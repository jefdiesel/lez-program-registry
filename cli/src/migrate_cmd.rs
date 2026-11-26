//! `lezreg migrate --from <listed.json | listed-today.js>`:
//! Dry-run migration plan to move today's hand-kept apps into `lez_program_registry`
//! (PLAN-APP-REGISTRY-v2 §8, BUILD-2 Part 2).
//!
//! Produces one validated `RegisterThirdParty` entry at `T(app_id(module), directory_account)` per
//! app, its canonical `lezreg-app/1` descriptor, its 4-6 KB Held-in-Trust static stub HTML, and
//! the exact list of LNS names the directory account would hold in trust (with `trust` text
//! records and NO `app.<module>` records). Prints the plan and NEVER sends.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;
use lezreg_sdk::{
    AutofillDraft, DescriptorTrust, RepoInspectInput, StubInput, StubStatus, TrustRecord,
    app_autofill::{
        AutofillReleaseFile, AutofillReleaseInput, autofill_app, deterministic_entry_address,
        suggest_lns_name,
    },
    app_stub::generate_stub_html,
    app_verify::TRUST_KEY,
    cid, lns,
    text::shown,
};
use lezreg_types::{AccountId, pda::sha256, validate};
use serde_json::{Value, json};

use crate::{add_cmd::today_iso_date, args, out::Out};

const DEFAULT_DIRECTORY_ACCOUNT: [u8; 32] = [0xD1; 32];
const DEFAULT_MIGRATE_REGISTRY: [u8; 32] = [0xA5; 32];

#[derive(Args, Clone)]
pub struct MigrateArgs {
    /// Path to `listed.json` (or `listed-today.js`) containing the hand-kept apps to migrate.
    #[arg(long)]
    pub from: PathBuf,
    /// Directory trust account ID that will hold the migrated LNS names in trust.
    #[arg(long)]
    pub directory_account: Option<String>,
    /// Public holder label placed in the `trust` LNS record and stub Held-in-Trust banner.
    #[arg(long, default_value = "Directory Trust Account")]
    pub trust_holder: String,
    /// Optional directory to write generated stub folders (`<dir>/<lns_name>/index.html` and `descriptor.json`).
    #[arg(long)]
    pub stubs_dir: Option<PathBuf>,
    /// Listing date override (`YYYY-MM-DD`; defaults to each item's `listed` field or today UTC).
    #[arg(long)]
    pub date: Option<String>,
}

/// Raw app entry parsed from `listed.json` or `listed-today.js`.
#[derive(Debug, Clone)]
pub struct ListedAppInput {
    pub module: String,
    pub title: String,
    pub description: String,
    pub developer: Option<String>,
    pub repo: Option<String>,
    pub commit: Option<String>,
    pub lns_name: Option<String>,
    pub catalog: Option<String>,
    pub platforms: Option<String>,
    pub needs: Vec<String>,
    pub note: Option<String>,
    pub listed: Option<String>,
    pub release: Option<ListedReleaseInput>,
}

#[derive(Debug, Clone)]
pub struct ListedReleaseInput {
    pub version: String,
    pub page: Option<String>,
    pub files: Vec<ListedReleaseFileInput>,
}

#[derive(Debug, Clone)]
pub struct ListedReleaseFileInput {
    pub file: String,
    pub module: Option<String>,
    pub sha256: String,
    pub root: String,
    pub manifest: Option<String>,
    pub cid: Option<String>,
}

/// One migrated app inside [`MigrationPlan`].
#[derive(Debug, Clone)]
pub struct MigratedAppPlan {
    pub module: String,
    pub title: String,
    pub lns_name: String,
    pub entry_address: AccountId,
    pub app_id: AccountId,
    pub draft: AutofillDraft,
    pub trust_record: TrustRecord,
    pub stub_html: String,
    pub stub_sha256: [u8; 32],
    pub stub_written_to: Option<PathBuf>,
}

/// Complete dry-run migration plan (never sends).
#[derive(Debug, Clone)]
pub struct MigrationPlan {
    pub source_file: PathBuf,
    pub registry: AccountId,
    pub directory_account: AccountId,
    pub directory_account_placeholder: bool,
    pub trust_holder: String,
    pub held_in_trust_names: Vec<String>,
    pub entries: Vec<MigratedAppPlan>,
}

/// Converts a JS array module like `repo/neon-job/listed-today.js` (`export const LISTED = [ ... ];`)
/// into strict JSON text (handling `//` and `/* */` comments outside strings, single-quoted strings,
/// unquoted identifier keys, and trailing commas).
fn js_array_to_json(src: &str) -> Result<String> {
    let chars: Vec<char> = src.chars().collect();
    let n = chars.len();
    // Phase 1: strip comments outside strings and normalize strings to double-quoted JSON strings.
    let mut cleaned = String::with_capacity(src.len() + 64);
    let mut i = 0;
    let mut started = false;
    let mut depth: i32 = 0;

    while i < n {
        let c = chars[i];
        // Skip line comment outside strings.
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            i += 2;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // Skip block comment outside strings.
        if c == '/' && i + 1 < n && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        if !started {
            if c == '[' {
                started = true;
                depth = 1;
                cleaned.push('[');
            }
            i += 1;
            continue;
        }
        // String literals (single or double quoted).
        if c == '\'' || c == '"' {
            let quote = c;
            cleaned.push('"');
            i += 1;
            while i < n {
                let sc = chars[i];
                if sc == '\\' && i + 1 < n {
                    let next = chars[i + 1];
                    if quote == '\'' && next == '\'' {
                        cleaned.push('\'');
                    } else if next == '"' {
                        cleaned.push_str("\\\"");
                    } else {
                        cleaned.push('\\');
                        cleaned.push(next);
                    }
                    i += 2;
                    continue;
                }
                if sc == quote {
                    i += 1;
                    break;
                }
                if sc == '"' {
                    cleaned.push_str("\\\"");
                } else {
                    cleaned.push(sc);
                }
                i += 1;
            }
            cleaned.push('"');
            continue;
        }
        if c == '[' {
            depth += 1;
        } else if c == ']' {
            depth -= 1;
            cleaned.push(']');
            if depth == 0 {
                break;
            }
            i += 1;
            continue;
        }
        cleaned.push(c);
        i += 1;
    }

    if !started || depth != 0 {
        bail!("could not locate top-level [...] array in JS input");
    }

    // Phase 2: quote bare identifier keys after `{` or `,`, and drop trailing commas before `}` or `]`.
    let c2: Vec<char> = cleaned.chars().collect();
    let m = c2.len();
    let mut out = String::with_capacity(cleaned.len() + 64);
    let mut j = 0;
    let mut in_str = false;
    let mut esc = false;

    while j < m {
        let ch = c2[j];
        if in_str {
            out.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            j += 1;
            continue;
        }
        if ch == '"' {
            in_str = true;
            out.push(ch);
            j += 1;
            continue;
        }
        // Drop trailing comma before `]` or `}`.
        if ch == ',' {
            let mut k = j + 1;
            while k < m && c2[k].is_whitespace() {
                k += 1;
            }
            if k < m && (c2[k] == ']' || c2[k] == '}') {
                j += 1;
                continue;
            }
            out.push(',');
            j += 1;
            continue;
        }
        // Quote bare object key: identifier followed by optional spaces and `:`.
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = j;
            while j < m && (c2[j].is_ascii_alphanumeric() || c2[j] == '_') {
                j += 1;
            }
            let ident: String = c2[start..j].iter().collect();
            let mut k = j;
            while k < m && c2[k].is_whitespace() {
                k += 1;
            }
            let prev_non_ws = out.chars().rev().find(|c| !c.is_whitespace());
            if k < m && c2[k] == ':' && matches!(prev_non_ws, Some('{') | Some(',')) {
                out.push('"');
                out.push_str(&ident);
                out.push('"');
            } else {
                out.push_str(&ident);
            }
            continue;
        }
        out.push(ch);
        j += 1;
    }

    Ok(out)
}

/// Parses either a `listed.json` file or `listed-today.js` into [`ListedAppInput`] entries.
pub fn parse_listed_file(path: &Path) -> Result<Vec<ListedAppInput>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let val: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(json_err) => {
            let converted = js_array_to_json(&text).with_context(|| {
                format!(
                    "{} is neither valid JSON ({json_err}) nor a listed-today.js array",
                    path.display()
                )
            })?;
            serde_json::from_str(&converted)
                .with_context(|| format!("parsing converted JS array in {}", path.display()))?
        }
    };

    let items = if let Some(arr) = val.as_array() {
        arr
    } else if let Some(arr) = val.get("apps").and_then(Value::as_array) {
        arr
    } else if let Some(arr) = val.get("listed").and_then(Value::as_array) {
        arr
    } else {
        bail!(
            "{} must be a JSON array (or object with `apps`/`listed` array)",
            path.display()
        );
    };

    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let o = item
            .as_object()
            .ok_or_else(|| anyhow!("item[{i}] must be an object"))?;
        let req_str = |k: &str| -> Result<String> {
            o.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("item[{i}].{k} must be a string"))
        };
        let opt_str = |k: &str| -> Option<String> {
            o.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|s| !s.is_empty())
        };
        let needs = o
            .get("needs")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let release = match o.get("release") {
            None | Some(Value::Null) => None,
            Some(Value::Object(ro)) => {
                let version = ro
                    .get("version")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("item[{i}].release.version must be a string"))?
                    .to_owned();
                let page = ro.get("page").and_then(Value::as_str).map(str::to_owned);
                let arr = ro
                    .get("files")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("item[{i}].release.files must be an array"))?;
                let mut files = Vec::with_capacity(arr.len());
                for (fi, fv) in arr.iter().enumerate() {
                    let fo = fv
                        .as_object()
                        .ok_or_else(|| anyhow!("item[{i}].release.files[{fi}] must be an object"))?;
                    files.push(ListedReleaseFileInput {
                        file: fo
                            .get("file")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                anyhow!("item[{i}].release.files[{fi}].file must be a string")
                            })?
                            .to_owned(),
                        module: fo.get("module").and_then(Value::as_str).map(str::to_owned),
                        sha256: fo
                            .get("sha256")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                anyhow!("item[{i}].release.files[{fi}].sha256 must be hex")
                            })?
                            .to_owned(),
                        root: fo
                            .get("root")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                anyhow!("item[{i}].release.files[{fi}].root must be hex")
                            })?
                            .to_owned(),
                        manifest: fo
                            .get("manifest")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        cid: fo.get("cid").and_then(Value::as_str).map(str::to_owned),
                    });
                }
                Some(ListedReleaseInput {
                    version,
                    page,
                    files,
                })
            }
            Some(_) => bail!("item[{i}].release must be an object or null"),
        };

        out.push(ListedAppInput {
            module: req_str("module")?,
            title: req_str("title")?,
            description: opt_str("description").unwrap_or_default(),
            developer: opt_str("developer"),
            repo: opt_str("repo"),
            commit: opt_str("commit"),
            lns_name: opt_str("lns_name"),
            catalog: opt_str("catalog"),
            platforms: opt_str("platforms"),
            needs,
            note: opt_str("note"),
            listed: opt_str("listed"),
            release,
        });
    }
    Ok(out)
}

/// Chooses the held-in-trust LNS name for a migrated app (matching PLAN-APP-REGISTRY-v2 §8.1).
fn planned_lns_name(item: &ListedAppInput) -> Result<String> {
    if let Some(explicit) = &item.lns_name {
        return lns::parse_name(explicit)
            .map_err(|e| anyhow!("invalid lns_name \"{}\": {e}", shown(explicit)));
    }
    let chosen = match item.module.as_str() {
        "dhun_commons" => "dhun".to_owned(),
        "offline_zcash" => "offlinezcash".to_owned(),
        other => suggest_lns_name(other),
    };
    lns::parse_name(&chosen)
        .map_err(|e| anyhow!("derived invalid LNS name \"{}\": {e}", shown(&chosen)))
}

/// Extracts a `https://.../logos-repo.json` catalog URL from `note` if not given explicitly.
fn extract_catalog_from_note(note: Option<&str>) -> Option<String> {
    let text = note?;
    for tok in text.split_whitespace() {
        let trimmed = tok.trim_end_matches(['.', ',', ';', ')']);
        if trimmed.starts_with("https://") && trimmed.ends_with("logos-repo.json") {
            return Some(trimmed.to_owned());
        }
    }
    None
}

/// Infers a Basecamp module name from a `.lgx` filename when `module` is not explicit.
fn infer_file_module(file: &str, primary_module: &str, file_count: usize) -> Option<String> {
    if file_count == 1 {
        return Some(primary_module.to_owned());
    }
    let stem = file.strip_suffix(".lgx").unwrap_or(file);
    // Strip trailing `-<semver>` version suffix if present.
    let base = match stem.rsplit_once('-') {
        Some((prefix, tail))
            if tail
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_digit()) =>
        {
            prefix
        }
        _ => stem,
    };
    let normalized = base.replace('-', "_").to_ascii_lowercase();
    lezreg_sdk::app_descriptor::is_entry_module_name(&normalized).then_some(normalized)
}

/// Builds the complete dry-run migration plan. Performs zero network I/O and sends nothing.
pub fn build_migration_plan(
    args: &MigrateArgs,
    registry_id: Option<AccountId>,
) -> Result<MigrationPlan> {
    let items = parse_listed_file(&args.from)?;
    if items.is_empty() {
        bail!("{} contains no apps to migrate", args.from.display());
    }

    let registry = registry_id.unwrap_or(AccountId(DEFAULT_MIGRATE_REGISTRY));
    let (directory_account, directory_account_placeholder) = match &args.directory_account {
        Some(raw) => {
            let bare = raw.trim().strip_prefix("Public/").unwrap_or(raw.trim());
            let id = AccountId::from_base58(bare)
                .ok_or_else(|| anyhow!("--directory-account '{raw}' is not an account id"))?;
            (id, false)
        }
        None => (AccountId(DEFAULT_DIRECTORY_ACCOUNT), true),
    };

    let mut entries = Vec::with_capacity(items.len());
    let mut held_in_trust_names = Vec::with_capacity(items.len());

    for item in &items {
        let lns_name = planned_lns_name(item)?;
        let listed_date = args
            .date
            .clone()
            .or_else(|| item.listed.clone())
            .unwrap_or_else(today_iso_date);
        let catalog_url = item
            .catalog
            .clone()
            .or_else(|| extract_catalog_from_note(item.note.as_deref()));

        let commit = match &item.commit {
            Some(c) => {
                let bytes = hex::decode(c.trim().strip_prefix("0x").unwrap_or(c.trim()))
                    .with_context(|| format!("{}: invalid commit hex", item.module))?;
                Some(bytes)
            }
            None => None,
        };

        let release = match &item.release {
            None => None,
            Some(rel) => {
                let file_count = rel.files.len();
                let mut files = Vec::with_capacity(file_count);
                for f in &rel.files {
                    let fmod = f
                        .module
                        .clone()
                        .or_else(|| infer_file_module(&f.file, &item.module, file_count));
                    let manifest = match &f.manifest {
                        Some(m) => Some(args::hex32(m, "manifest")?),
                        None => None,
                    };
                    files.push(AutofillReleaseFile {
                        file: f.file.clone(),
                        module: fmod,
                        sha256: args::hex32(&f.sha256, &format!("{}: sha256", f.file))?,
                        root: args::hex32(&f.root, &format!("{}: root", f.file))?,
                        manifest,
                        cid: f.cid.clone(),
                        variants: Vec::new(),
                    });
                }
                let is_prerelease = item
                    .note
                    .as_deref()
                    .is_some_and(|n| n.to_ascii_lowercase().contains("pre-release"));
                Some(AutofillReleaseInput {
                    version: rel.version.clone(),
                    page: rel.page.clone(),
                    is_prerelease,
                    files,
                })
            }
        };

        let trust = DescriptorTrust {
            in_trust: true,
            holder: Some(args.trust_holder.clone()),
            claim_repo: item.repo.clone(),
        };

        let input = RepoInspectInput {
            repo_url: item.repo.clone(),
            commit,
            metadata_json: None,
            metadata_path: Some("metadata.json".into()),
            module_override: Some(item.module.clone()),
            title_override: Some(item.title.clone()),
            description_override: Some(item.description.clone()),
            developer_override: item.developer.clone(),
            lns_name_override: Some(lns_name.clone()),
            catalog_url,
            platforms_override: item.platforms.clone(),
            needs_override: Some(item.needs.clone()),
            note: item.note.clone(),
            listed: Some(listed_date.clone()),
            programs: Vec::new(),
            program_id: None,
            trust: Some(trust),
            release,
            extra_tags: Vec::new(),
        };

        let draft = autofill_app(&input)
            .map_err(|e| anyhow!("migrating {}: {e}", item.module))?;
        validate::entry_fields(
            &draft.entry.name,
            &draft.entry.version,
            &draft.entry.author_label,
            &draft.entry.description,
            &draft.entry.tags,
            &draft.entry.idl,
            &draft.entry.source,
            &draft.entry.build,
        )
        .map_err(|m| anyhow!("migrating {} failed chain validation: {m}", item.module))?;

        let entry_address =
            deterministic_entry_address(&registry, &draft.entry.program, &directory_account, false);

        let trust_repo = draft
            .descriptor
            .repo
            .clone()
            .ok_or_else(|| anyhow!("{} has no repo URL for trust record", item.module))?;
        let trust_record = TrustRecord {
            module: draft.descriptor.module.clone(),
            repo: trust_repo,
            entry: entry_address,
            holder: args.trust_holder.clone(),
        };
        trust_record.to_value()?;

        let stub_html = generate_stub_html(&StubInput {
            descriptor: &draft.descriptor,
            entry_address: &entry_address,
            lns_name: &lns_name,
            status: StubStatus::ListedHeldInTrust,
            date: &listed_date,
            trust_holder: Some(&args.trust_holder),
        })
        .map_err(|e| anyhow!("stub generation for {}: {e}", item.module))?;
        let stub_sha256 = sha256(stub_html.as_bytes());

        let stub_written_to = if let Some(base) = &args.stubs_dir {
            let app_dir = base.join(&lns_name);
            std::fs::create_dir_all(&app_dir)
                .with_context(|| format!("cannot create {}", app_dir.display()))?;
            let index_path = app_dir.join("index.html");
            std::fs::write(&index_path, stub_html.as_bytes())
                .with_context(|| format!("cannot write {}", index_path.display()))?;
            let desc_path = app_dir.join("descriptor.json");
            std::fs::write(&desc_path, &draft.prepared.bytes)
                .with_context(|| format!("cannot write {}", desc_path.display()))?;
            Some(index_path)
        } else {
            None
        };

        held_in_trust_names.push(lns_name.clone());
        entries.push(MigratedAppPlan {
            module: draft.descriptor.module.clone(),
            title: draft.descriptor.title.clone(),
            lns_name,
            entry_address,
            app_id: draft.entry.program,
            draft,
            trust_record,
            stub_html,
            stub_sha256,
            stub_written_to,
        });
    }

    Ok(MigrationPlan {
        source_file: args.from.clone(),
        registry,
        directory_account,
        directory_account_placeholder,
        trust_holder: args.trust_holder.clone(),
        held_in_trust_names,
        entries,
    })
}

pub fn plan_to_json(plan: &MigrationPlan) -> Value {
    let entries_json: Vec<Value> = plan
        .entries
        .iter()
        .map(|e| {
            json!({
                "module": e.module,
                "title": e.title,
                "lns_name": e.lns_name,
                "held_in_trust_by": plan.directory_account.to_base58(),
                "instruction": "RegisterThirdParty",
                "app_id": e.app_id.to_base58(),
                "entry_address": e.entry_address.to_base58(),
                "entry": {
                    "program": e.draft.entry.program.to_base58(),
                    "name": e.draft.entry.name,
                    "version": e.draft.entry.version,
                    "author_label": e.draft.entry.author_label,
                    "description": e.draft.entry.description,
                    "tags": e.draft.entry.tags,
                    "idl": {
                        "cid": cid::to_string(&e.draft.entry.idl.cid),
                        "sha256": hex::encode(e.draft.entry.idl.sha256),
                        "size": e.draft.entry.idl.size,
                    },
                    "source": {
                        "repo": e.draft.entry.source.repo,
                        "commit": hex::encode(&e.draft.entry.source.commit),
                        "docker_root": e.draft.entry.source.docker_root,
                    },
                },
                "descriptor": e.draft.descriptor.to_json_value(),
                "trust_record": {
                    "key": TRUST_KEY,
                    "value": e.trust_record.to_value().unwrap_or_default(),
                    "app_record_set": false,
                },
                "stub": {
                    "bytes": e.stub_html.len(),
                    "sha256": hex::encode(e.stub_sha256),
                    "written_to": e.stub_written_to.as_ref().map(|p| p.display().to_string()),
                },
            })
        })
        .collect();

    json!({
        "dry_run": true,
        "sent": false,
        "source_file": plan.source_file.display().to_string(),
        "registry": plan.registry.to_base58(),
        "directory_account": plan.directory_account.to_base58(),
        "directory_account_placeholder": plan.directory_account_placeholder,
        "trust_holder": plan.trust_holder,
        "count": plan.entries.len(),
        "held_in_trust_names": plan.held_in_trust_names,
        "entries": entries_json,
    })
}

pub fn run(out: &mut Out, args: MigrateArgs, registry_id: Option<AccountId>) -> Result<()> {
    let plan = build_migration_plan(&args, registry_id)?;
    out.text(&format!(
        "== Migration plan (dry-run only — nothing sent): {} apps from {}",
        plan.entries.len(),
        plan.source_file.display()
    ));
    out.text(&format!(
        "  registry           {}",
        plan.registry
    ));
    out.text(&format!(
        "  directory account  {}{}",
        plan.directory_account,
        if plan.directory_account_placeholder {
            "  (placeholder: pass --directory-account <id> for final addresses)"
        } else {
            ""
        }
    ));
    out.text(&format!(
        "  names held in trust by directory account ({}): {}",
        plan.held_in_trust_names.len(),
        plan.held_in_trust_names
            .iter()
            .map(|n| format!("lns://{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for (idx, e) in plan.entries.iter().enumerate() {
        out.text(&format!(
            "\n{}. {} ({})  ->  lns://{}  [held in trust]",
            idx + 1,
            e.title,
            e.module,
            e.lns_name
        ));
        out.text(&format!("   instruction  RegisterThirdParty"));
        out.text(&format!("   app_id       {}", e.app_id));
        out.text(&format!("   entry        {}", e.entry_address));
        out.text(&format!(
            "   version      {}  tags: {}",
            e.draft.entry.version,
            e.draft.entry.tags.join(", ")
        ));
        out.text(&format!(
            "   descriptor   {} B  sha256 {}",
            e.draft.prepared.size,
            hex::encode(e.draft.prepared.sha256)
        ));
        out.text(&format!(
            "   stub html    {} B  sha256 {}{}",
            e.stub_html.len(),
            hex::encode(e.stub_sha256),
            e.stub_written_to
                .as_ref()
                .map(|p| format!("  written {}", p.display()))
                .unwrap_or_default()
        ));
        out.text(&format!(
            "   trust record {} = {}  (no app.{} set)",
            TRUST_KEY,
            e.trust_record.to_value().unwrap_or_default(),
            e.module
        ));
    }
    out.text("\ndry-run complete: nothing uploaded and nothing sent.");
    out.json(plan_to_json(&plan));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lezreg_sdk::app_stub::{MAX_STUB_HTML_BYTES, TARGET_STUB_MIN_BYTES};

    #[test]
    fn migrate_plan_from_listed_json_fixture_validates_all_outputs() {
        let dir = std::env::temp_dir().join(format!("lezreg-migrate-json-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let json_path = dir.join("listed.json");
        let stubs_dir = dir.join("stubs");
        std::fs::write(
            &json_path,
            json!([
                {
                    "module": "bosphorus_ui",
                    "title": "Bosphorus",
                    "description": "A wallet and lending app on LEZ.",
                    "developer": "merkle-groot",
                    "repo": "https://github.com/merkle-groot/bosphorus",
                    "release": {
                        "version": "0.2.0",
                        "page": "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0",
                        "files": [
                            { "file": "bosphorus-0.2.0.lgx", "sha256": "405bf88b8a5804f0c312db0667a148a1c9b25880b2e483a623053120944b183f", "root": "e8d258176579d1e5d76c4e8b88e449087c5e3e67ea6fcde72d159a13b1c27f9b" },
                            { "file": "bosphorus_ui-0.2.0.lgx", "sha256": "46c56aaa9bcac1e4246713d47fb6fa446acf7429d8e512491ed701d49a780cf6", "root": "b5502894600e7606b595f8ee9eed6728baefb9fd0f7efa485e56722bf12385b0" }
                        ]
                    },
                    "platforms": "macOS (Apple chip)",
                    "needs": ["bosphorus"],
                    "note": "Marked a pre-release by its developer.",
                    "listed": "2026-11-26"
                },
                {
                    "module": "offline_zcash",
                    "title": "Offline Zcash",
                    "description": "Private mesh Zcash wallet for Basecamp.",
                    "developer": "offlinezcash.com",
                    "repo": "https://offlinezcash.com/",
                    "release": null,
                    "platforms": "macOS and Linux",
                    "needs": [],
                    "listed": "2026-11-26"
                }
            ])
            .to_string(),
        )
        .unwrap();

        let reg = AccountId([0x11; 32]);
        let dir_acct = AccountId([0x22; 32]);
        let args = MigrateArgs {
            from: json_path,
            directory_account: Some(dir_acct.to_base58()),
            trust_holder: "Directory Trust Account".into(),
            stubs_dir: Some(stubs_dir.clone()),
            date: None,
        };
        let plan = build_migration_plan(&args, Some(reg)).unwrap();
        assert_eq!(plan.entries.len(), 2);
        assert_eq!(plan.held_in_trust_names, vec!["bosphorus", "offlinezcash"]);
        assert!(!plan.directory_account_placeholder);

        // First app: released multi-file app
        let b = &plan.entries[0];
        assert_eq!(b.module, "bosphorus_ui");
        assert_eq!(b.draft.entry.version, "0.2.0");
        assert!(b.draft.entry.tags.contains(&"in-trust".to_owned()));
        assert!(b.stub_html.contains("Held in trust:"));
        assert!(stubs_dir.join("bosphorus/index.html").is_file());
        assert!(stubs_dir.join("bosphorus/descriptor.json").is_file());

        // Second app: unreleased website-only app
        let oz = &plan.entries[1];
        assert_eq!(oz.module, "offline_zcash");
        assert_eq!(oz.draft.entry.version, "unreleased");
        assert!(oz.draft.entry.tags.contains(&"unreleased".to_owned()));
        assert!(stubs_dir.join("offlinezcash/index.html").is_file());

        // JSON report is always dry-run and never sends
        let j = plan_to_json(&plan);
        assert_eq!(j["dry_run"], json!(true));
        assert_eq!(j["sent"], json!(false));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrate_plan_directly_parses_real_listed_today_js() {
        let js_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../neon-job/listed-today.js");
        if !js_path.is_file() {
            return;
        }
        let args = MigrateArgs {
            from: js_path,
            directory_account: Some(AccountId([0x42; 32]).to_base58()),
            trust_holder: "Directory Trust Account".into(),
            stubs_dir: None,
            date: None,
        };
        let plan = build_migration_plan(&args, Some(AccountId([0xA5; 32]))).unwrap();
        assert_eq!(plan.entries.len(), 6);
        assert_eq!(
            plan.held_in_trust_names,
            vec![
                "manifesto",
                "bubble",
                "bosphorus",
                "dhun",
                "pukaar",
                "offlinezcash",
            ]
        );
        // Manifesto and Dhun Commons had catalog URLs extracted from their notes.
        assert_eq!(
            plan.entries[0].draft.descriptor.catalog.as_deref(),
            Some("https://raw.githubusercontent.com/roxanneen/basecamp-apps/main/logos-repo.json")
        );
        assert_eq!(
            plan.entries[3].draft.descriptor.catalog.as_deref(),
            Some("https://raw.githubusercontent.com/abhinavnowinew/dhun-commons/main/catalog/logos-repo.json")
        );
        for e in &plan.entries {
            assert!(
                e.stub_html.len() >= TARGET_STUB_MIN_BYTES && e.stub_html.len() <= MAX_STUB_HTML_BYTES,
                "{}: stub len {}",
                e.module,
                e.stub_html.len()
            );
            assert!(e.stub_html.contains("Held in trust:"));
            assert!(!e.stub_html.to_ascii_lowercase().contains("<script"));
        }
    }
}
