//! `lezreg claim <module>`: runs the honest three-way verification check (Leg 1 LNS name record,
//! Leg 2 repository `metadata.json` author, Leg 3 release `.lgx` hashes) and prints the verdict.
//!
//! For a name held in trust by the directory account, also checks the claim
//! ([`lezreg_sdk::check_trust_claim`]) and prints the transfer step the directory account runs
//! once it passes (PLAN-APP-REGISTRY-v2 §4.3). The name goes only to the account the trust
//! record's repository names in its own `.well-known/lns-claim.txt`, read by this tool from
//! GitHub, never to an account a claimant asks for (`--to` is only checked against it); the
//! entry the trust record names, `metadata.json` and a release on that repository must agree.
//! Local fixtures (`--profile-file`, `--metadata-file`, `--claim-file`, `--lgx`, …) run the same
//! checks offline but never make a transfer ready.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;
use lezreg_sdk::{
    AppVerdict, ClaimFileInput, HttpRpc, LegOutcome, LnsAppState, ObservedReleaseFile, Registry,
    ReleaseCheckInput, ReleaseFileEvidence, RepoMetadataInput, TrustClaimInput, TrustRecord,
    VerificationResult, VerifyAppInput,
    app_autofill::suggest_lns_name,
    app_descriptor::{is_entry_module_name, shell_quote},
    apps::{self, AppRecord, Forward, Names},
    check_trust_claim, github,
    lgx::Contents,
    lns::{self, Profile},
    text::shown,
    verify_app_entry,
};
use lezreg_types::{AccountId, Entry, pda::sha256};
use serde_json::{Value, json};

use crate::{args, out::Out};

#[derive(Args, Clone, Debug)]
pub struct ClaimArgs {
    /// Basecamp module name to check or claim (e.g. `bosphorus_ui`).
    pub module: String,
    /// LNS name to check (defaults to the registry entry's LNS name or suggested name).
    #[arg(long)]
    pub name: Option<String>,
    /// Repository URL (`https://github.com/owner/repo`).
    #[arg(long)]
    pub repo: Option<String>,
    /// The account the claimant asked for: only checked against the repository's
    /// `.well-known/lns-claim.txt`, which alone names the recipient.
    #[arg(long)]
    pub to: Option<String>,
    /// Directory trust account ID holding the name in trust (printed in transfer steps).
    #[arg(long)]
    pub directory_account: Option<String>,
    /// Local JSON fixture representing the LNS profile (`{"name": ..., "texts": [[k,v], ...], "forwarded_profile"?: ...}`).
    #[arg(long)]
    pub profile_file: Option<PathBuf>,
    /// Local `metadata.json` file (offline / testing).
    #[arg(long)]
    pub metadata_file: Option<PathBuf>,
    /// Local release evidence JSON fixture (offline / testing).
    #[arg(long)]
    pub release_file: Option<PathBuf>,
    /// Local `.lgx` file(s) to hash and check (repeatable, offline / testing).
    #[arg(long = "lgx")]
    pub lgx_files: Vec<PathBuf>,
    /// Download URL origin to associate with local `--lgx` files (defaults to `<repo>/releases/download/<ver>/<file>`).
    #[arg(long)]
    pub download_url: Option<String>,
    /// Local `.well-known/lns-claim.txt` (offline / testing; never makes a transfer ready: the
    /// real one is read from the repository).
    #[arg(long)]
    pub claim_file: Option<PathBuf>,
}

/// Result of checking a held-in-trust claim for directory-account handover.
#[derive(Debug, Clone)]
pub struct TrustClaimCheck {
    pub lns_name: String,
    pub trust: TrustRecord,
    pub destination: Option<AccountId>,
    pub trust_record_ok: bool,
    pub entry_ok: bool,
    pub evidence_fetched: bool,
    pub metadata_ok: bool,
    pub claim_file_ok: Option<bool>,
    pub release_ok: bool,
    pub checks_passed: bool,
    pub failure_reasons: Vec<String>,
    pub transfer_steps: Vec<String>,
    pub developer_steps: Vec<String>,
}

/// Complete output of `evaluate_claim`.
#[derive(Debug, Clone)]
pub struct ClaimReport {
    pub module: String,
    pub lns_name: Option<String>,
    pub repo_url: Option<String>,
    pub verification: VerificationResult,
    pub trust_claim: Option<TrustClaimCheck>,
}

/// Parses a local JSON LNS profile fixture (`{"name": "...", "texts": [["k", "v"]], "forwarded_profile"?: ...}`).
pub fn parse_profile_fixture(text: &str) -> Result<(Option<Profile>, Option<Profile>)> {
    let v: Value = serde_json::from_str(text).context("profile fixture is not valid JSON")?;
    if v.is_null() {
        return Ok((None, None));
    }
    let parse_one = |obj: &Value| -> Result<Profile> {
        let o = obj
            .as_object()
            .ok_or_else(|| anyhow!("profile fixture must be a JSON object"))?;
        let name = o
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("profile fixture missing string `name`"))?;
        let name = lns::parse_name(name)
            .map_err(|e| anyhow!("profile fixture invalid `name`: {e}"))?;
        let mut texts = Vec::new();
        if let Some(arr) = o.get("texts").and_then(Value::as_array) {
            for (i, item) in arr.iter().enumerate() {
                let pair = item
                    .as_array()
                    .filter(|a| a.len() == 2)
                    .ok_or_else(|| anyhow!("profile fixture texts[{i}] must be [key, value]"))?;
                let k = pair[0]
                    .as_str()
                    .ok_or_else(|| anyhow!("profile fixture texts[{i}][0] must be string"))?;
                let val = pair[1]
                    .as_str()
                    .ok_or_else(|| anyhow!("profile fixture texts[{i}][1] must be string"))?;
                texts.push((k.to_owned(), val.to_owned()));
            }
        }
        Ok(Profile { name, texts })
    };
    let primary = if v.get("profile").is_some() {
        if v["profile"].is_null() {
            None
        } else {
            Some(parse_one(&v["profile"])?)
        }
    } else {
        Some(parse_one(&v)?)
    };
    let forwarded = match v.get("forwarded_profile") {
        None | Some(Value::Null) => None,
        Some(fp) => Some(parse_one(fp)?),
    };
    Ok((primary, forwarded))
}

/// Parses a local JSON release evidence fixture for Leg 3.
pub fn parse_release_evidence_fixture(text: &str) -> Result<ReleaseCheckInput> {
    let v: Value = serde_json::from_str(text).context("release evidence fixture is not JSON")?;
    if v.is_null() {
        return Ok(ReleaseCheckInput::NoRelease);
    }
    let arr = v
        .get("files")
        .and_then(Value::as_array)
        .or_else(|| v.as_array())
        .ok_or_else(|| anyhow!("release evidence fixture must be an array or `{{\"files\": [...]}}`"))?;
    let mut files = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let o = item
            .as_object()
            .ok_or_else(|| anyhow!("release evidence files[{i}] must be an object"))?;
        let module = o
            .get("module")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release evidence files[{i}].module missing"))?
            .to_owned();
        let file = o
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release evidence files[{i}].file missing"))?
            .to_owned();
        let download_url = o
            .get("download_url")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release evidence files[{i}].download_url missing"))?
            .to_owned();
        let sha_s = o
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release evidence files[{i}].sha256 missing"))?;
        let file_sha = args::hex32(sha_s, &format!("files[{i}].sha256"))?;
        let evidence = if let Some(cr) = o.get("computed_root").and_then(Value::as_str) {
            let mr = o
                .get("manifest_root")
                .and_then(Value::as_str)
                .unwrap_or(cr);
            let ms = o
                .get("manifest_sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("files[{i}].manifest_sha256 missing"))?;
            let mname = o
                .get("manifest_name")
                .and_then(Value::as_str)
                .unwrap_or(&module)
                .to_owned();
            let mver = o
                .get("manifest_version")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("files[{i}].manifest_version missing"))?
                .to_owned();
            let mauth = o
                .get("manifest_author")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("files[{i}].manifest_author missing"))?
                .to_owned();
            ReleaseFileEvidence::Full {
                computed_root: args::hex32(cr, &format!("files[{i}].computed_root"))?,
                manifest_root: args::hex32(mr, &format!("files[{i}].manifest_root"))?,
                manifest_sha256: args::hex32(ms, &format!("files[{i}].manifest_sha256"))?,
                manifest_name: mname,
                manifest_version: mver,
                manifest_author: mauth,
            }
        } else {
            let version = o
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_owned);
            ReleaseFileEvidence::DigestOnly { version }
        };
        files.push(ObservedReleaseFile {
            module,
            file,
            download_url,
            sha256: file_sha,
            evidence,
        });
    }
    Ok(ReleaseCheckInput::Files(files))
}

fn observed_from_local_lgx(
    paths: &[PathBuf],
    repo_url: Option<&str>,
    override_download_url: Option<&str>,
) -> Result<Vec<ObservedReleaseFile>> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let bytes =
            std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let contents = Contents::from_lgx(&bytes)
            .with_context(|| format!("invalid .lgx {}", path.display()))?;
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow!("invalid filename {}", path.display()))?
            .to_owned();
        let download_url = if let Some(u) = override_download_url {
            u.to_owned()
        } else if let Some(repo) = repo_url {
            format!(
                "{}/releases/download/v{}/{}",
                repo.trim_end_matches('/'),
                contents.manifest.version,
                file
            )
        } else {
            String::new()
        };
        out.push(ObservedReleaseFile {
            module: contents.manifest.name.clone(),
            file,
            download_url,
            sha256: contents.file_sha256().unwrap_or_else(|| sha256(&bytes)),
            evidence: ReleaseFileEvidence::Full {
                computed_root: contents.root,
                manifest_root: contents.manifest.root,
                manifest_sha256: contents.manifest_sha256,
                manifest_name: contents.manifest.name,
                manifest_version: contents.manifest.version,
                manifest_author: contents.manifest.author,
            },
        });
    }
    Ok(out)
}

fn collect_siblings(profile: Option<&Profile>, target_module: &str) -> BTreeMap<String, AppRecord> {
    let mut out = BTreeMap::new();
    let Some(p) = profile else {
        return out;
    };
    for (m, rec) in apps::apps_of(p) {
        if m != target_module {
            if let Ok(r) = rec {
                out.insert(m, r);
            }
        }
    }
    out
}

/// The SDK's claim check, in the shape `lezreg claim` reports.
fn trust_claim_report(
    input: &TrustClaimInput<'_>,
    lns_name: &str,
    trust: &TrustRecord,
) -> TrustClaimCheck {
    let c = check_trust_claim(input);
    let developer_steps = if c.ready {
        vec![
            format!("lezreg app record <{}.lgx>  # then run the printed `names set-text` command", input.module),
            format!(
                "lezreg add {} --module {} --name {lns_name}  # dry run: check the plan, then add --yes --plan-sha256 <printed hash>",
                shell_quote(&trust.repo),
                input.module
            ),
        ]
    } else {
        Vec::new()
    };
    TrustClaimCheck {
        lns_name: lns_name.to_owned(),
        trust: trust.clone(),
        destination: c.destination,
        trust_record_ok: c.trust_record_ok,
        entry_ok: c.entry_ok,
        evidence_fetched: c.evidence_fetched,
        metadata_ok: c.metadata_ok,
        claim_file_ok: Some(c.claim_file_ok),
        release_ok: c.release_ok,
        checks_passed: c.ready,
        failure_reasons: c.failure_reasons,
        transfer_steps: c.transfer_steps,
        developer_steps,
    }
}

/// What [`evaluate_claim_with`] reads from: the chain (LNS profiles, registry entries) and
/// GitHub. `lezreg claim` passes the live sequencer and [`github::Https`]; tests pass fixtures.
pub struct ClaimSources<'a> {
    pub profile: &'a mut dyn FnMut(&str) -> Result<Option<Profile>>,
    pub entry: &'a mut dyn FnMut(&AccountId) -> Result<Option<Entry>>,
    pub entries_named: &'a mut dyn FnMut(&str) -> Result<Vec<Entry>>,
    pub http: &'a dyn github::Http,
    /// The registry entry the verdict is about, its descriptor (bound into the verdict) and
    /// whether the entry's author holds the claimed LNS name (C1).
    pub bound: Option<ClaimBound>,
}

/// What a claim check about one registry entry is bound to.
pub struct ClaimBound {
    pub binding: lezreg_sdk::VerifyBinding,
    pub descriptor: Option<lezreg_sdk::AppDescriptor>,
    pub author_holds_name: Option<bool>,
}

/// The claim check against the live chain and GitHub (or, with fixtures, offline).
pub fn evaluate_claim(
    args: &ClaimArgs,
    rpc: Option<&str>,
    registry: Option<&Registry<HttpRpc>>,
    lns_id: Option<&str>,
) -> Result<ClaimReport> {
    evaluate_claim_bound(args, rpc, registry, lns_id, None)
}

/// [`evaluate_claim`] for one registry entry: the verdict is bound to it, its descriptor is
/// checked against the LNS record, and its author (the third item) must hold the name.
pub fn evaluate_claim_bound(
    args: &ClaimArgs,
    rpc: Option<&str>,
    registry: Option<&Registry<HttpRpc>>,
    lns_id: Option<&str>,
    bound: Option<(lezreg_sdk::VerifyBinding, Option<lezreg_sdk::AppDescriptor>, AccountId)>,
) -> Result<ClaimReport> {
    let mut names = match (rpc, lns_id) {
        (Some(rpc_url), Some(lns_str)) => {
            let lns_prog = AccountId::from_base58(lns_str.trim())
                .ok_or_else(|| anyhow!("--lns is not a base58 program id: {lns_str}"))?;
            Some(Names::new(HttpRpc::new(rpc_url), lns_prog))
        }
        _ => None,
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let bound = match bound {
        Some((binding, descriptor, author)) => {
            let author_holds_name = match (names.as_mut(), args.name.as_deref()) {
                (Some(nm), Some(n)) => Some(nm.held_by(n, &author, now_ms)?),
                _ => None,
            };
            Some(ClaimBound { binding, descriptor, author_holds_name })
        }
        None => None,
    };
    let mut profile = |n: &str| -> Result<Option<Profile>> {
        match names.as_mut() {
            Some(nm) => Ok(nm.profile(n, now_ms)?),
            None => Ok(None),
        }
    };
    let mut entry = |a: &AccountId| -> Result<Option<Entry>> {
        match registry {
            Some(r) => Ok(r.entry(a)?),
            None => Ok(None),
        }
    };
    let mut entries_named = |m: &str| -> Result<Vec<Entry>> {
        match registry {
            Some(r) => Ok(r.by_name(m, 20)?.into_iter().filter_map(|i| i.entry).collect()),
            None => Ok(Vec::new()),
        }
    };
    let http = github::Https::default();
    evaluate_claim_with(
        args,
        ClaimSources { profile: &mut profile, entry: &mut entry, entries_named: &mut entries_named, http: &http, bound },
    )
}

/// [`evaluate_claim`] with its sources given.
pub fn evaluate_claim_with(args: &ClaimArgs, src: ClaimSources<'_>) -> Result<ClaimReport> {
    if !is_entry_module_name(&args.module) {
        bail!("invalid module name \"{}\"", shown(&args.module));
    }
    // A profile fixture makes the run offline (nothing is read from the chain or GitHub). Any
    // other file replaces only its own source; whatever was handed in rather than read by this
    // tool is checked but never makes a transfer ready.
    let fixtures = args.profile_file.is_some();

    let account = |s: &str, flag: &str| -> Result<AccountId> {
        let bare = s.trim().strip_prefix("Public/").unwrap_or(s.trim());
        AccountId::from_base58(bare).ok_or_else(|| anyhow!("{flag} '{s}' is not an account id"))
    };
    let destination = args.to.as_deref().map(|s| account(s, "--to")).transpose()?;
    let directory_account = args.directory_account.as_deref().map(|s| account(s, "--directory-account")).transpose()?;

    // The LNS name and repository: from the flags, else from the one entry using this module.
    let mut lns_name = args.name.clone();
    let mut repo_url = args.repo.clone();
    if (lns_name.is_none() || repo_url.is_none()) && !fixtures {
        let named = (src.entries_named)(&args.module)?;
        match named.as_slice() {
            [] => {}
            [e] => {
                if lns_name.is_none() {
                    lns_name = lezreg_sdk::app_verify::parse_lns_author_claim(&e.author_label).ok().flatten();
                }
                if repo_url.is_none() && !e.source.repo.is_empty() {
                    repo_url = Some(e.source.repo.clone());
                }
            }
            many => bail!(
                "{} entries use module \"{}\": pass --name and --repo for the one to check",
                many.len(),
                shown(&args.module)
            ),
        }
    }

    // The LNS profile: a fixture, or the chain.
    let (profile, forwarded_profile) = if let Some(pf) = &args.profile_file {
        let text = std::fs::read_to_string(pf).with_context(|| format!("cannot read {}", pf.display()))?;
        let (p, fp) = parse_profile_fixture(&text)?;
        if lns_name.is_none() {
            lns_name = p.as_ref().map(|pr| pr.name.clone());
        }
        (p, fp)
    } else {
        let target = lns_name.clone().unwrap_or_else(|| suggest_lns_name(&args.module));
        lns_name = Some(target.clone());
        if fixtures {
            (None, None)
        } else {
            let p = (src.profile)(&target)?;
            let fp = match p.as_ref().map(|pr| apps::forward_of(&pr.name, pr)) {
                Some(Forward::To(t)) => (src.profile)(&t)?,
                _ => None,
            };
            (p, fp)
        }
    };

    let lns_state = LnsAppState::from_profiles(lns_name.as_deref(), &args.module, profile.as_ref(), forwarded_profile.as_ref());

    // A held-in-trust name is checked against the repository its trust record names.
    if repo_url.is_none() {
        if let LnsAppState::HeldInTrust { trust, .. } = &lns_state {
            repo_url = Some(trust.repo.clone());
        }
    }
    let gh = if fixtures { None } else { repo_url.as_deref().and_then(github::github_repo) };
    let not_github = || "not a GitHub repository (https://github.com/<owner>/<repo>): pass --metadata-file and --lgx to check offline".to_owned();

    // Leg 2: metadata.json, read from the repository's HEAD.
    let metadata = if let Some(mf) = &args.metadata_file {
        if mf.exists() {
            RepoMetadataInput::Present(std::fs::read_to_string(mf).with_context(|| format!("cannot read {}", mf.display()))?)
        } else {
            RepoMetadataInput::Missing
        }
    } else if fixtures {
        RepoMetadataInput::Missing
    } else if let Some((o, r)) = &gh {
        github::fetch_metadata(src.http, o, r, "metadata.json")
    } else {
        RepoMetadataInput::Unavailable(not_github())
    };

    // Leg 3: release files: given, else the repository's releases (SHA-256 digests).
    let (release_candidates, release_fetched) = if let Some(rf) = &args.release_file {
        let text = std::fs::read_to_string(rf).with_context(|| format!("cannot read {}", rf.display()))?;
        (vec![parse_release_evidence_fixture(&text)?], false)
    } else if !args.lgx_files.is_empty() {
        let files = observed_from_local_lgx(&args.lgx_files, repo_url.as_deref(), args.download_url.as_deref())?;
        (vec![ReleaseCheckInput::Files(files)], false)
    } else if fixtures {
        (vec![ReleaseCheckInput::NoRelease], false)
    } else if let Some((o, r)) = &gh {
        // About an entry, the query is its descriptor's (version, each file's module: N3).
        let q = match &src.bound {
            Some(b) => github::ReleaseQuery::for_descriptor(&args.module, b.descriptor.as_ref()),
            None => github::ReleaseQuery { module: args.module.clone(), version: None, file_modules: Vec::new() },
        };
        (github::fetch_releases(src.http, o, r, &q).all(), true)
    } else {
        (vec![ReleaseCheckInput::Unavailable(not_github())], false)
    };

    let active_profile = forwarded_profile.as_ref().or(profile.as_ref());
    let sibling_records = collect_siblings(active_profile, &args.module);

    let mut verification: Option<(ReleaseCheckInput, VerificationResult)> = None;
    for cand in &release_candidates {
        let v = verify_app_entry(&VerifyAppInput {
            module: args.module.clone(),
            repo_url: repo_url.clone(),
            lns: lns_state.clone(),
            metadata: metadata.clone(),
            release: cand.clone(),
            sibling_records: sibling_records.clone(),
            binding: src.bound.as_ref().map(|b| b.binding.clone()),
            descriptor: src.bound.as_ref().and_then(|b| b.descriptor.clone()),
            author_holds_name: src.bound.as_ref().and_then(|b| b.author_holds_name),
        });
        let passed = v.leg3 == LegOutcome::Passed;
        if verification.is_none() || passed {
            verification = Some((cand.clone(), v));
        }
        if passed {
            break;
        }
    }
    let (_, verification) = verification.ok_or_else(|| anyhow!("no release input"))?;

    let trust_claim = match &lns_state {
        LnsAppState::HeldInTrust { name, trust } => {
            let claim_file = if let Some(p) = &args.claim_file {
                ClaimFileInput::Given(std::fs::read_to_string(p).with_context(|| format!("cannot read {}", p.display()))?)
            } else if fixtures {
                ClaimFileInput::Missing
            } else if let Some((o, r)) = &gh {
                github::fetch_claim_file(src.http, o, r)
            } else {
                ClaimFileInput::Unavailable(not_github())
            };
            let trust_entry = if fixtures { None } else { (src.entry)(&trust.entry)? };
            // The first release candidate the claim accepts, else the first.
            let mut chosen: Option<TrustClaimCheck> = None;
            for cand in &release_candidates {
                let tc = trust_claim_report(
                    &TrustClaimInput {
                        module: &args.module,
                        lns_name: name,
                        trust,
                        trust_entry: trust_entry.as_ref(),
                        repo_url: repo_url.as_deref(),
                        metadata: &metadata,
                        metadata_fetched: args.metadata_file.is_none() && gh.is_some(),
                        release: cand,
                        release_fetched,
                        claim_file: &claim_file,
                        to: destination,
                        directory_account,
                    },
                    name,
                    trust,
                );
                let ready = tc.checks_passed;
                if chosen.is_none() || ready {
                    chosen = Some(tc);
                }
                if ready {
                    break;
                }
            }
            chosen
        }
        _ => None,
    };

    Ok(ClaimReport {
        module: args.module.clone(),
        lns_name,
        repo_url,
        verification,
        trust_claim,
    })
}

fn leg_outcome_text(leg: &LegOutcome) -> String {
    match leg {
        LegOutcome::Passed => "PASS".into(),
        LegOutcome::NotChecked => "not checked".into(),
        LegOutcome::Failed(check, reason) => format!("FAIL ({}): {reason}", check.code()),
        LegOutcome::Unchecked(reason) => format!("UNCHECKED: {reason}"),
    }
}

fn leg_outcome_json(leg: &LegOutcome) -> Value {
    match leg {
        LegOutcome::Passed => json!({"status": "passed"}),
        LegOutcome::NotChecked => json!({"status": "not_checked"}),
        LegOutcome::Failed(check, reason) => json!({
            "status": "failed",
            "check": check.code(),
            "reason": reason,
        }),
        LegOutcome::Unchecked(reason) => json!({
            "status": "unchecked",
            "reason": reason,
        }),
    }
}

pub fn report_to_json(r: &ClaimReport) -> Value {
    let v = &r.verification;
    let trust_json = r.trust_claim.as_ref().map(|tc| {
        json!({
            "lns_name": tc.lns_name,
            "holder": tc.trust.holder,
            "repo": tc.trust.repo,
            "entry": tc.trust.entry.to_base58(),
            "destination": tc.destination.map(|d| d.to_base58()),
            "trust_record_ok": tc.trust_record_ok,
            "entry_ok": tc.entry_ok,
            "evidence_fetched": tc.evidence_fetched,
            "metadata_ok": tc.metadata_ok,
            "claim_file_ok": tc.claim_file_ok,
            "release_ok": tc.release_ok,
            "transfer_ready": tc.checks_passed,
            "failure_reasons": tc.failure_reasons,
            "transfer_steps": tc.transfer_steps,
            "developer_steps": tc.developer_steps,
        })
    });
    json!({
        "module": r.module,
        "lns_name": r.lns_name,
        "repo": r.repo_url,
        "verdict": v.verdict.status(),
        "reason": v.reason,
        "failed_check": v.failed_check.map(|c| c.code()),
        "failed_leg": v.failed_leg.map(|l| l.label()),
        "leg1_lns": leg_outcome_json(&v.leg1),
        "leg2_metadata": leg_outcome_json(&v.leg2),
        "leg3_release": leg_outcome_json(&v.leg3),
        "publisher": v.publisher,
        "forwarded_from": v.forwarded_from,
        "version": v.version,
        "unchecked_siblings": v.unchecked_siblings,
        "held_in_trust": r.trust_claim.is_some(),
        "trust_claim": trust_json,
    })
}

pub fn run(
    out: &mut Out,
    args: ClaimArgs,
    rpc: Option<String>,
    registry: Option<Registry<HttpRpc>>,
    lns_id: Option<&str>,
) -> Result<()> {
    let report = evaluate_claim(&args, rpc.as_deref(), registry.as_ref(), lns_id)?;
    let v = &report.verification;
    out.text(&format!(
        "claim check  {}  ->  {}",
        report.module,
        v.verdict.status()
    ));
    out.text(&format!("  reason        {}", v.reason));
    out.text(&format!("  leg 1 (LNS)   {}", leg_outcome_text(&v.leg1)));
    out.text(&format!("  leg 2 (repo)  {}", leg_outcome_text(&v.leg2)));
    out.text(&format!("  leg 3 (.lgx)  {}", leg_outcome_text(&v.leg3)));
    if let Some(pub_name) = &v.publisher {
        out.text(&format!("  publisher     lns:{pub_name}"));
    }
    if let Some(ver) = &v.version {
        out.text(&format!("  version       {ver}"));
    }
    if !v.unchecked_siblings.is_empty() {
        out.text(&format!(
            "  unchecked siblings  {}",
            v.unchecked_siblings.join(", ")
        ));
    }

    if let Some(tc) = &report.trust_claim {
        out.text(&format!(
            "\nheld in trust  lns://{}  (holder: {}, entry: {})",
            tc.lns_name, tc.trust.holder, tc.trust.entry
        ));
        out.text(&format!(
            "  claim checks  trust_record={}  entry={}  metadata={}  release={}{}",
            if tc.trust_record_ok { "PASS" } else { "FAIL" },
            if tc.entry_ok { "PASS" } else { "FAIL" },
            if tc.metadata_ok { "PASS" } else { "FAIL" },
            if tc.release_ok { "PASS" } else { "FAIL" },
            tc.claim_file_ok
                .map(|ok| format!("  claim_proof={}", if ok { "PASS" } else { "FAIL" }))
                .unwrap_or_default()
        ));
        if tc.checks_passed {
            out.text("  transfer      READY — directory account runs:");
            for (i, step) in tc.transfer_steps.iter().enumerate() {
                out.text(&format!("    {}. {step}", i + 1));
            }
            out.text("  developer follow-up after transfer:");
            for (i, step) in tc.developer_steps.iter().enumerate() {
                out.text(&format!("    {}. {step}", i + 4));
            }
        } else {
            out.text("  transfer      BLOCKED — checks did not pass:");
            for reason in &tc.failure_reasons {
                out.text(&format!("    - {reason}"));
            }
        }
    }

    out.json(report_to_json(&report));

    if v.verdict == AppVerdict::Mismatch {
        crate::FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::add_cmd::test_fixtures::build_lgx;
    use lezreg_sdk::{
        app_verify::TRUST_KEY,
        apps::{AppRecord, Release},
    };

    fn base_args(module: &str) -> ClaimArgs {
        ClaimArgs {
            module: module.into(),
            name: None,
            repo: None,
            to: None,
            directory_account: None,
            profile_file: None,
            metadata_file: None,
            release_file: None,
            lgx_files: Vec::new(),
            download_url: None,
            claim_file: None,
        }
    }

    #[test]
    fn claim_verified_passes_all_three_legs_offline() {
        let dir = std::env::temp_dir().join(format!("lezreg-claim-ok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let (lgx_bytes, root, msha) = build_lgx(
            "bosphorus_ui",
            "0.2.0",
            "lns:bosphorus",
            &[("variants/darwin-arm64/bosphorus_ui.dylib", b"payload")],
        );
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        std::fs::write(&lgx_path, &lgx_bytes).unwrap();

        let rec = AppRecord {
            releases: vec![Release {
                root,
                sha256: Some(sha256(&lgx_bytes)),
                manifest: Some(msha),
                version: Some("0.2.0".into()),
            }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };
        let profile_path = dir.join("profile.json");
        std::fs::write(
            &profile_path,
            json!({
                "name": "bosphorus",
                "texts": [["app.bosphorus_ui", rec.to_value().unwrap()]]
            })
            .to_string(),
        )
        .unwrap();

        let meta_path = dir.join("metadata.json");
        std::fs::write(
            &meta_path,
            r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#,
        )
        .unwrap();

        let mut args = base_args("bosphorus_ui");
        args.name = Some("bosphorus".into());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.profile_file = Some(profile_path);
        args.metadata_file = Some(meta_path);
        args.lgx_files = vec![lgx_path];

        let report = evaluate_claim(&args, None, None, None).unwrap();
        assert_eq!(report.verification.verdict, AppVerdict::Verified);
        assert_eq!(report.verification.publisher.as_deref(), Some("bosphorus"));
        assert_eq!(report.verification.leg1, LegOutcome::Passed);
        assert_eq!(report.verification.leg2, LegOutcome::Passed);
        assert_eq!(report.verification.leg3, LegOutcome::Passed);
        assert!(report.trust_claim.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_mismatch_catches_spoofed_origin_and_tampered_file() {
        let dir = std::env::temp_dir().join(format!("lezreg-claim-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let (lgx_bytes, root, msha) = build_lgx(
            "bosphorus_ui",
            "0.2.0",
            "lns:bosphorus",
            &[("variants/darwin-arm64/bosphorus_ui.dylib", b"payload")],
        );
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        std::fs::write(&lgx_path, &lgx_bytes).unwrap();

        let rec = AppRecord {
            releases: vec![Release {
                root,
                sha256: Some(sha256(&lgx_bytes)),
                manifest: Some(msha),
                version: Some("0.2.0".into()),
            }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };
        let profile_path = dir.join("profile.json");
        std::fs::write(
            &profile_path,
            json!({
                "name": "bosphorus",
                "texts": [["app.bosphorus_ui", rec.to_value().unwrap()]]
            })
            .to_string(),
        )
        .unwrap();
        let meta_path = dir.join("metadata.json");
        std::fs::write(
            &meta_path,
            r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#,
        )
        .unwrap();

        let mut args = base_args("bosphorus_ui");
        args.name = Some("bosphorus".into());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.profile_file = Some(profile_path);
        args.metadata_file = Some(meta_path);
        args.lgx_files = vec![lgx_path];
        args.download_url = Some("https://github.com/evil-fork/bosphorus/releases/download/v0.2.0/bosphorus_ui-0.2.0.lgx".into());

        let report = evaluate_claim(&args, None, None, None).unwrap();
        assert_eq!(report.verification.verdict, AppVerdict::Mismatch);
        assert_eq!(
            report.verification.failed_check,
            Some(lezreg_sdk::FailedCheck::ReleaseOriginMismatch)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn trust_fixture() -> (TrustRecord, Profile, Entry) {
        let trust = TrustRecord {
            module: "bosphorus_ui".into(),
            repo: "https://github.com/merkle-groot/bosphorus".into(),
            entry: AccountId([0x88; 32]),
            holder: "Directory Trust Account".into(),
        };
        let profile = Profile { name: "bosphorus".into(), texts: vec![(TRUST_KEY.into(), trust.to_value().unwrap())] };
        let entry = Entry {
            schema: 1,
            kind: 1,
            flags: 0,
            program: lezreg_sdk::app_id("bosphorus_ui").unwrap(),
            author: AccountId([0x77; 32]),
            registrant: AccountId([0x77; 32]),
            name: "bosphorus_ui".into(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: String::new(),
            tags: vec!["app".into(), "in-trust".into()],
            idl: lezreg_types::ContentRef { cid: Vec::new(), sha256: [0; 32], size: 1, peer_hint: None },
            source: lezreg_types::SourceRef { repo: trust.repo.clone(), commit: vec![0; 20], docker_root: ".".into(), archive: None },
            build: lezreg_sdk::no_program_build("bosphorus_ui", "metadata.json"),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        };
        (trust, profile, entry)
    }

    /// The live path with fixture answers: profile and entry from the "chain", the rest from
    /// "GitHub".
    fn run_online(args: &ClaimArgs, http: &github::testing::Fixtures, entry_found: bool) -> ClaimReport {
        let (trust, profile, entry) = trust_fixture();
        let mut prof = |n: &str| -> Result<Option<Profile>> { Ok((n == "bosphorus").then(|| profile.clone())) };
        let mut ent = |a: &AccountId| -> Result<Option<Entry>> { Ok((entry_found && *a == trust.entry).then(|| entry.clone())) };
        let mut named = |_: &str| -> Result<Vec<Entry>> { Ok(Vec::new()) };
        evaluate_claim_with(args, ClaimSources { profile: &mut prof, entry: &mut ent, entries_named: &mut named, http, bound: None }).unwrap()
    }

    fn github_answers(claim: Option<&str>) -> github::testing::Fixtures {
        let (o, r) = ("merkle-groot", "bosphorus");
        let mut f = github::testing::Fixtures::default()
            .with(&github::metadata_url(o, r, "metadata.json"), 200, r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#)
            .with(&github::releases_url(o, r), 200, &github::testing::releases_fixture(o, r, &"aa".repeat(32)));
        if let Some(c) = claim {
            f = f.with(&github::claim_file_url(o, r), 200, c);
        }
        f
    }

    #[test]
    fn c3_held_in_trust_transfers_only_to_the_repository_named_account() {
        let dev = AccountId([0x99; 32]);
        let attacker = AccountId([0x66; 32]);
        let dir_acct = AccountId([0x77; 32]);
        let claim = format!("# developer proof\ntransfer lns:bosphorus to {dev}\n");
        let mut args = base_args("bosphorus_ui");
        args.name = Some("bosphorus".into());
        args.directory_account = Some(dir_acct.to_base58());

        let report = run_online(&args, &github_answers(Some(&claim)), true);
        assert_eq!(report.verification.verdict, AppVerdict::ListedHeldInTrust);
        let tc = report.trust_claim.as_ref().expect("trust claim evaluated");
        assert!(tc.checks_passed, "reasons: {:?}", tc.failure_reasons);
        assert_eq!(tc.destination, Some(dev));
        // N9: the trust record goes first, while the directory still holds the name.
        assert_eq!(tc.transfer_steps[0], "names delete-text bosphorus trust");
        assert_eq!(tc.transfer_steps[1], format!("names transfer bosphorus --to {dev} --from {dir_acct}"));
        assert!(tc.transfer_steps[2].contains(&AccountId([0x88; 32]).to_base58()));

        // The claimant's own `--to` never becomes the recipient.
        let mut a2 = args.clone();
        a2.to = Some(attacker.to_base58());
        let r = run_online(&a2, &github_answers(Some(&claim)), true);
        let tc = r.trust_claim.unwrap();
        assert!(!tc.checks_passed && tc.transfer_steps.is_empty());

        // No claim file on the repository, two recipients, or the entry not on chain: refused.
        for (c, found) in [
            (None, true),
            (Some(format!("{claim}transfer lns:bosphorus to {attacker}\n")), true),
            (Some(claim.clone()), false),
        ] {
            let r = run_online(&args, &github_answers(c.as_deref()), found);
            let tc = r.trust_claim.unwrap();
            assert!(!tc.checks_passed && tc.transfer_steps.is_empty(), "{c:?} {found}");
        }
    }

    #[test]
    fn claim_live_name_with_a_local_lgx_still_verifies() {
        let dir = std::env::temp_dir().join(format!("lezreg-claim-live-lgx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (lgx_bytes, root, msha) = build_lgx("bosphorus_ui", "0.2.0", "lns:bosphorus", &[("variants/darwin-arm64/bosphorus_ui.dylib", b"payload")]);
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        std::fs::write(&lgx_path, &lgx_bytes).unwrap();
        let rec = AppRecord {
            releases: vec![Release { root, sha256: Some(sha256(&lgx_bytes)), manifest: Some(msha), version: Some("0.2.0".into()) }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };
        let profile = Profile { name: "bosphorus".into(), texts: vec![("app.bosphorus_ui".into(), rec.to_value().unwrap())] };
        let mut args = base_args("bosphorus_ui");
        args.name = Some("bosphorus".into());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.lgx_files = vec![lgx_path];
        let http = github_answers(None);
        let mut prof = |n: &str| -> Result<Option<Profile>> { Ok((n == "bosphorus").then(|| profile.clone())) };
        let mut ent = |_: &AccountId| -> Result<Option<Entry>> { Ok(None) };
        let mut named = |_: &str| -> Result<Vec<Entry>> { Ok(Vec::new()) };
        let report = evaluate_claim_with(&args, ClaimSources { profile: &mut prof, entry: &mut ent, entries_named: &mut named, http: &http, bound: None }).unwrap();
        assert_eq!(report.verification.verdict, AppVerdict::Verified, "{}", report.verification.reason);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn c3_fixture_evidence_never_makes_a_transfer_ready() {
        let dir = std::env::temp_dir().join(format!("lezreg-claim-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (_, profile, _) = trust_fixture();
        let attacker = AccountId([0x66; 32]);
        let profile_path = dir.join("profile.json");
        std::fs::write(&profile_path, json!({"name": "bosphorus", "texts": profile.texts}).to_string()).unwrap();
        let meta_path = dir.join("metadata.json");
        std::fs::write(&meta_path, r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#).unwrap();
        let claim_path = dir.join("lns-claim.txt");
        std::fs::write(&claim_path, format!("transfer lns:bosphorus to {attacker}\n")).unwrap();
        let (lgx_bytes, _, _) = build_lgx("bosphorus_ui", "0.2.0", "lns:bosphorus", &[("variants/darwin-arm64/bosphorus_ui.dylib", b"payload")]);
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        std::fs::write(&lgx_path, &lgx_bytes).unwrap();

        let mut args = base_args("bosphorus_ui");
        args.name = Some("bosphorus".into());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.to = Some(attacker.to_base58());
        args.profile_file = Some(profile_path);
        args.metadata_file = Some(meta_path);
        args.claim_file = Some(claim_path);
        args.lgx_files = vec![lgx_path];

        let report = evaluate_claim(&args, None, None, None).unwrap();
        let tc = report.trust_claim.as_ref().expect("trust claim evaluated");
        assert!(!tc.checks_passed);
        assert!(tc.transfer_steps.is_empty());
        assert!(!tc.evidence_fetched);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
