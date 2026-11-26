//! `lezreg claim <module>`: runs the honest three-way verification check (Leg 1 LNS name record,
//! Leg 2 repository `metadata.json` author, Leg 3 release `.lgx` hashes) and prints the verdict.
//!
//! For a name held in trust by the directory account, also checks developer repo control
//! (`metadata.json` author + module, optional `.well-known/lns-claim.txt`, and release `.lgx`
//! hashes if present) and prints the exact transfer step the directory account runs once the
//! checks pass (PLAN-APP-REGISTRY-v2 §4.3, BUILD-2 Part 2).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;
use lezreg_sdk::{
    AppVerdict, HttpRpc, LegOutcome, LnsAppState, ObservedReleaseFile, Registry, ReleaseCheckInput,
    ReleaseFileEvidence, RepoMetadata, RepoMetadataInput, TrustRecord, VerificationResult,
    VerifyAppInput,
    app_autofill::suggest_lns_name,
    app_descriptor::{is_entry_module_name, is_safe_https_url},
    app_verify::{normalize_repo_url, parse_lns_author_claim, same_repo_origin},
    apps::{self, AppRecord, Forward, Names},
    lgx::Contents,
    lns::{self, Profile},
    text::shown,
    verify_app_entry,
};
use lezreg_types::{AccountId, pda::sha256};
use serde_json::{Value, json};

use crate::{add_cmd::parse_github_repo, args, out::Out};

const MAX_REMOTE_JSON: u64 = 256 * 1024;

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
    /// Developer's destination LEZ account ID (for held-in-trust directory transfer step).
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
    /// Local `.well-known/lns-claim.txt` proof file (`transfer lns:<name> to <AccountId>`).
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

/// Parses `.well-known/lns-claim.txt` for a line `transfer lns:<name> to <AccountId>`.
pub fn parse_claim_proof(text: &str) -> Result<(String, AccountId)> {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() == 4
            && parts[0].eq_ignore_ascii_case("transfer")
            && parts[2].eq_ignore_ascii_case("to")
        {
            let name = lns::parse_name(parts[1])
                .map_err(|e| anyhow!("claim proof LNS name \"{}\": {e}", shown(parts[1])))?;
            let bare = parts[3].strip_prefix("Public/").unwrap_or(parts[3]);
            let dest = AccountId::from_base58(bare)
                .ok_or_else(|| anyhow!("claim proof destination \"{}\" is not a valid base58 account id", shown(parts[3])))?;
            return Ok((name, dest));
        }
    }
    bail!("claim proof must contain a line: transfer lns:<name> to <AccountId>")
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

fn fetch_remote_metadata(repo_url: &str) -> RepoMetadataInput {
    let Some((owner, repo)) = parse_github_repo(repo_url) else {
        return RepoMetadataInput::Unavailable("non-GitHub repository URL; pass --metadata-file".into());
    };
    let url = format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/metadata.json");
    if !is_safe_https_url(&url) {
        return RepoMetadataInput::Unavailable("unsafe URL".into());
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .max_redirects(2)
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    match agent.get(&url).header("User-Agent", "lezreg").call() {
        Ok(mut resp) => match resp.status().as_u16() {
            200..=299 => match resp
                .body_mut()
                .with_config()
                .limit(MAX_REMOTE_JSON)
                .read_to_string()
            {
                Ok(text) => RepoMetadataInput::Present(text),
                Err(e) => RepoMetadataInput::Unavailable(e.to_string()),
            },
            404 => RepoMetadataInput::Missing,
            code => RepoMetadataInput::Unavailable(format!("HTTP {code}")),
        },
        Err(e) => RepoMetadataInput::Unavailable(e.to_string()),
    }
}

fn evaluate_trust_claim(
    module: &str,
    lns_name: &str,
    trust: &TrustRecord,
    repo_url: Option<&str>,
    metadata: &RepoMetadataInput,
    release: &ReleaseCheckInput,
    destination: Option<AccountId>,
    claim_proof: Option<Result<(String, AccountId)>>,
    directory_account: Option<AccountId>,
) -> TrustClaimCheck {
    let mut failure_reasons = Vec::new();

    // 1. Trust record matches requested module and repo.
    let mut trust_record_ok = trust.module == module;
    if !trust_record_ok {
        failure_reasons.push(format!(
            "trust record on lns://{lns_name} is for module \"{}\", not \"{}\"",
            shown(&trust.module),
            shown(module)
        ));
    }
    if let Some(repo) = repo_url {
        if normalize_repo_url(&trust.repo) != normalize_repo_url(repo) {
            trust_record_ok = false;
            failure_reasons.push(format!(
                "trust record repo \"{}\" does not match \"{}\"",
                shown(&trust.repo),
                shown(repo)
            ));
        }
    }

    // 2. Repository default-branch metadata.json author == "lns:<lns_name>" & name == module.
    let metadata_ok = match metadata {
        RepoMetadataInput::Present(raw) => match RepoMetadata::parse(raw) {
            Ok(meta) => {
                let mut ok = true;
                if meta.name != module {
                    ok = false;
                    failure_reasons.push(format!(
                        "metadata.json names module \"{}\", expected \"{}\"",
                        shown(&meta.name),
                        shown(module)
                    ));
                }
                match meta.lns_author_claim() {
                    Ok(Some(claimed)) if claimed == lns_name => {}
                    Ok(Some(other)) => {
                        ok = false;
                        failure_reasons.push(format!(
                            "metadata.json claims \"lns:{other}\", expected \"lns:{lns_name}\""
                        ));
                    }
                    Ok(None) => {
                        ok = false;
                        failure_reasons.push(format!(
                            "metadata.json does not declare \"author\": \"lns:{lns_name}\""
                        ));
                    }
                    Err(e) => {
                        ok = false;
                        failure_reasons.push(format!("metadata.json has invalid LNS author: {e}"));
                    }
                }
                ok
            }
            Err(e) => {
                failure_reasons.push(format!("metadata.json is malformed: {e}"));
                false
            }
        },
        RepoMetadataInput::Missing => {
            failure_reasons.push("repository has no metadata.json".into());
            false
        }
        RepoMetadataInput::Unavailable(why) => {
            failure_reasons.push(format!("could not read metadata.json: {}", shown(why)));
            false
        }
    };

    // 3. Optional .well-known/lns-claim.txt binding destination LEZ account to repo HEAD.
    let mut resolved_dest = destination;
    let claim_file_ok = match claim_proof {
        None => None,
        Some(Ok((proof_name, proof_dest))) => {
            let mut ok = true;
            if proof_name != lns_name {
                ok = false;
                failure_reasons.push(format!(
                    "claim proof names lns:{proof_name}, expected lns:{lns_name}"
                ));
            }
            if let Some(given_dest) = destination {
                if given_dest != proof_dest {
                    ok = false;
                    failure_reasons.push(format!(
                        "claim proof destination {proof_dest} does not match --to {given_dest}"
                    ));
                }
            } else {
                resolved_dest = Some(proof_dest);
            }
            Some(ok)
        }
        Some(Err(e)) => {
            failure_reasons.push(format!("claim proof invalid: {e}"));
            Some(false)
        }
    };

    // 4. Release .lgx checks (required when a release exists; source-only apps may have NoRelease).
    let release_ok = match release {
        ReleaseCheckInput::NoRelease => true,
        ReleaseCheckInput::Unavailable(why) => {
            failure_reasons.push(format!("could not check release files: {}", shown(why)));
            false
        }
        ReleaseCheckInput::Files(files) => {
            let mut ok = true;
            let mut saw_target = false;
            for f in files {
                if !same_repo_origin(&trust.repo, &f.download_url) {
                    ok = false;
                    failure_reasons.push(format!(
                        "{}: download URL \"{}\" does not belong to trust repo \"{}\"",
                        shown(&f.file),
                        shown(&f.download_url),
                        shown(&trust.repo)
                    ));
                }
                if f.module == module {
                    saw_target = true;
                }
                if let ReleaseFileEvidence::Full {
                    computed_root,
                    manifest_root,
                    manifest_name,
                    manifest_author,
                    ..
                } = &f.evidence
                {
                    if computed_root != manifest_root {
                        ok = false;
                        failure_reasons.push(format!("{}: recomputed Merkle root mismatch", shown(&f.file)));
                    }
                    if manifest_name != &f.module {
                        ok = false;
                        failure_reasons.push(format!(
                            "{}: manifest module \"{}\" != \"{}\"",
                            shown(&f.file),
                            shown(manifest_name),
                            shown(&f.module)
                        ));
                    }
                    if parse_lns_author_claim(manifest_author).ok().flatten().as_deref()
                        != Some(lns_name)
                    {
                        ok = false;
                        failure_reasons.push(format!(
                            "{}: manifest author \"{}\" does not claim lns:{lns_name}",
                            shown(&f.file),
                            shown(manifest_author)
                        ));
                    }
                }
            }
            if !saw_target {
                ok = false;
                failure_reasons.push(format!(
                    "release files do not contain a package for module \"{}\"",
                    shown(module)
                ));
            }
            ok
        }
    };

    let checks_passed =
        trust_record_ok && metadata_ok && release_ok && claim_file_ok.unwrap_or(true);

    let dest_display = resolved_dest
        .map(|d| d.to_base58())
        .unwrap_or_else(|| "<DeveloperAccountId>".into());
    let dir_note = directory_account
        .map(|d| format!(" --from {d}"))
        .unwrap_or_default();

    let transfer_steps = if checks_passed {
        vec![
            format!("names transfer {lns_name} --to {dest_display}{dir_note}"),
            format!("names delete-text {lns_name} trust"),
            format!("lezreg update --entry {} --tag delisted --yes", trust.entry),
        ]
    } else {
        Vec::new()
    };

    let developer_steps = if checks_passed {
        vec![
            format!("lezreg app record <{module}.lgx>  # then run the printed `names set-text` command"),
            format!("lezreg add {} --module {module} --name {lns_name} --yes", trust.repo),
        ]
    } else {
        Vec::new()
    };

    TrustClaimCheck {
        lns_name: lns_name.to_owned(),
        trust: trust.clone(),
        destination: resolved_dest,
        trust_record_ok,
        metadata_ok,
        claim_file_ok,
        release_ok,
        checks_passed,
        failure_reasons,
        transfer_steps,
        developer_steps,
    }
}

/// Pure/offline-friendly claim evaluator. Uses local fixtures when supplied and falls back to
/// live RPC/LNS/GitHub reads only when fixtures are omitted.
pub fn evaluate_claim(
    args: &ClaimArgs,
    rpc: Option<&str>,
    registry: Option<&Registry<HttpRpc>>,
    lns_id: Option<&str>,
) -> Result<ClaimReport> {
    if !is_entry_module_name(&args.module) {
        bail!("invalid module name \"{}\"", shown(&args.module));
    }

    let destination = args
        .to
        .as_deref()
        .map(|s| {
            let bare = s.trim().strip_prefix("Public/").unwrap_or(s.trim());
            AccountId::from_base58(bare).ok_or_else(|| anyhow!("--to '{s}' is not an account id"))
        })
        .transpose()?;
    let directory_account = args
        .directory_account
        .as_deref()
        .map(|s| {
            let bare = s.trim().strip_prefix("Public/").unwrap_or(s.trim());
            AccountId::from_base58(bare)
                .ok_or_else(|| anyhow!("--directory-account '{s}' is not an account id"))
        })
        .transpose()?;

    // Resolve LNS name & repo from flags, or from on-chain registry entry when online and no fixtures.
    let mut lns_name = args.name.clone();
    let mut repo_url = args.repo.clone();
    if (lns_name.is_none() || repo_url.is_none()) && args.profile_file.is_none() {
        if let Some(reg) = registry {
            if let Ok(entries) = reg.by_name(&args.module, 20) {
                if let Some(e) = entries.into_iter().filter_map(|i| i.entry).next() {
                    if lns_name.is_none() {
                        lns_name = parse_lns_author_claim(&e.author_label).ok().flatten();
                    }
                    if repo_url.is_none() && !e.source.repo.is_empty() {
                        repo_url = Some(e.source.repo);
                    }
                }
            }
        }
    }

    // Load LNS profile (fixture or live sequencer).
    let (profile, forwarded_profile) = if let Some(pf) = &args.profile_file {
        let text =
            std::fs::read_to_string(pf).with_context(|| format!("cannot read {}", pf.display()))?;
        let (p, fp) = parse_profile_fixture(&text)?;
        if lns_name.is_none() {
            lns_name = p.as_ref().map(|pr| pr.name.clone());
        }
        (p, fp)
    } else {
        let target_name = lns_name
            .clone()
            .unwrap_or_else(|| suggest_lns_name(&args.module));
        lns_name = Some(target_name.clone());
        if let (Some(rpc_url), Some(lns_str)) = (rpc, lns_id) {
            let lns_prog = AccountId::from_base58(lns_str.trim())
                .ok_or_else(|| anyhow!("--lns is not a base58 program id: {lns_str}"))?;
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            let mut names = Names::new(HttpRpc::new(rpc_url), lns_prog);
            let p = names.profile(&target_name, now_ms)?;
            let fp = match p.as_ref().map(|pr| apps::forward_of(&pr.name, pr)) {
                Some(Forward::To(t)) => names.profile(&t, now_ms)?,
                _ => None,
            };
            (p, fp)
        } else {
            (None, None)
        }
    };

    let lns_state = LnsAppState::from_profiles(
        lns_name.as_deref(),
        &args.module,
        profile.as_ref(),
        forwarded_profile.as_ref(),
    );

    // If held in trust and --repo was omitted, use trust.repo.
    if repo_url.is_none() {
        if let LnsAppState::HeldInTrust { trust, .. } = &lns_state {
            repo_url = Some(trust.repo.clone());
        }
    }

    // Leg 2: metadata.json
    let metadata = if let Some(mf) = &args.metadata_file {
        if mf.exists() {
            RepoMetadataInput::Present(
                std::fs::read_to_string(mf)
                    .with_context(|| format!("cannot read {}", mf.display()))?,
            )
        } else {
            RepoMetadataInput::Missing
        }
    } else if args.profile_file.is_some() {
        RepoMetadataInput::Missing
    } else if let Some(ref repo) = repo_url {
        fetch_remote_metadata(repo)
    } else {
        RepoMetadataInput::Missing
    };

    // Leg 3: release files
    let release = if let Some(rf) = &args.release_file {
        let text =
            std::fs::read_to_string(rf).with_context(|| format!("cannot read {}", rf.display()))?;
        parse_release_evidence_fixture(&text)?
    } else if !args.lgx_files.is_empty() {
        ReleaseCheckInput::Files(observed_from_local_lgx(
            &args.lgx_files,
            repo_url.as_deref(),
            args.download_url.as_deref(),
        )?)
    } else {
        ReleaseCheckInput::NoRelease
    };

    let active_profile = forwarded_profile.as_ref().or(profile.as_ref());
    let sibling_records = collect_siblings(active_profile, &args.module);

    let verification = verify_app_entry(&VerifyAppInput {
        module: args.module.clone(),
        repo_url: repo_url.clone(),
        lns: lns_state.clone(),
        metadata: metadata.clone(),
        release: release.clone(),
        sibling_records,
    });

    let claim_proof = args.claim_file.as_deref().map(|p: &Path| {
        std::fs::read_to_string(p)
            .with_context(|| format!("cannot read {}", p.display()))
            .and_then(|t| parse_claim_proof(&t))
    });

    let trust_claim = match &lns_state {
        LnsAppState::HeldInTrust { name, trust } => Some(evaluate_trust_claim(
            &args.module,
            name,
            trust,
            repo_url.as_deref(),
            &metadata,
            &release,
            destination,
            claim_proof,
            directory_account,
        )),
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
            "  claim checks  trust_record={}  metadata={}  release={}{}",
            if tc.trust_record_ok { "PASS" } else { "FAIL" },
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

    #[test]
    fn claim_held_in_trust_prints_directory_transfer_step_when_checks_pass() {
        let dir = std::env::temp_dir().join(format!("lezreg-claim-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let trust_entry = AccountId([0x88; 32]);
        let dev_acct = AccountId([0x99; 32]);
        let dir_acct = AccountId([0x77; 32]);
        let trust = TrustRecord {
            module: "bosphorus_ui".into(),
            repo: "https://github.com/merkle-groot/bosphorus".into(),
            entry: trust_entry,
            holder: "Directory Trust Account".into(),
        };
        let profile_path = dir.join("profile.json");
        std::fs::write(
            &profile_path,
            json!({
                "name": "bosphorus",
                "texts": [[TRUST_KEY, trust.to_value().unwrap()]]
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

        let claim_path = dir.join("lns-claim.txt");
        std::fs::write(
            &claim_path,
            format!("# developer proof\ntransfer lns:bosphorus to {}\n", dev_acct.to_base58()),
        )
        .unwrap();

        let (lgx_bytes, _, _) = build_lgx(
            "bosphorus_ui",
            "0.2.0",
            "lns:bosphorus",
            &[("variants/darwin-arm64/bosphorus_ui.dylib", b"payload")],
        );
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        std::fs::write(&lgx_path, &lgx_bytes).unwrap();

        let mut args = base_args("bosphorus_ui");
        args.name = Some("bosphorus".into());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.directory_account = Some(dir_acct.to_base58());
        args.profile_file = Some(profile_path.clone());
        args.metadata_file = Some(meta_path);
        args.claim_file = Some(claim_path);
        args.lgx_files = vec![lgx_path];

        let report = evaluate_claim(&args, None, None, None).unwrap();
        assert_eq!(report.verification.verdict, AppVerdict::ListedHeldInTrust);
        let tc = report.trust_claim.as_ref().expect("trust claim evaluated");
        assert!(tc.checks_passed, "reasons: {:?}", tc.failure_reasons);
        assert_eq!(tc.destination, Some(dev_acct));
        assert!(
            tc.transfer_steps[0].contains(&format!(
                "names transfer bosphorus --to {} --from {}",
                dev_acct.to_base58(),
                dir_acct.to_base58()
            )),
            "transfer step: {:?}",
            tc.transfer_steps
        );
        assert!(tc.transfer_steps[2].contains(&trust_entry.to_base58()));

        // Without metadata author, transfer must be blocked.
        let bad_meta = dir.join("metadata-missing-author.json");
        std::fs::write(&bad_meta, r#"{"name":"bosphorus_ui","version":"0.2.0"}"#).unwrap();
        args.metadata_file = Some(bad_meta);
        let blocked = evaluate_claim(&args, None, None, None).unwrap();
        let tc_blocked = blocked.trust_claim.as_ref().unwrap();
        assert!(!tc_blocked.checks_passed);
        assert!(tc_blocked.transfer_steps.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
