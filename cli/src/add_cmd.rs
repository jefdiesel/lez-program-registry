//! `lezreg add <repo-url | .lgx> [--module M] [--name N] [--publish-stub]`:
//! One unified command for programs and program-less apps (PLAN-APP-REGISTRY-v2 §5, BUILD-2 Part 2).
//!
//! - Program-less apps (`--program` omitted) register via `register_third_party` at
//!   `T(app_id(module), publisher)` using the Part 0 no-program sentinel and a `lezreg-app/1`
//!   canonical JSON descriptor in `Entry.idl`.
//! - Real LEZ programs (`--program <id>`) use the existing program registration path
//!   (`register_deployer` at `(program, REG)`, or `register_third_party` at `T(program, publisher)`
//!   with `--third-party`).
//! - Prints everything that will be signed. `--dry-run` is ON by default; pass `--yes` to upload
//!   and send. A dry run prints the plan's SHA-256; when the plan was read from GitHub, `--yes`
//!   needs `--plan-sha256 <that hash>` and refuses if a fresh read gives any other plan, so what
//!   is signed is exactly what was reviewed. After the upload, the descriptor is read back from
//!   Logos Storage by the CID the node returned and checked against the planned bytes.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;
use lezreg_sdk::{
    AutofillDraft, DescriptorTrust, RepoInspectInput, StorageClient, StubInput, StubStatus,
    TrustRecord,
    app_autofill::{
        AutofillReleaseFile, AutofillReleaseInput, autofill_app, deterministic_entry_address,
    },
    app_descriptor::{NO_PROGRAM_COMMIT, is_entry_module_name, is_safe_https_url},
    github,
    app_stub::generate_stub_html,
    cid, idl,
    lgx::Contents,
    lns,
    text::shown,
    tx::{EntryInput, SendOpts, lid, tid},
};
use lezreg_types::{AccountId, BuildConfig, ContentRef, SourceRef, pda::sha256, validate};
use serde_json::{Value, json};

use crate::{
    WriteOpts,
    args::{self, BuildArgs, parse_account},
    config::Resolved as Net,
    out::Out,
    render,
};

/// Placeholder publisher/registry IDs used only for offline dry-run previews when none are configured.
const DRY_RUN_PLACEHOLDER_REG: [u8; 32] = [0xAA; 32];
const DRY_RUN_PLACEHOLDER_PUB: [u8; 32] = [0xBB; 32];

#[derive(Args, Clone)]
pub struct AddArgs {
    /// Repository URL (`https://github.com/owner/repo`), local `.lgx` package, or local project directory.
    pub target: String,
    /// Module / entry name override (auto-filled from metadata.json or .lgx when omitted).
    #[arg(long)]
    pub module: Option<String>,
    /// LNS name to associate with this entry (`lns:<name>`).
    #[arg(long)]
    pub name: Option<String>,
    /// Generate (and with --yes upload) the static stub site HTML for `lns://<name>`.
    #[arg(long)]
    pub publish_stub: bool,
    /// Directory to write the generated stub site (`index.html`) when `--publish-stub` is set.
    #[arg(long)]
    pub stub_out: Option<PathBuf>,
    /// On-chain LEZ program ID. Omit for program-less apps (registered at T(app_id(module), publisher)).
    #[arg(long)]
    pub program: Option<String>,
    /// With `--program`: create a third-party community entry instead of a deployer entry.
    #[arg(long)]
    pub third_party: bool,
    /// Publisher account for third-party / program-less app entries.
    #[arg(long)]
    pub publisher: Option<String>,
    /// Proven author account for `--program` deployer entries (default: `--program`).
    #[arg(long)]
    pub author: Option<String>,
    /// Repository URL override (useful when TARGET is a local `.lgx` file).
    #[arg(long)]
    pub repo: Option<String>,
    /// Source git commit (40- or 64-character hex).
    #[arg(long)]
    pub commit: Option<String>,
    /// Human-readable title override.
    #[arg(long)]
    pub title: Option<String>,
    /// Description override.
    #[arg(long)]
    pub description: Option<String>,
    /// Developer name/handle override.
    #[arg(long)]
    pub developer: Option<String>,
    /// Basecamp catalog `logos-repo.json` URL (`https://`).
    #[arg(long)]
    pub catalog: Option<String>,
    /// Supported platforms summary override.
    #[arg(long)]
    pub platforms: Option<String>,
    /// Extra note for the descriptor.
    #[arg(long)]
    pub note: Option<String>,
    /// Listing date (`YYYY-MM-DD`, default: today UTC).
    #[arg(long)]
    pub date: Option<String>,
    /// Extra tag (`[a-z0-9-]`); repeatable.
    #[arg(long = "tag")]
    pub tags: Vec<String>,
    /// Mark this listing as held in trust by the directory account (sets `in-trust` tag and trust record).
    #[arg(long)]
    pub in_trust: bool,
    /// Holder label for `--in-trust` listings.
    #[arg(long, default_value = "Directory Trust Account")]
    pub trust_holder: String,
    /// Local `metadata.json` file for offline auto-fill / testing.
    #[arg(long)]
    pub metadata_file: Option<PathBuf>,
    /// Local release fixture JSON file for offline auto-fill / testing.
    #[arg(long)]
    pub release_file: Option<PathBuf>,
    /// Local `.lgx` package file(s) to hash and include (repeatable, no network).
    #[arg(long = "lgx")]
    pub lgx_files: Vec<PathBuf>,
    /// SPEL IDL file for `--program` registrations (uses `lezreg-app/1` descriptor when omitted).
    #[arg(long)]
    pub idl_file: Option<PathBuf>,
    /// Claimed program image id (64 hex chars) for `--program` registrations.
    #[arg(long)]
    pub image_id: Option<String>,
    /// Build configuration flags (only used with `--program`).
    #[command(flatten)]
    pub build: BuildArgs,
    /// Logos Storage REST API URL (used when `--yes` uploads the descriptor / stub).
    #[arg(long, env = "LEZREG_STORAGE_API", default_value = lezreg_sdk::storage::DEFAULT_API)]
    pub storage_api: String,
    /// Account that pays the fee (default: first signer).
    #[arg(long, env = "LEZREG_PAYER")]
    pub payer: Option<String>,
    /// Dry run: print everything that will be signed, upload and send nothing (default).
    #[arg(long)]
    pub dry_run: bool,
    /// Actually upload to Storage and send the transaction to the sequencer.
    #[arg(long)]
    pub yes: bool,
    /// With `--yes`: the plan SHA-256 the dry run printed. Required when the plan is read from
    /// GitHub; the send is refused if the plan read now differs.
    #[arg(long)]
    pub plan_sha256: Option<String>,
}

/// Which on-chain instruction `lezreg add` will sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddInstruction {
    RegisterThirdParty,
    RegisterDeployer,
}

impl AddInstruction {
    pub const fn label(self) -> &'static str {
        match self {
            Self::RegisterThirdParty => "RegisterThirdParty",
            Self::RegisterDeployer => "RegisterDeployer",
        }
    }
}

/// Generated stub site preview / output attached to an `AddPlan`.
#[derive(Debug, Clone)]
pub struct StubPreview {
    pub lns_name: String,
    pub html: String,
    pub sha256: [u8; 32],
    pub status: StubStatus,
    pub written_to: Option<PathBuf>,
}

/// Complete, validated plan of what `lezreg add` will upload and sign.
#[derive(Debug, Clone)]
pub struct AddPlan {
    pub instruction: AddInstruction,
    pub is_pure_app: bool,
    pub registry: AccountId,
    pub registry_is_placeholder: bool,
    pub entry_address: AccountId,
    pub program: AccountId,
    pub publisher: Option<AccountId>,
    pub publisher_is_placeholder: bool,
    pub author: Option<AccountId>,
    pub signers: Vec<AccountId>,
    pub payer: Option<AccountId>,
    pub draft: AutofillDraft,
    pub entry_input: EntryInput,
    pub descriptor_bytes: Vec<u8>,
    pub descriptor_filename: String,
    pub uses_custom_idl: bool,
    pub trust_record: Option<TrustRecord>,
    pub stub: Option<StubPreview>,
    pub will_send: bool,
    /// Whether `metadata.json` or the commit was read from GitHub for this plan.
    pub fetched_remote: bool,
}

pub fn today_iso_date() -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    render::readable(now_ms)[..10].to_owned()
}

/// Extracts unique `variants/<name>/...` names from an unpacked `.lgx` `Contents`.
pub fn variants_from_contents(contents: &Contents) -> Vec<String> {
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

/// Reads and hashes a local `.lgx` file into an `AutofillReleaseFile` plus its `Contents`.
pub fn inspect_local_lgx(path: &Path) -> Result<(AutofillReleaseFile, Contents)> {
    let bytes =
        std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let contents =
        Contents::from_lgx(&bytes).with_context(|| format!("invalid .lgx {}", path.display()))?;
    if !contents.root_matches() {
        bail!(
            "{}: recomputed Merkle root {} does not match manifest root {}",
            path.display(),
            hex::encode(contents.root),
            hex::encode(contents.manifest.root)
        );
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("invalid filename for {}", path.display()))?
        .to_owned();
    let file_sha = contents
        .file_sha256()
        .unwrap_or_else(|| sha256(&bytes));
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

/// Parses a local release JSON fixture (`{version, page?, is_prerelease?, files: [...]}`).
pub fn parse_release_fixture(text: &str) -> Result<AutofillReleaseInput> {
    let v: Value = serde_json::from_str(text).context("release fixture is not valid JSON")?;
    let obj = v
        .as_object()
        .ok_or_else(|| anyhow!("release fixture must be a JSON object"))?;
    let version = obj
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("release fixture missing string `version`"))?
        .to_owned();
    let page = obj
        .get("page")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let is_prerelease = obj
        .get("is_prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let arr = obj
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("release fixture missing array `files`"))?;
    let mut files = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let fo = item
            .as_object()
            .ok_or_else(|| anyhow!("release fixture files[{i}] must be an object"))?;
        let file = fo
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release fixture files[{i}].file must be a string"))?
            .to_owned();
        let module = fo
            .get("module")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let sha_s = fo
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release fixture files[{i}].sha256 must be hex"))?;
        let root_s = fo
            .get("root")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("release fixture files[{i}].root must be hex"))?;
        let manifest = match fo.get("manifest").and_then(Value::as_str) {
            Some(m) => Some(args::hex32(m, &format!("files[{i}].manifest"))?),
            None => None,
        };
        let cid_s = fo.get("cid").and_then(Value::as_str).map(str::to_owned);
        let variants = fo
            .get("variants")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        files.push(AutofillReleaseFile {
            file,
            module,
            sha256: args::hex32(sha_s, &format!("files[{i}].sha256"))?,
            root: args::hex32(root_s, &format!("files[{i}].root"))?,
            manifest,
            cid: cid_s,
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

/// `(owner, repo)` of `https://github.com/<owner>/<repo>[.git]`: the SDK's strict parse (GitHub's
/// own name rules, no `..`, no encoded slashes, no query, no further path).
pub fn parse_github_repo(url: &str) -> Option<(String, String)> {
    github::github_repo(url)
}

fn fetch_github_metadata(owner: &str, repo: &str) -> Option<String> {
    match github::fetch_metadata(&github::Https::default(), owner, repo, "metadata.json") {
        lezreg_sdk::RepoMetadataInput::Present(t) => Some(t),
        _ => None,
    }
}

fn fetch_github_head_commit(owner: &str, repo: &str) -> Option<Vec<u8>> {
    github::fetch_head_commit(&github::Https::default(), owner, repo).ok().map(|c| c.to_vec())
}

fn parse_commit_hex(s: &str) -> Result<Vec<u8>> {
    let v = hex::decode(s.trim().strip_prefix("0x").unwrap_or(s.trim()))
        .context("--commit is not hex")?;
    if !matches!(v.len(), 20 | 32) {
        bail!("--commit must be 40 or 64 hex characters");
    }
    Ok(v)
}

/// Builds a complete, validated `AddPlan` from `AddArgs` and resolved network settings.
/// Performs zero network writes and zero chain transactions; when local files are provided
/// (`--lgx`, `--metadata-file`, `--release-file`, local `.lgx` target, or local directory),
/// performs zero network I/O of any kind.
pub fn build_add_plan(args: &AddArgs, net: Option<&Net>) -> Result<AddPlan> {
    let target_path = Path::new(&args.target);
    let target_is_url = args.target.starts_with("https://") || args.target.starts_with("http://");
    let target_is_dir = !target_is_url && target_path.is_dir();
    let target_is_lgx = !target_is_url
        && !target_is_dir
        && (target_path.extension().and_then(|e| e.to_str()) == Some("lgx")
            || target_path.is_file());

    let mut repo_url = args.repo.clone();
    if target_is_url {
        if !is_safe_https_url(&args.target) {
            bail!(
                "repository URL must be a safe public https:// URL (got \"{}\")",
                shown(&args.target)
            );
        }
        if repo_url.is_none() {
            repo_url = Some(args.target.clone());
        }
    }

    let mut lgx_paths: Vec<PathBuf> = Vec::new();
    if target_is_lgx {
        lgx_paths.push(target_path.to_path_buf());
    }
    lgx_paths.extend(args.lgx_files.iter().cloned());

    // Local metadata.json resolution (explicit flag, then local dir, then GitHub HEAD when online).
    let mut metadata_json: Option<String> = None;
    let mut metadata_path: Option<String> = None;
    if let Some(mf) = &args.metadata_file {
        metadata_json = Some(
            std::fs::read_to_string(mf)
                .with_context(|| format!("cannot read {}", mf.display()))?,
        );
        metadata_path = mf
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);
    } else if target_is_dir {
        let local_meta = target_path.join("metadata.json");
        if local_meta.is_file() {
            metadata_json = Some(
                std::fs::read_to_string(&local_meta)
                    .with_context(|| format!("cannot read {}", local_meta.display()))?,
            );
            metadata_path = Some("metadata.json".into());
        }
    }

    // Inspect local .lgx files (if any).
    let mut lgx_release_files = Vec::new();
    let mut first_lgx_contents: Option<Contents> = None;
    for lp in &lgx_paths {
        let (rf, contents) = inspect_local_lgx(lp)?;
        if first_lgx_contents.is_none() {
            first_lgx_contents = Some(contents);
        }
        lgx_release_files.push(rf);
    }

    // Resolve release input: explicit fixture -> local .lgx files -> None.
    let release = if let Some(rf_path) = &args.release_file {
        let text = std::fs::read_to_string(rf_path)
            .with_context(|| format!("cannot read {}", rf_path.display()))?;
        Some(parse_release_fixture(&text)?)
    } else if !lgx_release_files.is_empty() {
        let first = first_lgx_contents.as_ref().expect("non-empty");
        Some(AutofillReleaseInput {
            version: first.manifest.version.clone(),
            page: None,
            is_prerelease: false,
            files: lgx_release_files,
        })
    } else {
        None
    };

    // Only attempt remote GitHub auto-fill when target is a GitHub URL and no local fixtures
    // already supplied metadata.json (keeps tests 100% offline!).
    let mut commit = args
        .commit
        .as_deref()
        .map(parse_commit_hex)
        .transpose()?;
    let offline_fixtures_supplied = args.metadata_file.is_some()
        || args.release_file.is_some()
        || !lgx_paths.is_empty()
        || target_is_dir
        || target_is_lgx;
    let mut fetched_remote = false;
    if !offline_fixtures_supplied {
        if let Some(ref url) = repo_url {
            if let Some((owner, repo)) = parse_github_repo(url) {
                if metadata_json.is_none() {
                    metadata_json = fetch_github_metadata(&owner, &repo);
                    fetched_remote = true;
                }
                if commit.is_none() {
                    commit = fetch_github_head_commit(&owner, &repo);
                    fetched_remote = true;
                }
            }
        }
    }

    // Determine module override: explicit --module, else .lgx manifest name if no metadata.json.
    let module_override = args.module.clone().or_else(|| {
        if metadata_json.is_none() {
            first_lgx_contents.as_ref().map(|c| c.manifest.name.clone())
        } else {
            None
        }
    });

    // Determine LNS name override: explicit --name, else .lgx manifest lns: author if no metadata.json.
    let lns_name_override = match &args.name {
        Some(n) => Some(n.clone()),
        None if metadata_json.is_none() => first_lgx_contents
            .as_ref()
            .and_then(|c| c.manifest.publisher()),
        None => None,
    };

    let listed_date = args.date.clone().unwrap_or_else(today_iso_date);

    let trust = if args.in_trust {
        Some(DescriptorTrust {
            in_trust: true,
            holder: Some(args.trust_holder.clone()),
            claim_repo: repo_url.clone(),
        })
    } else {
        None
    };

    let program_override = args
        .program
        .as_deref()
        .map(|p| parse_account(p).map(|a| tid(&a)))
        .transpose()?;

    let inspect_input = RepoInspectInput {
        repo_url: repo_url.clone(),
        commit: commit.clone(),
        metadata_json,
        metadata_path,
        module_override,
        title_override: args.title.clone(),
        description_override: args.description.clone(),
        developer_override: args.developer.clone(),
        lns_name_override,
        catalog_url: args.catalog.clone(),
        platforms_override: args.platforms.clone(),
        needs_override: None,
        note: args.note.clone(),
        listed: Some(listed_date.clone()),
        programs: Vec::new(),
        program_id: program_override,
        trust,
        release,
        extra_tags: args.tags.clone(),
    };

    let draft = autofill_app(&inspect_input)
        .map_err(|e| anyhow!("auto-fill failed: {e}"))?;
    if !is_entry_module_name(&draft.entry.name) {
        bail!("invalid module name \"{}\"", shown(&draft.entry.name));
    }

    // Decide instruction & accounts.
    let is_pure_app = program_override.is_none();
    let instruction = if is_pure_app || args.third_party {
        AddInstruction::RegisterThirdParty
    } else {
        AddInstruction::RegisterDeployer
    };

    let (registry, registry_is_placeholder) = match net.and_then(|n| n.registry) {
        Some(r) => (r, false),
        None => (AccountId(DRY_RUN_PLACEHOLDER_REG), true),
    };

    let payer = args
        .payer
        .as_deref()
        .map(|p| parse_account(p).map(|a| tid(&a)))
        .transpose()?;

    let explicit_publisher = args
        .publisher
        .as_deref()
        .map(|p| parse_account(p).map(|a| tid(&a)))
        .transpose()?;
    let explicit_author = args
        .author
        .as_deref()
        .map(|a| parse_account(a).map(|id| tid(&id)))
        .transpose()?;

    let will_send = args.yes && !args.dry_run;

    let (publisher, publisher_is_placeholder, author, signers, entry_address) = match instruction {
        AddInstruction::RegisterThirdParty => {
            let (pub_id, is_ph) = match explicit_publisher.or(explicit_author).or(payer) {
                Some(p) => (p, false),
                None if !will_send => (AccountId(DRY_RUN_PLACEHOLDER_PUB), true),
                None => bail!(
                    "sending a third-party/app registration requires --publisher <account id> (or --payer)"
                ),
            };
            if pub_id == draft.entry.program {
                bail!("publisher cannot equal the target program id");
            }
            let addr = deterministic_entry_address(&registry, &draft.entry.program, &pub_id, false);
            (Some(pub_id), is_ph, None, vec![pub_id], addr)
        }
        AddInstruction::RegisterDeployer => {
            let prog = draft.entry.program;
            let auth = explicit_author.unwrap_or(prog);
            let mut s = vec![prog];
            if auth != prog {
                s.push(auth);
            }
            let addr = deterministic_entry_address(&registry, &prog, &auth, true);
            (None, false, Some(auth), s, addr)
        }
    };

    // Build EntryInput (either program-less sentinel + lezreg-app/1 descriptor, or program path).
    let (idl_ref, descriptor_bytes, descriptor_filename, uses_custom_idl) =
        if let Some(idl_path) = &args.idl_file {
            if is_pure_app {
                bail!("--idl-file is only for --program registrations; program-less apps use the generated lezreg-app/1 descriptor");
            }
            let raw = std::fs::read(idl_path)
                .with_context(|| format!("cannot read {}", idl_path.display()))?;
            let prep = idl::prepare_idl(&raw)
                .map_err(|e| anyhow!("{}: {e}", idl_path.display()))?;
            let cref = ContentRef {
                cid: cid::raw_cid(&prep.bytes),
                sha256: prep.sha256,
                size: u32::try_from(prep.bytes.len()).context("IDL too large")?,
                peer_hint: None,
            };
            (cref, prep.bytes, prep.filename, true)
        } else {
            (
                draft.entry.idl.clone(),
                draft.prepared.bytes.clone(),
                draft.prepared.filename.clone(),
                false,
            )
        };

    let build: BuildConfig = if is_pure_app {
        draft.entry.build.clone()
    } else if args.build.any() {
        args.build.apply(args::default_build(&draft.entry.name)?)?
    } else {
        args::default_build(&draft.entry.name)?
    };

    let image_id = if is_pure_app {
        Some(draft.entry.image_id)
    } else {
        args.image_id
            .as_deref()
            .map(|h| args::hex32(h, "--image-id"))
            .transpose()?
    };

    let source: SourceRef = if is_pure_app {
        draft.entry.source.clone()
    } else if let Some(ref repo) = repo_url {
        // `commit`: --commit, else the HEAD it read from GitHub above (what the plan shows).
        let c = commit.clone().unwrap_or_else(|| NO_PROGRAM_COMMIT.to_vec());
        SourceRef {
            repo: repo.clone(),
            commit: c,
            docker_root: ".".into(),
            archive: None,
        }
    } else {
        draft.entry.source.clone()
    };

    validate::entry_fields(
        &draft.entry.name,
        &draft.entry.version,
        &draft.entry.author_label,
        &draft.entry.description,
        &draft.entry.tags,
        &idl_ref,
        &source,
        &build,
    )
    .map_err(|m| anyhow!("entry failed on-chain validation: {m}"))?;

    let entry_input = EntryInput {
        name: draft.entry.name.clone(),
        version: draft.entry.version.clone(),
        author_label: draft.entry.author_label.clone(),
        description: draft.entry.description.clone(),
        tags: draft.entry.tags.clone(),
        idl: idl_ref,
        source,
        build,
        image_id,
    };

    // Build held-in-trust LNS record if --in-trust was requested.
    let trust_record = if args.in_trust {
        let repo = draft
            .descriptor
            .repo
            .clone()
            .ok_or_else(|| anyhow!("--in-trust requires a repository URL"))?;
        let tr = TrustRecord {
            module: draft.descriptor.module.clone(),
            repo,
            entry: entry_address,
            holder: args.trust_holder.clone(),
        };
        // Validate round-trip serialization (<= 512 bytes).
        tr.to_value()?;
        Some(tr)
    } else {
        None
    };

    // Build stub site HTML when --publish-stub is requested.
    let stub = if args.publish_stub {
        let stub_name = draft
            .descriptor
            .lns_name
            .clone()
            .unwrap_or_else(|| draft.suggested_lns_name.clone());
        let stub_name = lns::parse_name(&stub_name)
            .map_err(|e| anyhow!("invalid LNS name for stub: {e}"))?;
        let status = if args.in_trust {
            StubStatus::ListedHeldInTrust
        } else {
            StubStatus::Listed
        };
        let html = generate_stub_html(&StubInput {
            descriptor: &draft.descriptor,
            entry_address: &entry_address,
            lns_name: &stub_name,
            status,
            date: &listed_date,
            trust_holder: args.in_trust.then_some(args.trust_holder.as_str()),
        })
        .map_err(|e| anyhow!("stub generation failed: {e}"))?;
        let html_sha = sha256(html.as_bytes());
        let written_to = if let Some(dir) = &args.stub_out {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create stub directory {}", dir.display()))?;
            let index_path = dir.join("index.html");
            std::fs::write(&index_path, html.as_bytes())
                .with_context(|| format!("cannot write {}", index_path.display()))?;
            Some(index_path)
        } else {
            None
        };
        Some(StubPreview {
            lns_name: stub_name,
            html,
            sha256: html_sha,
            status,
            written_to,
        })
    } else {
        None
    };

    Ok(AddPlan {
        instruction,
        is_pure_app,
        registry,
        registry_is_placeholder,
        entry_address,
        program: draft.entry.program,
        publisher,
        publisher_is_placeholder,
        author,
        signers,
        payer,
        draft,
        entry_input,
        descriptor_bytes,
        descriptor_filename,
        uses_custom_idl,
        trust_record,
        stub,
        will_send,
        fetched_remote,
    })
}

/// SHA-256 of everything `--yes` would sign and upload (the entry as planned, the descriptor's
/// bytes, the stub's): the dry run prints it, `--plan-sha256` binds the send to it.
pub fn plan_sha256(plan: &AddPlan) -> [u8; 32] {
    let v = json!({
        "plan": plan_to_json(plan, None)["plan"],
        "descriptor_sha256": hex::encode(sha256(&plan.descriptor_bytes)),
        "stub_sha256": plan.stub.as_ref().map(|s| hex::encode(s.sha256)),
        "trust_record": plan.trust_record.as_ref().and_then(|t| t.to_value().ok()),
        // Every source and build field as signed (features, env, digests, archive included),
        // not only the ones the plan JSON names.
        "source_borsh_sha256": borsh::to_vec(&plan.entry_input.source).ok().map(|b| hex::encode(sha256(&b))),
        "build_borsh_sha256": borsh::to_vec(&plan.entry_input.build).ok().map(|b| hex::encode(sha256(&b))),
    });
    sha256(v.to_string().as_bytes())
}

/// Refuses a send whose plan is not the one reviewed: required for plans read from GitHub.
pub fn check_plan_binding(plan: &AddPlan, given: Option<&str>) -> Result<()> {
    let have = hex::encode(plan_sha256(plan));
    match given.map(|g| g.trim().to_ascii_lowercase()) {
        Some(g) if g == have => Ok(()),
        Some(g) => bail!(
            "the plan changed since the dry run (plan sha256 now {have}, reviewed {}): run the dry run again and check it",
            shown(&g)
        ),
        None if plan.fetched_remote => bail!(
            "this plan was read from GitHub: run the dry run first, check it, then send with --yes --plan-sha256 <the hash the dry run printed>"
        ),
        None => Ok(()),
    }
}

/// The node must serve exactly the planned bytes under the CID it returned.
fn check_uploaded(node: &StorageClient, cid_text: &str, bytes: &[u8]) -> Result<()> {
    let back = node
        .fetch(cid_text, bytes.len(), false)
        .map_err(|e| anyhow!("reading {cid_text} back from Logos Storage: {e}"))?;
    if back.len() != bytes.len() || sha256(&back) != sha256(bytes) {
        bail!("Logos Storage serves other bytes under {cid_text} than were uploaded: refusing to sign that CID");
    }
    Ok(())
}

fn plan_to_json(plan: &AddPlan, uploaded_stub_cid: Option<&str>) -> Value {
    let entry_json = json!({
        "instruction": plan.instruction.label(),
        "is_pure_app": plan.is_pure_app,
        "registry": plan.registry.to_base58(),
        "registry_placeholder": plan.registry_is_placeholder,
        "entry_address": plan.entry_address.to_base58(),
        "program": plan.program.to_base58(),
        "publisher": plan.publisher.map(|p| p.to_base58()),
        "publisher_placeholder": plan.publisher_is_placeholder,
        "author": plan.author.map(|a| a.to_base58()),
        "signers": plan.signers.iter().map(AccountId::to_base58).collect::<Vec<_>>(),
        "payer": plan.payer.map(|p| p.to_base58()),
        "name": plan.entry_input.name,
        "version": plan.entry_input.version,
        "author_label": plan.entry_input.author_label,
        "description": plan.entry_input.description,
        "tags": plan.entry_input.tags,
        "idl": {
            "cid": cid::to_string(&plan.entry_input.idl.cid),
            "sha256": hex::encode(plan.entry_input.idl.sha256),
            "size": plan.entry_input.idl.size,
            "filename": plan.descriptor_filename,
            "custom_idl": plan.uses_custom_idl,
        },
        "source": {
            "repo": plan.entry_input.source.repo,
            "commit": hex::encode(&plan.entry_input.source.commit),
            "docker_root": plan.entry_input.source.docker_root,
        },
        "build": {
            "manifest_path": plan.entry_input.build.manifest_path,
            "binary": plan.entry_input.build.binary,
            "image_tag": plan.entry_input.build.image_tag,
            "risc0_build": plan.entry_input.build.risc0_build,
            "no_program_sentinel": lezreg_sdk::app_descriptor::is_no_program_build(&plan.entry_input.build),
        },
        "image_id": plan.entry_input.image_id.map(hex::encode),
    });

    let stub_json = plan.stub.as_ref().map(|s| {
        json!({
            "lns_name": s.lns_name,
            "bytes": s.html.len(),
            "sha256": hex::encode(s.sha256),
            "written_to": s.written_to.as_ref().map(|p| p.display().to_string()),
            "cid": uploaded_stub_cid,
            "publish_command": format!(
                "lns publish {} {}",
                s.lns_name,
                s.written_to
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map_or_else(|| format!("stub-{}", plan.draft.descriptor.module), |d| lezreg_sdk::app_descriptor::shell_quote(&d.display().to_string()))
            ),
        })
    });

    let trust_json = plan.trust_record.as_ref().map(|t| {
        json!({
            "key": lezreg_sdk::app_verify::TRUST_KEY,
            "value": t.to_value().unwrap_or_default(),
            "module": t.module,
            "repo": t.repo,
            "entry": t.entry.to_base58(),
            "holder": t.holder,
        })
    });

    json!({
        "dry_run": !plan.will_send,
        "sent": false,
        "plan": entry_json,
        "descriptor": plan.draft.descriptor.to_json_value(),
        "suggested_lns_name": plan.draft.suggested_lns_name,
        "metadata_author_snippet": plan.draft.metadata_author_snippet,
        "trust_record": trust_json,
        "stub": stub_json,
        "warnings": plan.draft.warnings,
    })
}

fn print_plan(out: &Out, plan: &AddPlan, uploaded_stub_cid: Option<&str>) {
    out.text(&format!(
        "== Add plan ({}, {})",
        plan.instruction.label(),
        if plan.is_pure_app {
            "program-less app"
        } else {
            "LEZ program"
        }
    ));
    out.text(&format!(
        "  entry        {}{}",
        plan.entry_address,
        if plan.registry_is_placeholder || plan.publisher_is_placeholder {
            "  (preview: pass --registry and --publisher for the final address)"
        } else {
            ""
        }
    ));
    out.text(&format!(
        "  program id   {}{}",
        plan.program,
        if plan.is_pure_app {
            format!("  (app_id(\"{}\"))", plan.draft.descriptor.module)
        } else {
            String::new()
        }
    ));
    out.text(&format!(
        "  signers      {}",
        plan.signers
            .iter()
            .map(|a| a.to_base58())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if let Some(p) = plan.payer {
        out.text(&format!("  payer        {p}"));
    }
    out.text(&format!(
        "  module/name  {}  v{}",
        plan.entry_input.name, plan.entry_input.version
    ));
    out.text(&format!("  title        {}", plan.draft.descriptor.title));
    if !plan.entry_input.author_label.is_empty() {
        out.text(&format!(
            "  author label {}  (UNPROVEN until 3-way check passes)",
            plan.entry_input.author_label
        ));
    }
    if !plan.entry_input.description.is_empty() {
        out.text(&format!("  description  {}", plan.entry_input.description));
    }
    if !plan.entry_input.tags.is_empty() {
        out.text(&format!("  tags         {}", plan.entry_input.tags.join(", ")));
    }
    out.text(&format!(
        "  {}   {}  sha256 {}  {} B",
        if plan.uses_custom_idl {
            "idl       "
        } else {
            "descriptor"
        },
        cid::to_string(&plan.entry_input.idl.cid),
        hex::encode(plan.entry_input.idl.sha256),
        plan.entry_input.idl.size
    ));
    if !plan.entry_input.source.repo.is_empty() {
        out.text(&format!(
            "  source       {} @ {}",
            plan.entry_input.source.repo,
            hex::encode(&plan.entry_input.source.commit)
        ));
    }
    if let Some(a) = &plan.entry_input.source.archive {
        out.text(&format!("  archive      {}", cid::to_string(&a.cid)));
    }
    let b = &plan.entry_input.build;
    if !lezreg_sdk::app_descriptor::is_no_program_build(b) {
        out.text(&format!(
            "  build        {} {} (risc0 {}, host risc0 {}, image {} @ {})",
            b.manifest_path,
            b.binary,
            b.risc0_build,
            b.host_risc0_rust,
            b.image_tag,
            hex::encode(b.image_digest)
        ));
        if !b.features.is_empty() || !b.docker_env.is_empty() {
            out.text(&format!(
                "  build extras features [{}]; env [{}]",
                b.features.join(", "),
                b.docker_env
                    .iter()
                    .map(|e| format!("{}={}", e.key, e.value))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    out.text(&format!(
        "  image id     {}",
        plan.entry_input
            .image_id
            .map(hex::encode)
            .unwrap_or_else(|| "(live program header image_id)".into())
    ));
    if let Some(tr) = &plan.trust_record {
        out.text(&format!(
            "  trust record {} = {}  (no app.{} set while held in trust)",
            lezreg_sdk::app_verify::TRUST_KEY,
            tr.to_value().unwrap_or_default(),
            tr.module
        ));
    }
    if let Some(stub) = &plan.stub {
        out.text(&format!(
            "  stub site    lns://{}  {} B  sha256 {}{}{}",
            stub.lns_name,
            stub.html.len(),
            hex::encode(stub.sha256),
            stub.written_to
                .as_ref()
                .map(|p| format!("  written {}", p.display()))
                .unwrap_or_default(),
            uploaded_stub_cid
                .map(|c| format!("  cid {c}"))
                .unwrap_or_default()
        ));
    }
    for w in &plan.draft.warnings {
        out.text(&format!("  note         {w}"));
    }
}

pub async fn run(out: &mut Out, net: &Net, args: AddArgs) -> Result<()> {
    let mut plan = build_add_plan(&args, Some(net))?;

    let plan_hash = hex::encode(plan_sha256(&plan));
    if !plan.will_send {
        print_plan(out, &plan, None);
        out.text(&format!("  plan sha256  {plan_hash}"));
        out.text(&format!(
            "dry-run: nothing uploaded and nothing sent (to send exactly this plan: --yes --plan-sha256 {plan_hash})"
        ));
        let mut j = plan_to_json(&plan, None);
        j["plan_sha256"] = json!(plan_hash);
        out.json(j);
        return Ok(());
    }
    check_plan_binding(&plan, args.plan_sha256.as_deref())?;

    if plan.registry_is_placeholder {
        bail!(
            "no registry id configured: pass --registry <id> or run `lezreg network set {} --registry <id>`",
            net.name
        );
    }

    // Upload descriptor / IDL to Logos Storage before sending.
    let node = StorageClient::new(&args.storage_api);
    let peer_hint = node
        .info()
        .ok()
        .and_then(|i| bs58::decode(&i.id).into_vec().ok())
        .filter(|b| b.len() <= lezreg_types::limits::PEER_HINT);
    eprintln!(
        "uploading {} ({} B) to {}",
        plan.descriptor_filename,
        plan.descriptor_bytes.len(),
        args.storage_api
    );
    let cid_text = node
        .upload(&plan.descriptor_filename, &plan.descriptor_bytes)
        .map_err(|e| anyhow!("uploading {}: {e}", plan.descriptor_filename))?;
    let cid_bytes = cid::parse(&cid_text).map_err(|e| anyhow!("Storage returned bad CID: {e}"))?;
    check_uploaded(&node, &cid_text, &plan.descriptor_bytes)?;
    plan.entry_input.idl = ContentRef {
        cid: cid_bytes,
        sha256: plan.entry_input.idl.sha256,
        size: plan.entry_input.idl.size,
        peer_hint,
    };

    let uploaded_stub_cid = if let Some(stub) = &plan.stub {
        eprintln!(
            "uploading stub index.html ({} B) to {}",
            stub.html.len(),
            args.storage_api
        );
        let c = node
            .upload_as("index.html", "text/html; charset=utf-8", stub.html.as_bytes())
            .map_err(|e| anyhow!("uploading stub index.html: {e}"))?;
        Some(c)
    } else {
        None
    };

    print_plan(out, &plan, uploaded_stub_cid.as_deref());

    let write_opts = WriteOpts {
        payer: args.payer.clone(),
        dry_run: false,
        force_send: false,
        gas_limit: 400_000,
        yes: true,
    };
    let so = SendOpts {
        payer: plan.payer.map(|p| lid(&p)),
        dry_run: false,
        force_gas: None,
        max_gas: None,
    };
    let mut w = crate::writer(net, &write_opts).await?;
    let receipt = match plan.instruction {
        AddInstruction::RegisterThirdParty => {
            let pub_id = plan
                .publisher
                .ok_or_else(|| anyhow!("missing --publisher for RegisterThirdParty"))?;
            w.register_third_party(lid(&plan.program), lid(&pub_id), &plan.entry_input, &so)
                .await?
        }
        AddInstruction::RegisterDeployer => {
            let auth = plan.author.unwrap_or(plan.program);
            w.register_deployer(lid(&plan.program), lid(&auth), &plan.entry_input, &so)
                .await?
        }
    };
    render::receipt(out, &receipt);
    let mut j = plan_to_json(&plan, uploaded_stub_cid.as_deref());
    j["dry_run"] = json!(false);
    j["sent"] = json!(receipt.hash.is_some());
    j["receipt"] = receipt.json();
    out.json(j);
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    use std::collections::BTreeMap;

    use lezreg_sdk::lgx::merkle_tree;
    use lezreg_types::pda::sha256;
    use serde_json::json;

    fn ustar_header(path: &str, size: usize) -> [u8; 512] {
        let mut h = [0u8; 512];
        h[..path.len()].copy_from_slice(path.as_bytes());
        h[100..107].copy_from_slice(b"0000644");
        h[108..115].copy_from_slice(b"0000000");
        h[116..123].copy_from_slice(b"0000000");
        h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        h[136..147].copy_from_slice(b"00000000000");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        h
    }

    /// Builds a genuine, valid `.lgx` gzipped ustar archive in memory for offline tests.
    pub fn build_lgx(
        module: &str,
        version: &str,
        author: &str,
        files: &[(&str, &[u8])],
    ) -> (Vec<u8>, [u8; 32], [u8; 32]) {
        let hashed: BTreeMap<String, String> = files
            .iter()
            .map(|(p, d)| ((*p).to_owned(), hex::encode(sha256(d))))
            .collect();
        let tree = merkle_tree(&hashed);
        let root_hex = tree["root"].clone();
        let manifest = json!({
            "name": module,
            "version": version,
            "author": author,
            "type": "ui_qml",
            "hashes": tree,
        })
        .to_string();
        let manifest_sha = sha256(manifest.as_bytes());

        let mut tar = Vec::new();
        let mut add = |path: &str, data: &[u8]| {
            tar.extend_from_slice(&ustar_header(path, data.len()));
            tar.extend_from_slice(data);
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        };
        add("manifest.json", manifest.as_bytes());
        for (p, d) in files {
            add(p, d);
        }
        tar.extend_from_slice(&[0u8; 1024]);

        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        let bytes = gz.finish().unwrap();
        let root: [u8; 32] = hex::decode(root_hex).unwrap().try_into().unwrap();
        (bytes, root, manifest_sha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lezreg_sdk::{
        AppDescriptor,
        app_descriptor::{app_id, is_app_id, is_no_program_build},
    };

    fn test_net(reg: AccountId) -> Net {
        Net {
            name: "local".into(),
            rpc: Some("http://127.0.0.1:3062".into()),
            registry: Some(reg),
            chain_id: None,
            lns: None,
            storage_api: None,
            registry_images: Vec::new(),
        }
    }

    fn base_args(target: String) -> AddArgs {
        AddArgs {
            target,
            module: None,
            name: None,
            publish_stub: false,
            stub_out: None,
            program: None,
            third_party: false,
            publisher: None,
            author: None,
            repo: None,
            commit: None,
            title: None,
            description: None,
            developer: None,
            catalog: None,
            platforms: None,
            note: None,
            date: Some("2026-11-26".into()),
            tags: Vec::new(),
            in_trust: false,
            trust_holder: "Directory Trust Account".into(),
            metadata_file: None,
            release_file: None,
            lgx_files: Vec::new(),
            idl_file: None,
            image_id: None,
            build: BuildArgs::default(),
            storage_api: lezreg_sdk::storage::DEFAULT_API.into(),
            payer: None,
            dry_run: false,
            yes: false,
            plan_sha256: None,
        }
    }

    #[test]
    fn add_programless_app_from_local_lgx_defaults_to_dry_run() {
        let dir = std::env::temp_dir().join(format!("lezreg-add-lgx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        let (bytes, root, _msha) = test_fixtures::build_lgx(
            "bosphorus_ui",
            "0.2.0",
            "lns:bosphorus",
            &[("variants/darwin-arm64/bosphorus_ui.dylib", b"binary")],
        );
        std::fs::write(&lgx_path, &bytes).unwrap();

        let reg = AccountId([0x11; 32]);
        let pub_id = AccountId([0x22; 32]);
        let mut args = base_args(lgx_path.display().to_string());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.publisher = Some(pub_id.to_base58());
        args.publish_stub = true;
        let stub_dir = dir.join("stub-site");
        args.stub_out = Some(stub_dir.clone());

        let plan = build_add_plan(&args, Some(&test_net(reg))).unwrap();
        assert!(!plan.will_send, "dry-run must be default when --yes is not passed");
        assert!(plan.is_pure_app);
        assert_eq!(plan.instruction, AddInstruction::RegisterThirdParty);
        assert!(is_app_id(&plan.program, "bosphorus_ui"));
        assert_eq!(plan.program, app_id("bosphorus_ui").unwrap());
        assert_eq!(
            plan.entry_address,
            lezreg_types::pda::addr::third_party_entry(&reg, &plan.program, &pub_id)
        );
        assert!(is_no_program_build(&plan.entry_input.build));
        assert_eq!(plan.entry_input.name, "bosphorus_ui");
        assert_eq!(plan.entry_input.version, "0.2.0");
        assert_eq!(plan.entry_input.author_label, "lns:bosphorus");
        assert_eq!(
            plan.draft.descriptor.release.as_ref().unwrap().files[0].root,
            root
        );
        let stub = plan.stub.as_ref().expect("stub generated");
        assert_eq!(stub.lns_name, "bosphorus");
        let index_html = std::fs::read_to_string(stub_dir.join("index.html")).unwrap();
        assert!(index_html.contains(&plan.entry_address.to_base58()));
        assert!(!index_html.to_ascii_lowercase().contains("<script"));

        // Verify descriptor round-trip against ContentRef.
        let parsed =
            AppDescriptor::verify_against_ref(&plan.descriptor_bytes, &plan.entry_input.idl)
                .unwrap();
        assert_eq!(parsed, plan.draft.descriptor);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_programless_app_from_repo_and_local_metadata_fixture_in_trust() {
        let dir = std::env::temp_dir().join(format!("lezreg-add-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let meta_path = dir.join("metadata.json");
        std::fs::write(
            &meta_path,
            r#"{"name":"dhun_commons","version":"0.5.1","title":"Dhun Commons","description":"Farmer coordination app.","dependencies":["lez_core","chat_module"]}"#,
        )
        .unwrap();
        let rel_path = dir.join("release.json");
        std::fs::write(
            &rel_path,
            format!(
                r#"{{"version":"0.5.1","page":"https://github.com/abhinavnowinew/dhun-commons/releases/tag/v0.5.1","files":[{{"file":"dhun_commons-0.5.1.lgx","module":"dhun_commons","sha256":"{}","root":"{}"}}]}}"#,
                "aa".repeat(32),
                "bb".repeat(32)
            ),
        )
        .unwrap();

        let reg = AccountId([0x33; 32]);
        let dir_acct = AccountId([0x44; 32]);
        let mut args = base_args("https://github.com/abhinavnowinew/dhun-commons".into());
        args.metadata_file = Some(meta_path);
        args.release_file = Some(rel_path);
        args.name = Some("dhun".into());
        args.publisher = Some(dir_acct.to_base58());
        args.in_trust = true;
        args.publish_stub = true;
        args.yes = true;
        args.dry_run = true; // explicit --dry-run overrides --yes

        let plan = build_add_plan(&args, Some(&test_net(reg))).unwrap();
        assert!(!plan.will_send, "--dry-run must override --yes");
        assert!(plan.entry_input.tags.contains(&"in-trust".to_owned()));
        let tr = plan.trust_record.as_ref().expect("trust record");
        assert_eq!(tr.module, "dhun_commons");
        assert_eq!(tr.entry, plan.entry_address);
        let stub = plan.stub.as_ref().expect("stub");
        assert!(stub.html.contains("Held in trust:"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_program_uses_existing_register_deployer_path() {
        let dir = std::env::temp_dir().join(format!("lezreg-add-prog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let meta_path = dir.join("metadata.json");
        std::fs::write(
            &meta_path,
            r#"{"name":"token","version":"1.2.0","description":"A LEZ token program."}"#,
        )
        .unwrap();
        let idl_path = dir.join("token.idl.json");
        std::fs::write(
            &idl_path,
            r#"{"version":"2","name":"token","messages":[]}"#,
        )
        .unwrap();

        let reg = AccountId([0x55; 32]);
        let prog = AccountId([0x66; 32]);
        let author = AccountId([0x77; 32]);
        let mut args = base_args("https://github.com/acme/token".into());
        args.metadata_file = Some(meta_path);
        args.program = Some(prog.to_base58());
        args.author = Some(author.to_base58());
        args.idl_file = Some(idl_path);
        args.image_id = Some("44".repeat(32));
        args.commit = Some("ab".repeat(20));

        let plan = build_add_plan(&args, Some(&test_net(reg))).unwrap();
        assert!(!plan.is_pure_app);
        assert_eq!(plan.instruction, AddInstruction::RegisterDeployer);
        assert_eq!(plan.entry_address, prog);
        assert_eq!(plan.signers, vec![prog, author]);
        assert!(plan.uses_custom_idl);
        assert!(!is_no_program_build(&plan.entry_input.build));
        assert_eq!(plan.entry_input.image_id, Some([0x44; 32]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn h6_yes_is_bound_to_the_reviewed_plan_hash() {
        let dir = std::env::temp_dir().join(format!("lezreg-add-h6-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lgx_path = dir.join("bosphorus_ui-0.2.0.lgx");
        let (bytes, _, _) = test_fixtures::build_lgx("bosphorus_ui", "0.2.0", "lns:bosphorus", &[("variants/darwin-arm64/bosphorus_ui.dylib", b"binary")]);
        std::fs::write(&lgx_path, &bytes).unwrap();
        let reg = AccountId([0x11; 32]);
        let mut args = base_args(lgx_path.display().to_string());
        args.repo = Some("https://github.com/merkle-groot/bosphorus".into());
        args.publisher = Some(AccountId([0x22; 32]).to_base58());
        let mut plan = build_add_plan(&args, Some(&test_net(reg))).unwrap();
        let reviewed = hex::encode(plan_sha256(&plan));
        assert_eq!(plan_sha256(&plan), plan_sha256(&build_add_plan(&args, Some(&test_net(reg))).unwrap()), "deterministic");
        // A local plan may send without a hash; a GitHub-read one may not.
        assert!(check_plan_binding(&plan, None).is_ok());
        plan.fetched_remote = true;
        assert!(check_plan_binding(&plan, None).is_err());
        assert!(check_plan_binding(&plan, Some(&reviewed)).is_ok());
        // Anything that changes between review and send (here the description) is refused.
        args.description = Some("swapped after review".into());
        let mut changed = build_add_plan(&args, Some(&test_net(reg))).unwrap();
        changed.fetched_remote = true;
        assert!(check_plan_binding(&changed, Some(&reviewed)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn h4_github_repo_parse_is_strict() {
        assert_eq!(parse_github_repo("https://github.com/o/r.git"), Some(("o".into(), "r".into())));
        for bad in [
            "https://github.com/attacker/x%2f..%2f..%2fvictim%2freal?foo=1",
            "https://github.com/o/r?x=1",
            "https://github.com/../r",
            "https://github.com.evil.example/o/r",
            "http://github.com/o/r",
        ] {
            assert_eq!(parse_github_repo(bad), None, "{bad}");
        }
    }
}
