//! Unified app + program operations for the `program_registry` Basecamp core module
//! (PLAN-APP-REGISTRY-v2 Part 3, BUILD-2 Part 3):
//!
//! - Unified list assembly (`assemble_unified_list`): combines deployed programs and program-less
//!   apps (`app_id(module)`), attaches `lezreg-app/1` descriptors and 3-leg verdicts, and applies
//!   the canonical deduplication/superseding and filter-pill rules.
//! - Add flow plan builder (`build_add_plan`): auto-fills from `metadata.json` / `.lgx` / release
//!   fields via `lezreg-sdk`, constructs either `RegisterThirdParty` at `T(app_id(module), publisher)`
//!   for program-less apps or `RegisterDeployer` / `RegisterThirdParty` for real programs, and
//!   generates a stub preview and held-in-trust record when requested.
//! - Three-way claim check (`run_claim_check`): runs `verify_app_entry` plus held-in-trust claim
//!   readiness checks and emits the directory account's transfer steps once checks pass.
//! - Deterministic static stub site generation (`run_stub_generation`).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use lezreg_sdk::{
    AppDescriptor, AutofillDraft, DescriptorTrust, LegOutcome, LnsAppState, ObservedReleaseFile,
    Registry, ReleaseCheckInput, ReleaseFileEvidence, RepoInspectInput, RepoMetadata,
    RepoMetadataInput, ResolveOptions, Rpc, StubInput, StubStatus, TrustRecord, UnifiedEntry,
    UnifiedFilter, VerificationResult, VerifyAppInput,
    app_autofill::{
        AutofillReleaseFile, AutofillReleaseInput, autofill_app, deterministic_entry_address,
        suggest_lns_name,
    },
    app_descriptor::{NO_PROGRAM_IMAGE_ID, app_id, is_entry_module_name},
    app_stub::generate_stub_html,
    app_verify::{normalize_repo_url, parse_lns_author_claim, same_repo_origin, TRUST_KEY},
    apps::{self, AppRecord, Forward},
    cid, filter_unified_list, json as js,
    lgx::Contents,
    lns::{self, Profile},
    resolve_unified_list,
    types::{AccountId, Entry, pda::sha256},
    verify_app_entry,
};
use serde_json::{Value, json};

use crate::{
    clean,
    writes::{self, Built, Failure, Res},
};

/// Current UTC date formatted as `YYYY-MM-DD`.
pub fn today_iso_date() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = seconds / 86_400 + 719_468;
    let era = days / 146_097;
    let doe = days % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn leg_outcome_json(leg: &LegOutcome) -> Value {
    match leg {
        LegOutcome::Passed => json!({"status": "passed"}),
        LegOutcome::NotChecked => json!({"status": "not_checked"}),
        LegOutcome::Failed(check, reason) => json!({
            "status": "failed",
            "check": check.code(),
            "reason": clean(reason),
        }),
        LegOutcome::Unchecked(reason) => json!({
            "status": "unchecked",
            "reason": clean(reason),
        }),
    }
}

/// Stable JSON view of a three-way [`VerificationResult`].
pub fn verification_to_json(v: &VerificationResult) -> Value {
    json!({
        "status": v.verdict.status(),
        "is_verified": v.verdict.is_verified(),
        "reason": clean(&v.reason),
        "failed_check": v.failed_check.map(|c| c.code()),
        "failed_leg": v.failed_leg.map(|l| l.label()),
        "leg1_lns": leg_outcome_json(&v.leg1),
        "leg2_metadata": leg_outcome_json(&v.leg2),
        "leg3_release": leg_outcome_json(&v.leg3),
        "publisher": v.publisher,
        "forwarded_from": v.forwarded_from,
        "version": v.version,
        "unchecked_siblings": v.unchecked_siblings,
    })
}

/// Stable JSON view of one [`UnifiedEntry`] for Basecamp QML views.
pub fn unified_entry_to_json(u: &UnifiedEntry) -> Value {
    let alts: Vec<Value> = u
        .alternatives
        .iter()
        .map(|a| {
            json!({
                "address": a.address.to_base58(),
                "seq": a.seq,
                "kind": js::kind(Some(&a.kind)),
                "author": a.entry.author.to_base58(),
                "version": clean(a.effective_version()),
                "lns_name": a.lns_name,
                "verdict": a.verification.as_ref().map(|v| v.verdict.status()),
            })
        })
        .collect();
    json!({
        "address": u.address.to_base58(),
        "seq": u.seq,
        "kind": js::kind(Some(&u.kind)),
        "entry": js::entry(&u.entry),
        "header": js::header(u.header.as_ref()),
        "freshness": js::freshness(&u.freshness),
        "program_status": u.program_status().label(),
        "is_pure_app": u.is_pure_app,
        "has_program": u.has_program(),
        "title": clean(u.title()),
        "module": clean(&u.entry.name),
        "version": clean(u.effective_version()),
        "lns_name": u.lns_name,
        "is_installable": u.is_installable(),
        "is_in_trust": u.is_in_trust(),
        "is_delisted": u.is_delisted(),
        "is_backed": u.is_backed(),
        "is_verified": u.is_verified(),
        "descriptor": u.descriptor.as_ref().map(AppDescriptor::to_json_value),
        "verdict": u.verification.as_ref().map(verification_to_json),
        "alternatives_count": alts.len(),
        "alternatives": alts,
    })
}

/// Parses the filter pill option for `list_unified`.
pub fn parse_filter(opts: &Value) -> Result<(UnifiedFilter, &'static str), String> {
    let raw = opts
        .get("filter")
        .and_then(Value::as_str)
        .unwrap_or("all")
        .trim()
        .to_ascii_lowercase();
    match raw.as_str() {
        "" | "all" => Ok((UnifiedFilter::All, "all")),
        "verified" => Ok((UnifiedFilter::Verified, "verified")),
        "has_program" | "has-program" => Ok((UnifiedFilter::HasProgram, "has_program")),
        "installable" => Ok((UnifiedFilter::Installable, "installable")),
        "mine" => {
            let acct_str = opts
                .get("mine_account")
                .and_then(Value::as_str)
                .ok_or_else(|| "filter \"mine\" requires `mine_account`".to_owned())?;
            let bare = acct_str.trim().strip_prefix("Public/").unwrap_or(acct_str.trim());
            let acct = AccountId::from_base58(bare)
                .ok_or_else(|| format!("mine_account '{acct_str}' is not an account id"))?;
            Ok((UnifiedFilter::Mine(acct), "mine"))
        }
        other => Err(format!(
            "unknown filter '{}': expected all, verified, has_program, installable, or mine",
            clean(other)
        )),
    }
}

/// Parses `include_delisted` / `include_unbacked` options for `list_unified`.
pub fn parse_resolve_options(opts: &Value) -> ResolveOptions {
    ResolveOptions {
        include_delisted: opts
            .get("include_delisted")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        include_unbacked: opts
            .get("include_unbacked")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }
}

/// Builds the unified list JSON from any [`Registry<R>`] (live `HttpRpc` or test `MockRpc`),
/// pairing on-chain entries with their live headers, optional `lezreg-app/1` descriptors,
/// and three-way verdicts, then applying canonical deduplication and filter pills.
pub fn assemble_unified_list<R: Rpc>(
    reader: &Registry<R>,
    after: Option<&AccountId>,
    limit: usize,
    filter: &UnifiedFilter,
    filter_name: &str,
    resolve_opts: &ResolveOptions,
    mut descriptor_of: impl FnMut(&Entry) -> Option<AppDescriptor>,
    mut verdict_of: impl FnMut(&Entry, Option<&AppDescriptor>) -> Option<VerificationResult>,
) -> Result<Value, String> {
    let page = reader.list(after, limit).map_err(|e| e.to_string())?;
    let raw_count = page.items.len();

    let mut programs: Vec<AccountId> = page
        .items
        .iter()
        .filter_map(|i| i.entry.as_ref().map(|e| e.program))
        .collect();
    programs.sort_unstable();
    programs.dedup();
    let headers: HashMap<AccountId, Option<lezreg_sdk::Header>> = if programs.is_empty() {
        HashMap::new()
    } else {
        let fetched = reader.headers(&programs).map_err(|e| e.to_string())?;
        programs.into_iter().zip(fetched).collect()
    };

    let mut unified = Vec::with_capacity(page.items.len());
    for item in page.items {
        let entry = match item.entry {
            Some(e) => e,
            None => continue,
        };
        let kind = match item.kind {
            Some(k) => k,
            None => continue,
        };
        let header = headers.get(&entry.program).copied().flatten();
        let descriptor = descriptor_of(&entry);
        let verification = verdict_of(&entry, descriptor.as_ref());
        unified.push(UnifiedEntry::from_parts(
            item.address,
            item.link.seq,
            entry,
            kind,
            header,
            descriptor,
            verification,
        ));
    }

    let resolved = resolve_unified_list(unified, resolve_opts);
    let filtered = filter_unified_list(&resolved, filter);
    let items_json: Vec<Value> = filtered.into_iter().map(unified_entry_to_json).collect();

    Ok(json!({
        "items": items_json,
        "next": page.next.map(|n| n.to_base58()),
        "total": page.total,
        "raw_count": raw_count,
        "resolved_count": resolved.len(),
        "filter": filter_name,
    }))
}

fn hex32_str(s: &str, what: &str) -> Res<[u8; 32]> {
    let raw = s.trim().strip_prefix("0x").unwrap_or(s.trim());
    let bytes = hex::decode(raw).map_err(|_| Failure::input(format!("{what} is not hex")))?;
    bytes
        .try_into()
        .map_err(|_| Failure::input(format!("{what} must be 32 bytes (64 hex characters)")))
}

fn opt_str_field(v: &Value, key: &str) -> Res<Option<String>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(Failure::input(format!("{key} must be text"))),
    }
}

fn string_list_field(v: &Value, key: &str) -> Res<Option<Vec<String>>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| Failure::input(format!("{key} must be a list of text")))?;
                out.push(s.to_owned());
            }
            Ok(Some(out))
        }
        Some(_) => Err(Failure::input(format!("{key} must be a list of text"))),
    }
}

fn variants_from_contents(contents: &Contents) -> Vec<String> {
    let mut set = BTreeSet::new();
    for path in contents.files.keys() {
        if let Some(rest) = path.strip_prefix("variants/") {
            if let Some((variant, _)) = rest.split_once('/') {
                if !variant.is_empty() {
                    set.insert(variant.to_owned());
                }
            }
        }
    }
    set.into_iter().collect()
}

fn inspect_lgx_path(path_str: &str) -> Res<(AutofillReleaseFile, Contents)> {
    let path = Path::new(path_str.trim());
    let contents = if path.is_dir() {
        Contents::from_installed(path)
            .map_err(|e| Failure::input(format!("{}: {e}", path.display())))?
    } else {
        let bytes = std::fs::read(path)
            .map_err(|e| Failure::input(format!("cannot read {}: {e}", path.display())))?;
        Contents::from_lgx(&bytes)
            .map_err(|e| Failure::input(format!("{}: {e}", path.display())))?
    };
    if !contents.root_matches() {
        return Err(Failure::input(format!(
            "{}: recomputed Merkle root does not match manifest root",
            path.display()
        )));
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("package.lgx")
        .to_owned();
    let file_sha = contents.file_sha256().unwrap_or(contents.manifest_sha256);
    let variants = variants_from_contents(&contents);
    let rf = AutofillReleaseFile {
        file: file_name,
        module: Some(contents.manifest.name.clone()),
        sha256: file_sha,
        root: contents.root,
        manifest: Some(contents.manifest_sha256),
        cid: None,
        variants,
    };
    Ok((rf, contents))
}

fn parse_autofill_release(v: &Value) -> Res<AutofillReleaseInput> {
    let o = v
        .as_object()
        .ok_or_else(|| Failure::input("release must be an object"))?;
    let version = o
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::input("release.version must be text"))?
        .to_owned();
    let page = opt_str_field(v, "page")?;
    let is_prerelease = o
        .get("is_prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let arr = o
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::input("release.files must be an array"))?;
    let mut files = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let fo = item
            .as_object()
            .ok_or_else(|| Failure::input(format!("release.files[{i}] must be an object")))?;
        let file = fo
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].file must be text")))?
            .to_owned();
        let module = opt_str_field(item, "module")?;
        let sha_s = fo
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].sha256 must be hex")))?;
        let root_s = fo
            .get("root")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].root must be hex")))?;
        let manifest = match opt_str_field(item, "manifest")? {
            Some(m) => Some(hex32_str(&m, &format!("release.files[{i}].manifest"))?),
            None => None,
        };
        let f_cid = opt_str_field(item, "cid")?;
        let variants = string_list_field(item, "variants")?.unwrap_or_default();
        files.push(AutofillReleaseFile {
            file,
            module,
            sha256: hex32_str(sha_s, &format!("release.files[{i}].sha256"))?,
            root: hex32_str(root_s, &format!("release.files[{i}].root"))?,
            manifest,
            cid: f_cid,
            variants,
        });
    }
    Ok(AutofillReleaseInput {
        version,
        page,
        is_prerelease,
        files,
    })
}

/// Output of [`build_add_plan`], ready for `ProgramRegistry::plan_add`.
pub struct AddPlanParts {
    pub built: Built,
    pub is_pure_app: bool,
    pub draft: AutofillDraft,
    pub trust_record: Option<TrustRecord>,
    pub stub_preview: Option<Value>,
    /// The entry's `idl` is the `lezreg-app/1` descriptor (`draft.prepared`), with its interim
    /// raw CID until the descriptor is uploaded; false when the caller gave a program's own IDL.
    pub descriptor_is_idl: bool,
}

/// Builds a unified add plan (for either a program-less app or a real LEZ program), returning
/// the exact transaction (`Built`), canonical `lezreg-app/1` descriptor, and stub preview.
/// Sends nothing.
pub fn build_add_plan(
    reg: &AccountId,
    input: &Value,
    now: u64,
    live_image: Option<[u8; 32]>,
) -> Res<AddPlanParts> {
    if !input.is_object() {
        return Err(Failure::input("add input must be a JSON object"));
    }

    let repo_url = opt_str_field(input, "repo")?;
    let commit = match opt_str_field(input, "commit")? {
        Some(c) if !c.trim().is_empty() => {
            let raw = c.trim().strip_prefix("0x").unwrap_or(c.trim());
            let bytes = hex::decode(raw).map_err(|_| Failure::input("commit is not hex"))?;
            Some(bytes)
        }
        _ => None,
    };
    let metadata_json = opt_str_field(input, "metadata_json")?;
    let metadata_path = opt_str_field(input, "metadata_path")?;

    // Optional local .lgx / installed package inspection.
    let mut lgx_files = Vec::new();
    let mut first_lgx: Option<Contents> = None;
    if let Some(paths) = string_list_field(input, "lgx_paths")? {
        for p in paths {
            let (rf, contents) = inspect_lgx_path(&p)?;
            if first_lgx.is_none() {
                first_lgx = Some(contents);
            }
            lgx_files.push(rf);
        }
    }

    let release = match input.get("release") {
        Some(v) if !v.is_null() => Some(parse_autofill_release(v)?),
        _ if !lgx_files.is_empty() => {
            let first = first_lgx.as_ref().expect("non-empty");
            Some(AutofillReleaseInput {
                version: first.manifest.version.clone(),
                page: None,
                is_prerelease: false,
                files: lgx_files,
            })
        }
        _ => None,
    };

    let module_override = opt_str_field(input, "module")?
        .or_else(|| opt_str_field(input, "name").ok().flatten())
        .or_else(|| {
            if metadata_json.is_none() {
                first_lgx.as_ref().map(|c| c.manifest.name.clone())
            } else {
                None
            }
        });
    let lns_name_override = opt_str_field(input, "lns_name")?.or_else(|| {
        if metadata_json.is_none() {
            first_lgx.as_ref().and_then(|c| c.manifest.publisher())
        } else {
            None
        }
    });

    let listed_date = opt_str_field(input, "date")?
        .or_else(|| opt_str_field(input, "listed").ok().flatten())
        .unwrap_or_else(today_iso_date);

    let in_trust = input
        .get("in_trust")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let trust_holder = opt_str_field(input, "trust_holder")?
        .unwrap_or_else(|| "Directory Trust Account".to_owned());
    let trust = if in_trust {
        Some(DescriptorTrust {
            in_trust: true,
            holder: Some(trust_holder.clone()),
            claim_repo: repo_url.clone(),
        })
    } else {
        None
    };

    let mut programs = Vec::new();
    if let Some(plist) = string_list_field(input, "programs")? {
        for p in plist {
            let bare = p.trim().strip_prefix("Public/").unwrap_or(p.trim());
            let id = AccountId::from_base58(bare)
                .ok_or_else(|| Failure::input(format!("programs entry '{p}' is not an account id")))?;
            programs.push(id);
        }
    }

    let explicit_program = match input.get("program") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(v) => Some(writes::account(v, "program")?),
    };
    let is_pure_app = explicit_program.is_none();
    let third_party = is_pure_app
        || input
            .get("third_party")
            .and_then(Value::as_bool)
            .unwrap_or(false);

    let inspect_input = RepoInspectInput {
        repo_url: repo_url.clone(),
        commit,
        metadata_json,
        metadata_path,
        module_override,
        title_override: opt_str_field(input, "title")?,
        description_override: opt_str_field(input, "description")?,
        developer_override: opt_str_field(input, "developer")?,
        lns_name_override,
        catalog_url: opt_str_field(input, "catalog")?,
        platforms_override: opt_str_field(input, "platforms")?,
        needs_override: string_list_field(input, "needs")?,
        note: opt_str_field(input, "note")?,
        listed: Some(listed_date.clone()),
        programs,
        program_id: explicit_program,
        trust,
        release,
        extra_tags: string_list_field(input, "tags")?.unwrap_or_default(),
    };

    let draft = autofill_app(&inspect_input).map_err(|e| Failure::input(e.to_string()))?;

    // Assemble the JSON payload expected by `writes::register_third_party` / `writes::register`.
    let descriptor_is_idl = !(!is_pure_app && input.get("idl").is_some() && !input["idl"].is_null());
    let idl_json = if !descriptor_is_idl {
        input["idl"].clone()
    } else {
        json!({
            "cid": cid::to_string(&draft.entry.idl.cid),
            "sha256": hex::encode(draft.entry.idl.sha256),
            "size": draft.entry.idl.size,
        })
    };

    let source_json = if !is_pure_app && input.get("source").is_some() && !input["source"].is_null()
    {
        input["source"].clone()
    } else {
        let mut s = json!({
            "repo": draft.entry.source.repo,
            "commit": hex::encode(&draft.entry.source.commit),
            "docker_root": draft.entry.source.docker_root,
        });
        if let Some(arch) = &draft.entry.source.archive {
            s["archive"] = json!({
                "cid": cid::to_string(&arch.cid),
                "sha256": hex::encode(arch.sha256),
                "size": arch.size,
            });
        }
        s
    };

    let build_json = if !is_pure_app && input.get("build").is_some() && !input["build"].is_null() {
        input["build"].clone()
    } else {
        json!({
            "schema": draft.entry.build.schema,
            "builder": draft.entry.build.builder,
            "image_digest": hex::encode(draft.entry.build.image_digest),
            "image_tag": draft.entry.build.image_tag,
            "risc0_build": draft.entry.build.risc0_build,
            "host_risc0_rust": draft.entry.build.host_risc0_rust,
            "manifest_path": draft.entry.build.manifest_path,
            "binary": draft.entry.build.binary,
            "features": draft.entry.build.features,
            "lock_sha256": hex::encode(draft.entry.build.lock_sha256),
            "docker_env": [],
        })
    };

    let image_id_val = if is_pure_app {
        json!(hex::encode(NO_PROGRAM_IMAGE_ID))
    } else {
        input.get("image_id").cloned().unwrap_or(Value::Null)
    };

    let mut tx_input = json!({
        "program": draft.entry.program.to_base58(),
        "name": draft.entry.name,
        "version": draft.entry.version,
        "author_label": draft.entry.author_label,
        "description": draft.entry.description,
        "tags": draft.entry.tags,
        "idl": idl_json,
        "source": source_json,
        "build": build_json,
        "image_id": image_id_val,
    });
    if let Some(p) = input.get("publisher") {
        tx_input["publisher"] = p.clone();
    }
    if let Some(a) = input.get("author") {
        tx_input["author"] = a.clone();
    }

    let built = if third_party {
        writes::register_third_party(reg, &tx_input, now, live_image)?
    } else {
        writes::register(reg, &tx_input, now, live_image)?
    };

    let trust_record = if in_trust {
        let repo = draft
            .descriptor
            .repo
            .clone()
            .ok_or_else(|| Failure::input("in_trust requires a repository URL"))?;
        let tr = TrustRecord {
            module: draft.descriptor.module.clone(),
            repo,
            entry: built.entry,
            holder: trust_holder.clone(),
        };
        tr.to_value().map_err(|e| Failure::input(e.to_string()))?;
        Some(tr)
    } else {
        None
    };

    let want_stub = input
        .get("publish_stub")
        .and_then(Value::as_bool)
        .unwrap_or(draft.descriptor.lns_name.is_some());
    let stub_preview = if want_stub {
        let stub_name = draft
            .descriptor
            .lns_name
            .clone()
            .unwrap_or_else(|| draft.suggested_lns_name.clone());
        let stub_name =
            lns::parse_name(&stub_name).map_err(|e| Failure::input(format!("lns_name: {e}")))?;
        let status = if in_trust {
            StubStatus::ListedHeldInTrust
        } else {
            StubStatus::Listed
        };
        let html = generate_stub_html(&StubInput {
            descriptor: &draft.descriptor,
            entry_address: &built.entry,
            lns_name: &stub_name,
            status,
            date: &listed_date,
            trust_holder: if in_trust {
                Some(trust_holder.as_str())
            } else {
                None
            },
        })
        .map_err(|e| Failure::input(format!("stub generation: {e}")))?;
        let digest = sha256(html.as_bytes());
        Some(json!({
            "lns_name": stub_name,
            "status": match status {
                StubStatus::Verified => "verified",
                StubStatus::ListedHeldInTrust => "held_in_trust",
                StubStatus::Listed => "listed",
            },
            "date": listed_date,
            "bytes": html.len(),
            "sha256": hex::encode(digest),
            "html": html,
        }))
    } else {
        None
    };

    Ok(AddPlanParts {
        built,
        is_pure_app,
        draft,
        trust_record,
        stub_preview,
        descriptor_is_idl,
    })
}

fn parse_profile_json(v: &Value) -> Res<Profile> {
    let o = v
        .as_object()
        .ok_or_else(|| Failure::input("profile must be an object"))?;
    let name_raw = o
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::input("profile.name must be text"))?;
    let name = lns::parse_name(name_raw).map_err(|e| Failure::input(format!("profile.name: {e}")))?;
    let mut texts = Vec::new();
    if let Some(arr) = o.get("texts").and_then(Value::as_array) {
        for (i, pair) in arr.iter().enumerate() {
            let p = pair
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or_else(|| Failure::input(format!("profile.texts[{i}] must be [key, value]")))?;
            let k = p[0]
                .as_str()
                .ok_or_else(|| Failure::input(format!("profile.texts[{i}][0] must be text")))?;
            let val = p[1]
                .as_str()
                .ok_or_else(|| Failure::input(format!("profile.texts[{i}][1] must be text")))?;
            texts.push((k.to_owned(), val.to_owned()));
        }
    }
    Ok(Profile { name, texts })
}

fn parse_claim_proof_text(text: &str) -> Result<(String, AccountId), String> {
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
            let name = lns::parse_name(parts[1]).map_err(|e| format!("claim proof name: {e}"))?;
            let bare = parts[3].strip_prefix("Public/").unwrap_or(parts[3]);
            let dest = AccountId::from_base58(bare)
                .ok_or_else(|| format!("claim proof destination '{}' is not an account id", parts[3]))?;
            return Ok((name, dest));
        }
    }
    Err("claim proof must contain `transfer lns:<name> to <AccountId>`".to_owned())
}

fn parse_release_check_json(v: &Value) -> Res<ReleaseCheckInput> {
    if v.is_null() {
        return Ok(ReleaseCheckInput::NoRelease);
    }
    let arr = v
        .get("files")
        .and_then(Value::as_array)
        .or_else(|| v.as_array())
        .ok_or_else(|| Failure::input("release must be null, an array, or {files: [...]}"))?;
    let mut files = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let o = item
            .as_object()
            .ok_or_else(|| Failure::input(format!("release.files[{i}] must be an object")))?;
        let module = o
            .get("module")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].module missing")))?
            .to_owned();
        let file = o
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].file missing")))?
            .to_owned();
        let download_url = o
            .get("download_url")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].download_url missing")))?
            .to_owned();
        let sha_s = o
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::input(format!("release.files[{i}].sha256 missing")))?;
        let file_sha = hex32_str(sha_s, &format!("release.files[{i}].sha256"))?;
        let evidence = if let Some(cr) = o.get("computed_root").and_then(Value::as_str) {
            let mr = o.get("manifest_root").and_then(Value::as_str).unwrap_or(cr);
            let ms = o
                .get("manifest_sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| Failure::input(format!("release.files[{i}].manifest_sha256 missing")))?;
            let mname = o
                .get("manifest_name")
                .and_then(Value::as_str)
                .unwrap_or(&module)
                .to_owned();
            let mver = o
                .get("manifest_version")
                .and_then(Value::as_str)
                .ok_or_else(|| Failure::input(format!("release.files[{i}].manifest_version missing")))?
                .to_owned();
            let mauth = o
                .get("manifest_author")
                .and_then(Value::as_str)
                .ok_or_else(|| Failure::input(format!("release.files[{i}].manifest_author missing")))?
                .to_owned();
            ReleaseFileEvidence::Full {
                computed_root: hex32_str(cr, &format!("release.files[{i}].computed_root"))?,
                manifest_root: hex32_str(mr, &format!("release.files[{i}].manifest_root"))?,
                manifest_sha256: hex32_str(ms, &format!("release.files[{i}].manifest_sha256"))?,
                manifest_name: mname,
                manifest_version: mver,
                manifest_author: mauth,
            }
        } else {
            ReleaseFileEvidence::DigestOnly {
                version: opt_str_field(item, "version")?,
            }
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

/// Runs the three-check verifier and (for held-in-trust names) directory-account transfer readiness
/// check.
pub fn run_claim_check(
    input: &Value,
    profile_resolver: impl FnMut(&str) -> Result<Option<Profile>, String>,
) -> Res<Value> {
    run_claim_check_with(input, profile_resolver, &Fetched::default()).map(|(v, _)| v)
}

/// What the module fetched for legs 2 and 3 (`None`: not fetched). Explicit `metadata_json`,
/// `release` or `lgx_paths` in the input win over it.
#[derive(Debug, Clone, Default)]
pub struct Fetched {
    pub metadata: Option<RepoMetadataInput>,
    pub release: Option<crate::github::ReleaseEvidence>,
}

/// [`run_claim_check`] with fetched evidence; also returns the verdict itself. With several
/// release candidates (fetched releases), the first whose release check passes is kept, else
/// the first.
pub fn run_claim_check_with(
    input: &Value,
    mut profile_resolver: impl FnMut(&str) -> Result<Option<Profile>, String>,
    fetched: &Fetched,
) -> Res<(Value, VerificationResult)> {
    if !input.is_object() {
        return Err(Failure::input("claim check input must be a JSON object"));
    }
    let module = opt_str_field(input, "module")?
        .ok_or_else(|| Failure::input("module is missing"))?;
    if !is_entry_module_name(&module) {
        return Err(Failure::input(format!(
            "'{}' is not a valid module name",
            clean(&module)
        )));
    }
    let mut lns_name = opt_str_field(input, "lns_name")?
        .or_else(|| opt_str_field(input, "name").ok().flatten());
    let mut repo_url = opt_str_field(input, "repo")?;

    let (profile, forwarded_profile) = if let Some(p_val) = input.get("profile") {
        let p = if p_val.is_null() {
            None
        } else {
            let parsed = parse_profile_json(p_val)?;
            if lns_name.is_none() {
                lns_name = Some(parsed.name.clone());
            }
            Some(parsed)
        };
        let fp = match input.get("forwarded_profile") {
            None | Some(Value::Null) => None,
            Some(fv) => Some(parse_profile_json(fv)?),
        };
        (p, fp)
    } else {
        let target = lns_name
            .clone()
            .unwrap_or_else(|| suggest_lns_name(&module));
        lns_name = Some(target.clone());
        let p = profile_resolver(&target).map_err(|e| Failure::new("transport", e))?;
        let fp = match p.as_ref().map(|pr| apps::forward_of(&pr.name, pr)) {
            Some(Forward::To(t)) => profile_resolver(&t).map_err(|e| Failure::new("transport", e))?,
            _ => None,
        };
        (p, fp)
    };

    let lns_state = LnsAppState::from_profiles(
        lns_name.as_deref(),
        &module,
        profile.as_ref(),
        forwarded_profile.as_ref(),
    );

    if repo_url.is_none() {
        if let LnsAppState::HeldInTrust { ref trust, .. } = lns_state {
            repo_url = Some(trust.repo.clone());
        }
    }

    let metadata = match opt_str_field(input, "metadata_json")? {
        Some(raw) => RepoMetadataInput::Present(raw),
        None => fetched.metadata.clone().unwrap_or(RepoMetadataInput::Missing),
    };

    let explicit_release = input.get("release").is_some_and(|v| !v.is_null())
        || string_list_field(input, "lgx_paths")?.is_some_and(|p| !p.is_empty());
    let release = match input.get("release") {
        Some(v) if !v.is_null() => parse_release_check_json(v)?,
        _ => match string_list_field(input, "lgx_paths")? {
            Some(paths) if !paths.is_empty() => {
                let mut obs = Vec::with_capacity(paths.len());
                let override_url = opt_str_field(input, "download_url")?;
                for p in &paths {
                    let (rf, contents) = inspect_lgx_path(p)?;
                    let dl = if let Some(ref u) = override_url {
                        u.clone()
                    } else if let Some(ref r) = repo_url {
                        format!(
                            "{}/releases/download/v{}/{}",
                            r.trim_end_matches('/'),
                            contents.manifest.version,
                            rf.file
                        )
                    } else {
                        String::new()
                    };
                    obs.push(ObservedReleaseFile {
                        module: contents.manifest.name.clone(),
                        file: rf.file,
                        download_url: dl,
                        sha256: rf.sha256,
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
                ReleaseCheckInput::Files(obs)
            }
            _ => ReleaseCheckInput::NoRelease,
        },
    };

    let mut sibling_records: BTreeMap<String, AppRecord> = BTreeMap::new();
    let active_profile = forwarded_profile.as_ref().or(profile.as_ref());
    if let Some(p) = active_profile {
        for (m, rec) in apps::apps_of(p) {
            if m != module {
                if let Ok(r) = rec {
                    sibling_records.insert(m, r);
                }
            }
        }
    }

    let candidates = match (&fetched.release, explicit_release) {
        (Some(ev), false) => ev.all(),
        _ => vec![release],
    };
    let mut chosen: Option<(ReleaseCheckInput, VerificationResult)> = None;
    for cand in candidates {
        let v = verify_app_entry(&VerifyAppInput {
            module: module.clone(),
            repo_url: repo_url.clone(),
            lns: lns_state.clone(),
            metadata: metadata.clone(),
            release: cand.clone(),
            sibling_records: sibling_records.clone(),
        });
        let passed = v.leg3 == LegOutcome::Passed;
        if chosen.is_none() || passed {
            chosen = Some((cand, v));
        }
        if passed {
            break;
        }
    }
    let (release, verification) = chosen.expect("at least one candidate");

    // Held-in-trust claim readiness & directory transfer steps.
    let trust_claim_json = match &lns_state {
        LnsAppState::HeldInTrust { name, trust } => {
            let mut failures: Vec<String> = Vec::new();
            let mut trust_ok = trust.module == module;
            if !trust_ok {
                failures.push(format!(
                    "trust record is for module '{}', not '{}'",
                    clean(&trust.module),
                    clean(&module)
                ));
            }
            if let Some(ref repo) = repo_url {
                if normalize_repo_url(&trust.repo) != normalize_repo_url(repo) {
                    trust_ok = false;
                    failures.push("trust record repo does not match requested repo".into());
                }
            }

            let metadata_ok = match &metadata {
                RepoMetadataInput::Present(raw) => match RepoMetadata::parse(raw) {
                    Ok(meta) => {
                        let mut ok = true;
                        if meta.name != module {
                            ok = false;
                            failures.push(format!(
                                "metadata.json names '{}', expected '{}'",
                                clean(&meta.name),
                                clean(&module)
                            ));
                        }
                        match meta.lns_author_claim() {
                            Ok(Some(c)) if c == *name => {}
                            Ok(Some(other)) => {
                                ok = false;
                                failures.push(format!(
                                    "metadata.json claims lns:{other}, expected lns:{name}"
                                ));
                            }
                            Ok(None) => {
                                ok = false;
                                failures.push(format!(
                                    "metadata.json does not declare \"author\": \"lns:{name}\""
                                ));
                            }
                            Err(e) => {
                                ok = false;
                                failures.push(format!("invalid metadata.json author: {e}"));
                            }
                        }
                        ok
                    }
                    Err(e) => {
                        failures.push(format!("metadata.json malformed: {e}"));
                        false
                    }
                },
                RepoMetadataInput::Missing => {
                    failures.push("metadata.json missing".into());
                    false
                }
                RepoMetadataInput::Unavailable(why) => {
                    failures.push(format!("metadata.json unavailable: {}", clean(why)));
                    false
                }
            };

            let mut destination = match input.get("to") {
                None | Some(Value::Null) => None,
                Some(v) => Some(writes::account(v, "to")?),
            };
            let directory_account = match input.get("directory_account") {
                None | Some(Value::Null) => None,
                Some(v) => Some(writes::account(v, "directory_account")?),
            };

            let claim_proof_ok = match opt_str_field(input, "claim_text")? {
                None => None,
                Some(ct) => match parse_claim_proof_text(&ct) {
                    Ok((pname, pdest)) => {
                        let mut ok = true;
                        if pname != *name {
                            ok = false;
                            failures.push(format!("claim proof names lns:{pname}, expected lns:{name}"));
                        }
                        if let Some(given) = destination {
                            if given != pdest {
                                ok = false;
                                failures.push("claim proof destination does not match `to`".into());
                            }
                        } else {
                            destination = Some(pdest);
                        }
                        Some(ok)
                    }
                    Err(e) => {
                        failures.push(e);
                        Some(false)
                    }
                },
            };

            let release_ok = match &release {
                ReleaseCheckInput::NoRelease => true,
                ReleaseCheckInput::Unavailable(why) => {
                    failures.push(format!("release unavailable: {}", clean(why)));
                    false
                }
                ReleaseCheckInput::Files(files) => {
                    let mut ok = true;
                    let mut saw_target = false;
                    for f in files {
                        if !same_repo_origin(&trust.repo, &f.download_url) {
                            ok = false;
                            failures.push(format!("{}: download URL origin mismatch", clean(&f.file)));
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
                                failures.push(format!("{}: Merkle root mismatch", clean(&f.file)));
                            }
                            if manifest_name != &f.module {
                                ok = false;
                                failures.push(format!("{}: manifest module mismatch", clean(&f.file)));
                            }
                            if parse_lns_author_claim(manifest_author).ok().flatten().as_deref()
                                != Some(name.as_str())
                            {
                                ok = false;
                                failures.push(format!(
                                    "{}: manifest author does not claim lns:{name}",
                                    clean(&f.file)
                                ));
                            }
                        }
                    }
                    if !saw_target {
                        ok = false;
                        failures.push(format!("release missing package for '{}'", clean(&module)));
                    }
                    ok
                }
            };

            let claim_ready = trust_ok && metadata_ok && release_ok && claim_proof_ok.unwrap_or(true);
            let dest_s = destination
                .map(|d| d.to_base58())
                .unwrap_or_else(|| "<DeveloperAccountId>".into());
            let dir_flag = directory_account
                .map(|d| format!(" --from {}", d.to_base58()))
                .unwrap_or_default();
            let transfer_steps = if claim_ready {
                vec![
                    format!("names transfer {name} --to {dest_s}{dir_flag}"),
                    format!("names delete-text {name} {TRUST_KEY}"),
                    format!("lezreg update --entry {} --tag delisted --yes", trust.entry.to_base58()),
                ]
            } else {
                Vec::new()
            };

            Some(json!({
                "lns_name": name,
                "holder": clean(&trust.holder),
                "repo": trust.repo,
                "entry": trust.entry.to_base58(),
                "destination": destination.map(|d| d.to_base58()),
                "claim_ready": claim_ready,
                "checks": {
                    "trust_record": trust_ok,
                    "metadata": metadata_ok,
                    "claim_proof": claim_proof_ok,
                    "release": release_ok,
                },
                "failure_reasons": failures,
                "transfer_steps": transfer_steps,
            }))
        }
        _ => None,
    };

    let mut out = verification_to_json(&verification);
    if let Some(o) = out.as_object_mut() {
        o.insert("module".into(), json!(module));
        o.insert("lns_name".into(), json!(lns_name));
        o.insert("repo".into(), json!(repo_url));
        o.insert("held_in_trust".into(), json!(trust_claim_json.is_some()));
        o.insert("trust_claim".into(), trust_claim_json.unwrap_or(Value::Null));
    }
    Ok((out, verification))
}

/// Generates a deterministic zero-JS static stub HTML page (and optionally writes `index.html`
/// into `out_dir` when `allow_write_disk` is true).
pub fn run_stub_generation(
    input: &Value,
    configured_registry: Option<AccountId>,
    allow_write_disk: bool,
) -> Res<Value> {
    if !input.is_object() {
        return Err(Failure::input("stub input must be a JSON object"));
    }

    let descriptor = match input.get("descriptor") {
        Some(v) if !v.is_null() => {
            AppDescriptor::from_json_value(v).map_err(|e| Failure::input(e.to_string()))?
        }
        _ => {
            // Allow passing fields directly and auto-filling a descriptor.
            let module = opt_str_field(input, "module")?
                .ok_or_else(|| Failure::input("pass either `descriptor` or `module`"))?;
            let in_trust = input
                .get("in_trust")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let repo_url = opt_str_field(input, "repo")?;
            let trust = if in_trust {
                Some(DescriptorTrust {
                    in_trust: true,
                    holder: opt_str_field(input, "trust_holder")?
                        .or_else(|| Some("Directory Trust Account".into())),
                    claim_repo: repo_url.clone(),
                })
            } else {
                None
            };
            let release = match input.get("release") {
                Some(v) if !v.is_null() => Some(parse_autofill_release(v)?),
                _ => None,
            };
            let draft = autofill_app(&RepoInspectInput {
                repo_url,
                module_override: Some(module),
                title_override: opt_str_field(input, "title")?,
                description_override: opt_str_field(input, "description")?,
                developer_override: opt_str_field(input, "developer")?,
                lns_name_override: opt_str_field(input, "lns_name")?,
                catalog_url: opt_str_field(input, "catalog")?,
                platforms_override: opt_str_field(input, "platforms")?,
                needs_override: string_list_field(input, "needs")?,
                note: opt_str_field(input, "note")?,
                listed: opt_str_field(input, "date")?,
                trust,
                release,
                ..Default::default()
            })
            .map_err(|e| Failure::input(e.to_string()))?;
            draft.descriptor
        }
    };

    let entry_address = match input.get("entry") {
        Some(v) if !v.is_null() => writes::account(v, "entry")?,
        _ => {
            let reg = match input.get("registry") {
                Some(v) if !v.is_null() => writes::account(v, "registry")?,
                _ => configured_registry.ok_or_else(|| {
                    Failure::new(
                        "no_registry",
                        "pass `entry`, or configure a registry and pass `publisher`",
                    )
                })?,
            };
            let publisher = writes::account(&input["publisher"], "publisher")?;
            let prog = app_id(&descriptor.module).map_err(|e| Failure::input(e.to_string()))?;
            deterministic_entry_address(&reg, &prog, &publisher, false)
        }
    };

    let raw_name = opt_str_field(input, "lns_name")?
        .or_else(|| descriptor.lns_name.clone())
        .unwrap_or_else(|| suggest_lns_name(&descriptor.module));
    let lns_name =
        lns::parse_name(&raw_name).map_err(|e| Failure::input(format!("lns_name: {e}")))?;

    let status = match opt_str_field(input, "status")? {
        None => {
            if descriptor
                .trust
                .as_ref()
                .map_or(false, |t| t.in_trust)
            {
                StubStatus::ListedHeldInTrust
            } else {
                StubStatus::Listed
            }
        }
        Some(s) => match s.trim().to_ascii_lowercase().as_str() {
            "verified" => StubStatus::Verified,
            "held_in_trust" | "held-in-trust" | "in-trust" => StubStatus::ListedHeldInTrust,
            "listed" => StubStatus::Listed,
            other => {
                return Err(Failure::input(format!(
                    "unknown status '{}': expected listed, held_in_trust, or verified",
                    clean(other)
                )));
            }
        },
    };

    let date = opt_str_field(input, "date")?
        .or_else(|| descriptor.listed.clone())
        .unwrap_or_else(today_iso_date);
    let trust_holder = opt_str_field(input, "trust_holder")?;

    let html = generate_stub_html(&StubInput {
        descriptor: &descriptor,
        entry_address: &entry_address,
        lns_name: &lns_name,
        status,
        date: &date,
        trust_holder: trust_holder.as_deref(),
    })
    .map_err(|e| Failure::input(e.to_string()))?;

    let digest = sha256(html.as_bytes());

    let written_to = match opt_str_field(input, "out_dir")? {
        None => None,
        Some(dir_str) if dir_str.trim().is_empty() => None,
        Some(dir_str) => {
            if !allow_write_disk {
                return Err(Failure::new(
                    "not_allowed",
                    "only the Program Registry app or the host may write stub files to disk",
                ));
            }
            let dir = PathBuf::from(dir_str.trim());
            std::fs::create_dir_all(&dir)
                .map_err(|e| Failure::new("error", format!("cannot create {}: {e}", dir.display())))?;
            let index = dir.join("index.html");
            std::fs::write(&index, html.as_bytes())
                .map_err(|e| Failure::new("error", format!("cannot write {}: {e}", index.display())))?;
            Some(index.display().to_string())
        }
    };

    let publish_dir = written_to
        .as_deref()
        .and_then(|p| Path::new(p).parent())
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| format!("stub-{}", descriptor.module));

    Ok(json!({
        "module": descriptor.module,
        "lns_name": lns_name,
        "entry": entry_address.to_base58(),
        "status": match status {
            StubStatus::Verified => "verified",
            StubStatus::ListedHeldInTrust => "held_in_trust",
            StubStatus::Listed => "listed",
        },
        "date": date,
        "bytes": html.len(),
        "sha256": hex::encode(digest),
        "html": html,
        "written_to": written_to,
        "publish_command": format!("lns publish {lns_name} {publish_dir}"),
    }))
}
