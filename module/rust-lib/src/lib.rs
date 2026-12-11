//! `program_registry`: the LEZ Program Registry as a Logos core module (DESIGN §7.3), so any
//! Basecamp app, a wallet's approval prompt above all, can turn an opaque program id into a
//! name, an author and a verification status with one call.
//!
//! Every method returns JSON text in the shape Logos modules use:
//!
//! ```json
//! { "success": true,  "value": <answer>, "error": null }
//! { "success": false, "value": null,     "error": "why" }
//! ```
//!
//! It reads the sequencer the user configured and nothing else (the IDL also from the user's
//! own Logos Storage node). Method and parameter names avoid C++ keywords: the generated C++
//! wrappers use them verbatim (logos-cpp-sdk#183).

use std::path::PathBuf;

mod app_ops;
mod bridge;
mod github;
mod network_file;
mod storage_up;
pub mod writes;

use lezreg_sdk::{
    HttpRpc, Kind, Registry, Rpc as _,
    apps::{self, Names},
    idl::{self, FetchConfig, IdlStatus},
    lgx::Contents,
    json as js,
    types::AccountId,
};
use serde_json::{Value, json};

/// Fallback only: normal builds take their RPC and program ids from the embedded
/// `names-network/2` profile (audit row 440).
const DEFAULT_SEQUENCER: &str = "http://127.0.0.1:3062";
/// Most entries a list or search call returns.
const MAX_LIMIT: i64 = 200;
/// How long an app check is kept: a name's records change rarely, and deriving a name takes a
/// second of Argon2.
const APP_CHECK_TTL_MS: u64 = 5 * 60 * 1000;

pub trait ProgramRegistryModule: Send + 'static {
    /// Everything the registry says about a program: `{program, deployer_entry, header, freshness,
    /// third_party_count, repo_link}`. `deployer_entry` is the entry only the program's own header
    /// key could write; `freshness` is `fresh`, `stale` (the program now runs another image) or
    /// `no-program`; `repo_link` is `{status, repo, ref, path, named, reason}`.
    fn resolve_program(&mut self, program_id: String) -> String;

    /// A one-line label for a wallet prompt: `{text, kind, verified, stale, upgradeable,
    /// name, version, author, author_short, author_label_unproven, community_count}`. `kind` is
    /// `deployer` (written by the program's own header key), `community` (no deployer entry, but
    /// others described it: unproven) or `unregistered`; `verified` is true only when this
    /// machine rebuilt the running image from its recorded source (`lezreg verify --mark`) and
    /// it still runs that image.
    fn program_label(&mut self, program_id: String) -> String;

    /// The program's IDL from Logos Storage, hash-checked against the chain: `{status, reason,
    /// format, format_version, calls, idl}`. `status` is `ok` (a format the SDK knows: SPEL v1 or
    /// v2), `unknown-format` (the right bytes, a JSON object, but no format the SDK knows: `idl`
    /// still holds it), `unavailable`, `hash-mismatch` or `unparseable`, with `reason` in words;
    /// `calls` is the common call view (`[{name, tag, args}]`). Never fails because of the IDL.
    fn get_idl(&mut self, program_id: String) -> String;

    /// The global list, newest first: `{items, next, total}`. Pass `next` back as `after`
    /// (empty for the first page).
    fn list_entries(&mut self, after: String, limit: i64) -> String;

    /// Entries whose name matches `query`: exact first, then containing it.
    fn search_name(&mut self, query: String, limit: i64) -> String;

    /// Community (third-party) entries for a program.
    fn third_party_entries(&mut self, program_id: String) -> String;

    /// Whether the installed Basecamp module `module_name` is really published by the LNS name
    /// its package names (docs/APPS.md): `{status, publisher, module, version, root, record}`.
    /// `status` is `verified` (the name vouches for this exact package), `files_verified` (the
    /// recorded root is not vouched for, but the installed files match it), `mismatch`,
    /// `root_mismatch`, `file_mismatch`, `manifest_mismatch`, `ambiguous`, `not_published`,
    /// `no_such_name`, or `unclaimed`. The root in the result is **recomputed from the files**,
    /// never copied from `manifest.json`. `claimed.record.programs` are the programs the app
    /// says it calls. Reads the installed package from Basecamp's data folder and one LNS
    /// record from the sequencer.
    fn verify_app(&mut self, module_name: String) -> String;

    /// The same check for a package not yet installed, given a path to an `.lgx` file or an
    /// installed package directory (not a bare manifest: a manifest's root is a claim, and the
    /// SDK cannot recompute it without the files). For an install view.
    fn verify_package(&mut self, package_path: String) -> String;

    /// The apps an LNS name publishes: `{name, apps: [{module, version, roots, catalog,
    /// programs: [label]}]}`, each program with its `program_label`. Only someone who knows a name
    /// can read its apps: nothing lists them.
    fn publisher_apps(&mut self, name: String) -> String;

    /// `{sequencer, registry, storage_api, lns, basecamp_data, cli, git}`.
    fn config_get(&mut self) -> String;

    /// Changes any of `storage_api`, `lns` (the LNS program id, for the app checks; empty for
    /// the network's default) and `git` (bool, default true: whether the module may read source
    /// repositories from GitHub, GitLab or Codeberg) from a JSON object, and remembers them
    /// (defaults are never written). **Only the registry browser or the host may call it**
    /// (`code: "not_allowed"` otherwise). `sequencer` (https://, or http:// to this machine),
    /// `registry`, `basecamp_data`, `cli` (the `lezreg` that signs) and `registry_images`
    /// (registry code to trust beyond the committed build) are the host's alone, or the settings
    /// file's.
    fn config_set(&mut self, settings_json: String) -> String;

    /// A deployer entry for a program (DESIGN §2.4 `RegisterDeployer`), as a change to sign:
    /// input `{program, author?, name, version, author_label?, description?, tags?, idl, source,
    /// build, image_id?, payer?, allow_remote?}`. `idl`, `source` and `build` take the shapes
    /// `resolve_program` shows; `image_id` defaults to the live program's. The program's header
    /// key and `author` (default: the program) sign. Nothing is sent: pass the answer to
    /// `submit`. Errors carry a `code` (`bad_input`, `no_registry`, `no_program`, `exists`, …).
    fn prepare_register(&mut self, input_json: String) -> String;

    /// A community (third-party) entry for someone else's program, by `publisher`: the same
    /// input with `publisher` instead of `author`. The publisher signs.
    fn prepare_register_third_party(&mut self, input_json: String) -> String;

    /// An update by the entry's author: `{entry (or program, for its deployer entry), author?,
    /// version?, description?, tags?, author_label?, idl?, source?, build?, image_id?}`; only the
    /// fields given change. Reads the entry for its revision, author and frozen flag.
    fn prepare_update(&mut self, input_json: String) -> String;

    /// Hands an entry to `new_author`: `{entry (or program), new_author, author?}`. Both the
    /// current and the new author sign, in one transaction, so one wallet must hold both keys.
    fn prepare_transfer(&mut self, input_json: String) -> String;

    /// Freezes an entry for good (no more updates or transfers): `{entry (or program), author?}`.
    fn prepare_freeze(&mut self, input_json: String) -> String;

    /// Signs and sends a change a `prepare_*` method returned. Answers at once with
    /// `{job, state: "running"}`; `submit_status(job)` follows it and the `change_settled`
    /// event fires when it ends (with only the job and its state; details are for
    /// `submit_status`). Takes only a change this same app prepared, exactly as returned, once
    /// (`code: "unknown_change"` / `"changed"`). From any app other than the registry browser or
    /// the host, nothing is signed yet: the change waits as a request (`{request, state:
    /// "awaiting_approval"}`) until the person approves it in the registry browser
    /// (`approve_request`) or it expires with its window; its job then shows in
    /// `submit_status(request)`. Signed by the person's `lezreg` CLI wallet (`signer` absent or
    /// `"cli"`); `"signer": "lez_core"` answers `code: "lez_core_unavailable"` until a usable
    /// release of that module exists. A change prepared more than 10 minutes ago is refused
    /// (`code: "expired"`): the registry's time window has passed. Prepared changes, requests
    /// and jobs live in memory: a module restart forgets them (a `lezreg` already started keeps
    /// running and its transaction may still land; read the chain to know).
    fn submit(&mut self, change_json: String) -> String;

    /// A submitted change: `{job, what, entry, state (running|applied|failed), receipt,
    /// error, code, log_tail, requested_by}`, or a request still `awaiting_approval` /
    /// `denied`. An empty `job` lists the recent ones. An app sees only what it submitted.
    fn submit_status(&mut self, job: String) -> String;

    /// Who would sign: `{cli, cli_version, cli_error, lez_core}`. Trusted callers only.
    fn signer_status(&mut self) -> String;

    /// Changes other apps submitted that wait for the person's approval: `[{request, from,
    /// at, change}]`. Trusted callers only (the registry browser shows them).
    fn pending_requests(&mut self) -> String;

    /// Signs and sends a waiting request (as `submit` does) and answers its job. Trusted callers.
    fn approve_request(&mut self, request: String) -> String;

    /// Refuses a waiting request; nothing is signed. Trusted callers only.
    fn deny_request(&mut self, request: String) -> String;

    /// Unified list of apps (including program-less apps at `app_id(module)`) and programs,
    /// deduplicated per PLAN-APP-REGISTRY-v2 §2.4 with `lezreg-app/1` descriptors and verdicts.
    /// `options_json`: `{after?, limit?, filter? ("all"|"verified"|"has_program"|"installable"|"mine"),
    /// mine_account?, include_delisted?, include_unbacked?, fetch_descriptors?, check_lns?}` (or `""`).
    fn list_unified(&mut self, options_json: String) -> String;

    /// Plan step of the unified `+ Add` flow (for program-less apps and real LEZ programs):
    /// auto-fills from `metadata_json` / `lgx_paths` / `release` via the SDK, builds the
    /// `lezreg-app/1` descriptor, stub preview, and `lezreg-change/1` transaction (`RegisterThirdParty`
    /// at `T(app_id(module), publisher)` for program-less apps; `RegisterDeployer` or
    /// `RegisterThirdParty` for real programs). Sends nothing: pass the answer (or its `change`)
    /// to `confirm_add`.
    fn plan_add(&mut self, input_json: String) -> String;

    /// Confirm step of the unified `+ Add` flow: validates the exact plan/change returned by
    /// `plan_add` (single-use `change_id`, same caller, unchanged, unexpired, same network), puts
    /// the `lezreg-app/1` descriptor and the stub site on Logos Storage through Basecamp's
    /// `storage_module`, then signs/sends the change with the descriptor's Storage CID as the
    /// entry's `idl` via the same caller-gated signer bridge as `submit` (another app's add waits
    /// for approval and is uploaded then). A failed upload signs nothing (`code:
    /// "storage_failed"`); the answer's `uploaded` has `descriptor_cid` and `stub_cid`.
    fn confirm_add(&mut self, plan_json: String) -> String;

    /// Runs the three-way claim/verification check (Leg 1 LNS record, Leg 2 `metadata.json` author,
    /// Leg 3 release `.lgx` hashes) and returns the honest verdict; for a name held in trust by
    /// the directory account, also evaluates transfer readiness and returns the exact transfer steps.
    fn check_claim(&mut self, input_json: String) -> String;

    /// The three checks with the evidence fetched by the module: the LNS name (leg 1), then the
    /// repository's default-branch `metadata.json` from `raw.githubusercontent.com` (leg 2, only
    /// once leg 1 passes or the name is held in trust), then the release files' SHA-256 digests
    /// from `api.github.com`'s releases list (leg 3, only once leg 2 passes). GitHub over HTTPS
    /// only; any other repository is "not checked". `input_json`: `{module, lns_name?, repo?,
    /// version?, release_files? ([{file, module}]), metadata_path?, lgx_paths?, refresh?, entry?}`.
    /// With `entry` the check is about that registry entry: module, name, repository, release
    /// query and the root `metadata.json` come from the chain and the entry's own descriptor (the
    /// caller's are ignored), the verdict is bound to entry + module + descriptor hash, and it is
    /// verified only if the descriptor is the entry's own and the entry's author holds the name.
    /// The answer is `check_claim`'s plus `fetched` (what was read, from where), `cached` and, for
    /// a descriptor that could not be bound, `descriptor_note`. Results are kept per caller for a
    /// few minutes (failures for less) and `list_unified` shows them; calls are rate-limited.
    fn check_app(&mut self, input_json: String) -> String;

    /// Generates the deterministic zero-JS static stub HTML page for `lns://<name>` (`<= 16 KB`),
    /// embedding the deterministic registry entry link and Held-in-Trust banner when applicable.
    /// `status: "verified"` needs `entry`, the entry's own `descriptor` and this caller's passing
    /// `check_app` of the entry as it is on chain now; the stub carries the verified name.
    /// Writing to `out_dir` is restricted to trusted callers (`code: "not_allowed"` otherwise).
    fn generate_stub(&mut self, input_json: String) -> String;

    /// Reads a repository's `metadata.json` and `lezreg.toml` (or `lezreg/<module>.toml`) at
    /// `HEAD` to fill the + Add form. `input_json`: `{repo, module?}`. When `git` is false (or
    /// `LEZREG_NO_GIT=1`), fetches nothing and returns `{status: "off", ...}`.
    fn inspect_repo(&mut self, input_json: String) -> String;

    /// Checks a held-in-trust entry's claim repository for `.well-known/lns-claim.txt` at `HEAD`.
    /// Reads `trust.claim_repo` from the entry's descriptor, fetches with the GitHub reader
    /// (respecting the `git` setting), parses with `parse_claim_proof`, and returns
    /// `{status: found|missing|invalid|off|not_in_trust, name, account, reason}`.
    fn check_claim_file(&mut self, entry: String) -> String;

    /// Called once the module is wired to the host.
    fn on_context_ready(&mut self, _ctx: &RustModuleContext) {}
}

/// Events (the builder generates an `emit_<event>` for each).
pub trait ProgramRegistryModuleEvents {
    /// A change handed to `submit` ended: its `job`, `state` (`applied` or `failed`) and
    /// `submit_status`'s answer for it as JSON text.
    fn change_settled(&self, job: String, state: String, detail: String);
}

#[cfg(test)]
pub struct RustModuleContext;

/// Unit tests build without the generated scaffold and its event emitters.
#[cfg(test)]
fn emit_change_settled(_job: &str, _state: &str, _detail: &str) {}

pub struct ProgramRegistry {
    sequencer: String,
    registry: Option<AccountId>,
    storage_api: String,
    lns: Option<AccountId>,
    basecamp_data: Option<PathBuf>,
    /// The `lezreg` that signs changes, when set (else found on PATH and the usual places).
    cli: Option<PathBuf>,
    /// Registry images trusted beyond [`KNOWN_REGISTRY_IMAGES`] (host-pinned).
    registry_images: Vec<[u8; 32]>,
    /// Whether the module may read source repositories (GitHub, GitLab, Codeberg).
    git: bool,
    /// LNS reads, kept with their derived names, for the sequencer and LNS program they read.
    names: Option<(String, AccountId, Names<HttpRpc>)>,
    /// `(module, root)` → (verdict, when), for [`APP_CHECK_TTL_MS`].
    checked: std::collections::HashMap<(String, [u8; 32]), (Value, u64)>,
    /// `check_app` results by [`entry_check_key`] or [`app_check_key`].
    app_checks: std::collections::HashMap<String, AppCheck>,
    /// `repo_link` results by `(entry_addr, revision, updated_at, git_on)`, for [`APP_CHECK_TTL_MS`].
    repo_links: std::collections::HashMap<(AccountId, u32, u64, bool), (lezreg_sdk::RepoLink, u64)>,
    /// Set when saved settings pointed at our rc3 test chain and were dropped on load.
    moved_from_rc3: bool,
}

/// Shown when `git` is turned off in Settings (or `LEZREG_NO_GIT=1`).
const GIT_OFF_NOTE: &str = "off: repository reads are turned off in Settings";

/// One kept `check_app` result: its answer, its verdict, the descriptor the verdict was bound
/// with (read from the entry, for a verified stub), when, and how long it is kept.
#[derive(Clone)]
struct AppCheck {
    answer: Value,
    verdict: lezreg_sdk::VerificationResult,
    descriptor: Option<lezreg_sdk::AppDescriptor>,
    at: u64,
    ttl: u64,
}

impl AppCheck {
    fn fresh(&self, now: u64) -> bool {
        now.saturating_sub(self.at) < self.ttl
    }
}

impl ProgramRegistry {
    fn with_settings(sequencer: String, registry: Option<AccountId>, storage_api: String, lns: Option<AccountId>, basecamp_data: Option<PathBuf>) -> Self {
        Self { sequencer, registry, storage_api, lns, basecamp_data, cli: None, registry_images: Vec::new(), git: true, names: None, checked: std::collections::HashMap::new(), app_checks: std::collections::HashMap::new(), repo_links: std::collections::HashMap::new(), moved_from_rc3: false }
    }

    fn git_on(&self) -> bool {
        self.git && !idl::no_git_env()
    }

    fn entry_repo_link(&mut self, addr: &AccountId, e: &lezreg_sdk::types::Entry) -> lezreg_sdk::RepoLink {
        let http = lezreg_sdk::git_idl::GitHttp::default();
        self.entry_repo_link_with(addr, e, &http)
    }

    fn entry_repo_link_with(&mut self, addr: &AccountId, e: &lezreg_sdk::types::Entry, http: &dyn github::Http) -> lezreg_sdk::RepoLink {
        let git_on = self.git_on();
        if !git_on {
            return lezreg_sdk::RepoLink::Off;
        }
        let now = now_ms();
        let key = (*addr, e.revision, e.updated_at, git_on);
        if let Some((rl, at)) = self.repo_links.get(&key) {
            if now.saturating_sub(*at) < APP_CHECK_TTL_MS {
                return rl.clone();
            }
        }
        let rl = lezreg_sdk::repo_link(e, http, git_on);
        if self.repo_links.len() > 256 {
            self.repo_links.retain(|_, (_, at)| now.saturating_sub(*at) < APP_CHECK_TTL_MS);
        }
        self.repo_links.insert(key, (rl.clone(), now));
        rl
    }
}

impl Default for ProgramRegistry {
    fn default() -> Self {
        let profile = network_file::builtin().ok();
        let sequencer = profile.as_ref().map(|p| p.rpc.clone()).unwrap_or_else(|| DEFAULT_SEQUENCER.to_owned());
        let storage = profile.as_ref().and_then(|p| p.storage_api.clone()).unwrap_or_else(|| lezreg_sdk::storage::DEFAULT_API.to_owned());
        let mut me = Self::with_settings(
            sequencer,
            profile.as_ref().and_then(|p| p.registry),
            storage,
            profile.as_ref().and_then(|p| p.lns),
            None,
        );
        if let Some(image) = profile.as_ref().and_then(|p| p.registry_image) {
            me.registry_images.push(image);
        }
        if let Some(mut saved) = config_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            me.moved_from_rc3 = drop_rc3_settings(&mut saved);
            let _ = me.apply(&saved);
        }
        me
    }
}

/// Registry ids and sequencer of our earlier rc3 test chain (lez.nameswallet.app), which
/// 0.4.x builds had as their default.
const RC3_SEQUENCER_HOST: &str = "lez.nameswallet.app";
const RC3_IDS: &[&str] = &[
    "7sGWX1JTYoD2GFs69sWdX9PqJzhpcdk8ouZBu3BYeY82",
    "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN",
    "6Yxj5k8AiuBSuMAYVQFGrYKjJGUSSaWWgoB9D9XXN3gA",
];

/// Saved settings that still point at our rc3 test chain: drop the chain settings
/// (`sequencer`, `registry`, `lns`, `registry_images`) so the build's default, the LEZ testnet
/// (v0.4.1), is used. A sequencer the person chose that isn't the rc3 one stays. Returns
/// whether anything was dropped.
fn drop_rc3_settings(saved: &mut Value) -> bool {
    let rc3_sequencer = saved.get("sequencer").and_then(Value::as_str).is_some_and(|s| s.contains(RC3_SEQUENCER_HOST));
    let rc3_ids = ["registry", "lns"].iter().any(|k| saved.get(*k).and_then(Value::as_str).is_some_and(|v| RC3_IDS.contains(&v)));
    if !(rc3_sequencer || rc3_ids) {
        return false;
    }
    if let Some(map) = saved.as_object_mut() {
        for key in ["sequencer", "registry", "lns", "registry_images"] {
            map.remove(key);
        }
    }
    true
}

fn reply(r: Result<Value, String>) -> String {
    match r {
        Ok(v) => json!({"success": true, "value": v, "error": null}),
        Err(e) => json!({"success": false, "value": null, "error": e}),
    }
    .to_string()
}

/// Like [`reply`], with a stable `code` beside the error text.
fn reply_coded(r: Result<Value, writes::Failure>) -> String {
    match r {
        Ok(v) => json!({"success": true, "value": v, "error": null, "code": null}),
        Err(f) => json!({"success": false, "value": null, "error": f.message, "code": f.code}),
    }
    .to_string()
}

/// The one app that may change this module's settings, see other apps' requests and sign
/// through it without a request: its own browser. The host itself (Basecamp, or `logosctl`
/// driving the module) is trusted too; a caller that can't be named is not. Reads and
/// `prepare_*` stay open to everyone.
///
/// **What this trusts:** Basecamp names each app's credential after the package name the
/// package chose for itself. Until the module can check `registry_browser`'s publisher (the
/// LNS app checks, docs/APPS.md, once their root recomputation lands), any package that calls
/// itself `registry_browser` and gets installed in its place is trusted the same way.
const TRUSTED_APPS: &[&str] = &["registry_browser"];

/// Told once settings from our rc3 test chain were dropped on load.
const MOVED_NOTE: &str = "Moved to the LEZ testnet (v0.4.1). Settings for our earlier test network were cleared.";

fn trusted(caller: &logos_rust_sdk::LogosCaller) -> bool {
    matches!(caller, logos_rust_sdk::LogosCaller::HostAnchor) || TRUSTED_APPS.iter().any(|app| caller.is_module(app))
}

/// Settings that decide where changes are built and signed (`sequencer`, `registry`), point the
/// module at programs it runs or files it reads (`cli`, `basecamp_data`) or widen what it
/// trusts (`registry_images`): the host or the settings file only, never an app, not even the
/// browser (a package can take its name).
const HOST_ONLY_SETTINGS: &[&str] = &["sequencer", "registry", "cli", "basecamp_data", "registry_images"];

#[cfg(not(test))]
fn calling() -> logos_rust_sdk::LogosCaller {
    logos_rust_sdk::current_caller()
}

// Tests run outside any dispatch; they act as the host unless a test says otherwise.
#[cfg(test)]
thread_local! {
    static TEST_CALLER: std::cell::RefCell<logos_rust_sdk::LogosCaller> =
        const { std::cell::RefCell::new(logos_rust_sdk::LogosCaller::HostAnchor) };
}

#[cfg(test)]
fn calling() -> logos_rust_sdk::LogosCaller {
    TEST_CALLER.with(|caller| caller.borrow().clone())
}

/// A name for who is calling, as the app chose it (shown, never trusted on its own).
fn caller_name(caller: &logos_rust_sdk::LogosCaller) -> String {
    match caller {
        logos_rust_sdk::LogosCaller::Module { name, .. } => clean(name),
        other => other.describe_for_human(),
    }
}

/// Inputs naming local files (`lgx_paths`) are for the Program Registry app and the host only.
fn local_paths_allowed(input: &Value) -> Result<(), writes::Failure> {
    if input.get("lgx_paths").is_some_and(|v| !v.is_null()) && !trusted(&calling()) {
        return Err(writes::Failure::new("not_allowed", "only the Program Registry app may read local .lgx files"));
    }
    Ok(())
}

fn only_trusted() -> Result<(), writes::Failure> {
    let caller = calling();
    if trusted(&caller) {
        Ok(())
    } else {
        Err(writes::Failure::new("not_allowed", format!(
            "only the Program Registry app or the host may do this; refused for {}", caller.describe_for_human()
        )))
    }
}

/// Text from the chain or from an app, safe to put in a line someone reads, as ONE line: every
/// line or paragraph break (`\n`, `\r`, U+2028, U+2029, …) becomes a visible "⏎", so a value
/// can't add lines of its own; controls, bidirectional overrides and isolates, zero-width and
/// other invisible characters (soft hyphen, U+180E, U+2060–2064, U+206A–206F, U+FFF9–FFFB, tag
/// characters) are dropped.
pub fn clean(s: &str) -> String {
    s.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('⏎'),
            c if c.is_control() => None,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}' => None,
            c => Some(c),
        })
        .collect()
}

/// The registry code this module builds changes for: the committed reproducible build
/// (`artifacts/lez_program_registry.imageid`, kept equal by `sdk/rust/tests/registry_image.rs`),
/// plus images the host pins with `config_set({"registry_images": [...]})`. `lezreg` checks the
/// same before it signs (`lezreg network set --registry-image`).
pub const KNOWN_REGISTRY_IMAGES: &[&str] = &["5ffbf8f5a8efa74ab8c1bb02396c9448daf4db2fba3a526150f9da411baf6bdc", "b234bacfc4b8bd52b83334ab682e50f84d0be20f619e9560ffb19bf44474850f"];

/// A change `prepare_*` built: for the caller that prepared it, until it is submitted once or
/// its window passes. Submitting needs its random `change_id`, the same caller and the change
/// exactly as returned (M6 review A: keyed by the message alone, another app could prepare the
/// same message with its own payer and `allow_remote` and have it signed instead).
struct Prepared {
    by: String,
    change: Value,
    expires: u64,
}

static PREPARED: std::sync::Mutex<std::collections::BTreeMap<String, Prepared>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

const PREPARED_PER_CALLER: usize = 32;
const PREPARED_TOTAL: usize = 4096;

/// 16 bytes from the OS's random source, as hex: a change id no other app can guess.
fn fresh_id() -> Result<String, writes::Failure> {
    use std::io::Read as _;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| writes::Failure::new("error", format!("no randomness for a change id: {e}")))?;
    Ok(hex::encode(b))
}

/// Keeps `change` for `caller` and stamps it with its `change_id`.
fn remember(change: &mut Value, caller: &logos_rust_sdk::LogosCaller) -> Result<(), writes::Failure> {
    let id = fresh_id()?;
    change["change_id"] = json!(id);
    let expires = change["expires_at"].as_u64().unwrap_or(0);
    let mut p = PREPARED.lock().map_err(|_| writes::Failure::new("error", "prepared changes unavailable"))?;
    let now = now_ms();
    p.retain(|_, c| c.expires > now);
    // Per app, so one app preparing in a loop can't lock the others out; a global backstop.
    let by = caller.identity();
    if p.values().filter(|c| c.by == by).count() >= PREPARED_PER_CALLER {
        return Err(writes::Failure::new("too_many_changes", format!("this app has {PREPARED_PER_CALLER} changes waiting to be submitted; submit them or let them expire")));
    }
    if p.len() >= PREPARED_TOTAL {
        return Err(writes::Failure::new("too_many_changes", "too many changes are waiting to be submitted; try again in a few minutes"));
    }
    p.insert(id, Prepared { by, change: change.clone(), expires });
    Ok(())
}

/// Takes (once) the change `given` names: prepared by this same caller, unexpired, unchanged.
fn take_prepared(given: &Value, caller: &logos_rust_sdk::LogosCaller) -> Result<Value, writes::Failure> {
    let unknown = || writes::Failure::new("unknown_change", "submit only a change a prepare_* method returned to this app, unchanged, within 10 minutes, once");
    let id = given["change_id"].as_str().ok_or_else(unknown)?;
    let mut p = PREPARED.lock().map_err(|_| writes::Failure::new("error", "prepared changes unavailable"))?;
    let now = now_ms();
    p.retain(|_, c| c.expires > now);
    let stored = p.get(id).ok_or_else(unknown)?;
    if stored.by != caller.identity() {
        return Err(unknown());
    }
    let mut asked = given.clone();
    if let Some(o) = asked.as_object_mut() {
        o.remove("signer");
    }
    if asked != stored.change {
        p.remove(id);
        return Err(writes::Failure::new("changed", "this change differs from the one prepared (nothing outside the message may change either): prepare it again"));
    }
    Ok(p.remove(id).map(|c| c.change).expect("checked above"))
}

/// A change another app submitted, waiting for the person's approval until its window passes.
struct Request {
    /// The app's own name for itself (unverified) and its identity.
    from: String,
    by: String,
    at: u64,
    expires: u64,
    change: Value,
    /// Set once approved (the job) or denied.
    outcome: Option<Result<String, ()>>,
    /// An add's descriptor and stub, uploaded only once the person approves.
    upload: Option<AddUpload>,
}

static REQUESTS: std::sync::Mutex<std::collections::BTreeMap<String, Request>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// IDLs found unavailable, by content sha256, with when: asked again within
/// [`IDL_RETRY_MS`] they answer from here instead of waiting on Storage again.
static IDL_MISSES: std::sync::Mutex<std::collections::BTreeMap<String, (Value, u64)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Storage fetches each caller started, by caller identity: (window start, count).
static IDL_FETCHES: std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
const IDL_RETRY_MS: u64 = 60_000;
/// Storage fetches one caller may start a minute (a fetch can hold the module up to ~12 s,
/// and the module answers one call at a time).
const IDL_FETCHES_PER_MINUTE: u32 = 4;
/// The browser opens entries one after another: a larger allowance.
const IDL_FETCHES_PER_MINUTE_TRUSTED: u32 = 30;

/// A `check_app` whose fetches all answered is kept this long; one that could not fetch
/// (GitHub unreachable, rate-limiting) only briefly, so a Retry soon means something.
const APP_CHECK_FETCH_TTL_MS: u64 = 5 * 60 * 1000;
const APP_CHECK_FAIL_TTL_MS: u64 = 30 * 1000;
/// Fresh `check_app` checks (each at most two GitHub reads) a caller may start a minute: the
/// GitHub API allows an anonymous machine 60 reads an hour.
const APP_CHECKS_PER_MINUTE: u32 = 4;
const APP_CHECKS_PER_MINUTE_TRUSTED: u32 = 20;
/// Most LNS names one `list_unified` call reads, and most descriptors it fetches from Storage:
/// one call can't hold the module (and every wallet's `program_label`) for minutes.
const LIST_LNS_LOOKUPS: usize = 25;
const LIST_DESCRIPTOR_FETCHES: usize = 50;
/// Another app gets less per call: at most a few seconds of the module's thread.
const LIST_LNS_LOOKUPS_UNTRUSTED: usize = 4;
const LIST_DESCRIPTOR_FETCHES_UNTRUSTED: usize = 4;
/// No more reads start once a call has run this long (names or descriptors not read show as
/// unchecked; the next page or a Retry reads them).
const LIST_BUDGET: std::time::Duration = std::time::Duration::from_secs(15);
/// Fresh checks each caller started, by caller identity: (window start, count).
static APP_CHECKS: std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Every `check_app` call (kept answers included), by caller, before any read (N7): a loop of
/// calls can't keep the module's one thread on the chain or Storage.
static CHECK_CALLS: std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
const CHECK_CALLS_PER_MINUTE: u32 = 20;
const CHECK_CALLS_PER_MINUTE_TRUSTED: u32 = 240;
/// `list_unified` calls that read names or Storage, by caller (H5): past the allowance another
/// app's list answers from the chain alone (no descriptors, no names) until the minute is over.
static LIST_CALLS: std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
const LIST_CALLS_PER_MINUTE_UNTRUSTED: u32 = 3;

/// Counts one more use in `map`'s window for `who`: `false` once `allowance` is used this minute.
fn take_allowance(map: &std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>>, who: &str, allowance: u32, now: u64) -> Result<bool, writes::Failure> {
    let mut f = map.lock().map_err(|_| writes::Failure::new("error", "busy"))?;
    if f.len() > 1024 {
        f.retain(|_, (start, _)| now.saturating_sub(*start) < 60_000);
    }
    let slot = f.entry(who.to_owned()).or_insert((now, 0));
    if now.saturating_sub(slot.0) >= 60_000 {
        *slot = (now, 0);
    }
    if slot.1 >= allowance {
        return Ok(false);
    }
    slot.1 += 1;
    Ok(true)
}

/// How a `check_app` about a registry entry is found again, also by `list_unified` and
/// `generate_stub`: per caller, the entry address and the descriptor hash it held when checked
/// (an entry updated since is a new check, N7). Nothing a caller passes shapes it.
fn entry_check_key(caller: &str, entry: &AccountId, descriptor_sha256: &[u8; 32]) -> String {
    format!("{caller}\nentry\n{}\n{}", entry.to_base58(), hex::encode(descriptor_sha256))
}

/// How a `check_app` about no entry (a developer checking their own app) is found again: per
/// caller (an app's own inputs never shape what another app is shown), the module, the LNS name
/// it claims, its repository (normalized) and everything else that shapes the check (`extra`).
fn app_check_key(caller: &str, module: &str, lns_name: Option<&str>, repo: Option<&str>, extra: &str) -> String {
    let repo = repo.and_then(lezreg_sdk::app_verify::normalize_repo_url).unwrap_or_default();
    format!("{caller}\nmodule\n{}\n{}\n{repo}\n{extra}", module.trim(), lns_name.unwrap_or("").trim().to_ascii_lowercase())
}

/// What a check about an entry is bound to: the binding, the entry's descriptor (none for a
/// program's own IDL) and whether the entry's author holds the claimed LNS name.
struct Bound {
    binding: lezreg_sdk::VerifyBinding,
    descriptor: Option<lezreg_sdk::AppDescriptor>,
    author_holds_name: Option<bool>,
}

/// Whether a prepared change is for the registry and sequencer the module is set to now (L1).
fn approve_network_ok(change: &Value, registry: &AccountId, sequencer: &str) -> Result<(), writes::Failure> {
    if change["registry"].as_str() != Some(registry.to_base58().as_str()) || change["sequencer"].as_str() != Some(sequencer) {
        return Err(writes::Failure::new("wrong_network", "this request was prepared for another registry or sequencer than the module is set to now: the app must prepare it again"));
    }
    Ok(())
}

fn metadata_label(m: &lezreg_sdk::RepoMetadataInput) -> String {
    match m {
        lezreg_sdk::RepoMetadataInput::Present(_) => "present".into(),
        lezreg_sdk::RepoMetadataInput::Missing => "missing (the default branch has none)".into(),
        lezreg_sdk::RepoMetadataInput::Unavailable(w) => format!("unavailable: {}", clean(w)),
    }
}

/// `check_app` about the registry entry `e` at `addr`, given its fetched IDL slot: binds the
/// verdict only to the entry's own descriptor (N1), takes module, name and repository from the
/// entry and its descriptor (written into `input`), asks `author_holds(name, author)` whether the
/// entry's author holds the name (C1), and runs the checks. A refused descriptor makes the
/// verdict unchecked or mismatch and bound to nothing (N8). Answers `(answer, verdict, complete,
/// the bound descriptor, refused)`.
#[allow(clippy::too_many_arguments)]
fn check_entry_core(
    addr: AccountId,
    e: &lezreg_sdk::types::Entry,
    fetched_idl: &IdlStatus,
    input: &mut Value,
    author_holds: impl FnOnce(&str, &AccountId) -> Option<bool>,
    resolver: impl FnMut(&str) -> Result<Option<lezreg_sdk::lns::Profile>, String>,
    entry_reader: impl FnMut(&AccountId) -> Result<Option<lezreg_sdk::types::Entry>, String>,
    http: &dyn github::Http,
) -> Result<(Value, lezreg_sdk::VerificationResult, bool, Option<lezreg_sdk::AppDescriptor>, bool), writes::Failure> {
    check_entry_core_with_git(addr, e, fetched_idl, input, author_holds, resolver, entry_reader, http, true)
}

#[allow(clippy::too_many_arguments)]
fn check_entry_core_with_git(
    addr: AccountId,
    e: &lezreg_sdk::types::Entry,
    fetched_idl: &IdlStatus,
    input: &mut Value,
    author_holds: impl FnOnce(&str, &AccountId) -> Option<bool>,
    resolver: impl FnMut(&str) -> Result<Option<lezreg_sdk::lns::Profile>, String>,
    entry_reader: impl FnMut(&AccountId) -> Result<Option<lezreg_sdk::types::Entry>, String>,
    http: &dyn github::Http,
    git_on: bool,
) -> Result<(Value, lezreg_sdk::VerificationResult, bool, Option<lezreg_sdk::AppDescriptor>, bool), writes::Failure> {
    let (desc, binding, refused) = match lezreg_sdk::bind_entry(addr, e, fetched_idl) {
        Ok((b, d)) => (d, Some(b), None),
        Err(why) => (None, None, Some(why)),
    };
    let lns = desc
        .as_ref()
        .and_then(|d| d.lns_name.clone())
        .or_else(|| lezreg_sdk::app_verify::parse_lns_author_claim(&e.author_label).ok().flatten());
    let repo = desc
        .as_ref()
        .and_then(|d| d.repo.clone())
        .or_else(|| (!e.source.repo.is_empty()).then(|| e.source.repo.clone()));
    if let Some(o) = input.as_object_mut() {
        for k in ["name", "version", "release_files", "metadata_path"] {
            o.remove(k);
        }
        o.insert("module".into(), json!(e.name));
        o.insert("lns_name".into(), json!(lns));
        o.insert("repo".into(), json!(repo));
    }
    let bound = binding.map(|binding| Bound {
        binding,
        descriptor: desc.clone(),
        author_holds_name: lns.as_deref().and_then(|n| author_holds(n, &e.author)),
    });
    let (mut out, mut verdict, complete) = check_app_core_with_git(input, resolver, entry_reader, bound, http, git_on)?;
    if let Some((why, mismatch)) = &refused {
        verdict = lezreg_sdk::unbound_entry_verdict(verdict, why, *mismatch);
        let j = app_ops::verification_to_json(&verdict);
        for k in ["status", "is_verified", "binding", "reason", "failed_check", "failed_leg", "publisher", "version"] {
            out[k] = j[k].clone();
        }
        out["descriptor_note"] = json!(clean(why));
    }
    Ok((out, verdict, complete, desc.filter(|_| refused.is_none()), refused.is_some()))
}

/// `check_app` without its cache: leg by leg, fetching only what the next leg needs (leg 2
/// once leg 1 passes or the name is held in trust, leg 3 once leg 2 passes or likewise), from
/// GitHub through `http`. Also says whether every fetch it tried answered.
fn check_app_core(
    input: &Value,
    resolver: impl FnMut(&str) -> Result<Option<lezreg_sdk::lns::Profile>, String>,
    entry_reader: impl FnMut(&AccountId) -> Result<Option<lezreg_sdk::types::Entry>, String>,
    bound: Option<Bound>,
    http: &dyn github::Http,
) -> Result<(Value, lezreg_sdk::VerificationResult, bool), writes::Failure> {
    check_app_core_with_git(input, resolver, entry_reader, bound, http, true)
}

fn check_app_core_with_git(
    input: &Value,
    mut resolver: impl FnMut(&str) -> Result<Option<lezreg_sdk::lns::Profile>, String>,
    mut entry_reader: impl FnMut(&AccountId) -> Result<Option<lezreg_sdk::types::Entry>, String>,
    bound: Option<Bound>,
    http: &dyn github::Http,
    git_on: bool,
) -> Result<(Value, lezreg_sdk::VerificationResult, bool), writes::Failure> {
    use lezreg_sdk::{LegOutcome, RepoMetadataInput};
    const NOT_YET: &str = "not checked yet";
    let mut memo: std::collections::HashMap<String, Option<lezreg_sdk::lns::Profile>> = std::collections::HashMap::new();
    let mut resolve = |name: &str| -> Result<Option<lezreg_sdk::lns::Profile>, String> {
        if let Some(p) = memo.get(name) {
            return Ok(p.clone());
        }
        let p = resolver(name)?;
        memo.insert(name.to_owned(), p.clone());
        Ok(p)
    };
    let text = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let module = text("module").unwrap_or_default();
    let mut repo = text("repo");
    let explicit_meta = input.get("metadata_json").is_some_and(|v| !v.is_null());
    let explicit_release = input.get("release").is_some_and(|v| !v.is_null())
        || input.get("lgx_paths").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let is_bound = bound.is_some();
    // About an entry, the release query comes from its own descriptor (N3), never the input.
    let entry_query = bound.as_ref().map(|b| github::ReleaseQuery::for_descriptor(&module, b.descriptor.as_ref()));
    let (binding, descriptor, author_holds_name) = match bound {
        Some(b) => (Some(b.binding), b.descriptor, b.author_holds_name),
        None => (None, None, None),
    };
    let mut fetched = app_ops::Fetched {
        metadata: Some(RepoMetadataInput::Unavailable(NOT_YET.into())),
        release: Some(github::ReleaseEvidence::Unavailable(NOT_YET.into())),
        binding,
        descriptor,
        author_holds_name,
        ..app_ops::Fetched::default()
    };
    let mut complete = true;
    let (mut out, mut v) = app_ops::run_claim_check_with(input, &mut resolve, &fetched)?;
    let held = |out: &Value| out["held_in_trust"] == true;
    // A name held in trust is checked against the repository its trust record names.
    if repo.is_none() && held(&out) {
        repo = out["repo"].as_str().map(str::to_owned);
    }
    let gh = repo.as_deref().and_then(github::github_repo);
    let mut info = json!({
        "repo": gh.as_ref().map(|(o, r)| format!("{o}/{r}")),
        "metadata": if explicit_meta { "given" } else if !git_on { "off" } else { "not fetched" },
        "release": if explicit_release { "given" } else if !git_on { "off" } else { "not fetched" },
    });

    if !git_on {
        if !explicit_meta {
            fetched.metadata = Some(RepoMetadataInput::Unavailable(GIT_OFF_NOTE.into()));
        }
        if !explicit_release {
            fetched.release = Some(github::ReleaseEvidence::Unavailable(GIT_OFF_NOTE.into()));
        }
        if held(&out) {
            fetched.claim_file = Some(lezreg_sdk::ClaimFileInput::Unavailable(GIT_OFF_NOTE.into()));
            info["claim_file"] = json!("off");
            if let Some(entry) = out["trust_claim"]["entry"].as_str().and_then(AccountId::from_base58) {
                fetched.trust_entry = entry_reader(&entry).map_err(|e| writes::Failure::new("transport", e))?;
            }
        }
        let (mut o2, v2) = app_ops::run_claim_check_with(input, &mut resolve, &fetched)?;
        if !explicit_meta || !explicit_release {
            info["note"] = json!(GIT_OFF_NOTE);
        }
        o2["fetched"] = info;
        return Ok((o2, v2, false));
    }

    let Some((owner, name)) = gh else {
        let why = if repo.is_none() {
            "the entry names no repository".to_owned()
        } else {
            "only GitHub repositories (https://github.com/<owner>/<repo>) are checked from Basecamp".to_owned()
        };
        fetched.metadata = Some(RepoMetadataInput::Unavailable(why.clone()));
        fetched.release = Some(github::ReleaseEvidence::Unavailable(why.clone()));
        let (o2, v2) = app_ops::run_claim_check_with(input, &mut resolve, &fetched)?;
        let mut o2 = o2;
        info["note"] = json!(why);
        o2["fetched"] = info;
        return Ok((o2, v2, true));
    };

    if v.leg1 == LegOutcome::Passed || held(&out) {
        if !explicit_meta {
            // The repository's root metadata.json for an entry or a held-in-trust claim: a
            // caller's path could point at any JSON file in the repository (N6).
            let path = if is_bound || held(&out) { None } else { text("metadata_path") }.unwrap_or_else(|| "metadata.json".to_owned());
            let m = github::fetch_metadata(http, &owner, &name, &path);
            complete &= !matches!(m, RepoMetadataInput::Unavailable(_));
            info["metadata"] = json!(metadata_label(&m));
            if github::metadata_path_ok(&path) {
                info["metadata_url"] = json!(github::metadata_url(&owner, &name, &path));
            }
            fetched.metadata = Some(m);
            (out, v) = app_ops::run_claim_check_with(input, &mut resolve, &fetched)?;
        }
        if (v.leg2 == LegOutcome::Passed || held(&out)) && !explicit_release {
            let file_modules = input
                .get("release_files")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|f| Some((f["file"].as_str()?.to_owned(), f["module"].as_str()?.to_owned())))
                        .collect()
                })
                .unwrap_or_default();
            let q = entry_query.clone().unwrap_or(github::ReleaseQuery { module: module.clone(), version: text("version"), file_modules });
            let ev = github::fetch_releases(http, &owner, &name, &q);
            complete &= !matches!(ev, github::ReleaseEvidence::Unavailable(_));
            info["release"] = json!(ev.label());
            info["releases_url"] = json!(github::releases_url(&owner, &name));
            fetched.release = Some(ev);
            (out, v) = app_ops::run_claim_check_with(input, &mut resolve, &fetched)?;
        }
        // A held-in-trust claim: the repository's own claim file (the only recipient proof)
        // and the entry the trust record names, from the chain.
        if held(&out) {
            let c = github::fetch_claim_file(http, &owner, &name);
            complete &= !matches!(c, lezreg_sdk::ClaimFileInput::Unavailable(_));
            info["claim_file"] = json!(match &c {
                lezreg_sdk::ClaimFileInput::Fetched(_) => "present".to_owned(),
                lezreg_sdk::ClaimFileInput::Missing => "missing".to_owned(),
                lezreg_sdk::ClaimFileInput::Unavailable(w) => format!("unavailable: {}", clean(w)),
                lezreg_sdk::ClaimFileInput::Given(_) => "given".to_owned(),
            });
            fetched.claim_file = Some(c);
            if let Some(entry) = out["trust_claim"]["entry"].as_str().and_then(AccountId::from_base58) {
                fetched.trust_entry = entry_reader(&entry).map_err(|e| writes::Failure::new("transport", e))?;
            }
            (out, v) = app_ops::run_claim_check_with(input, &mut resolve, &fetched)?;
        }
    }
    out["fetched"] = info;
    Ok((out, v, complete))
}

/// Reads a repository's `metadata.json` and `lezreg.toml` (or `lezreg/<module>.toml`) at `HEAD`
/// to fill the + Add form. When `git_on` is false, reads nothing from any forge and reports `"off"`.
fn inspect_repo_core(input: &Value, http: &dyn github::Http, git_on: bool) -> writes::Res<Value> {
    if !input.is_object() {
        return Err(writes::Failure::input("inspect_repo input must be a JSON object"));
    }
    let repo = input
        .get("repo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| writes::Failure::input("repo is required"))?;
    let forge = lezreg_sdk::git_idl::forge_of(repo).ok_or_else(|| {
        writes::Failure::input(format!(
            "'{}' is not an https repository URL this client reads",
            clean(repo)
        ))
    })?;
    if !git_on {
        return Ok(json!({
            "status": "off",
            "repo": repo,
            "reason": GIT_OFF_NOTE,
            "metadata": null,
            "project": null,
        }));
    }
    let module = input
        .get("module")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut metadata_note: Option<String> = None;
    let meta_url = lezreg_sdk::git_idl::raw_url(&forge, "HEAD", "metadata.json");
    let metadata = match http.get(&meta_url, github::METADATA_CAP) {
        Ok((200, body, _)) if body.len() <= github::METADATA_CAP => match std::str::from_utf8(&body) {
            Ok(text) => match lezreg_sdk::RepoMetadata::parse(text) {
                Ok(m) => {
                    let lns_name = m.lns_author_claim().ok().flatten();
                    json!({
                        "name": clean(&m.name),
                        "title": m.title.as_deref().map(clean),
                        "version": m.version.as_deref().map(clean),
                        "description": m.description.as_deref().map(clean),
                        "author": m.author.as_deref().map(clean),
                        "lns_name": lns_name,
                    })
                }
                Err(e) => {
                    metadata_note = Some(clean(&e.to_string()));
                    Value::Null
                }
            },
            Err(_) => {
                metadata_note = Some("metadata.json is not UTF-8 text".into());
                Value::Null
            }
        },
        Ok((200, _, _)) => {
            metadata_note = Some("metadata.json is too large".into());
            Value::Null
        }
        Ok((404, _, _)) => Value::Null,
        Ok((status @ 300..=399, _, _)) => {
            metadata_note = Some(format!("HTTP {status} (redirects are not followed)"));
            Value::Null
        }
        Ok((status, _, _)) => {
            metadata_note = Some(format!("HTTP {status}"));
            Value::Null
        }
        Err(e) => {
            metadata_note = Some(clean(&e));
            Value::Null
        }
    };

    let mut project_note: Option<String> = None;
    let project = match lezreg_sdk::repo_link::fetch_project_at_head(repo, module, http, git_on) {
        lezreg_sdk::ProjectFetch::Found { path, project } => {
            let author = project
                .author
                .as_deref()
                .and_then(lezreg_sdk::repo_link::parse_project_account)
                .map(|a| a.to_base58());
            let program = project
                .program
                .as_deref()
                .and_then(lezreg_sdk::repo_link::parse_project_account)
                .map(|a| a.to_base58());
            json!({
                "path": clean(&path),
                "name": clean(&project.name),
                "version": clean(&project.version),
                "description": clean(&project.description),
                "program": program,
                "program_raw": project.program.as_deref().map(clean),
                "author": author,
                "author_raw": project.author.as_deref().map(clean),
            })
        }
        lezreg_sdk::ProjectFetch::Missing => Value::Null,
        lezreg_sdk::ProjectFetch::Off => Value::Null,
        lezreg_sdk::ProjectFetch::Error(e) => {
            project_note = Some(clean(&e));
            Value::Null
        }
    };

    Ok(json!({
        "status": "ok",
        "repo": repo,
        "metadata": metadata,
        "project": project,
        "metadata_note": metadata_note,
        "project_note": project_note,
    }))
}

/// Pure core of `check_claim_file(entry)`: reads `trust.claim_repo` from the entry's descriptor,
/// fetches `.well-known/lns-claim.txt` at `HEAD` via `github.rs` (respecting `git_on`), parses
/// with `parse_claim_proof`, and returns
/// `{status: found|missing|invalid|off|not_in_trust, name, account, reason}`.
fn check_claim_file_core(
    entry: &lezreg_sdk::types::Entry,
    descriptor: Option<&lezreg_sdk::AppDescriptor>,
    http: &dyn github::Http,
    git_on: bool,
) -> Value {
    let expected_name = descriptor
        .and_then(|d| d.lns_name.clone())
        .or_else(|| lezreg_sdk::app_verify::parse_lns_author_claim(&entry.author_label).ok().flatten());
    let trust = descriptor.and_then(|d| d.trust.as_ref());
    let in_trust = match trust {
        Some(t) => t.in_trust,
        None => entry.tags.iter().any(|t| t == lezreg_sdk::app_descriptor::TAG_IN_TRUST),
    };
    if !in_trust {
        return json!({
            "status": "not_in_trust",
            "name": expected_name,
            "account": Value::Null,
            "reason": "this entry is not held in trust",
        });
    }
    let claim_repo = match trust
        .and_then(|t| t.claim_repo.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(r) => r,
        None => {
            return json!({
                "status": "not_in_trust",
                "name": expected_name,
                "account": Value::Null,
                "reason": "the entry's descriptor has no trust.claim_repo",
            });
        }
    };
    if !git_on {
        return json!({
            "status": "off",
            "name": expected_name,
            "account": Value::Null,
            "reason": GIT_OFF_NOTE,
        });
    }
    let (owner, repo) = match github::github_repo(claim_repo) {
        Some(pair) => pair,
        None => {
            return json!({
                "status": "invalid",
                "name": expected_name,
                "account": Value::Null,
                "reason": format!("claim repository '{}' is not a GitHub https:// URL", clean(claim_repo)),
            });
        }
    };
    match github::fetch_claim_file(http, &owner, &repo) {
        lezreg_sdk::ClaimFileInput::Missing => json!({
            "status": "missing",
            "name": expected_name,
            "account": Value::Null,
            "reason": "the repository has no .well-known/lns-claim.txt on its default branch",
        }),
        lezreg_sdk::ClaimFileInput::Unavailable(why) => json!({
            "status": "invalid",
            "name": expected_name,
            "account": Value::Null,
            "reason": clean(&why),
        }),
        lezreg_sdk::ClaimFileInput::Fetched(text) | lezreg_sdk::ClaimFileInput::Given(text) => {
            match lezreg_sdk::parse_claim_proof(&text) {
                Err(why) => json!({
                    "status": "invalid",
                    "name": expected_name,
                    "account": Value::Null,
                    "reason": clean(&why),
                }),
                Ok((claimed_name, dest)) => {
                    let account_str = dest.to_base58();
                    if let Some(ref exp) = expected_name {
                        if claimed_name != *exp {
                            return json!({
                                "status": "invalid",
                                "name": claimed_name,
                                "account": account_str,
                                "reason": format!("the file names lns:{claimed_name}, not lns:{exp}"),
                            });
                        }
                    }
                    json!({
                        "status": "found",
                        "name": claimed_name,
                        "account": account_str,
                        "reason": Value::Null,
                    })
                }
            }
        }
    }
}

/// What `confirm_add` puts on Logos Storage for a planned add, by the plan's `change_id`: the
/// `lezreg-app/1` descriptor (when it is the entry's `idl`) and the stub site, with the built
/// change whose `idl` gets the descriptor's Storage CID. Only what the module itself generated
/// at plan time, never bytes from the caller's JSON.
struct AddUpload {
    built: writes::Built,
    descriptor: Option<DescriptorUpload>,
    stub: Option<String>,
    expires: u64,
}

struct DescriptorUpload {
    filename: String,
    text: String,
    sha256: [u8; 32],
    size: u32,
}

static ADD_UPLOADS: std::sync::Mutex<std::collections::BTreeMap<String, AddUpload>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn stash_upload(id: &str, up: AddUpload) -> Result<(), writes::Failure> {
    let mut u = ADD_UPLOADS.lock().map_err(|_| writes::Failure::new("error", "planned uploads unavailable"))?;
    let now = now_ms();
    u.retain(|_, x| x.expires > now);
    if u.len() >= PREPARED_TOTAL {
        return Err(writes::Failure::new("too_many_changes", "too many adds are waiting to be confirmed; try again in a few minutes"));
    }
    u.insert(id.to_owned(), up);
    Ok(())
}

/// The planned uploads of `change` (taken: once).
fn take_upload(change: &Value) -> Option<AddUpload> {
    let id = change["change_id"].as_str()?;
    ADD_UPLOADS.lock().ok()?.remove(id)
}

#[cfg(not(test))]
fn with_storage<T>(f: impl FnOnce(&mut dyn storage_up::Storage) -> T) -> T {
    let mut s = storage_up::StorageModule::default();
    f(&mut s)
}

#[cfg(test)]
thread_local! {
    static TEST_STORAGE: std::cell::RefCell<storage_up::fake::FakeStorage> = std::cell::RefCell::new(storage_up::fake::FakeStorage::default());
}

#[cfg(test)]
fn with_storage<T>(f: impl FnOnce(&mut dyn storage_up::Storage) -> T) -> T {
    TEST_STORAGE.with(|s| f(&mut *s.borrow_mut()))
}

#[cfg(test)]
fn config_path() -> Option<PathBuf> {
    // Never the real settings file: a Basecamp-installed module reads that one.
    Some(std::env::temp_dir().join(format!("lezreg-module-test-{}", std::process::id())).join("module.json"))
}

#[cfg(not(test))]
fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("lez-registry").join("module.json"))
}

/// The CLI's marks file (`lezreg verify --mark`), the same path rules as `lezreg`.
fn marks_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        Some(if cfg!(target_os = "macos") { home.join("Library/Application Support") } else { home.join(".local/share") })
    })?;
    Some(base.join("lez-registry").join("verified.json"))
}

/// Whether a local mark covers `program` running `image`.
fn locally_verified(program: &str, image: &[u8; 32]) -> bool {
    let Some(text) = marks_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return false };
    let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) else { return false };
    let img = hex::encode(image);
    m.values().any(|v| v["program"].as_str() == Some(program) && v["image_id"].as_str() == Some(&img) && v["verdict"].as_str() == Some("Match"))
}

/// A sequencer URL the module will talk to: `https://`, or `http://` only to this machine.
fn usable_sequencer(url: &str) -> bool {
    if url.starts_with("https://") {
        // A plain host (and port, path) with no credentials, spaces or controls (L2); a public
        // host by the SDK's rules, or this machine.
        // A plain host (a LAN or Tailscale name is fine: only the host sets it), an optional
        // port, no credentials, spaces or control characters (L2).
        let rest = &url["https://".len()..];
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        return url.len() <= 256
            && url.bytes().all(|b| b.is_ascii_graphic())
            && !authority.contains('@')
            && !host.is_empty()
            && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            && !host.starts_with(['.', '-'])
            && port.is_none_or(|p| !p.is_empty() && p.parse::<u16>().is_ok());
    }
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = if let Some(b) = host.strip_prefix('[') { b.split(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn program_arg(s: &str) -> Result<AccountId, String> {
    AccountId::from_base58(s.trim()).ok_or_else(|| format!("'{s}' is not a program id"))
}

fn limit_arg(limit: i64) -> usize {
    usize::try_from(limit.clamp(1, MAX_LIMIT)).unwrap_or(20)
}

impl ProgramRegistry {
    fn apply(&mut self, v: &Value) -> Result<(), String> {
        if let Some(s) = v.get("sequencer").and_then(Value::as_str) {
            if !usable_sequencer(s) {
                return Err(format!("sequencer '{s}' must be https://, or http:// to this machine"));
            }
            s.clone_into(&mut self.sequencer);
        }
        if let Some(r) = v.get("registry").and_then(Value::as_str) {
            self.registry = if r.is_empty() { None } else { Some(program_arg(r)?) };
        }
        if let Some(s) = v.get("storage_api").and_then(Value::as_str) {
            if !usable_sequencer(s) {
                return Err(format!("storage_api '{s}' must be https://, or http:// to this machine"));
            }
            s.clone_into(&mut self.storage_api);
        }
        if let Some(l) = v.get("lns").and_then(Value::as_str) {
            self.lns = if l.is_empty() { None } else { Some(program_arg(l)?) };
        }
        if let Some(d) = v.get("basecamp_data").and_then(Value::as_str) {
            self.basecamp_data = if d.is_empty() { None } else { Some(PathBuf::from(d)) };
        }
        if let Some(c) = v.get("cli").and_then(Value::as_str) {
            if !c.is_empty() && !std::path::Path::new(c).is_absolute() {
                return Err(format!("cli '{c}' must be an absolute path"));
            }
            self.cli = if c.is_empty() { None } else { Some(PathBuf::from(c)) };
        }
        if let Some(list) = v.get("registry_images") {
            let list = list.as_array().ok_or("registry_images must be a list of 64-hex image ids")?;
            self.registry_images = list
                .iter()
                .map(|i| hex::decode(i.as_str().unwrap_or_default()).ok().and_then(|b| <[u8; 32]>::try_from(b).ok()).ok_or_else(|| format!("'{i}' is not a 64-hex image id")))
                .collect::<Result<_, _>>()?;
        }
        if let Some(g) = v.get("git") {
            self.git = g.as_bool().ok_or("git must be true or false")?;
        }
        Ok(())
    }

    /// The settings as set (defaults left out, so a default never gets pinned in the file).
    fn settings(&self) -> Value {
        json!({"sequencer": self.sequencer, "registry": self.registry.map(|r| r.to_base58()), "storage_api": self.storage_api,
               "lns": self.lns.map(|l| l.to_base58()), "basecamp_data": self.basecamp_data.as_ref().map(|d| d.display().to_string()),
               "cli": self.cli.as_ref().map(|d| d.display().to_string()),
               "registry_images": self.registry_images.iter().map(hex::encode).collect::<Vec<_>>(),
               "git": self.git})
    }

    fn shown(&self) -> Value {
        json!({"sequencer": self.sequencer, "registry": self.registry.map(|r| r.to_base58()), "storage_api": self.storage_api,
               "lns": self.lns.map(|l| l.to_base58()), "basecamp_data": self.basecamp_data.as_ref().map(|d| d.display().to_string()),
               "cli": self.cli.as_ref().map(|d| d.display().to_string()),
               "registry_images": KNOWN_REGISTRY_IMAGES.iter().map(|i| (*i).to_owned()).chain(self.registry_images.iter().map(hex::encode)).collect::<Vec<_>>(),
               "git": self.git,
               "note": if self.moved_from_rc3 { Value::from(MOVED_NOTE) } else { Value::Null }})
    }

    fn reader(&self) -> Result<Registry<HttpRpc>, String> {
        let reg = self.registry.ok_or("no registry configured: call config_set with {\"registry\": \"<id>\"}")?;
        Ok(Registry::new(HttpRpc::new(&self.sequencer), reg))
    }

    fn save(&self) -> Result<(), String> {
        let p = config_path().ok_or("no config directory")?;
        let dir = p.parent().expect("has a parent");
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // Unique per save, so two saves at once can't rename each other's file.
        static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tmp = dir.join(format!(".module.json.{}.{}.tmp", std::process::id(), SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(&tmp, self.settings().to_string()).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    fn label(&self, program_id: &str) -> Result<Value, String> {
        let program = program_arg(program_id)?;
        let r = self.reader()?.resolve(&program).map_err(|e| e.to_string())?;
        let short = format!("{}…{}", &program_id.get(..6).unwrap_or(program_id), program_id.get(program_id.len().saturating_sub(4)..).unwrap_or(""));
        let live = r.header.as_ref().map(|h| h.image_id);
        let upgradeable = r.header.as_ref().is_some_and(|h| !h.immutable);
        let Some(e) = &r.deployer else {
            // No deployer entry: what others say about it, shown as theirs (unproven).
            let community: Vec<lezreg_sdk::types::Entry> = self.reader()?.third_party(&program, 20).map_err(|e| e.to_string())?
                .into_iter().filter(|i| matches!(i.kind, Some(Kind::ThirdParty { .. }))).filter_map(|i| i.entry).collect();
            if let Some(c) = community.first() {
                return Ok(json!({"text": format!("{} {} (community entry, unproven)", clean(&c.name), clean(&c.version)), "kind": "community", "verified": false,
                                  "stale": live.is_some_and(|l| l != c.image_id), "upgradeable": upgradeable, "deployed": live.is_some(),
                                  "name": clean(&c.name), "version": clean(&c.version), "author": c.author.to_base58(), "author_short": short_id(&c.author.to_base58()),
                                  "author_label_unproven": clean(&c.author_label), "community_count": community.len()}));
            }
            return Ok(json!({"text": format!("{short} (not in the registry)"), "kind": "unregistered", "verified": false, "stale": false, "upgradeable": upgradeable, "deployed": live.is_some(), "community_count": 0}));
        };
        // Stale: a program runs here, but not the code registered. No program at all is said so.
        let stale = live.is_some_and(|l| l != e.image_id);
        let verified = !stale && live.is_some_and(|i| locally_verified(program_id, &i));
        // Names and versions are anyone's text: cleaned of characters that reorder or hide what a
        // reader sees (the registry's own validation allows them inside versions and labels).
        let mut text = format!("{} {}", clean(&e.name), clean(&e.version));
        if verified {
            text.push_str(" ✓ verified");
        }
        if stale {
            text.push_str(" (stale: the program runs other code than registered)");
        }
        if live.is_none() {
            text.push_str(" (no program deployed at this id)");
        }
        Ok(json!({"text": text, "kind": "deployer", "verified": verified, "stale": stale, "upgradeable": upgradeable, "deployed": live.is_some(),
                  "name": clean(&e.name), "version": clean(&e.version), "author": e.author.to_base58(), "author_short": short_id(&e.author.to_base58()),
                  "author_label_unproven": clean(&e.author_label)}))
    }

    /// The registry a write is for, coded.
    fn write_registry(&self) -> Result<AccountId, writes::Failure> {
        self.registry.ok_or_else(|| writes::Failure::new("no_registry", "no registry configured: call config_set with {\"registry\": \"<id>\"}"))
    }

    /// Builds changes only for a registry running known code (M6 review E: a program that
    /// answers with a fake self-entry and receives the signer's account can move its funds).
    /// `lezreg` checks the same before it signs.
    fn check_registry_code(&self, reader: &Registry<HttpRpc>, reg: &AccountId) -> Result<(), writes::Failure> {
        let header = reader.header(reg).map_err(|e| writes::Failure::new("transport", e.to_string()))?
            .ok_or_else(|| writes::Failure::new("unknown_registry", format!("no program is deployed at the registry id {}", reg.to_base58())))?;
        let live = hex::encode(header.image_id);
        if KNOWN_REGISTRY_IMAGES.contains(&live.as_str()) || self.registry_images.iter().any(|i| hex::encode(i) == live) {
            return Ok(());
        }
        Err(writes::Failure::new("unknown_registry", format!(
            "the registry id {} runs image {live}, which is not LEZ Program Registry code this module knows: nothing was prepared. \
             The host can pin a newer registry image with config_set({{\"registry_images\": [...]}}), and lezreg with `lezreg network set --registry-image`",
            reg.to_base58()
        )))
    }

    /// The most a change of `gas` gas and `len` message bytes can cost now (the fee reserve the
    /// signer holds: the next block's ceilings), or `None` if the sequencer won't say.
    fn max_fee(&self, gas: u64, len: usize) -> Option<u128> {
        let q = HttpRpc::new(&self.sequencer).call("getFeeState", json!([])).ok()?;
        let exec = u128::from(q["next_base_fee_exec_ceiling"].as_u64()?);
        let stor = u128::from(q["next_base_fee_stor_ceiling"].as_u64()?);
        Some(u128::from(gas) * exec + (u128::try_from(len).ok()? + 2_000) * stor)
    }

    /// The chain's clock (ms), which the registry checks a change's `now` against.
    fn chain_now(&self) -> Result<u64, writes::Failure> {
        let (account, program) = writes::clock_actor();
        let state = HttpRpc::new(&self.sequencer).get_actor_state(&account, &program).map_err(|e| writes::Failure::new("transport", e.to_string()))?;
        writes::clock_time(&state).ok_or_else(|| writes::Failure::new("no_clock", format!("the sequencer at {} has no clock account to time the change by", self.sequencer)))
    }

    /// A built change, with the caller's send options and a summary for a confirm sheet. Every
    /// word of the summary comes from the instruction and the chain, never from the caller.
    fn change(&self, built: &writes::Built, input: &Value, now: u64, current: Option<&lezreg_sdk::types::Entry>) -> Result<Value, writes::Failure> {
        let reg = self.write_registry()?;
        let payer = input.get("payer").filter(|p| !p.is_null()).map(|p| writes::account(p, "payer")).transpose()?;
        let allow_remote = input.get("allow_remote") == Some(&json!(true));
        let gas = writes::max_gas(&built.ix);
        let current = current.map(|e| json!({"name": clean(&e.name), "version": clean(&e.version), "author": e.author.to_base58(),
                                            "revision": e.revision, "kind": if e.kind == lezreg_sdk::types::KIND_DEPLOYER { "deployer" } else { "community" }}));
        let summary = json!({
            "what": built.what, "entry": built.entry.to_base58(), "current": current,
            "values": built.ix.values(),
            "signers": built.signers.iter().map(AccountId::to_base58).collect::<Vec<_>>(),
            "payer": payer.map(|p| p.to_base58()),
            "registry": reg.to_base58(), "sequencer": self.sequencer,
            "spends_real_funds": allow_remote, "irreversible": built.what == "Freeze",
            "max_gas": gas, "max_fee": self.max_fee(gas, built.message().len()).map(|f| f.to_string()),
        });
        let mut c = built.change(&self.sequencer, &reg, now, summary);
        if let Some(p) = payer {
            c["payer"] = json!(p.to_base58());
        }
        c["allow_remote"] = json!(allow_remote);
        c["max_gas"] = json!(gas);
        remember(&mut c, &calling())?;
        Ok(c)
    }

    /// `prepare_register` and `prepare_register_third_party`.
    fn prepare_new(&self, input_json: &str, third_party: bool) -> Result<Value, writes::Failure> {
        let input: Value = serde_json::from_str(input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
        let reg = self.write_registry()?;
        let reader = Registry::new(HttpRpc::new(&self.sequencer), reg);
        self.check_registry_code(&reader, &reg)?;
        let program = writes::account(&input["program"], "program")?;
        let live = reader.header(&program).map_err(|e| writes::Failure::new("transport", e.to_string()))?.map(|h| h.image_id);
        let now = self.chain_now()?;
        let built = if third_party { writes::register_third_party(&reg, &input, now, live)? } else { writes::register(&reg, &input, now, live)? };
        if reader.entry(&built.entry).map_err(|e| writes::Failure::new("transport", e.to_string()))?.is_some() {
            return Err(writes::Failure::new("exists", format!("{} already holds an entry: use prepare_update", built.entry.to_base58())));
        }
        self.change(&built, &input, now, None)
    }

    /// `prepare_update`, `prepare_transfer` and `prepare_freeze`: they read the entry first.
    fn prepare_change(&self, input_json: &str, build: fn(&AccountId, &Value, u64, &writes::Stored) -> writes::Res<writes::Built>) -> Result<Value, writes::Failure> {
        let input: Value = serde_json::from_str(input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
        let reg = self.write_registry()?;
        let at = writes::target(&input)?;
        let reader = Registry::new(HttpRpc::new(&self.sequencer), reg);
        self.check_registry_code(&reader, &reg)?;
        let e = reader.entry(&at).map_err(|e| writes::Failure::new("transport", e.to_string()))?
            .ok_or_else(|| writes::Failure::new("no_entry", format!("there is no registry entry at {}", at.to_base58())))?;
        let stored = writes::Stored { revision: e.revision, author: e.author, registrant: e.registrant, frozen: e.is_frozen() };
        let now = self.chain_now()?;
        let built = build(&reg, &input, now, &stored)?;
        self.change(&built, &input, now, Some(&e))
    }

    /// Starts signing `change` with the lezreg CLI, for the app named `requested_by`.
    fn start_job(&self, change: &Value, requested_by: &str) -> Result<Value, writes::Failure> {
        let cli = bridge::find_cli(self.cli.as_deref())?;
        let job = bridge::start(&cli, change, now_ms(), requested_by, |job| {
            // Every subscriber sees this: only the job and how it ended. The rest (entry, who
            // asked, the CLI's output) is for submit_status, which shows each app only its own.
            let detail = json!({"job": job.id, "state": job.state}).to_string();
            emit_change_settled(&job.id, job.state, &detail);
        })?;
        Ok(job.json())
    }

    /// LNS reads for the configured sequencer and LNS program, kept across calls.
    fn names(&mut self) -> Result<&mut Names<HttpRpc>, String> {
        let lns = self.lns.ok_or("no LNS program configured: call config_set with {\"lns\": \"<program id>\"}")?;
        let current = matches!(&self.names, Some((seq, l, _)) if *seq == self.sequencer && *l == lns);
        if !current {
            self.names = Some((self.sequencer.clone(), lns, Names::new(HttpRpc::new(&self.sequencer), lns)));
        }
        Ok(&mut self.names.as_mut().expect("just set").2)
    }

    /// A package checked against its publisher, kept for [`APP_CHECK_TTL_MS`].
    fn check(&mut self, contents: &Contents) -> Result<Value, String> {
        let now = now_ms();
        let key = (contents.manifest.name.clone(), contents.root);
        if let Some((verdict, at)) = self.checked.get(&key) {
            if now.saturating_sub(*at) < APP_CHECK_TTL_MS {
                return Ok(verdict.clone());
            }
        }
        let (verdict, via) = if !contents.root_matches() {
            (apps::Verdict::RootMismatch, None)
        } else if contents.manifest.publisher().is_none() {
            (apps::Verdict::Unclaimed, None)
        } else {
            self.names()?.verify(contents, now).map_err(|e| e.to_string())?
        };
        let mut shown = verdict.to_json(contents);
        // A publisher name that forwards was checked where it points; the prompt says so.
        shown["forwarded_from"] = json!(via);
        if let Some(programs) = shown["claimed"]["record"]["programs"].as_array().cloned() {
            let labels: Vec<Value> = programs.iter().filter_map(Value::as_str).map(|p| self.label(p).unwrap_or_else(|e| json!({"text": p, "error": e}))).collect();
            shown["claimed"]["record"]["program_labels"] = json!(labels);
        }
        if self.checked.len() > 256 {
            self.checked.clear();
        }
        self.checked.insert(key, (shown.clone(), now));
        Ok(shown)
    }

    /// Shared implementation for `submit` and `confirm_add`: validates the caller's exact
    /// prepared change (single-use `change_id`, unchanged, unexpired, same network) and either
    /// starts the CLI signer job (for trusted callers) or queues an approval request.
    fn submit_change_value(&mut self, given: &Value) -> writes::Res<Value> {
        match given.get("signer").and_then(Value::as_str).unwrap_or("cli") {
            "cli" => {}
            "lez_core" => return Err(writes::Failure::new("lez_core_unavailable", bridge::LEZ_CORE_BLOCKED)),
            other => return Err(writes::Failure::input(format!("unknown signer '{other}': use \"cli\""))),
        }
        if given["format"] != writes::FORMAT {
            return Err(writes::Failure::input("not a change: pass what a prepare_* or plan_add method returned"));
        }
        let caller = calling();
        let change = take_prepared(given, &caller)?;
        let reg = self.write_registry()?;
        if change["registry"].as_str() != Some(reg.to_base58().as_str()) || change["sequencer"].as_str() != Some(self.sequencer.as_str()) {
            return Err(writes::Failure::new("wrong_network", "this change was prepared for another registry or sequencer than the module is set to: prepare it again"));
        }
        let expires = change["expires_at"].as_u64().unwrap_or(0);
        let at = now_ms();
        if at >= expires {
            return Err(writes::Failure::new("expired", "this change was prepared more than 10 minutes ago and the registry would refuse it: prepare it again"));
        }
        if !trusted(&caller) {
            let from = caller_name(&caller);
            let by = caller.identity();
            let id = format!("req-{}", fresh_id()?);
            let mut r = REQUESTS.lock().map_err(|_| writes::Failure::new("error", "request list unavailable"))?;
            // An expired request stays a minute so its app can still read "expired" (another
            // app's submit no longer erases it at once); it no longer counts towards the cap.
            r.retain(|_, q| at < q.expires.saturating_add(60_000) || (q.outcome.is_some() && at.saturating_sub(q.at) < 3_600_000));
            if r.values().filter(|q| q.by == by && q.outcome.is_none() && at < q.expires).count() >= 5 {
                return Err(writes::Failure::new("too_many_requests", "this app already has 5 changes waiting for approval"));
            }
            let upload = take_upload(&change);
            r.insert(id.clone(), Request { from: from.clone(), by, at, expires, change, outcome: None, upload });
            return Ok(json!({"request": id, "state": "awaiting_approval", "from": from, "expires_at": expires,
                             "note": "the person approves or refuses it in the Program Registry app before it expires"}));
        }
        match take_upload(&change) {
            None => self.start_job(&change, &caller.identity()),
            Some(up) => match self.upload_and_patch(&change, &up) {
                Ok((patched, uploaded)) => {
                    let mut job = self.start_job(&patched, &caller.identity())?;
                    job["uploaded"] = uploaded;
                    Ok(job)
                }
                Err(f) => {
                    // Nothing was signed: the plan stays confirmable (Retry) until it expires.
                    if let (Some(id), Ok(mut p)) = (change["change_id"].as_str(), PREPARED.lock()) {
                        p.insert(id.to_owned(), Prepared { by: caller.identity(), change: change.clone(), expires });
                        let _ = stash_upload(id, up);
                    }
                    Err(f)
                }
            },
        }
    }

    /// Puts an add's descriptor and stub site on Logos Storage (through Basecamp's
    /// `storage_module`) and returns the change with the descriptor's Storage CID (and the
    /// node's peer hint) as the entry's `idl`: same sha256 and size as planned, every other
    /// field unchanged. Any failure means nothing is signed.
    fn upload_and_patch(&self, change: &Value, up: &AddUpload) -> writes::Res<(Value, Value)> {
        if change["message"].as_str() != Some(hex::encode(up.built.message()).as_str()) {
            return Err(writes::Failure::new("error", "the planned uploads do not belong to this change: plan the add again"));
        }
        let mut built = up.built.clone();
        let mut uploaded = json!({});
        with_storage(|st| -> writes::Res<()> {
            if let Some(d) = &up.descriptor {
                if lezreg_sdk::types::pda::sha256(d.text.as_bytes()) != d.sha256 || usize::try_from(d.size).ok() != Some(d.text.len()) {
                    return Err(writes::Failure::new("error", "the planned descriptor does not match its hash: plan the add again"));
                }
                let cid_text = st.upload(&d.filename, &d.text).map_err(|e| writes::Failure::new("storage_failed", format!(
                    "could not put the app descriptor on Logos Storage: {}. Nothing was signed; start Basecamp's Storage module and confirm again", clean(&e))))?;
                let cid_bytes = lezreg_sdk::cid::parse(&cid_text).map_err(|e| writes::Failure::new("storage_failed", format!(
                    "Logos Storage answered something that is not a CID ({e}). Nothing was signed")))?;
                let peer_hint = st.peer_id()
                    .and_then(|p| bs58::decode(p.trim()).into_vec().ok())
                    .filter(|b| !b.is_empty() && b.len() <= lezreg_sdk::types::limits::PEER_HINT);
                let c = lezreg_sdk::types::ContentRef { cid: cid_bytes, sha256: d.sha256, size: d.size, peer_hint };
                lezreg_sdk::types::validate::content_ref(&c).map_err(|m| writes::Failure::new("storage_failed", format!("the descriptor's Storage reference is not valid: {m}")))?;
                writes::set_idl(&mut built.ix, c)?;
                uploaded["descriptor_cid"] = json!(cid_text);
                uploaded["descriptor_file"] = json!(d.filename);
                uploaded["descriptor_bytes"] = json!(d.size);
            }
            if let Some(html) = &up.stub {
                let cid_text = st.upload("index.html", html).map_err(|e| writes::Failure::new("storage_failed", format!(
                    "could not put the stub site on Logos Storage: {}. Nothing was signed; start Basecamp's Storage module and confirm again", clean(&e))))?;
                lezreg_sdk::cid::parse(&cid_text).map_err(|e| writes::Failure::new("storage_failed", format!(
                    "Logos Storage answered something that is not a CID for the stub ({e}). Nothing was signed")))?;
                uploaded["stub_cid"] = json!(cid_text);
                uploaded["stub_bytes"] = json!(html.len());
            }
            Ok(())
        })?;
        let mut patched = change.clone();
        let message = built.message();
        patched["message"] = json!(hex::encode(&message));
        patched["summary"]["values"] = built.ix.values();
        if let Some(fee) = self.max_fee(writes::max_gas(&built.ix), message.len()) {
            patched["summary"]["max_fee"] = json!(fee.to_string());
        }
        Ok((patched, uploaded))
    }

    /// Formats a `plan_add` response from a built `AddPlanParts`, remembering the prepared change.
    fn finish_add_plan(&self, parts: app_ops::AddPlanParts, input: &Value, now: u64) -> writes::Res<Value> {
        let change = self.change(&parts.built, input, now, None)?;
        let descriptor = if parts.descriptor_is_idl {
            let p = &parts.draft.prepared;
            let text = String::from_utf8(p.bytes.clone()).map_err(|_| writes::Failure::new("error", "the descriptor is not UTF-8"))?;
            // The entry must point at exactly these bytes.
            (parts.draft.entry.idl.sha256 == p.sha256 && parts.draft.entry.idl.size == p.size)
                .then(|| DescriptorUpload { filename: p.filename.clone(), text, sha256: p.sha256, size: p.size })
        } else {
            None
        };
        let stub = parts.stub_preview.as_ref().and_then(|s| s["html"].as_str()).map(str::to_owned);
        let uploads = json!({
            "descriptor": descriptor.as_ref().map(|d| json!({"file": d.filename, "bytes": d.size})),
            "stub": stub.as_ref().map(|h| json!({"file": "index.html", "bytes": h.len()})),
            "note": "put on Logos Storage through Basecamp's Storage module when the add is confirmed, before anything is signed",
        });
        if descriptor.is_some() || stub.is_some() {
            let id = change["change_id"].as_str().unwrap_or_default().to_owned();
            stash_upload(&id, AddUpload { built: parts.built.clone(), descriptor, stub, expires: change["expires_at"].as_u64().unwrap_or(0) })?;
        }
        let trust_json = parts.trust_record.as_ref().map(|t| {
            json!({
                "key": lezreg_sdk::app_verify::TRUST_KEY,
                "value": t.to_value().unwrap_or_default(),
                "module": t.module,
                "repo": t.repo,
                "entry": t.entry.to_base58(),
                "holder": clean(&t.holder),
            })
        });
        Ok(json!({
            "change": change,
            "is_pure_app": parts.is_pure_app,
            "entry": parts.built.entry.to_base58(),
            "program": parts.draft.entry.program.to_base58(),
            // What is written: the descriptor only when it is the entry's idl; with a program's
            // own IDL the plan shows that IDL's reference, as signed (H6).
            "descriptor": if parts.descriptor_is_idl { parts.draft.descriptor.to_json_value() } else { Value::Null },
            "descriptor_ref": if parts.descriptor_is_idl {
                json!({
                    "cid": lezreg_sdk::cid::to_string(&parts.draft.entry.idl.cid),
                    "sha256": hex::encode(parts.draft.entry.idl.sha256),
                    "size": parts.draft.entry.idl.size,
                    "filename": parts.draft.prepared.filename,
                })
            } else {
                parts.signed["idl"].clone()
            },
            "signed": parts.signed,
            "suggested_lns_name": parts.draft.suggested_lns_name,
            "metadata_author_snippet": parts.draft.metadata_author_snippet,
            "trust_record": trust_json,
            "stub_preview": parts.stub_preview,
            "uploads": uploads,
            "warnings": parts.draft.warnings,
        }))
    }

    /// Pure offline helper for `plan_add` (used by tests to exercise `plan_add` -> `confirm_add`
    /// without a live sequencer).
    #[cfg(test)]
    fn plan_add_offline(&self, input_json: &str, now: u64, live_image: Option<[u8; 32]>) -> writes::Res<Value> {
        let input: Value = serde_json::from_str(input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
        let reg = self.write_registry()?;
        let parts = app_ops::build_add_plan(&reg, &input, now, live_image)?;
        self.finish_add_plan(parts, &input, now)
    }

    /// Basecamp's data folder: the configured one, else where Basecamp keeps it.
    fn basecamp_data(&self) -> Option<PathBuf> {
        self.basecamp_data.clone().or_else(default_basecamp_data)
    }
}

/// `7Pq3…kZ9d`: an account id short enough for one line.
fn short_id(id: &str) -> String {
    if id.len() <= 12 {
        return id.to_owned();
    }
    format!("{}…{}", &id[..4], &id[id.len() - 4..])
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Where Basecamp keeps installed modules: Qt's app data folder for `Logos/LogosBasecamp`.
fn default_basecamp_data() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Logos/LogosBasecamp")
    } else {
        std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from).join("Logos/LogosBasecamp")
    })
}

/// The installed package of `module`: core modules under `modules/`, ui apps under `plugins/`.
/// The SDK recomputes the root from the files; the manifest's root stays only a claim.
fn installed_contents(data: &std::path::Path, module: &str) -> Result<Contents, String> {
    // A module name becomes a path: only the characters an app record's key allows, no `..`.
    if !apps::is_module_name(module) || module.contains("..") || module.starts_with('.') {
        return Err(format!("'{module}' is not a module name"));
    }
    for dir in ["modules", "plugins"] {
        let path = data.join(dir).join(module);
        if path.is_dir() {
            let contents = Contents::from_installed(&path).map_err(|e| e.to_string())?;
            if contents.manifest.name != module {
                return Err(format!("{} names another module ({})", path.display(), contents.manifest.name));
            }
            return Ok(contents);
        }
    }
    Err(format!("{module} is not installed in {}", data.display()))
}

/// A path to an unpacked directory or a `.lgx` package, for `verify_package`.
fn contents_from_path(text: &str) -> Result<Contents, String> {
    let path = std::path::PathBuf::from(text.trim());
    if path.is_dir() {
        Contents::from_installed(&path).map_err(|e| e.to_string())
    } else {
        let bytes = app_ops::read_package_file(&path)?;
        Contents::from_lgx(&bytes).map_err(|e| e.to_string())
    }
}

impl ProgramRegistryModule for ProgramRegistry {
    fn resolve_program(&mut self, program_id: String) -> String {
        reply((|| {
            let program = program_arg(&program_id)?;
            let reader = self.reader()?;
            let r = reader.resolve(&program).map_err(|e| e.to_string())?;
            let third = reader.third_party(&program, 50).map_err(|e| e.to_string())?.len();
            let mut v = js::resolved(&r);
            v["third_party_count"] = json!(third);
            let rl = r.deployer.as_ref().map(|e| self.entry_repo_link(&program, e));
            v["repo_link"] = rl.as_ref().map(js::repo_link).unwrap_or(Value::Null);
            if let (Some(de), Some(rl)) = (
                v.get_mut("deployer_entry").and_then(Value::as_object_mut),
                rl.as_ref(),
            ) {
                de.insert("repo_link".into(), js::repo_link(rl));
            }
            Ok(v)
        })())
    }

    fn program_label(&mut self, program_id: String) -> String {
        reply(self.label(&program_id))
    }

    fn get_idl(&mut self, program_id: String) -> String {
        reply((|| {
            let program = program_arg(&program_id)?;
            let r = self.reader()?.resolve(&program).map_err(|e| e.to_string())?;
            let e = r.deployer.ok_or("the program has no deployer entry")?;
            let git_on = self.git_on();
            // An IDL just found unavailable answers from memory for a minute; each app may start
            // only a few Storage fetches a minute (one holds the module up to ~12 s, and the
            // module answers one call at a time, so a loop on get_idl would starve every label).
            let key = format!("{}:{git_on}", hex::encode(e.idl.sha256));
            let now = now_ms();
            if let Some((v, at)) = IDL_MISSES.lock().ok().and_then(|m| m.get(&key).cloned()) {
                if now.saturating_sub(at) < IDL_RETRY_MS {
                    return Ok(v);
                }
            }
            {
                let caller = calling();
                let allowance = if trusted(&caller) { IDL_FETCHES_PER_MINUTE_TRUSTED } else { IDL_FETCHES_PER_MINUTE };
                let mut f = IDL_FETCHES.lock().map_err(|_| "busy")?;
                let slot = f.entry(caller.identity()).or_insert((now, 0));
                if now.saturating_sub(slot.0) >= 60_000 {
                    *slot = (now, 0);
                }
                if slot.1 >= allowance {
                    return Ok(json!({"status": "unavailable", "reason": "rate limited: this app asked for too many IDLs in the last minute; try again shortly",
                                     "format": null, "format_version": null, "calls": [], "idl": null}));
                }
                slot.1 += 1;
            }
            // One bounded attempt (at most ~12 s): a host call gives up after about 20 s (logosctl)
            // and the module answers one call at a time, so it must not wait out the CLI's
            // full ladder. Content no node has comes back as `unavailable`, not as a timeout.
            let s = std::time::Duration::from_secs;
            let cfg = FetchConfig {
                storage_api: Some(self.storage_api.clone()),
                backoff: Vec::new(),
                timeouts: lezreg_sdk::storage::Timeouts { manifest: s(4), stream: s(6), dial: s(2) },
                git_fallback: git_on,
                ..FetchConfig::default()
            };
            let fetched = idl::fetch_entry_idl(&e, &cfg);
            let mut v = js::idl_fetch(&fetched);
            if !git_on && fetched.source.is_none() {
                v["git"] = json!("off");
            }
            // An IDL in a format the SDK does not know is still the IDL: hand it over.
            v["idl"] = match &fetched.status {
                IdlStatus::Ok(i) | IdlStatus::UnknownFormat(i) => i.clone(),
                IdlStatus::Pending | IdlStatus::Unavailable(_) | IdlStatus::HashMismatch { .. } | IdlStatus::ParseError(_) => Value::Null,
            };
            if matches!(fetched.status, IdlStatus::Unavailable(_)) {
                if let Ok(mut m) = IDL_MISSES.lock() {
                    m.retain(|_, (_, at)| now.saturating_sub(*at) < IDL_RETRY_MS);
                    m.insert(key, (v.clone(), now));
                }
            }
            Ok(v)
        })())
    }

    fn list_entries(&mut self, after: String, limit: i64) -> String {
        reply((|| {
            let after = if after.trim().is_empty() { None } else { Some(program_arg(&after)?) };
            let page = self.reader()?.list(after.as_ref(), limit_arg(limit)).map_err(|e| e.to_string())?;
            Ok(json!({"items": page.items.iter().map(js::listed).collect::<Vec<_>>(), "next": page.next.map(|n| n.to_base58()), "total": page.total}))
        })())
    }

    fn search_name(&mut self, query: String, limit: i64) -> String {
        reply((|| {
            let found = self.reader()?.search_name(&query, limit_arg(limit), 1000).map_err(|e| e.to_string())?;
            Ok(json!({"items": found.items.iter().map(js::listed).collect::<Vec<_>>(), "scanned": found.scanned, "truncated": found.truncated}))
        })())
    }

    fn third_party_entries(&mut self, program_id: String) -> String {
        reply((|| {
            let program = program_arg(&program_id)?;
            let items = self.reader()?.third_party(&program, 50).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for item in items.iter().filter(|i| matches!(i.kind, Some(Kind::ThirdParty { .. }))) {
                let mut v = js::listed(item);
                if let Some(e) = &item.entry {
                    let rl = self.entry_repo_link(&item.address, e);
                    v["repo_link"] = js::repo_link(&rl);
                }
                out.push(v);
            }
            Ok(json!(out))
        })())
    }

    fn verify_app(&mut self, module_name: String) -> String {
        reply((|| {
            let data = self.basecamp_data().ok_or("no Basecamp data folder: call config_set with {\"basecamp_data\": \"<path>\"}")?;
            let contents = installed_contents(&data, module_name.trim())?;
            self.check(&contents)
        })())
    }

    fn verify_package(&mut self, package_path: String) -> String {
        reply((|| {
            // Reading a path the caller names is for the Program Registry app and the host only:
            // another app could probe or exhaust the files of the machine (H5).
            only_trusted().map_err(|f| f.message)?;
            let contents = contents_from_path(&package_path)?;
            self.check(&contents)
        })())
    }

    fn publisher_apps(&mut self, name: String) -> String {
        reply((|| {
            let name = name.trim().strip_prefix("lns:").unwrap_or(name.trim()).to_owned();
            let profile = self.names()?.profile(&name, now_ms()).map_err(|e| e.to_string())?.ok_or_else(|| format!("{name} is not a registered LNS name"))?;
            let mut shown = Vec::new();
            for (module, record) in apps::apps_of(&profile) {
                match record {
                    Ok(r) => {
                        let labels: Vec<Value> = r.programs.iter().map(|p| self.label(&p.to_base58()).unwrap_or_else(|e| json!({"text": p.to_base58(), "error": e}))).collect();
                        shown.push(json!({"module": module, "version": r.newest().version, "roots": r.roots().iter().map(hex::encode).collect::<Vec<_>>(), "catalog": r.catalog, "programs": labels}));
                    }
                    Err(e) => shown.push(json!({"module": module, "error": e.to_string()})),
                }
            }
            Ok(json!({"name": name, "apps": shown}))
        })())
    }

    fn config_get(&mut self) -> String {
        reply(Ok(self.shown()))
    }

    fn config_set(&mut self, settings_json: String) -> String {
        reply_coded((|| {
            only_trusted()?;
            let v: Value = serde_json::from_str(&settings_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            let caller = calling();
            if let Some(k) = HOST_ONLY_SETTINGS.iter().find(|k| v.get(**k).is_some()) {
                if !matches!(caller, logos_rust_sdk::LogosCaller::HostAnchor) {
                    return Err(writes::Failure::new("not_allowed", format!(
                        "{k} names a program to run, files to read or code to trust: only the host (or the settings file) may set it; refused for {}",
                        caller.describe_for_human()
                    )));
                }
            }
            let mut next = Self::with_settings(self.sequencer.clone(), self.registry, self.storage_api.clone(), self.lns, self.basecamp_data.clone());
            next.cli = self.cli.clone();
            next.registry_images = self.registry_images.clone();
            next.git = self.git;
            next.apply(&v).map_err(writes::Failure::input)?;
            next.save()?;
            if next.git == self.git {
                next.repo_links = self.repo_links.clone();
            } else if let Ok(mut m) = IDL_MISSES.lock() {
                m.clear();
            }
            *self = next;
            Ok(self.shown())
        })())
    }

    fn prepare_register(&mut self, input_json: String) -> String {
        reply_coded(self.prepare_new(&input_json, false))
    }

    fn prepare_register_third_party(&mut self, input_json: String) -> String {
        reply_coded(self.prepare_new(&input_json, true))
    }

    fn prepare_update(&mut self, input_json: String) -> String {
        reply_coded(self.prepare_change(&input_json, writes::update))
    }

    fn prepare_transfer(&mut self, input_json: String) -> String {
        reply_coded(self.prepare_change(&input_json, writes::transfer))
    }

    fn prepare_freeze(&mut self, input_json: String) -> String {
        reply_coded(self.prepare_change(&input_json, writes::freeze))
    }

    fn submit(&mut self, change_json: String) -> String {
        reply_coded((|| {
            let given: Value = serde_json::from_str(&change_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            self.submit_change_value(&given)
        })())
    }

    fn submit_status(&mut self, job: String) -> String {
        let caller = calling();
        let me = caller.identity();
        let all = trusted(&caller);
        let job = job.trim();
        let now = now_ms();
        reply_coded(if job.is_empty() {
            Ok(json!(bridge::jobs().into_iter().filter(|j| all || j["requested_by"] == me.as_str()).collect::<Vec<_>>()))
        } else if let Some(state) = REQUESTS.lock().ok().and_then(|r| r.get(job).filter(|q| all || q.by == me).map(|q| match &q.outcome {
            None if now >= q.expires => json!({"request": job, "state": "expired"}),
            None => json!({"request": job, "state": "awaiting_approval", "expires_at": q.expires}),
            Some(Err(())) => json!({"request": job, "state": "denied"}),
            Some(Ok(j)) => bridge::status(j).map_or_else(|| json!({"request": job, "job": j}), |s| s.json()),
        })) {
            Ok(state)
        } else {
            bridge::status(job).filter(|j| all || j.requested_by == me).map(|j| j.json())
                .ok_or_else(|| writes::Failure::new("no_job", format!("no change '{job}' was submitted by this app since the module started")))
        })
    }

    fn pending_requests(&mut self) -> String {
        reply_coded((|| {
            only_trusted()?;
            let now = now_ms();
            let r = REQUESTS.lock().map_err(|_| writes::Failure::new("error", "request list unavailable"))?;
            Ok(json!(r.iter().filter(|(_, q)| q.outcome.is_none() && now < q.expires).map(|(id, q)| json!({
                "request": id, "from": q.from, "from_note": "the name this app gave itself: not verified",
                "at": q.at, "expires_at": q.expires, "change": q.change,
            })).collect::<Vec<_>>()))
        })())
    }

    fn approve_request(&mut self, request: String) -> String {
        reply_coded((|| {
            only_trusted()?;
            let (change, by) = {
                let r = REQUESTS.lock().map_err(|_| writes::Failure::new("error", "request list unavailable"))?;
                let q = r.get(request.trim()).filter(|q| q.outcome.is_none()).ok_or_else(|| writes::Failure::new("no_request", format!("no request '{request}' is waiting")))?;
                if now_ms() >= q.expires {
                    return Err(writes::Failure::new("expired", "this request's change has expired: the app must prepare it again"));
                }
                (q.change.clone(), q.by.clone())
            };
            // The module may have been switched to another network since the app asked (L1).
            // Checked before the planned upload is taken, so a refusal keeps it (N11).
            approve_network_ok(&change, &self.write_registry()?, &self.sequencer)?;
            let upload = REQUESTS
                .lock()
                .map_err(|_| writes::Failure::new("error", "request list unavailable"))?
                .get_mut(request.trim())
                .filter(|q| q.outcome.is_none())
                .and_then(|q| q.upload.take());
            let (change, uploaded) = match upload {
                None => (change, Value::Null),
                Some(up) => match self.upload_and_patch(&change, &up) {
                    Ok(done) => done,
                    Err(f) => {
                        // Nothing was signed; the request waits (Approve again) until it expires.
                        if let Ok(mut r) = REQUESTS.lock() {
                            if let Some(q) = r.get_mut(request.trim()) {
                                q.upload = Some(up);
                            }
                        }
                        return Err(f);
                    }
                },
            };
            let mut job = self.start_job(&change, &by)?;
            if !uploaded.is_null() {
                job["uploaded"] = uploaded;
            }
            if let Ok(mut r) = REQUESTS.lock() {
                if let Some(q) = r.get_mut(request.trim()) {
                    q.outcome = Some(Ok(job["job"].as_str().unwrap_or_default().to_owned()));
                }
            }
            Ok(job)
        })())
    }

    fn deny_request(&mut self, request: String) -> String {
        reply_coded((|| {
            only_trusted()?;
            let mut r = REQUESTS.lock().map_err(|_| writes::Failure::new("error", "request list unavailable"))?;
            let q = r.get_mut(request.trim()).filter(|q| q.outcome.is_none()).ok_or_else(|| writes::Failure::new("no_request", format!("no request '{request}' is waiting")))?;
            q.outcome = Some(Err(()));
            Ok(json!({"request": request.trim(), "state": "denied"}))
        })())
    }

    fn signer_status(&mut self) -> String {
        if let Err(f) = only_trusted() {
            return reply_coded(Err(f));
        }
        let cli = bridge::find_cli(self.cli.as_deref());
        let version = cli.as_ref().ok().map(|c| bridge::cli_version(c));
        reply(Ok(json!({
            "cli": cli.as_ref().ok().map(|c| c.display().to_string()),
            "cli_version": version.as_ref().and_then(|v| v.as_ref().ok()).cloned(),
            "cli_error": cli.as_ref().err().map(|f| f.message.clone()).or_else(|| version.and_then(Result::err).map(|f| f.message)),
            "lez_core": bridge::LEZ_CORE_BLOCKED,
        })))
    }

    fn list_unified(&mut self, options_json: String) -> String {
        reply((|| {
            let opts: Value = if options_json.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&options_json).map_err(|e| format!("options_json is not JSON: {e}"))?
            };
            let after = match opts.get("after").and_then(Value::as_str) {
                Some(s) if !s.trim().is_empty() => Some(program_arg(s)?),
                _ => None,
            };
            let limit = limit_arg(opts.get("limit").and_then(Value::as_i64).unwrap_or(50));
            let (filter, filter_name) = app_ops::parse_filter(&opts)?;
            let resolve_opts = app_ops::parse_resolve_options(&opts);
            let mut fetch_descriptors = opts.get("fetch_descriptors").and_then(Value::as_bool).unwrap_or(true);
            let mut check_lns = opts.get("check_lns").and_then(Value::as_bool).unwrap_or(false);
            let mut check_repo_link = opts.get("check_repo_link").and_then(Value::as_bool).unwrap_or(true);
            let git_on = self.git_on();
            let now = now_ms();
            let me = calling().identity();
            let trusted_caller = trusted(&calling());
            // H5: another app gets a few lists a minute that read names or Storage; past that,
            // the list answers from the chain alone until the minute is over.
            let mut throttled = false;
            if !trusted_caller && (fetch_descriptors || check_lns || check_repo_link) && !take_allowance(&LIST_CALLS, &me, LIST_CALLS_PER_MINUTE_UNTRUSTED, now).map_err(|f| f.message)? {
                fetch_descriptors = false;
                check_lns = false;
                check_repo_link = false;
                throttled = true;
            }
            let reader = self.reader()?;
            let storage_api = self.storage_api.clone();
            let s = std::time::Duration::from_secs;
            let cfg = FetchConfig {
                storage_api: Some(storage_api),
                backoff: Vec::new(),
                timeouts: lezreg_sdk::storage::Timeouts { manifest: s(2), stream: s(3), dial: s(1) },
                git_fallback: false,
                ..FetchConfig::default()
            };
            let checks = self.app_checks.clone();
            // One call does a bounded amount of work on the module's one thread: at most
            // LIST_LNS_LOOKUPS name reads (through the module's own Names, whose Argon2 cache
            // outlives the call) and LIST_DESCRIPTOR_FETCHES Storage reads; descriptors found
            // missing a minute ago are not fetched again (IDL_MISSES).
            let mut lns_left = if trusted_caller { LIST_LNS_LOOKUPS } else { LIST_LNS_LOOKUPS_UNTRUSTED };
            let mut fetches_left = if trusted_caller { LIST_DESCRIPTOR_FETCHES } else { LIST_DESCRIPTOR_FETCHES_UNTRUSTED };
            let mut repo_links_left = if trusted_caller { LIST_LNS_LOOKUPS } else { LIST_LNS_LOOKUPS_UNTRUSTED };
            let started = std::time::Instant::now();
            let mut entries_seen: std::collections::HashMap<String, (AccountId, lezreg_sdk::types::Entry)> = std::collections::HashMap::new();
            let mut answer = {
                let mut names = if check_lns { self.names().ok() } else { None };
                app_ops::assemble_unified_list(
                    &reader,
                    after.as_ref(),
                    limit,
                    &filter,
                    filter_name,
                    &resolve_opts,
                    |entry| {
                        // A descriptor a kept check already read is the same bytes (its hash is the
                        // entry's descriptor hash): no Storage read for it.
                        if let Some(d) = checks
                            .values()
                            .filter(|c| c.fresh(now))
                            .find(|c| c.verdict.binding.as_ref().is_some_and(|b| b.descriptor_sha256 == entry.idl.sha256 && b.module == entry.name) && c.descriptor.is_some())
                            .and_then(|c| c.descriptor.clone())
                        {
                            return Some(d);
                        }
                        if !fetch_descriptors || fetches_left == 0 || started.elapsed() >= LIST_BUDGET {
                            return None;
                        }
                        let key = format!("{}:false", hex::encode(entry.idl.sha256));
                        if IDL_MISSES.lock().ok().and_then(|m| m.get(&key).map(|(_, at)| now.saturating_sub(*at) < IDL_RETRY_MS)) == Some(true) {
                            return None;
                        }
                        fetches_left -= 1;
                        let fetched = idl::fetch_idl(&entry.idl, &cfg);
                        if matches!(fetched, IdlStatus::Unavailable(_)) {
                            if let Ok(mut m) = IDL_MISSES.lock() {
                                m.retain(|_, (_, at)| now.saturating_sub(*at) < IDL_RETRY_MS);
                                m.insert(key, (js::idl_status(&fetched), now));
                            }
                        }
                        fetched
                            .idl()
                            .and_then(|v| lezreg_sdk::AppDescriptor::extract_from_idl(v).ok().flatten())
                    },
                    |address, entry, desc| {
                        entries_seen.insert(address.to_base58(), (*address, entry.clone()));
                        // A descriptor for another module says nothing about this entry (N12); the
                        // card still records it as refused.
                        let desc = desc.filter(|d| d.module == entry.name);
                        let is_app = lezreg_sdk::is_app_id(&entry.program, &entry.name)
                            || desc.is_some()
                            || entry.tags.iter().any(|t| t == lezreg_sdk::app_descriptor::TAG_APP);
                        if !is_app {
                            return None;
                        }
                        let claimed_name = desc
                            .and_then(|d| d.lns_name.clone())
                            .or_else(|| lezreg_sdk::app_verify::parse_lns_author_claim(&entry.author_label).ok().flatten());
                        let repo = desc
                            .and_then(|d| d.repo.clone())
                            .or_else(|| (!entry.source.repo.is_empty()).then(|| entry.source.repo.clone()));
                        // This caller's check_app result for exactly this entry as it is now (address
                        // and descriptor hash), while it is kept; never another entry's.
                        if let Some(c) = checks.get(&entry_check_key(&me, address, &entry.idl.sha256)).filter(|c| c.fresh(now)) {
                            return Some(c.verdict.clone());
                        }
                        // Without reading the name there is no verdict: an entry's own tags or
                        // descriptor never make it "held in trust" (or anything else) here.
                        let names = names.as_deref_mut()?;
                        let lns_state = match claimed_name.as_deref() {
                            Some(n) => {
                                if lns_left == 0 || started.elapsed() >= LIST_BUDGET {
                                    return None;
                                }
                                lns_left -= 1;
                                let p = names.profile(n, now).ok().flatten();
                                let fp = match p.as_ref().map(|pr| apps::forward_of(&pr.name, pr)) {
                                    Some(apps::Forward::To(t)) => names.profile(&t, now).ok().flatten(),
                                    _ => None,
                                };
                                lezreg_sdk::LnsAppState::from_profiles(Some(n), &entry.name, p.as_ref(), fp.as_ref())
                            }
                            None => lezreg_sdk::LnsAppState::NoName,
                        };
                        Some(lezreg_sdk::verify_app_entry(&lezreg_sdk::VerifyAppInput {
                            module: entry.name.clone(),
                            repo_url: repo,
                            lns: lns_state,
                            // The list reads no repository: an app whose name passes is "not checked
                            // yet" here (check_app fetches it), never a claim about the repository.
                            metadata: lezreg_sdk::RepoMetadataInput::Unavailable("not checked yet: open the entry to check its repository and release files".into()),
                            release: lezreg_sdk::ReleaseCheckInput::NoRelease,
                            sibling_records: std::collections::BTreeMap::new(),
                            binding: Some(lezreg_sdk::VerifyBinding::of_entry(*address, entry)),
                            descriptor: desc.cloned(),
                            author_holds_name: None,
                        }))
                    },
                )?
            };
            if let Some(items) = answer.get_mut("items").and_then(Value::as_array_mut) {
                for item in items.iter_mut() {
                    let addr_str = match item.get("address").and_then(Value::as_str) {
                        Some(a) => a.to_owned(),
                        None => continue,
                    };
                    let (addr, entry) = match entries_seen.get(&addr_str) {
                        Some(pair) => pair,
                        None => continue,
                    };
                    if !git_on {
                        item["repo_link"] = js::repo_link(&lezreg_sdk::RepoLink::Off);
                    } else if entry.program == lezreg_sdk::app_id_unchecked(&entry.name) {
                        item["repo_link"] = js::repo_link(&lezreg_sdk::RepoLink::App);
                    } else {
                        let key = (*addr, entry.revision, entry.updated_at, git_on);
                        if let Some((rl, at)) = self.repo_links.get(&key) {
                            if now.saturating_sub(*at) < APP_CHECK_TTL_MS {
                                item["repo_link"] = js::repo_link(rl);
                                continue;
                            }
                        }
                        if check_repo_link && repo_links_left > 0 && started.elapsed() < LIST_BUDGET {
                            repo_links_left -= 1;
                            let rl = self.entry_repo_link(addr, entry);
                            item["repo_link"] = js::repo_link(&rl);
                        }
                    }
                }
            }
            if throttled {
                answer["throttled"] = json!("this app listed too often in the last minute: descriptors and names were not read");
            }
            Ok(answer)
        })())
    }

    fn plan_add(&mut self, input_json: String) -> String {
        reply_coded((|| {
            let input: Value = serde_json::from_str(&input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            local_paths_allowed(&input)?;
            let reg = self.write_registry()?;
            let reader = Registry::new(HttpRpc::new(&self.sequencer), reg);
            self.check_registry_code(&reader, &reg)?;
            let live = match input.get("program") {
                Some(Value::String(s)) if !s.trim().is_empty() => {
                    let program = writes::account(&input["program"], "program")?;
                    reader
                        .header(&program)
                        .map_err(|e| writes::Failure::new("transport", e.to_string()))?
                        .map(|h| h.image_id)
                }
                _ => None,
            };
            let now = self.chain_now()?;
            let parts = app_ops::build_add_plan(&reg, &input, now, live)?;
            if reader
                .entry(&parts.built.entry)
                .map_err(|e| writes::Failure::new("transport", e.to_string()))?
                .is_some()
            {
                return Err(writes::Failure::new(
                    "exists",
                    format!("{} already holds an entry: use prepare_update", parts.built.entry.to_base58()),
                ));
            }
            self.finish_add_plan(parts, &input, now)
        })())
    }

    fn confirm_add(&mut self, plan_json: String) -> String {
        reply_coded((|| {
            let given: Value = serde_json::from_str(&plan_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            let mut change = match given.get("change") {
                Some(c) if c.is_object() => c.clone(),
                _ => given.clone(),
            };
            if let Some(signer) = given.get("signer") {
                if let Some(o) = change.as_object_mut() {
                    if !o.contains_key("signer") {
                        o.insert("signer".into(), signer.clone());
                    }
                }
            }
            self.submit_change_value(&change)
        })())
    }

    fn check_claim(&mut self, input_json: String) -> String {
        reply_coded((|| {
            let input: Value = serde_json::from_str(&input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            local_paths_allowed(&input)?;
            let now = now_ms();
            app_ops::run_claim_check(&input, |name| {
                self.names()?.profile(name, now).map_err(|e| e.to_string())
            })
        })())
    }

    fn check_app(&mut self, input_json: String) -> String {
        reply_coded((|| {
            let mut input: Value = serde_json::from_str(&input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            if !input.is_object() {
                return Err(writes::Failure::input("check_app input must be a JSON object"));
            }
            let caller = calling();
            let me = caller.identity();
            let is_trusted = trusted(&caller);
            // Only the Program Registry app (or the host) may make the module read local files.
            if !is_trusted && input.get("lgx_paths").is_some_and(|v| !v.is_null()) {
                return Err(writes::Failure::new("not_allowed", "only the Program Registry app may check local .lgx files"));
            }
            let entry_addr = match input.get("entry").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                Some(s) => Some(AccountId::from_base58(s).ok_or_else(|| writes::Failure::input(format!("entry '{}' is not an account id", clean(s))))?),
                None => None,
            };
            let now = now_ms();
            // Before any read (N7): every call counts, kept answers included.
            let calls = if is_trusted { CHECK_CALLS_PER_MINUTE_TRUSTED } else { CHECK_CALLS_PER_MINUTE };
            if !take_allowance(&CHECK_CALLS, &me, calls, now)? {
                return Err(writes::Failure::new("rate_limited", "this app asked for too many checks in the last minute: try again shortly"));
            }
            // With `entry`, the check is about that registry entry: its module, name and
            // repository come from the chain, its descriptor from Storage, and the release query
            // from that descriptor (N3/N6): whatever the caller passed for them is dropped.
            let entry = match entry_addr {
                Some(addr) => {
                    if let Some(o) = input.as_object_mut() {
                        for k in ["module", "lns_name", "name", "repo", "version", "release_files", "metadata_path"] {
                            o.remove(k);
                        }
                    }
                    let e = self
                        .reader()
                        .map_err(|e| writes::Failure::new("no_registry", e))?
                        .entry(&addr)
                        .map_err(|e| writes::Failure::new("transport", e.to_string()))?
                        .ok_or_else(|| writes::Failure::input(format!("{} holds no registry entry", addr.to_base58())))?;
                    Some((addr, e))
                }
                None => None,
            };
            let text = |input: &Value, k: &str| input.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
            let key = match &entry {
                Some((addr, e)) => entry_check_key(&me, addr, &e.idl.sha256),
                None => {
                    let extra = json!([input.get("version"), input.get("release_files"), input.get("metadata_path")]).to_string();
                    app_check_key(&me, &text(&input, "module").unwrap_or_default(), text(&input, "lns_name").as_deref(), text(&input, "repo").as_deref(), &extra)
                }
            };
            // Given evidence (a downloaded .lgx, a metadata.json) and a claim's own details (its
            // destination, proof text) are checked as given, never cached.
            let local = ["lgx_paths", "metadata_json", "release", "profile", "to", "directory_account", "claim_text"]
                .iter()
                .any(|k| input.get(*k).is_some_and(|v| !v.is_null()));
            if input.get("refresh") != Some(&json!(true)) && !local {
                if let Some(c) = self.app_checks.get(&key).filter(|c| c.fresh(now)) {
                    let mut v = c.answer.clone();
                    v["cached"] = json!(true);
                    return Ok(v);
                }
            }
            if !take_allowance(&APP_CHECKS, &me, if is_trusted { APP_CHECKS_PER_MINUTE_TRUSTED } else { APP_CHECKS_PER_MINUTE }, now)? {
                return Err(writes::Failure::new("rate_limited", "this app started too many checks in the last minute (GitHub allows few reads an hour): try again shortly"));
            }
            // The entry's descriptor: bound only if it is the entry's own (N1); a descriptor
            // found missing a minute ago is not fetched again (IDL_MISSES).
            let mut fetched = None;
            if let Some((_, e)) = &entry {
                let miss_key = format!("{}:false", hex::encode(e.idl.sha256));
                let recent_miss = IDL_MISSES.lock().ok().and_then(|m| m.get(&miss_key).map(|(_, at)| now.saturating_sub(*at) < IDL_RETRY_MS)) == Some(true);
                let fetched_idl = if recent_miss {
                    IdlStatus::Unavailable(lezreg_sdk::Unavailable::NotFound("not found a minute ago; try again shortly".into()))
                } else {
                    let s = std::time::Duration::from_secs;
                    let cfg = FetchConfig {
                        storage_api: Some(self.storage_api.clone()),
                        backoff: Vec::new(),
                        timeouts: lezreg_sdk::storage::Timeouts { manifest: s(2), stream: s(3), dial: s(1) },
                        git_fallback: false,
                        ..FetchConfig::default()
                    };
                    let f = idl::fetch_idl(&e.idl, &cfg);
                    if matches!(f, IdlStatus::Unavailable(_)) {
                        if let Ok(mut m) = IDL_MISSES.lock() {
                            m.retain(|_, (_, at)| now.saturating_sub(*at) < IDL_RETRY_MS);
                            m.insert(miss_key, (js::idl_status(&f), now));
                        }
                    }
                    f
                };
                fetched = Some(fetched_idl);
            }
            let git_on = self.git_on();
            let (mut out, verdict, complete, checked_descriptor, refused) = {
                let http = github::Https::with_user_agent("lezreg-program-registry-module");
                let reader = self.reader().ok();
                let names = std::cell::RefCell::new(self.names().ok());
                let resolver = |name: &str| match names.borrow_mut().as_mut() {
                    Some(n) => n.profile(name, now).map_err(|e| e.to_string()),
                    None => Err("no LNS program configured".to_owned()),
                };
                let entry_reader = |a: &AccountId| match &reader {
                    Some(r) => r.entry(a).map_err(|e| e.to_string()),
                    None => Ok(None),
                };
                match (&entry, fetched) {
                    (Some((addr, e)), Some(f)) => check_entry_core_with_git(
                        *addr,
                        e,
                        &f,
                        &mut input,
                        |n, a| names.borrow_mut().as_mut().and_then(|names| names.held_by(n, a, now).ok()),
                        resolver,
                        entry_reader,
                        &http,
                        git_on,
                    )?,
                    _ => {
                        let (o, v, c) = check_app_core_with_git(&input, resolver, entry_reader, None, &http, git_on)?;
                        (o, v, c, None, false)
                    }
                }
            };
            if let Some((addr, e)) = &entry {
                let rl = self.entry_repo_link(addr, e);
                out["repo_link"] = js::repo_link(&rl);
            }
            out["cached"] = json!(false);
            out["checked_at"] = json!(now);
            if !local {
                if self.app_checks.len() > 256 {
                    self.app_checks.retain(|_, c| c.fresh(now));
                }
                let ttl = if complete && !refused { APP_CHECK_FETCH_TTL_MS } else { APP_CHECK_FAIL_TTL_MS };
                self.app_checks.insert(key, AppCheck { answer: out.clone(), verdict, descriptor: checked_descriptor, at: now, ttl });
            }
            Ok(out)
        })())
    }

    fn generate_stub(&mut self, input_json: String) -> String {
        reply_coded((|| {
            let mut input: Value = serde_json::from_str(&input_json).map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            let allow_write = trusted(&calling());
            // A stub says "Verified" only after this caller's own check_app verified exactly that
            // entry as it is on chain now, with exactly the descriptor that check read, under the
            // name it verified (M5/N2): never because a caller asked for the word.
            let wants_verified = input.get("status").and_then(Value::as_str).is_some_and(|s| s.trim().eq_ignore_ascii_case("verified"));
            if wants_verified {
                let entry = input.get("entry").and_then(Value::as_str).and_then(AccountId::from_base58).ok_or_else(|| {
                    writes::Failure::input("status \"verified\" needs the `entry` that check_app verified")
                })?;
                let given = match input.get("descriptor") {
                    Some(v) if !v.is_null() => lezreg_sdk::AppDescriptor::from_json_value(v).map_err(|e| writes::Failure::input(e.to_string()))?,
                    _ => return Err(writes::Failure::input("status \"verified\" needs the entry's `descriptor` (the one check_app read)")),
                };
                let e = self
                    .reader()
                    .map_err(|e| writes::Failure::new("no_registry", e))?
                    .entry(&entry)
                    .map_err(|e| writes::Failure::new("transport", e.to_string()))?
                    .ok_or_else(|| writes::Failure::input(format!("{} holds no registry entry", entry.to_base58())))?;
                let now = now_ms();
                let check = self
                    .app_checks
                    .get(&entry_check_key(&calling().identity(), &entry, &e.idl.sha256))
                    .filter(|c| c.fresh(now))
                    .ok_or_else(|| writes::Failure::new("not_verified", "status \"verified\" needs a passing check_app for this entry first (within the last few minutes)"))?;
                let name = input
                    .get("lns_name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| given.lns_name.clone())
                    .unwrap_or_default();
                lezreg_sdk::verified_stub_allowed(&check.verdict, &entry, &e, check.descriptor.as_ref(), &given, &name)
                    .map_err(|why| writes::Failure::new("not_verified", format!("status \"verified\" refused: {why}")))?;
                input["lns_name"] = json!(check.verdict.publisher);
            }
            app_ops::run_stub_generation(&input, self.registry, allow_write)
        })())
    }

    fn inspect_repo(&mut self, input_json: String) -> String {
        reply_coded((|| {
            let input: Value = serde_json::from_str(&input_json)
                .map_err(|e| writes::Failure::input(format!("not JSON: {e}")))?;
            let git_on = self.git_on();
            if git_on {
                let caller = calling();
                let me = caller.identity();
                let is_trusted = trusted(&caller);
                let now = now_ms();
                if !take_allowance(
                    &APP_CHECKS,
                    &me,
                    if is_trusted { APP_CHECKS_PER_MINUTE_TRUSTED } else { APP_CHECKS_PER_MINUTE },
                    now,
                )? {
                    return Err(writes::Failure::new(
                        "rate_limited",
                        "this app read too many repositories in the last minute: try again shortly",
                    ));
                }
            }
            let http = lezreg_sdk::git_idl::GitHttp::default();
            inspect_repo_core(&input, &http, git_on)
        })())
    }

    fn check_claim_file(&mut self, entry: String) -> String {
        reply_coded((|| {
            let trimmed = entry.trim();
            let addr = AccountId::from_base58(trimmed)
                .ok_or_else(|| writes::Failure::input(format!("entry '{}' is not an account id", clean(trimmed))))?;
            let caller = calling();
            let me = caller.identity();
            let is_trusted = trusted(&caller);
            let now = now_ms();
            let calls = if is_trusted { CHECK_CALLS_PER_MINUTE_TRUSTED } else { CHECK_CALLS_PER_MINUTE };
            if !take_allowance(&CHECK_CALLS, &me, calls, now)? {
                return Err(writes::Failure::new("rate_limited", "this app asked for too many checks in the last minute: try again shortly"));
            }
            let e = self
                .reader()
                .map_err(|e| writes::Failure::new("no_registry", e))?
                .entry(&addr)
                .map_err(|e| writes::Failure::new("transport", e.to_string()))?
                .ok_or_else(|| writes::Failure::input(format!("{} holds no registry entry", addr.to_base58())))?;
            let cached_desc = self
                .app_checks
                .values()
                .filter(|c| c.fresh(now))
                .find(|c| {
                    c.verdict
                        .binding
                        .as_ref()
                        .is_some_and(|b| b.descriptor_sha256 == e.idl.sha256 && b.module == e.name)
                        && c.descriptor.is_some()
                })
                .and_then(|c| c.descriptor.clone());
            let desc = match cached_desc {
                Some(d) => Some(d),
                None => {
                    let s = std::time::Duration::from_secs;
                    let cfg = FetchConfig {
                        storage_api: Some(self.storage_api.clone()),
                        backoff: Vec::new(),
                        timeouts: lezreg_sdk::storage::Timeouts { manifest: s(2), stream: s(3), dial: s(1) },
                        git_fallback: false,
                        ..FetchConfig::default()
                    };
                    let fetched = idl::fetch_idl(&e.idl, &cfg);
                    fetched
                        .idl()
                        .and_then(|v| lezreg_sdk::AppDescriptor::extract_from_idl(v).ok().flatten())
                        .filter(|d| d.module == e.name)
                }
            };
            let git_on = self.git_on();
            if git_on {
                if !take_allowance(
                    &APP_CHECKS,
                    &me,
                    if is_trusted { APP_CHECKS_PER_MINUTE_TRUSTED } else { APP_CHECKS_PER_MINUTE },
                    now,
                )? {
                    return Err(writes::Failure::new(
                        "rate_limited",
                        "this app read too many repositories in the last minute: try again shortly",
                    ));
                }
            }
            let http = github::Https::with_user_agent("lezreg-program-registry-module");
            Ok(check_claim_file_core(&e, desc.as_ref(), &http, git_on))
        })())
    }
}

// The builder injects the generated scaffold here (the `install` entry point). Unit tests build
// without it.
#[cfg(not(test))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/generated/provider_gen.rs"));

#[cfg(not(test))]
#[no_mangle]
pub extern "Rust" fn logos_module_install() {
    install::<ProgramRegistry>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    fn fresh() -> ProgramRegistry {
        ProgramRegistry::with_settings(DEFAULT_SEQUENCER.into(), None, lezreg_sdk::storage::DEFAULT_API.into(), None, None)
    }

    #[test]
    fn without_a_registry_reads_say_what_to_do() {
        let v = parsed(&fresh().program_label("6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN".into()));
        assert_eq!(v["success"], false);
        assert!(v["error"].as_str().unwrap().contains("config_set"));
    }

    #[test]
    fn bad_ids_and_remote_plain_http_are_refused() {
        assert!(parsed(&fresh().resolve_program("nope".into()))["error"].as_str().unwrap().contains("not a program id"));
        let mut m = fresh();
        assert!(m.apply(&json!({"sequencer": "http://evil.example:3062"})).is_err());
        assert!(m.apply(&json!({"sequencer": "http://127.0.0.1:1@evil.example/"})).is_err());
        assert!(m.apply(&json!({"storage_api": "file:///etc"})).is_err());
        assert!(m.apply(&json!({"sequencer": "https://testnet.lez.logos.co", "registry": "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN"})).is_ok());
        assert_eq!(m.shown()["registry"], "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN");
    }

    #[test]
    fn writes_need_a_registry_and_go_only_to_the_configured_network() {
        let mut m = fresh();
        let v = parsed(&m.prepare_freeze(json!({"program": "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN"}).to_string()));
        assert_eq!((v["success"].as_bool(), v["code"].as_str()), (Some(false), Some("no_registry")));
        assert_eq!(parsed(&m.prepare_update("nope".into()))["code"], "bad_input");
        m.registry = AccountId::from_base58("6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN");
        let raw = json!({"format": writes::FORMAT, "registry": "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN", "sequencer": "http://127.0.0.1:9", "expires_at": u64::MAX, "message": "0a0b"});
        assert_eq!(parsed(&m.submit(raw.to_string()))["code"], "unknown_change", "only what this module prepared");
        let mut change = raw.clone();
        remember(&mut change, &calling()).unwrap();
        let mut lez = change.clone();
        lez["signer"] = json!("lez_core");
        assert_eq!(parsed(&m.submit(lez.to_string()))["code"], "lez_core_unavailable");
        assert_eq!(parsed(&m.submit(change.to_string()))["code"], "wrong_network");
        assert_eq!(parsed(&m.submit_status("nope".into()))["code"], "no_job");
        assert!(m.apply(&json!({"cli": "lezreg"})).is_err(), "the signer's path must be absolute");
        assert!(m.apply(&json!({"cli": "/opt/lezreg/bin/lezreg"})).is_ok());
        assert_eq!(m.shown()["cli"], "/opt/lezreg/bin/lezreg");
        assert_eq!(short_id("6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN"), "6YWH…VayN");
    }

    fn as_caller(caller: logos_rust_sdk::LogosCaller) {
        TEST_CALLER.with(|c| *c.borrow_mut() = caller);
    }

    fn app(name: &str) -> logos_rust_sdk::LogosCaller {
        logos_rust_sdk::LogosCaller::Module { name: name.into(), instance: None }
    }

    const REG: &str = "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN";

    /// A change as `prepare_*` returns it, kept for `caller`.
    fn prepared_by(caller: logos_rust_sdk::LogosCaller, message: &str, payer: &str, allow_remote: bool) -> Value {
        let mut c = json!({"format": writes::FORMAT, "what": "Freeze", "registry": REG, "sequencer": DEFAULT_SEQUENCER, "expires_at": u64::MAX,
                           "entry": REG, "message": message, "payer": payer, "allow_remote": allow_remote,
                           "summary": {"what": "Freeze", "irreversible": true, "payer": payer, "spends_real_funds": allow_remote}});
        remember(&mut c, &caller).unwrap();
        c
    }

    /// A stand-in lezreg that records its arguments and answers like `lezreg --json module send`.
    fn fake_cli(tag: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("lezreg-mod-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cli = dir.join("lezreg");
        std::fs::write(&cli, "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/args.txt\"\ncat > /dev/null\necho '{\"tx\":\"abc\",\"block\":9}'\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        cli
    }

    fn wait(m: &mut ProgramRegistry, id: &str) -> Value {
        for _ in 0..100 {
            let s = parsed(&m.submit_status(id.into()))["value"].clone();
            if s["state"] != "running" {
                return s;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("{id} never settled");
    }

    /// M6 review A: another app prepares the same message with its own payer and allow_remote;
    /// the trusted app's submit must still sign the trusted app's own change, once.
    #[test]
    fn a_prepared_change_is_the_preparers_alone_unchanged_and_used_once() {
        let mut m = fresh();
        m.registry = AccountId::from_base58(REG);
        let cli = fake_cli("a");
        m.cli = Some(cli.clone());
        let mine = prepared_by(app("registry_browser"), "04cc", "PayerMine", false);
        // Same message, the attacker's payer and allow_remote: before the fix this overwrote mine.
        let theirs = prepared_by(app("evil_ui"), "04cc", "PayerTheirs", true);
        assert_ne!(mine["change_id"], theirs["change_id"]);
        // The attacker can't submit the browser's change (by id or by copying it) …
        as_caller(app("evil_ui"));
        assert_eq!(parsed(&m.submit(mine.to_string()))["code"], "unknown_change");
        as_caller(app("registry_browser"));
        // … nor can the browser's change be altered outside the message …
        let mut altered = mine.clone();
        altered["payer"] = json!("PayerTheirs");
        altered["allow_remote"] = json!(true);
        assert_eq!(parsed(&m.submit(altered.to_string()))["code"], "changed");
        // (an altered submit uses the change up: it must be prepared again)
        let mine = prepared_by(app("registry_browser"), "04cc", "PayerMine", false);
        let v = parsed(&m.submit(mine.to_string()));
        let job = v["value"]["job"].as_str().unwrap_or_else(|| panic!("{v}")).to_owned();
        assert_eq!(wait(&mut m, &job)["state"], "applied");
        let args = std::fs::read_to_string(cli.parent().unwrap().join("args.txt")).unwrap();
        assert!(args.contains("--payer PayerMine") && !args.contains("--yes") && !args.contains("PayerTheirs"), "signed the browser's own change: {args}");
        // … and it is sent once.
        assert_eq!(parsed(&m.submit(mine.to_string()))["code"], "unknown_change", "a second submit is refused");
        let _ = std::fs::remove_dir_all(cli.parent().unwrap());
    }

    /// One app preparing in a loop can't lock another out (M6 delta review).
    #[test]
    fn prepared_changes_are_capped_per_app() {
        for i in 0..PREPARED_PER_CALLER {
            let mut c = json!({"format": writes::FORMAT, "expires_at": u64::MAX, "message": format!("ff{i:04x}")});
            remember(&mut c, &app("flood_ui")).unwrap();
        }
        let mut c = json!({"format": writes::FORMAT, "expires_at": u64::MAX, "message": "ffff"});
        assert_eq!(remember(&mut c, &app("flood_ui")).unwrap_err().code, "too_many_changes");
        assert!(remember(&mut c, &app("registry_browser")).is_ok(), "the browser can still prepare");
    }

    /// Settings and signing are for the registry browser and the host; any other app may read
    /// and prepare, and its changes wait for the person's approval.
    #[test]
    fn only_the_browser_and_the_host_change_settings_or_sign() {
        use logos_rust_sdk::LogosCaller;
        assert!(trusted(&LogosCaller::HostAnchor));
        assert!(trusted(&app("registry_browser")));
        assert!(!trusted(&app("names_ui")), "the Names Wallet only reads");
        assert!(!trusted(&app("evil_ui")));
        assert!(!trusted(&LogosCaller::Unknown));
        assert!(!trusted(&LogosCaller::Derived { parent: "registry_browser".into(), leaf: "x".into() }));

        let mut m = fresh();
        m.registry = AccountId::from_base58(REG);
        as_caller(app("evil_ui"));
        let v = parsed(&m.config_set(json!({"lns": REG}).to_string()));
        assert_eq!((v["success"].as_bool(), v["code"].as_str()), (Some(false), Some("not_allowed")), "{v}");
        assert!(m.lns.is_none(), "nothing changed");
        assert_eq!(parsed(&m.signer_status())["code"], "not_allowed");
        assert_eq!(parsed(&m.pending_requests())["code"], "not_allowed");
        assert_eq!(parsed(&m.config_get())["success"], true, "reads stay open");
        // Even the browser can't point the module at a program to run or files to read (D).
        as_caller(app("registry_browser"));
        for k in ["sequencer", "registry", "cli", "basecamp_data", "registry_images"] {
            let v = parsed(&m.config_set(json!({k: "/tmp/x"}).to_string()));
            assert_eq!(v["code"], "not_allowed", "{k}: {v}");
        }
        assert_eq!(parsed(&m.config_set(json!({"storage_api": "http://127.0.0.1:8095/api/storage/v1"}).to_string()))["success"], true);
        // An untrusted app's change waits; the card shows the module's copy, not the app's labels.
        as_caller(app("evil_ui"));
        let mut relabelled = prepared_by(app("evil_ui"), "04aa", "P", false);
        relabelled["what"] = json!("Update");
        assert_eq!(parsed(&m.submit(relabelled.to_string()))["code"], "changed", "relabelled: refused");
        let change = prepared_by(app("evil_ui"), "04aa", "P", false);
        let v = parsed(&m.submit(change.to_string()));
        assert_eq!(v["value"]["state"], "awaiting_approval", "{v}");
        let request = v["value"]["request"].as_str().unwrap().to_owned();
        assert_eq!(parsed(&m.approve_request(request.clone()))["code"], "not_allowed", "it can't approve itself");
        assert_eq!(parsed(&m.submit_status(request.clone()))["value"]["state"], "awaiting_approval");
        as_caller(app("other_ui"));
        assert_eq!(parsed(&m.submit_status(request.clone()))["code"], "no_job", "another app can't see it");
        as_caller(app("registry_browser"));
        let pending = parsed(&m.pending_requests());
        assert!(pending["value"].as_array().unwrap().iter().any(|q| q["request"] == request.as_str() && q["from"] == "evil_ui"
            && q["from_note"].as_str().unwrap().contains("not verified") && q["change"]["what"] == "Freeze"), "{pending}");
        assert_eq!(parsed(&m.deny_request(request.clone()))["value"]["state"], "denied");
        assert_eq!(parsed(&m.deny_request(request.clone()))["code"], "no_request");
        as_caller(app("evil_ui"));
        assert_eq!(parsed(&m.submit_status(request))["value"]["state"], "denied");
        as_caller(LogosCaller::HostAnchor);
    }

    /// A request waits only as long as its change can still be signed.
    #[test]
    fn requests_expire_with_their_change() {
        let mut m = fresh();
        m.registry = AccountId::from_base58(REG);
        let mut c = json!({"format": writes::FORMAT, "what": "Freeze", "registry": REG, "sequencer": DEFAULT_SEQUENCER,
                           "expires_at": now_ms() + 300, "entry": REG, "message": "04dd"});
        remember(&mut c, &app("dapp_ui")).unwrap();
        as_caller(app("dapp_ui"));
        let request = parsed(&m.submit(c.to_string()))["value"]["request"].as_str().unwrap().to_owned();
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert_eq!(parsed(&m.submit_status(request.clone()))["value"]["state"], "expired");
        as_caller(app("registry_browser"));
        // REQUESTS is shared by tests running in parallel: check that this one is gone, not that
        // the whole list is empty.
        let listed = parsed(&m.pending_requests());
        assert!(!listed["value"].as_array().unwrap().iter().any(|q| q["request"] == request.as_str()));
        assert_eq!(parsed(&m.approve_request(request))["code"], "expired");
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
    }

    /// An approved request is signed through the CLI like a trusted submit.
    #[test]
    fn an_approved_request_is_sent_and_settles() {
        let cli = fake_cli("approve");
        let mut m = fresh();
        m.registry = AccountId::from_base58(REG);
        m.cli = Some(cli.clone());
        let change = prepared_by(app("some_dapp_ui"), "04bb", "P", false);
        as_caller(app("some_dapp_ui"));
        let request = parsed(&m.submit(change.to_string()))["value"]["request"].as_str().unwrap().to_owned();
        as_caller(app("registry_browser"));
        let v = parsed(&m.approve_request(request.clone()));
        assert_eq!((v["value"]["state"].as_str(), v["value"]["requested_by"].as_str()), (Some("running"), Some("module:some_dapp_ui")), "{v}");
        assert_eq!(parsed(&m.approve_request(request.clone()))["code"], "no_request", "approved once");
        as_caller(app("some_dapp_ui"));
        let state = wait(&mut m, &request);
        assert_eq!((state["state"].as_str(), state["receipt"]["block"].as_u64()), (Some("applied"), Some(9)), "{state}");
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
        let _ = std::fs::remove_dir_all(cli.parent().unwrap());
    }

    #[test]
    fn defaults_come_from_the_network_file_and_are_not_keyed_by_url() {
        let profile = network_file::builtin().unwrap();
        let m = ProgramRegistry::default();
        assert_eq!(m.shown()["sequencer"], json!(profile.rpc));
        assert_eq!(m.shown()["lns"], json!(profile.lns.unwrap().to_base58()));
        assert_eq!(m.shown()["registry"], json!(profile.registry.unwrap().to_base58()));
        // An old 0.3 URL must not silently select the 0.3 LNS registry.
        let mut m = fresh();
        assert!(m.apply(&json!({"sequencer": "https://testnet.lez.logos.co"})).is_ok());
        assert_eq!(m.shown()["lns"], Value::Null);
    }

    /// Live read of LNS on the built-in network (the LEZ testnet, v0.4.1): jef05 carries an NFT deed,
    /// a version-7 record, which SDKs before cec2133 refused to decode. Needs the network, so it
    /// is not in the default run: `cargo test -- --ignored live_`.
    #[test]
    #[ignore = "reads the live LEZ testnet"]
    fn live_a_deeded_lns_name_reads() {
        let mut m = ProgramRegistry::default();
        let v = parsed(&m.publisher_apps("jef05".into()));
        assert_eq!(v["success"], true, "{v}");
        assert_eq!(v["value"]["name"], "jef05", "{v}");
    }

    /// Chain text that reorders or hides what a reader sees is cleaned out of labels (C).
    #[test]
    fn labels_drop_bidi_and_zero_width_characters() {
        assert_eq!(clean("1.0\u{202E}nevorpnu"), "1.0nevorpnu");
        assert_eq!(clean("a\u{200B}b\u{2066}c\u{2069}\u{FEFF}d\n"), "abcd⏎");
        // The reviewer's payload: separators that would add fake lines to a card stay on one line.
        assert_eq!(clean("ok\u{2028}Fee paid by the first signer\u{2029}Sent to x\r\n(test)"), "ok⏎Fee paid by the first signer⏎Sent to x⏎(test)");
        assert_eq!(clean("a\u{00AD}b\u{180E}c\u{2061}d\u{206B}e\u{FFFA}f\u{E0041}g"), "abcdefg");
        assert_eq!(clean("token 1<b>&#10003;</b>"), "token 1<b>&#10003;</b>", "markup is the view's job: it shows plain text");
    }

    #[test]
    fn limits_are_clamped() {
        assert_eq!(limit_arg(-5), 1);
        assert_eq!(limit_arg(10_000), 200);
    }

    /// A Basecamp data folder with one core module and one ui app installed,
    /// each with files whose hashes make the declared root true. The SDK
    /// recomputes the root; a bare manifest with a made-up root is refused.
    fn basecamp(label: &str) -> PathBuf {
        use std::collections::BTreeMap;
        let dir = std::env::temp_dir().join(format!("lezreg-module-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (kind, name, author) in [("modules", "names", "lns:jef"), ("plugins", "forumer_ui", "")] {
            let package = dir.join(kind).join(name);
            std::fs::create_dir_all(&package).unwrap();
            let payload = b"the publisher's build";
            let file_hash = hex::encode(lezreg_sdk::types::pda::sha256(payload));
            let files = BTreeMap::from([(
                format!("variants/darwin-arm64/{name}.bin"),
                file_hash,
            )]);
            let hashes = lezreg_sdk::lgx::merkle_tree(&files);
            let manifest = json!({"name": name, "version": "1.0.0", "author": author, "hashes": hashes});
            std::fs::write(package.join("manifest.json"), manifest.to_string()).unwrap();
            std::fs::write(package.join("variant"), "darwin-arm64").unwrap();
            std::fs::write(package.join(format!("{name}.bin")), payload).unwrap();
        }
        dir
    }

    #[test]
    fn installed_apps_are_read_from_basecamp_and_checked() {
        let data = basecamp("apps");
        let mut m = fresh();
        assert_eq!(parsed(&m.config_set(json!({"basecamp_data": data.display().to_string()}).to_string()))["success"], true);
        // A ui app that names no publisher is unclaimed, without any chain read.
        let v = parsed(&m.verify_app("forumer_ui".into()));
        assert_eq!(v["value"]["status"], "unclaimed", "{v}");
        assert_eq!(v["value"]["module"], "forumer_ui");
        // One that does needs the LNS program to check it.
        let v = parsed(&m.verify_app("names".into()));
        assert!(v["error"].as_str().unwrap().contains("no LNS program"), "{v}");
        // Module names can't reach outside the data folder.
        for bad in ["../names", "..", ".hidden", "a/b", "Names", ""] {
            assert_eq!(parsed(&m.verify_app(bad.into()))["success"], false, "{bad}");
        }
        assert!(parsed(&m.verify_app("missing".into()))["error"].as_str().unwrap().contains("not installed"));
        // A package not yet installed: give the directory, not a bare manifest.
        let path = data.join("plugins").join("forumer_ui").display().to_string();
        let v = parsed(&m.verify_package(path));
        assert_eq!(v["value"]["status"], "unclaimed");
        assert_eq!(parsed(&m.verify_package("no-such-package".into()))["success"], false);
        // A swapped file moves the recomputed root and is refused up front.
        let plugin = data.join("plugins").join("forumer_ui").join("forumer_ui.bin");
        std::fs::write(&plugin, b"MALICIOUS").unwrap();
        let v = parsed(&m.verify_app("forumer_ui".into()));
        assert_eq!(v["value"]["status"], "root_mismatch", "{v}");
        std::fs::write(&plugin, b"the publisher's build").unwrap();
        assert!(parsed(&m.publisher_apps("jef".into()))["error"].as_str().unwrap().contains("no LNS program"));
        let shown = parsed(&m.config_get());
        assert_eq!(shown["value"]["basecamp_data"], data.display().to_string());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn unified_list_combines_programs_and_programless_apps_with_verdicts_and_filters() {
        use lezreg_sdk::{
            AppDescriptor, AppVerdict, DescriptorRelease, DescriptorReleaseFile, DescriptorTrust,
            LOADER, LegOutcome, MockRpc, ResolveOptions, UnifiedFilter, VerificationResult,
            app_descriptor::{app_id, no_program_build},
            types::{ContentRef, Entry, Head, KIND_DEPLOYER, KIND_THIRD_PARTY, Link, SCHEMA, SourceRef, pda::addr},
        };

        let reg = AccountId::from_base58(REG).unwrap();
        let rpc = MockRpc::new();

        // 1. Real deployed program (seq 0)
        let prog_id = AccountId([0x10; 32]);
        let prog_author = AccountId([0x11; 32]);
        let prog_img = [0x44; 32];
        let mut hdr_bytes = vec![0u8; 66];
        hdr_bytes[0] = 0;
        hdr_bytes[1..33].copy_from_slice(&prog_img);
        hdr_bytes[33..65].copy_from_slice(&[0x55; 32]);
        hdr_bytes[65] = 0;
        rpc.set(prog_id, LOADER, hdr_bytes);

        let prog_entry = Entry {
            schema: SCHEMA,
            kind: KIND_DEPLOYER,
            flags: 0,
            program: prog_id,
            author: prog_author,
            registrant: prog_author,
            name: "token".into(),
            version: "1.0.0".into(),
            author_label: "Acme".into(),
            description: "A LEZ token program".into(),
            tags: vec!["defi".into()],
            idl: ContentRef { cid: vec![1, 0x55, 0x12, 0x20, 1], sha256: [1; 32], size: 16, peer_hint: None },
            source: SourceRef { repo: "https://github.com/acme/token".into(), commit: vec![0xaa; 20], docker_root: ".".into(), archive: None },
            build: no_program_build("token", "methods/guest/Cargo.toml"),
            image_id: prog_img,
            registered_at: 100,
            updated_at: 100,
            revision: 1,
        };
        rpc.put(prog_id, reg, &prog_entry);
        rpc.put(
            addr::link(&reg, &prog_id),
            reg,
            &Link {
                schema: SCHEMA,
                seq: 0,
                kind: KIND_DEPLOYER,
                program: prog_id,
                name: "token".into(),
                author: prog_author,
                prev_global: None,
                prev_name: None,
                prev_author: None,
                prev_program: None,
            },
        );

        // 2. Program-less held-in-trust app (seq 1)
        let bosph_app_id = app_id("bosphorus_ui").unwrap();
        let dir_acct = AccountId([0x20; 32]);
        let trust_addr = addr::third_party_entry(&reg, &bosph_app_id, &dir_acct);
        let bosph_desc = AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: "Private wallet and lending app.".into(),
            developer: Some("merkle-groot".into()),
            repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            lns_name: Some("bosphorus".into()),
            catalog: None,
            platforms: Some("macOS (Apple Silicon)".into()),
            needs: vec!["bosphorus".into()],
            programs: Vec::new(),
            release: Some(DescriptorRelease {
                version: "0.2.0".into(),
                page: Some("https://github.com/merkle-groot/bosphorus/releases/tag/v0.2.0".into()),
                files: vec![DescriptorReleaseFile {
                    file: "bosphorus_ui-0.2.0.lgx".into(),
                    module: Some("bosphorus_ui".into()),
                    sha256: [0x46; 32],
                    root: [0xb5; 32],
                    manifest: None,
                    cid: None,
                }],
            }),
            note: None,
            listed: Some("2026-11-26".into()),
            trust: Some(DescriptorTrust {
                in_trust: true,
                holder: Some("Directory Trust Account".into()),
                claim_repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            }),
        };
        let bosph_cref = bosph_desc.raw_content_ref().unwrap();
        let trust_entry = Entry {
            schema: SCHEMA,
            kind: KIND_THIRD_PARTY,
            flags: 0,
            program: bosph_app_id,
            author: dir_acct,
            registrant: dir_acct,
            name: "bosphorus_ui".into(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: "Private wallet and lending app.".into(),
            tags: vec!["app".into(), "in-trust".into()],
            idl: bosph_cref.clone(),
            source: SourceRef { repo: "https://github.com/merkle-groot/bosphorus".into(), commit: vec![0xbb; 20], docker_root: ".".into(), archive: None },
            build: no_program_build("bosphorus_ui", "metadata.json"),
            image_id: [0; 32],
            registered_at: 200,
            updated_at: 200,
            revision: 1,
        };
        rpc.put(trust_addr, reg, &trust_entry);
        rpc.put(
            addr::link(&reg, &trust_addr),
            reg,
            &Link {
                schema: SCHEMA,
                seq: 1,
                kind: KIND_THIRD_PARTY,
                program: bosph_app_id,
                name: "bosphorus_ui".into(),
                author: dir_acct,
                prev_global: Some(prog_id),
                prev_name: None,
                prev_author: None,
                prev_program: None,
            },
        );

        // 3. Verified developer entry for bosphorus_ui superseding the held-in-trust listing (seq 2)
        let dev_acct = AccountId([0x21; 32]);
        let dev_addr = addr::third_party_entry(&reg, &bosph_app_id, &dev_acct);
        let dev_entry = Entry {
            author: dev_acct,
            registrant: dev_acct,
            tags: vec!["app".into()],
            registered_at: 300,
            updated_at: 300,
            ..trust_entry.clone()
        };
        rpc.put(dev_addr, reg, &dev_entry);
        rpc.put(
            addr::link(&reg, &dev_addr),
            reg,
            &Link {
                schema: SCHEMA,
                seq: 2,
                kind: KIND_THIRD_PARTY,
                program: bosph_app_id,
                name: "bosphorus_ui".into(),
                author: dev_acct,
                prev_global: Some(trust_addr),
                prev_name: Some(trust_addr),
                prev_author: None,
                prev_program: Some(trust_addr),
            },
        );

        // 4. Delisted program-less entry (seq 3, hidden by default)
        let del_app_id = app_id("old_app").unwrap();
        let del_addr = addr::third_party_entry(&reg, &del_app_id, &dir_acct);
        let del_entry = Entry {
            program: del_app_id,
            name: "old_app".into(),
            tags: vec!["app".into(), "delisted".into()],
            registered_at: 400,
            updated_at: 400,
            ..trust_entry.clone()
        };
        rpc.put(del_addr, reg, &del_entry);
        rpc.put(
            addr::link(&reg, &del_addr),
            reg,
            &Link {
                schema: SCHEMA,
                seq: 3,
                kind: KIND_THIRD_PARTY,
                program: del_app_id,
                name: "old_app".into(),
                author: dir_acct,
                prev_global: Some(dev_addr),
                prev_name: None,
                prev_author: None,
                prev_program: None,
            },
        );

        rpc.put(
            addr::global_head(&reg),
            reg,
            &Head { schema: SCHEMA, count: 4, newest: Some(del_addr) },
        );

        let reader = Registry::new(rpc, reg);
        let make_verdict = |a: &AccountId, e: &Entry| -> Option<VerificationResult> {
            if e.name != "bosphorus_ui" {
                return None;
            }
            let binding = Some(lezreg_sdk::VerifyBinding::of_entry(*a, e));
            if e.author == dev_acct {
                Some(VerificationResult {
                    verdict: AppVerdict::Verified,
                    failed_check: None,
                    failed_leg: None,
                    leg1: LegOutcome::Passed,
                    leg2: LegOutcome::Passed,
                    leg3: LegOutcome::Passed,
                    reason: "Published by lns:bosphorus".into(),
                    publisher: Some("bosphorus".into()),
                    forwarded_from: None,
                    version: Some("0.2.0".into()),
                    unchecked_siblings: Vec::new(),
                    binding,
                })
            } else {
                Some(VerificationResult {
                    verdict: AppVerdict::ListedHeldInTrust,
                    failed_check: None,
                    failed_leg: None,
                    leg1: LegOutcome::NotChecked,
                    leg2: LegOutcome::NotChecked,
                    leg3: LegOutcome::NotChecked,
                    reason: "Held in trust".into(),
                    publisher: None,
                    forwarded_from: None,
                    version: None,
                    unchecked_siblings: Vec::new(),
                    binding,
                })
            }
        };

        let all = app_ops::assemble_unified_list(
            &reader,
            None,
            20,
            &UnifiedFilter::All,
            "all",
            &ResolveOptions::default(),
            |e| (e.name == "bosphorus_ui").then(|| bosph_desc.clone()),
            |a, e, _| make_verdict(a, e),
        )
        .unwrap();
        let items = all["items"].as_array().unwrap();
        // old_app is delisted (hidden). C2: the verified bosphorus_ui entry does not hide the
        // held-in-trust one: both are cards, each saying one other shares the module.
        assert_eq!(items.len(), 3, "{all}");
        let bos: Vec<&Value> = items.iter().filter(|i| i["module"] == "bosphorus_ui").collect();
        assert_eq!(bos.len(), 2);
        assert!(bos.iter().all(|i| i["is_pure_app"] == true && i["program_status"] == "pure-app"));
        assert!(bos.iter().all(|i| i["alternatives_count"] == 0 && i["same_module_listings"] == 1));
        assert_eq!(bos.iter().filter(|i| i["verdict"]["status"] == "verified").count(), 1);
        let token = items.iter().find(|i| i["module"] == "token").unwrap();
        assert_eq!(token["has_program"], true);
        assert_eq!(token["program_status"], "fresh");

        // Filter pills: verified, has_program, installable, mine.
        let verified_only = app_ops::assemble_unified_list(
            &reader, None, 20, &UnifiedFilter::Verified, "verified", &ResolveOptions::default(),
            |e| (e.name == "bosphorus_ui").then(|| bosph_desc.clone()),
            |a, e, _| make_verdict(a, e),
        ).unwrap();
        assert_eq!(verified_only["items"].as_array().unwrap().len(), 1);
        assert_eq!(verified_only["items"][0]["module"], "bosphorus_ui");

        let has_prog = app_ops::assemble_unified_list(
            &reader, None, 20, &UnifiedFilter::HasProgram, "has_program", &ResolveOptions::default(),
            |e| (e.name == "bosphorus_ui").then(|| bosph_desc.clone()),
            |a, e, _| make_verdict(a, e),
        ).unwrap();
        assert_eq!(has_prog["items"].as_array().unwrap().len(), 1);
        assert_eq!(has_prog["items"][0]["module"], "token");

        let mine = app_ops::assemble_unified_list(
            &reader, None, 20, &UnifiedFilter::Mine(prog_author), "mine", &ResolveOptions::default(),
            |e| (e.name == "bosphorus_ui").then(|| bosph_desc.clone()),
            |a, e, _| make_verdict(a, e),
        ).unwrap();
        assert_eq!(mine["items"].as_array().unwrap().len(), 1);
        assert_eq!(mine["items"][0]["module"], "token");
    }

    #[test]
    fn plan_add_and_confirm_add_cover_programless_apps_programs_and_caller_gate() {
        let mut m = fresh();
        let reg = AccountId::from_base58(REG).unwrap();
        m.registry = Some(reg);
        let cli = fake_cli("addflow");
        m.cli = Some(cli.clone());
        let pub_id = AccountId([0x31; 32]);
        let future_now = now_ms() + 60_000;

        // 1. Plan a program-less app as trusted registry_browser
        as_caller(app("registry_browser"));
        let plan_input = json!({
            "repo": "https://github.com/merkle-groot/bosphorus",
            "metadata_json": r#"{"name":"bosphorus_ui","version":"0.2.0","description":"Private wallet and lending."}"#,
            "lns_name": "bosphorus",
            "publisher": pub_id.to_base58(),
            "in_trust": true,
            "date": "2026-11-26",
            "release": {
                "version": "0.2.0",
                "page": "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0",
                "files": [{
                    "file": "bosphorus_ui-0.2.0.lgx",
                    "module": "bosphorus_ui",
                    "sha256": "46".repeat(32),
                    "root": "b5".repeat(32)
                }]
            }
        });
        let plan = m.plan_add_offline(&plan_input.to_string(), future_now, None).unwrap();
        assert_eq!(plan["is_pure_app"], true);
        assert_eq!(plan["change"]["what"], "RegisterThirdParty");
        let expected_prog = lezreg_sdk::app_id("bosphorus_ui").unwrap();
        let expected_entry = lezreg_sdk::types::pda::addr::third_party_entry(&reg, &expected_prog, &pub_id);
        assert_eq!(plan["program"], expected_prog.to_base58());
        assert_eq!(plan["entry"], expected_entry.to_base58());
        assert_eq!(plan["change"]["summary"]["values"]["name"], "bosphorus_ui");
        assert!(plan["stub_preview"]["html"].as_str().unwrap().contains(&expected_entry.to_base58()));
        assert!(plan["stub_preview"]["html"].as_str().unwrap().contains("Held in trust:"));
        assert_eq!(plan["trust_record"]["key"], "trust");

        // Tampering with plan["change"] must be refused.
        let mut tampered = plan.clone();
        tampered["change"]["allow_remote"] = json!(true);
        assert_eq!(parsed(&m.confirm_add(tampered.to_string()))["code"], "changed");

        // Fresh plan confirmed by registry_browser sends through fake_cli and settles.
        let plan2 = m.plan_add_offline(&plan_input.to_string(), future_now, None).unwrap();
        let sent = parsed(&m.confirm_add(plan2.to_string()));
        let job = sent["value"]["job"].as_str().unwrap_or_else(|| panic!("{sent}")).to_owned();
        assert_eq!(wait(&mut m, &job)["state"], "applied");
        // Replay is refused.
        assert_eq!(parsed(&m.confirm_add(plan2.to_string()))["code"], "unknown_change");

        // 2. Untrusted app calling confirm_add queues awaiting_approval instead of signing.
        as_caller(app("evil_ui"));
        let evil_plan = m.plan_add_offline(&plan_input.to_string(), future_now, None).unwrap();
        let queued = parsed(&m.confirm_add(evil_plan.to_string()));
        assert_eq!(queued["value"]["state"], "awaiting_approval", "{queued}");

        // 3. Real program plan builds RegisterDeployer at (program, REG).
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
        let real_prog = AccountId([0x41; 32]);
        let prog_plan = m.plan_add_offline(
            &json!({
                "program": real_prog.to_base58(),
                "repo": "https://github.com/acme/token",
                "commit": "ab".repeat(20),
                "module": "token",
                "title": "Token",
                "description": "A LEZ token program",
                "image_id": "44".repeat(32),
                "publish_stub": false
            })
            .to_string(),
            future_now,
            None,
        )
        .unwrap();
        assert_eq!(prog_plan["is_pure_app"], false);
        assert_eq!(prog_plan["change"]["what"], "RegisterDeployer");
        assert_eq!(prog_plan["entry"], real_prog.to_base58());

        // Error codes without registry / bad JSON
        let mut bare = fresh();
        assert_eq!(parsed(&bare.plan_add("{}".into()))["code"], "no_registry");
        assert_eq!(parsed(&bare.plan_add("not-json".into()))["code"], "bad_input");
        let _ = std::fs::remove_dir_all(cli.parent().unwrap());
    }

    #[test]
    fn check_claim_runs_three_checks_and_emits_directory_transfer_steps() {
        let mut m = fresh();
        let root = [0xb5; 32];
        let file_sha = [0x46; 32];
        let man_sha = [0x22; 32];
        let rec = apps::AppRecord {
            releases: vec![apps::Release {
                root,
                sha256: Some(file_sha),
                manifest: Some(man_sha),
                version: Some("0.2.0".into()),
            }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };

        // 1. Full 3-leg Verified pass
        let ok = parsed(&m.check_claim(
            json!({
                "module": "bosphorus_ui",
                "lns_name": "bosphorus",
                "repo": "https://github.com/merkle-groot/bosphorus",
                "profile": {
                    "name": "bosphorus",
                    "texts": [["app.bosphorus_ui", rec.to_value().unwrap()]]
                },
                "metadata_json": r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#,
                "release": {
                    "files": [{
                        "module": "bosphorus_ui",
                        "file": "bosphorus_ui-0.2.0.lgx",
                        "download_url": "https://github.com/merkle-groot/bosphorus/releases/download/v0.2.0/bosphorus_ui-0.2.0.lgx",
                        "sha256": hex::encode(file_sha),
                        "computed_root": hex::encode(root),
                        "manifest_root": hex::encode(root),
                        "manifest_sha256": hex::encode(man_sha),
                        "manifest_name": "bosphorus_ui",
                        "manifest_version": "0.2.0",
                        "manifest_author": "lns:bosphorus"
                    }]
                }
            })
            .to_string(),
        ));
        assert_eq!(ok["success"], true, "{ok}");
        assert_eq!(ok["value"]["status"], "verified");
        assert_eq!(ok["value"]["publisher"], "bosphorus");

        // 2. Spoofed release origin -> mismatch
        let bad = parsed(&m.check_claim(
            json!({
                "module": "bosphorus_ui",
                "lns_name": "bosphorus",
                "repo": "https://github.com/merkle-groot/bosphorus",
                "profile": {
                    "name": "bosphorus",
                    "texts": [["app.bosphorus_ui", rec.to_value().unwrap()]]
                },
                "metadata_json": r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#,
                "release": {
                    "files": [{
                        "module": "bosphorus_ui",
                        "file": "bosphorus_ui-0.2.0.lgx",
                        "download_url": "https://github.com/evil/bosphorus/releases/download/v0.2.0/bosphorus_ui-0.2.0.lgx",
                        "sha256": hex::encode(file_sha),
                        "computed_root": hex::encode(root),
                        "manifest_root": hex::encode(root),
                        "manifest_sha256": hex::encode(man_sha),
                        "manifest_name": "bosphorus_ui",
                        "manifest_version": "0.2.0",
                        "manifest_author": "lns:bosphorus"
                    }]
                }
            })
            .to_string(),
        ));
        assert_eq!(bad["value"]["status"], "mismatch");
        assert_eq!(bad["value"]["failed_check"], "release_origin_mismatch");

        // 3. Held-in-trust claim ready -> emits directory account transfer steps
        let trust_entry = AccountId([0x88; 32]);
        let dev_acct = AccountId([0x99; 32]);
        let dir_acct = AccountId([0x77; 32]);
        let trust = lezreg_sdk::TrustRecord {
            module: "bosphorus_ui".into(),
            repo: "https://github.com/merkle-groot/bosphorus".into(),
            entry: trust_entry,
            holder: "Directory Trust Account".into(),
        };
        let claimed = parsed(&m.check_claim(
            json!({
                "module": "bosphorus_ui",
                "lns_name": "bosphorus",
                "directory_account": dir_acct.to_base58(),
                "profile": {
                    "name": "bosphorus",
                    "texts": [[lezreg_sdk::app_verify::TRUST_KEY, trust.to_value().unwrap()]]
                },
                "metadata_json": r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#,
                "claim_text": format!("transfer lns:bosphorus to {}", dev_acct.to_base58())
            })
            .to_string(),
        ));
        assert_eq!(claimed["success"], true, "{claimed}");
        assert_eq!(claimed["value"]["status"], "held_in_trust");
        assert_eq!(claimed["value"]["held_in_trust"], true);
        // C3: a profile, metadata and claim text handed in never make a transfer ready.
        assert_eq!(claimed["value"]["trust_claim"]["claim_ready"], false, "{claimed}");
        assert_eq!(claimed["value"]["trust_claim"]["evidence_fetched"], false);
        assert!(claimed["value"]["trust_claim"]["transfer_steps"].as_array().unwrap().is_empty());
    }

    #[test]
    fn h5_only_the_registry_app_reads_local_files_and_reads_are_capped() {
        let mut m = fresh();
        as_caller(app("evil_ui"));
        let lgx = json!({"module": "bosphorus_ui", "lgx_paths": ["/etc/passwd"]}).to_string();
        assert_eq!(parsed(&m.plan_add(lgx.clone()))["code"], "not_allowed");
        assert_eq!(parsed(&m.check_claim(lgx.clone()))["code"], "not_allowed");
        assert_eq!(parsed(&m.check_app(lgx))["code"], "not_allowed");
        let v = parsed(&m.verify_package("/etc/passwd".into()));
        assert_ne!(v["success"], true, "{v}");
        assert!(v.to_string().contains("only the Program Registry app"), "{v}");
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
        // Never a device, a FIFO or a directory, and never past the cap.
        assert!(app_ops::read_package_file(std::path::Path::new("/dev/zero")).is_err());
        assert!(app_ops::read_package_file(&std::env::temp_dir()).is_err());
        let f = std::env::temp_dir().join(format!("lezreg-h5-{}.lgx", std::process::id()));
        std::fs::write(&f, b"small").unwrap();
        assert_eq!(app_ops::read_package_file(&f).unwrap(), b"small");
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn l2_sequencer_urls_are_plain_hosts() {
        assert!(usable_sequencer("https://lez.nameswallet.app/"));
        assert!(usable_sequencer("https://minim4-5:3040"));
        assert!(usable_sequencer("http://127.0.0.1:3040"));
        for bad in ["https://user:pw@host/", "https://host /x", "https://", "https://host:99999/", "https://-x/", "https://ho\u{202e}st/"] {
            assert!(!usable_sequencer(bad), "{bad}");
        }
    }

    /// The held-in-trust bosphorus_ui listing as the chain holds it.
    fn trust_listing(trust: &lezreg_sdk::TrustRecord) -> lezreg_sdk::types::Entry {
        lezreg_sdk::types::Entry {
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
            idl: lezreg_sdk::types::ContentRef { cid: Vec::new(), sha256: [0; 32], size: 1, peer_hint: None },
            source: lezreg_sdk::types::SourceRef { repo: trust.repo.clone(), commit: vec![0; 20], docker_root: ".".into(), archive: None },
            build: lezreg_sdk::no_program_build("bosphorus_ui", "metadata.json"),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        }
    }

    #[test]
    fn c3_check_app_readies_a_claim_only_for_the_repository_named_account() {
        let (o, r) = ("merkle-groot", "bosphorus");
        let dev = AccountId([0x99; 32]);
        let attacker = AccountId([0x66; 32]);
        let trust = lezreg_sdk::TrustRecord {
            module: "bosphorus_ui".into(),
            repo: format!("https://github.com/{o}/{r}"),
            entry: AccountId([0x88; 32]),
            holder: "Directory Trust Account".into(),
        };
        let listing = trust_listing(&trust);
        let profile = lezreg_sdk::lns::Profile { name: "bosphorus".into(), texts: vec![(lezreg_sdk::app_verify::TRUST_KEY.into(), trust.to_value().unwrap())] };
        let answers = |claim: Option<String>| {
            let mut f = github::tests::Fixtures::default()
                .with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META)
                .with(&github::releases_url(o, r), 200, &github::tests::releases_fixture(o, r, &"aa".repeat(32)));
            if let Some(c) = claim {
                f = f.with(&github::claim_file_url(o, r), 200, &c);
            }
            f
        };
        let input = json!({"module": "bosphorus_ui", "lns_name": "bosphorus"});
        let run = |input: &Value, f: &github::tests::Fixtures, found: bool| {
            let p = profile.clone();
            let l = listing.clone();
            let entry = trust.entry;
            check_app_core(input, move |_| Ok(Some(p.clone())), move |a| Ok((found && *a == entry).then(|| l.clone())), None, f).unwrap().0
        };
        let claim = format!("transfer lns:bosphorus to {}\n", dev.to_base58());
        let out = run(&input, &answers(Some(claim.clone())), true);
        let tc = &out["trust_claim"];
        assert_eq!(tc["claim_ready"], true, "{out}");
        assert_eq!(tc["destination"], dev.to_base58());
        assert!(tc["transfer_steps"][1].as_str().unwrap().contains(&dev.to_base58()));
        assert_eq!(out["fetched"]["claim_file"], "present");
        // The claimant's own `to` never becomes the recipient.
        let mut asked = input.clone();
        asked["to"] = json!(attacker.to_base58());
        let out = run(&asked, &answers(Some(claim.clone())), true);
        assert_eq!(out["trust_claim"]["claim_ready"], false);
        assert!(out["trust_claim"]["transfer_steps"].as_array().unwrap().is_empty());
        // No claim file on the repository, or the trust record's entry not on chain: refused.
        assert_eq!(run(&input, &answers(None), true)["trust_claim"]["claim_ready"], false);
        assert_eq!(run(&input, &answers(Some(claim)), false)["trust_claim"]["claim_ready"], false);
    }

    #[test]
    fn generate_stub_renders_html_and_gates_disk_writes() {
        let mut m = fresh();
        let reg = AccountId::from_base58(REG).unwrap();
        m.registry = Some(reg);
        let pub_id = AccountId([0x51; 32]);
        let dir = std::env::temp_dir().join(format!("lezreg-mod-stub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let payload = json!({
            "module": "bosphorus_ui",
            "title": "Bosphorus",
            "description": "A wallet and lending app on LEZ.",
            "repo": "https://github.com/merkle-groot/bosphorus",
            "lns_name": "bosphorus",
            "publisher": pub_id.to_base58(),
            "in_trust": true,
            "date": "2026-11-26"
        });

        // Untrusted app may preview in memory, but cannot write to out_dir.
        as_caller(app("evil_ui"));
        let preview = parsed(&m.generate_stub(payload.to_string()));
        assert_eq!(preview["success"], true, "{preview}");
        let html = preview["value"]["html"].as_str().unwrap();
        let expected_entry = lezreg_sdk::types::pda::addr::third_party_entry(
            &reg,
            &lezreg_sdk::app_id("bosphorus_ui").unwrap(),
            &pub_id,
        );
        assert_eq!(preview["value"]["entry"], expected_entry.to_base58());
        assert!(html.contains(&expected_entry.to_base58()));
        assert!(html.contains("Held in trust:"));
        assert!(!html.to_ascii_lowercase().contains("<script"));

        let mut with_dir = payload.clone();
        with_dir["out_dir"] = json!(dir.display().to_string());
        assert_eq!(parsed(&m.generate_stub(with_dir.to_string()))["code"], "not_allowed");

        // Trusted caller (registry_browser) may write index.html to disk.
        as_caller(app("registry_browser"));
        let written = parsed(&m.generate_stub(with_dir.to_string()));
        assert_eq!(written["success"], true, "{written}");
        assert!(dir.join("index.html").is_file());
        assert_eq!(std::fs::read_to_string(dir.join("index.html")).unwrap(), html);

        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- check_app: leg by leg, GitHub fixtures (no network) ----

    fn bosphorus_profile(file_sha: [u8; 32]) -> lezreg_sdk::lns::Profile {
        let rec = apps::AppRecord {
            releases: vec![apps::Release { root: [0xb5; 32], sha256: Some(file_sha), manifest: Some([0x22; 32]), version: Some("0.2.0".into()) }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };
        // The release also ships the core module `bosphorus`: the name vouches for it too (M2/N3:
        // every package of the release is checked).
        let core = apps::AppRecord {
            releases: vec![apps::Release { root: [0xb6; 32], sha256: Some([0xbb; 32]), manifest: None, version: Some("0.2.0".into()) }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };
        lezreg_sdk::lns::Profile {
            name: "bosphorus".into(),
            texts: vec![("app.bosphorus_ui".into(), rec.to_value().unwrap()), ("app.bosphorus".into(), core.to_value().unwrap())],
        }
    }

    const BOS_META: &str = r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#;

    fn bos_input() -> Value {
        json!({"module": "bosphorus_ui", "lns_name": "bosphorus", "repo": "https://github.com/merkle-groot/bosphorus", "version": "0.2.0"})
    }

    #[test]
    fn check_app_fetches_metadata_and_release_digests_and_reaches_verified_digest() {
        let sha = [0x46; 32];
        let (o, r) = ("merkle-groot", "bosphorus");
        let f = github::tests::Fixtures::default()
            .with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META)
            .with(&github::releases_url(o, r), 200, &github::tests::releases_fixture(o, r, &hex::encode(sha)));
        let resolver = |_: &str| -> Result<Option<lezreg_sdk::lns::Profile>, String> { Ok(Some(bosphorus_profile(sha))) };
        let (out, v, complete) = check_app_core(&bos_input(), resolver, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["status"], "verified_digest", "{out}");
        // C1: a check about no entry is not "verified" for any entry.
        assert_eq!(out["is_verified"], false);
        assert!(v.verdict.is_verified() && complete);
        // Bound to an entry, it is verified for that entry alone.
        let addr = AccountId([0x31; 32]);
        let binding = lezreg_sdk::VerifyBinding { entry: addr, module: "bosphorus_ui".into(), descriptor_sha256: [0x51; 32] };
        let f3 = github::tests::Fixtures::default()
            .with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META)
            .with(&github::releases_url(o, r), 200, &github::tests::releases_fixture(o, r, &hex::encode(sha)));
        let bound = |holds| Some(Bound { binding: binding.clone(), descriptor: None, author_holds_name: holds });
        let (out, v, _) = check_app_core(&bos_input(), resolver, |_| Ok(None), bound(Some(true)), &f3).unwrap();
        assert_eq!(out["is_verified"], true, "{out}");
        assert_eq!(out["binding"]["entry"], addr.to_base58());
        assert_eq!(v.binding.as_ref(), Some(&binding));
        assert_eq!(out["leg2_metadata"]["status"], "passed");
        assert_eq!(out["leg3_release"]["status"], "passed");
        assert_eq!(out["fetched"]["repo"], "merkle-groot/bosphorus");
        assert_eq!(out["fetched"]["metadata"], "present");
        assert!(out["fetched"]["release"].as_str().unwrap().contains("basecamp-v0.2.0"));
        assert_eq!(f.asked.borrow().len(), 2, "one metadata read, one releases read");
        // A digest that is not the LNS record's: a mismatch, named by leg 3.
        let f2 = github::tests::Fixtures::default()
            .with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META)
            .with(&github::releases_url(o, r), 200, &github::tests::releases_fixture(o, r, &"99".repeat(32)));
        let (out, _, _) = check_app_core(&bos_input(), resolver, |_| Ok(None), None, &f2).unwrap();
        assert_eq!(out["status"], "mismatch");
        assert_eq!(out["failed_check"], "file_hash_mismatch");
        // C1: bound to an entry whose author does not hold the name (anyone can write
        // lns:bosphorus in a label): listed, decided by leg 1, and GitHub is not asked.
        let f4 = github::tests::Fixtures::default();
        let (out, v, _) = check_app_core(&bos_input(), resolver, |_| Ok(None), bound(Some(false)), &f4).unwrap();
        assert_eq!((out["status"].as_str(), out["failed_check"].as_str()), (Some("listed"), Some("author_not_holder")), "{out}");
        assert!(!v.verdict.is_verified() && f4.asked.borrow().is_empty());
    }

    #[test]
    fn n1_c1_check_app_about_an_entry_binds_only_its_own_descriptor_and_holder() {
        let sha = [0x46; 32];
        let (o, r) = ("merkle-groot", "bosphorus");
        let fixtures = || {
            github::tests::Fixtures::default()
                .with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META)
                .with(&github::releases_url(o, r), 200, &github::tests::releases_fixture(o, r, &hex::encode(sha)))
        };
        let file = |name: &str, module: &str, sha256: [u8; 32], root: [u8; 32], manifest: Option<[u8; 32]>| lezreg_sdk::DescriptorReleaseFile {
            file: name.into(),
            module: Some(module.into()),
            sha256,
            root,
            manifest,
            cid: None,
        };
        let desc = lezreg_sdk::AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: "A wallet".into(),
            developer: None,
            repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            lns_name: Some("bosphorus".into()),
            catalog: None,
            platforms: None,
            needs: Vec::new(),
            programs: Vec::new(),
            release: Some(lezreg_sdk::DescriptorRelease {
                version: "0.2.0".into(),
                page: None,
                files: vec![
                    file("bosphorus_ui-0.2.0.lgx", "bosphorus_ui", sha, [0xb5; 32], Some([0x22; 32])),
                    file("bosphorus-0.2.0.lgx", "bosphorus", [0xbb; 32], [0xb6; 32], None),
                ],
            }),
            note: None,
            listed: None,
            trust: None,
        };
        let addr = AccountId([0x31; 32]);
        let e = lezreg_sdk::types::Entry {
            schema: 1,
            kind: 1,
            flags: 0,
            program: lezreg_sdk::app_id("bosphorus_ui").unwrap(),
            author: AccountId([0x44; 32]),
            registrant: AccountId([0x44; 32]),
            name: "bosphorus_ui".into(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: String::new(),
            tags: vec!["app".into()],
            idl: lezreg_sdk::types::ContentRef { cid: Vec::new(), sha256: [0x51; 32], size: 1, peer_hint: None },
            source: lezreg_sdk::types::SourceRef { repo: "https://github.com/merkle-groot/bosphorus".into(), commit: vec![0; 20], docker_root: ".".into(), archive: None },
            build: lezreg_sdk::no_program_build("bosphorus_ui", "metadata.json"),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        };
        let profile = |_: &str| -> Result<Option<lezreg_sdk::lns::Profile>, String> { Ok(Some(bosphorus_profile(sha))) };
        let run = |fetched: IdlStatus, holds: Option<bool>, input: Value| {
            let f = fixtures();
            let mut input = input;
            let got = check_entry_core(addr, &e, &fetched, &mut input, |n, a| {
                assert_eq!((n, *a), ("bosphorus", AccountId([0x44; 32])), "the holder asked about is the entry author");
                holds
            }, profile, |_| Ok(None), &f)
            .unwrap();
            let asked = f.asked.borrow().clone();
            (got, asked)
        };
        // The entry's own descriptor, its author holding the name: verified, bound, and the
        // caller's module, name, repository, version, file mapping and metadata path are ignored.
        let liar = json!({"module": "other_ui", "lns_name": "attacker", "repo": "https://github.com/attacker/x", "version": "9.9.9",
                          "release_files": [{"file": "bosphorus-0.2.0.lgx", "module": "bosphorus_ui"}], "metadata_path": "tests/fixture.json"});
        let ((out, v, _, d, refused), asked) = run(IdlStatus::UnknownFormat(desc.to_json_value()), Some(true), liar.clone());
        assert_eq!((out["status"].as_str(), out["is_verified"].as_bool()), (Some("verified_digest"), Some(true)), "{out}");
        assert!(v.is_verified_for(&addr, &e) && !refused && d == Some(desc.clone()));
        assert!(asked.contains(&github::metadata_url(o, r, "metadata.json")), "root metadata.json: {asked:?}");
        // The author does not hold the name: listed, decided by leg 1.
        let ((out, v, ..), _) = run(IdlStatus::UnknownFormat(desc.to_json_value()), Some(false), liar.clone());
        assert_eq!(out["failed_check"], "author_not_holder");
        assert!(!v.verdict.is_verified());
        // Not a descriptor, another module's, or unreadable: never verified, bound to nothing.
        let mut other = desc.to_json_value();
        other["module"] = json!("other_ui");
        for (fetched, status) in [
            (IdlStatus::UnknownFormat(json!({"note": "download from evil.example"})), "mismatch"),
            (IdlStatus::UnknownFormat(other), "mismatch"),
            (IdlStatus::Unavailable(lezreg_sdk::Unavailable::NotFound("gone".into())), "unchecked"),
        ] {
            let ((out, v, _, d, refused), _) = run(fetched, Some(true), liar.clone());
            assert_eq!((out["status"].as_str(), out["is_verified"].as_bool()), (Some(status), Some(false)), "{out}");
            assert!(out["binding"].is_null() && out["descriptor_note"].is_string() && refused && d.is_none());
            assert!(v.binding.is_none() && !v.verdict.is_verified());
        }
    }

    #[test]
    fn check_app_fetches_only_what_the_next_leg_needs() {
        let sha = [0x46; 32];
        let (o, r) = ("merkle-groot", "bosphorus");
        // Leg 1 fails (the name is not registered): GitHub is not asked at all.
        let f = github::tests::Fixtures::default();
        let none = |_: &str| -> Result<Option<lezreg_sdk::lns::Profile>, String> { Ok(None) };
        let (out, _, _) = check_app_core(&bos_input(), none, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["status"], "listed");
        assert_eq!(out["failed_check"], "lns_not_registered");
        assert!(f.asked.borrow().is_empty());
        assert_eq!(out["fetched"]["metadata"], "not fetched");
        // Leg 2 fails (metadata.json names no author): the releases are not read.
        let f = github::tests::Fixtures::default().with(&github::metadata_url(o, r, "metadata.json"), 200, r#"{"name":"bosphorus_ui"}"#);
        let some = |_: &str| -> Result<Option<lezreg_sdk::lns::Profile>, String> { Ok(Some(bosphorus_profile(sha))) };
        let (out, _, complete) = check_app_core(&bos_input(), some, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["failed_check"], "metadata_author_missing");
        assert_eq!(f.asked.borrow().len(), 1);
        assert!(complete);
        // No metadata.json on the default branch (404): "missing", a fact about the repository.
        let f = github::tests::Fixtures::default();
        let (out, _, _) = check_app_core(&bos_input(), some, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["failed_check"], "metadata_missing");
        // GitHub rate-limiting the releases read: unchecked, never verified, kept only briefly.
        let mut f = github::tests::Fixtures::default().with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META);
        f.answers.insert(github::releases_url(o, r), Ok((403, Vec::new(), Some("0".into()))));
        let (out, v, complete) = check_app_core(&bos_input(), some, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["status"], "unchecked");
        assert!(!v.verdict.is_verified() && !complete);
        // Not a GitHub repository: nothing is fetched, the verdict says why.
        let f = github::tests::Fixtures::default();
        let mut input = bos_input();
        input["repo"] = json!("https://gitlab.com/merkle-groot/bosphorus");
        let (out, _, _) = check_app_core(&input, some, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["status"], "unchecked");
        assert!(out["fetched"]["note"].as_str().unwrap().contains("only GitHub"));
        assert!(f.asked.borrow().is_empty());
        // An LNS record that keeps an older release: the newest release disagrees, the older
        // one is the record's, so the check passes on it.
        let releases = format!(
            r#"[{{"tag_name":"v0.3.0","draft":false,"assets":[{{"name":"bosphorus_ui-0.3.0.lgx","browser_download_url":"https://github.com/{o}/{r}/releases/download/v0.3.0/bosphorus_ui-0.3.0.lgx","digest":"sha256:{n}"}}]}},
                {{"tag_name":"v0.2.0","draft":false,"assets":[{{"name":"bosphorus_ui-0.2.0.lgx","browser_download_url":"https://github.com/{o}/{r}/releases/download/v0.2.0/bosphorus_ui-0.2.0.lgx","digest":"sha256:{k}"}}]}}]"#,
            n = "77".repeat(32),
            k = hex::encode(sha)
        );
        let f = github::tests::Fixtures::default()
            .with(&github::metadata_url(o, r, "metadata.json"), 200, BOS_META)
            .with(&github::releases_url(o, r), 200, &releases);
        let mut input = bos_input();
        input.as_object_mut().unwrap().remove("version");
        let (out, _, _) = check_app_core(&input, some, |_| Ok(None), None, &f).unwrap();
        assert_eq!(out["status"], "verified_digest", "{out}");
    }

    #[test]
    fn check_app_keys_match_the_lists_and_bad_input_is_refused() {
        assert_eq!(
            app_check_key("app", "bosphorus_ui", Some("Bosphorus"), Some("https://github.com/Merkle-Groot/bosphorus.git"), ""),
            app_check_key("app", "bosphorus_ui", Some("bosphorus"), Some("https://github.com/merkle-groot/bosphorus"), "")
        );
        // One app's checks are its own, and one entry's are not another's (C1); an entry whose
        // descriptor changed since is a new check (N7); the release query shapes the key.
        assert_ne!(app_check_key("evil_ui", "m", Some("n"), None, ""), app_check_key("registry_browser", "m", Some("n"), None, ""));
        assert_ne!(app_check_key("app", "m", Some("n"), None, "[\"0.1\"]"), app_check_key("app", "m", Some("n"), None, "[\"0.2\"]"));
        assert_ne!(entry_check_key("app", &AccountId([1; 32]), &[0; 32]), entry_check_key("app", &AccountId([2; 32]), &[0; 32]));
        assert_ne!(entry_check_key("app", &AccountId([1; 32]), &[0; 32]), entry_check_key("app", &AccountId([1; 32]), &[1; 32]));
        assert_ne!(entry_check_key("evil_ui", &AccountId([1; 32]), &[0; 32]), entry_check_key("registry_browser", &AccountId([1; 32]), &[0; 32]));
        let mut m = fresh();
        assert_eq!(parsed(&m.check_app("not json".into()))["code"], "bad_input");
        assert_eq!(parsed(&m.check_app("[]".into()))["code"], "bad_input");
    }

    #[test]
    fn n7_check_app_is_rate_limited_before_any_read() {
        // No registry: every allowed call fails reading the entry; past the allowance the call
        // is refused before it reads anything.
        let mut m = fresh();
        as_caller(app("n7_loop_ui"));
        let input = json!({"entry": AccountId([0x31; 32]).to_base58()}).to_string();
        for _ in 0..CHECK_CALLS_PER_MINUTE {
            assert_eq!(parsed(&m.check_app(input.clone()))["code"], "no_registry");
        }
        assert_eq!(parsed(&m.check_app(input))["code"], "rate_limited");
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
    }

    #[test]
    fn h5_other_apps_get_few_reading_lists_a_minute() {
        let mut m = fresh();
        as_caller(app("h5_list_ui"));
        for _ in 0..LIST_CALLS_PER_MINUTE_UNTRUSTED {
            let _ = m.list_unified(r#"{"check_lns": true}"#.into());
        }
        // The allowance is spent: the next list of this app reads neither names nor Storage.
        assert!(!take_allowance(&LIST_CALLS, &app("h5_list_ui").identity(), LIST_CALLS_PER_MINUTE_UNTRUSTED, now_ms()).unwrap());
        // A list that asks for no reads spends nothing; the browser is not limited.
        assert!(take_allowance(&LIST_CALLS, &app("h5_other_ui").identity(), LIST_CALLS_PER_MINUTE_UNTRUSTED, now_ms()).unwrap());
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
    }

    #[test]
    fn n2_a_verified_stub_needs_the_entrys_checked_descriptor() {
        let mut m = fresh();
        as_caller(app("n2_stub_ui"));
        let entry = AccountId([0x31; 32]).to_base58();
        // No descriptor (the auto-fill path): refused before anything is read.
        let r = parsed(&m.generate_stub(json!({"status": "verified", "entry": entry, "module": "bosphorus_ui", "lns_name": "bosphorus"}).to_string()));
        assert_eq!(r["code"], "bad_input", "{r}");
        // A descriptor, but the entry can't be read (no registry): refused, never a stub.
        let d = json!({"format": "lezreg-app/1", "module": "bosphorus_ui", "title": "Bosphorus"});
        let r = parsed(&m.generate_stub(json!({"status": "verified", "entry": entry, "descriptor": d, "lns_name": "bosphorus"}).to_string()));
        assert_eq!(r["code"], "no_registry", "{r}");
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
    }

    // ---- confirm_add: the descriptor and stub go to Storage before anything is signed ----

    /// A stand-in lezreg that keeps the change it was handed (stdin) beside itself.
    fn saving_cli(tag: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("lezreg-mod-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cli = dir.join("lezreg");
        std::fs::write(&cli, "#!/bin/sh\ncat > \"$(dirname \"$0\")/change.json\"\necho '{\"tx\":\"abc\",\"block\":9}'\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        cli
    }

    fn add_input(pub_id: &AccountId) -> Value {
        json!({
            "repo": "https://github.com/merkle-groot/bosphorus",
            "metadata_json": r#"{"name":"bosphorus_ui","version":"0.2.0","description":"Private wallet and lending."}"#,
            "lns_name": "bosphorus",
            "publisher": pub_id.to_base58(),
            "in_trust": true,
            "date": "2026-11-26",
        })
    }

    fn without_idl(v: &Value) -> Value {
        let mut v = v.clone();
        v.as_object_mut().unwrap().remove("idl");
        v
    }

    #[test]
    fn confirm_add_uploads_the_descriptor_and_stub_and_signs_their_storage_cid() {
        let mut m = fresh();
        m.registry = AccountId::from_base58(REG);
        let cli = saving_cli("upload");
        m.cli = Some(cli.clone());
        let pub_id = AccountId([0x32; 32]);
        let future_now = now_ms() + 60_000;
        as_caller(app("registry_browser"));
        let plan = m.plan_add_offline(&add_input(&pub_id).to_string(), future_now, None).unwrap();
        assert_eq!(plan["uploads"]["stub"]["file"], "index.html");
        assert!(plan["uploads"]["descriptor"]["file"].as_str().unwrap().ends_with(".app.json"));
        let planned = plan["change"]["summary"]["values"].clone();
        assert_eq!(planned["idl"]["cid"], plan["descriptor_ref"]["cid"], "planned with the interim raw CID");

        // Storage down: refused, nothing signed, and the same plan can be confirmed again.
        TEST_STORAGE.with(|s| s.borrow_mut().fail = Some("storage_module is not loaded".into()));
        let failed = parsed(&m.confirm_add(plan.to_string()));
        assert_eq!(failed["code"], "storage_failed", "{failed}");
        assert!(failed["error"].as_str().unwrap().contains("Nothing was signed"));
        assert!(!cli.parent().unwrap().join("change.json").exists(), "the signer never ran");
        TEST_STORAGE.with(|s| s.borrow_mut().fail = None);

        let sent = parsed(&m.confirm_add(plan.to_string()));
        let job = sent["value"]["job"].as_str().unwrap_or_else(|| panic!("{sent}")).to_owned();
        assert_eq!(wait(&mut m, &job)["state"], "applied");
        let uploads = TEST_STORAGE.with(|s| s.borrow().uploads.clone());
        assert_eq!(uploads.len(), 2, "descriptor and stub");
        let (dfile, dtext) = &uploads[0];
        assert!(dfile.ends_with(".app.json"));
        assert_eq!(hex::encode(lezreg_sdk::types::pda::sha256(dtext.as_bytes())), plan["descriptor_ref"]["sha256"].as_str().unwrap());
        assert_eq!(uploads[1].0, "index.html");
        assert_eq!(uploads[1].1, plan["stub_preview"]["html"].as_str().unwrap());
        let dcid = storage_up::fake::FakeStorage::cid_of(dtext);
        assert_eq!(sent["value"]["uploaded"]["descriptor_cid"], dcid);
        assert_eq!(sent["value"]["uploaded"]["stub_cid"], storage_up::fake::FakeStorage::cid_of(&uploads[1].1));

        // What was signed: the Storage CID with the planned sha256 and size, and nothing else changed.
        let signed: Value = serde_json::from_str(&std::fs::read_to_string(cli.parent().unwrap().join("change.json")).unwrap()).unwrap();
        let values = &signed["summary"]["values"];
        assert_eq!(values["idl"]["cid"], dcid);
        assert_eq!(values["idl"]["sha256"], planned["idl"]["sha256"]);
        assert_eq!(values["idl"]["size"], planned["idl"]["size"]);
        assert!(values["idl"]["peer_hint"].is_string(), "the node's peer id as the hint");
        assert_eq!(without_idl(values), without_idl(&planned));
        assert_ne!(signed["message"], plan["change"]["message"]);
        let cid_hex = hex::encode(lezreg_sdk::cid::parse(&dcid).unwrap());
        assert!(signed["message"].as_str().unwrap().contains(&cid_hex), "the message carries the Storage CID");
        let raw_hex = hex::encode(lezreg_sdk::cid::parse(plan["descriptor_ref"]["cid"].as_str().unwrap()).unwrap());
        assert!(!signed["message"].as_str().unwrap().contains(&raw_hex));
        for k in ["accounts", "signers", "entry", "now", "expires_at", "registry", "sequencer", "what", "change_id"] {
            assert_eq!(signed[k], plan["change"][k], "{k}");
        }
        // Used once.
        assert_eq!(parsed(&m.confirm_add(plan.to_string()))["code"], "unknown_change");

        // Another app's add: queued without uploading; uploaded when the person approves.
        as_caller(app("evil_ui"));
        let theirs = m.plan_add_offline(&add_input(&AccountId([0x33; 32])).to_string(), future_now, None).unwrap();
        let queued = parsed(&m.confirm_add(theirs.to_string()));
        assert_eq!(queued["value"]["state"], "awaiting_approval", "{queued}");
        assert_eq!(TEST_STORAGE.with(|s| s.borrow().uploads.len()), 2, "nothing uploaded for a request");
        as_caller(app("registry_browser"));
        let req = queued["value"]["request"].as_str().unwrap().to_owned();
        // N11: approving after the module moved to another network is refused and keeps the
        // planned upload: back on the right network, the approval still uploads before signing.
        let seq = m.sequencer.clone();
        m.sequencer = "http://127.0.0.1:9".into();
        assert_eq!(parsed(&m.approve_request(req.clone()))["code"], "wrong_network");
        m.sequencer = seq;
        let approved = parsed(&m.approve_request(req));
        assert!(approved["value"]["uploaded"]["descriptor_cid"].is_string(), "{approved}");
        assert_eq!(TEST_STORAGE.with(|s| s.borrow().uploads.len()), 4);
        let job = approved["value"]["job"].as_str().unwrap().to_owned();
        assert_eq!(wait(&mut m, &job)["state"], "applied");
        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
        let _ = std::fs::remove_dir_all(cli.parent().unwrap());
    }

    #[test]
    fn a_program_with_its_own_idl_uploads_no_descriptor() {
        let mut m = fresh();
        m.registry = AccountId::from_base58(REG);
        let future_now = now_ms() + 60_000;
        let plan = m.plan_add_offline(
            &json!({
                "program": AccountId([0x41; 32]).to_base58(), "repo": "https://github.com/acme/token", "commit": "ab".repeat(20),
                "module": "token", "title": "Token", "description": "A LEZ token program", "image_id": "44".repeat(32),
                "idl": {"cid": "raw", "sha256": "55".repeat(32), "size": 100}, "publish_stub": false
            })
            .to_string(),
            future_now,
            None,
        )
        .unwrap();
        assert!(plan["uploads"]["descriptor"].is_null() && plan["uploads"]["stub"].is_null());
        assert!(take_upload(&plan["change"]).is_none());
    }

    #[test]
    fn git_setting_defaults_true_is_ui_settable_and_disables_all_forge_reads() {
        let mut m = fresh();
        assert_eq!(parsed(&m.config_get())["value"]["git"], true);
        // Untrusted app cannot change git; the registry browser UI can (not host-only).
        as_caller(app("evil_ui"));
        assert_eq!(parsed(&m.config_set(json!({"git": false}).to_string()))["code"], "not_allowed");
        assert!(m.git);
        as_caller(app("registry_browser"));
        assert_eq!(parsed(&m.config_set(json!({"git": "nope"}).to_string()))["code"], "bad_input");
        let off = parsed(&m.config_set(json!({"git": false}).to_string()));
        assert_eq!(off["success"], true, "{off}");
        assert_eq!(off["value"]["git"], false);
        assert_eq!(m.settings()["git"], false);

        // Round-tripping the saved settings JSON keeps git = false.
        let mut reloaded = fresh();
        let saved: Value = serde_json::from_str(&m.settings().to_string()).unwrap();
        reloaded.apply(&saved).unwrap();
        assert!(!reloaded.git);

        // 1) repo_link reports Off and fetches nothing.
        let author = AccountId::from_base58("4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi").unwrap();
        let program = AccountId::from_base58("CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8").unwrap();
        let entry = lezreg_sdk::types::Entry {
            schema: 1,
            kind: 0,
            flags: 0,
            program,
            author,
            registrant: author,
            name: "toy".into(),
            version: "1.0.0".into(),
            author_label: String::new(),
            description: String::new(),
            tags: Vec::new(),
            idl: lezreg_sdk::types::ContentRef::default(),
            source: lezreg_sdk::types::SourceRef {
                repo: "https://github.com/o/r".into(),
                commit: vec![0xcd; 20],
                docker_root: ".".into(),
                archive: None,
            },
            build: lezreg_sdk::types::BuildConfig::default(),
            image_id: [0u8; 32],
            registered_at: 0,
            updated_at: 0,
            revision: 1,
        };
        let toml = "[program]\nname = \"toy\"\nversion = \"1.0.0\"\ndescription = \"Toy program\"\n[deploy]\nprogram = \"CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8\"\nauthor = \"Public/4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi\"\n";
        let commit = "cd".repeat(20);
        let f_off = github::tests::Fixtures::default()
            .with(&format!("https://raw.githubusercontent.com/o/r/{commit}/lezreg.toml"), 200, toml)
            .with("https://raw.githubusercontent.com/o/r/HEAD/lezreg.toml", 200, toml)
            .with("https://raw.githubusercontent.com/o/r/HEAD/metadata.json", 200, BOS_META);
        let rl_off = m.entry_repo_link_with(&program, &entry, &f_off);
        assert_eq!(rl_off.status(), "off");
        assert!(f_off.asked.borrow().is_empty(), "no forge reads when git is false");

        // 2) inspect_repo reports "off" and fetches nothing.
        let insp_off = inspect_repo_core(&json!({"repo": "https://github.com/o/r"}), &f_off, false).unwrap();
        assert_eq!(insp_off["status"], "off");
        assert!(f_off.asked.borrow().is_empty(), "inspect_repo must fetch nothing when git is false");

        // 3) check_app reports "off" for metadata/release and fetches nothing.
        let sha = [0x46; 32];
        let resolver = |_: &str| -> Result<Option<lezreg_sdk::lns::Profile>, String> { Ok(Some(bosphorus_profile(sha))) };
        let (check_off, v_off, complete_off) = check_app_core_with_git(&bos_input(), resolver, |_| Ok(None), None, &f_off, false).unwrap();
        assert!(!complete_off);
        assert!(!v_off.verdict.is_verified());
        assert_eq!(check_off["fetched"]["metadata"], "off");
        assert_eq!(check_off["fetched"]["release"], "off");
        assert_eq!(check_off["fetched"]["note"], GIT_OFF_NOTE);
        assert!(f_off.asked.borrow().is_empty(), "check_app must fetch nothing when git is false");

        // 4) IDL git fallback fetches nothing when git_fallback is false.
        let cfg_off = FetchConfig {
            storage_api: None,
            cache_dir: None,
            byo_dirs: Vec::new(),
            pin_peers: Vec::new(),
            backoff: Vec::new(),
            git_fallback: false,
            ..FetchConfig::default()
        };
        let idl_off = idl::fetch_entry_idl_with(&entry, &cfg_off, &f_off);
        assert_eq!(idl_off.status.label(), "unavailable");
        assert!(idl_off.source.is_none());
        assert!(f_off.asked.borrow().is_empty(), "IDL git fallback must fetch nothing when git is false");

        // Turn git back on: repo_link links (and caches) and inspect_repo reads both files.
        let on = parsed(&m.config_set(json!({"git": true}).to_string()));
        assert_eq!(on["success"], true);
        assert_eq!(on["value"]["git"], true);
        let rl_on = m.entry_repo_link_with(&program, &entry, &f_off);
        assert_eq!(rl_on.status(), "linked");
        let after_first = f_off.asked.borrow().len();
        assert!(after_first > 0);
        let rl_cached = m.entry_repo_link_with(&program, &entry, &f_off);
        assert_eq!(rl_cached.status(), "linked");
        assert_eq!(f_off.asked.borrow().len(), after_first, "cached repo_link makes no new reads");

        let insp_on = inspect_repo_core(&json!({"repo": "https://github.com/o/r"}), &f_off, true).unwrap();
        assert_eq!(insp_on["status"], "ok");
        assert_eq!(insp_on["metadata"]["name"], "bosphorus_ui");
        assert_eq!(insp_on["project"]["name"], "toy");
        assert_eq!(insp_on["project"]["version"], "1.0.0");
        assert_eq!(insp_on["project"]["description"], "Toy program");
        assert_eq!(insp_on["project"]["program"], "CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8");
        assert_eq!(insp_on["project"]["author"], "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi");

        as_caller(logos_rust_sdk::LogosCaller::HostAnchor);
    }

    #[test]
    fn check_claim_file_checks_repo_head_and_respects_git_setting() {
        let dir_acct = AccountId::from_base58("57czQWjjPiHNYmuaxKnL5MmCuFmgdvpMCo2kDEYQBukD").unwrap();
        let dev_acct = "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi";
        let app_prog = lezreg_sdk::app_id_unchecked("bosphorus_ui");
        let entry = lezreg_sdk::types::Entry {
            schema: 1,
            kind: 1,
            flags: 0,
            program: app_prog,
            author: dir_acct,
            registrant: dir_acct,
            name: "bosphorus_ui".into(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: "Bosphorus".into(),
            tags: vec!["app".into(), "in-trust".into()],
            idl: lezreg_sdk::types::ContentRef::default(),
            source: lezreg_sdk::types::SourceRef {
                repo: "https://github.com/o/r".into(),
                commit: vec![0u8; 20],
                docker_root: ".".into(),
                archive: None,
            },
            build: lezreg_sdk::types::BuildConfig::default(),
            image_id: [0u8; 32],
            registered_at: 0,
            updated_at: 0,
            revision: 1,
        };
        let desc = lezreg_sdk::AppDescriptor::from_json_value(&json!({
            "format": "lezreg-app/1",
            "module": "bosphorus_ui",
            "title": "Bosphorus",
            "repo": "https://github.com/o/r",
            "lns_name": "bosphorus",
            "trust": {
                "in_trust": true,
                "holder": "Names Wallet apps directory",
                "claim_repo": "https://github.com/o/r"
            }
        }))
        .unwrap();
        let url = github::claim_file_url("o", "r");

        // 1. Found: valid claim file naming the expected LNS name and developer account.
        let f_found = github::tests::Fixtures::default()
            .with(&url, 200, &format!("# claim\ntransfer lns:bosphorus to Public/{dev_acct}\n"));
        let res = check_claim_file_core(&entry, Some(&desc), &f_found, true);
        assert_eq!(res["status"], "found", "{res}");
        assert_eq!(res["name"], "bosphorus");
        assert_eq!(res["account"], dev_acct);
        assert!(res["reason"].is_null());
        assert_eq!(f_found.asked.borrow().as_slice(), [url.clone()]);

        // 2. Missing: 404 at HEAD.
        let f_missing = github::tests::Fixtures::default();
        let res = check_claim_file_core(&entry, Some(&desc), &f_missing, true);
        assert_eq!(res["status"], "missing", "{res}");
        assert_eq!(res["name"], "bosphorus");
        assert!(res["account"].is_null());

        // 3. Invalid: malformed content (two transfer lines).
        let f_bad = github::tests::Fixtures::default().with(
            &url,
            200,
            &format!("transfer lns:bosphorus to {dev_acct}\ntransfer lns:bosphorus to {dev_acct}\n"),
        );
        let res = check_claim_file_core(&entry, Some(&desc), &f_bad, true);
        assert_eq!(res["status"], "invalid", "{res}");
        assert!(res["account"].is_null());
        assert!(res["reason"].as_str().unwrap().contains("more than one"));

        // 4. Invalid: file names a different LNS name than the entry's.
        let f_wrong = github::tests::Fixtures::default()
            .with(&url, 200, &format!("transfer lns:other to {dev_acct}\n"));
        let res = check_claim_file_core(&entry, Some(&desc), &f_wrong, true);
        assert_eq!(res["status"], "invalid", "{res}");
        assert_eq!(res["name"], "other");
        assert_eq!(res["account"], dev_acct);
        assert!(res["reason"].as_str().unwrap().contains("lns:bosphorus"));

        // 5. Invalid: GitHub rate limit (429).
        let f_429 = github::tests::Fixtures::default().with(&url, 429, "");
        let res = check_claim_file_core(&entry, Some(&desc), &f_429, true);
        assert_eq!(res["status"], "invalid", "{res}");
        assert!(res["reason"].as_str().unwrap().contains("rate"));

        // 6. Off: git_on == false fetches nothing.
        let f_off = github::tests::Fixtures::default()
            .with(&url, 200, &format!("transfer lns:bosphorus to {dev_acct}\n"));
        let res = check_claim_file_core(&entry, Some(&desc), &f_off, false);
        assert_eq!(res["status"], "off", "{res}");
        assert_eq!(res["reason"], GIT_OFF_NOTE);
        assert!(f_off.asked.borrow().is_empty(), "check_claim_file must fetch nothing when git is off");

        // 7. Not in trust: regular entry without trust fetches nothing.
        let mut normal_entry = entry.clone();
        normal_entry.tags = vec!["app".into()];
        let mut normal_desc = desc.clone();
        normal_desc.trust = None;
        let f_not = github::tests::Fixtures::default();
        let res = check_claim_file_core(&normal_entry, Some(&normal_desc), &f_not, true);
        assert_eq!(res["status"], "not_in_trust", "{res}");
        assert!(f_not.asked.borrow().is_empty());

        // 8. Descriptor missing trust.claim_repo returns not_in_trust and fetches nothing.
        let mut no_repo_desc = desc.clone();
        if let Some(t) = no_repo_desc.trust.as_mut() {
            t.claim_repo = None;
        }
        let res = check_claim_file_core(&entry, Some(&no_repo_desc), &f_not, true);
        assert_eq!(res["status"], "not_in_trust", "{res}");
        assert!(f_not.asked.borrow().is_empty());

        // 9. Non-GitHub claim_repo returns invalid and fetches nothing.
        let mut gitlab_desc = desc.clone();
        if let Some(t) = gitlab_desc.trust.as_mut() {
            t.claim_repo = Some("https://gitlab.com/o/r".into());
        }
        let res = check_claim_file_core(&entry, Some(&gitlab_desc), &f_not, true);
        assert_eq!(res["status"], "invalid", "{res}");
        assert!(f_not.asked.borrow().is_empty());

        // 10. Trait method refuses invalid entry account id.
        let mut m = fresh();
        assert_eq!(parsed(&m.check_claim_file("not-an-id".into()))["code"], "bad_input");
    }
}

#[cfg(test)]
mod lez_testnet_default {
    use super::*;

    #[test]
    fn the_built_in_network_is_the_lez_testnet() {
        let profile = network_file::builtin().unwrap();
        assert_eq!(profile.rpc, "https://testnet.lez.logos.co");
        assert_eq!(profile.registry.unwrap().to_base58(), "6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP");
        assert_eq!(profile.lns.unwrap().to_base58(), "7UDc3BkLYFtZnzrztiui4zZidXAcGYg1LVGbk3xqTB3U");
        // Our rc3 test chain's file still reads, for reference.
        let rc3 = network_file::parse(network_file::RC3_RAW).unwrap();
        assert_eq!(rc3.rpc, "https://lez.nameswallet.app/");
    }

    #[test]
    fn rc3_settings_are_dropped_once_and_others_kept() {
        let mut saved = json!({"sequencer": "https://lez.nameswallet.app/", "registry": "7sGWX1JTYoD2GFs69sWdX9PqJzhpcdk8ouZBu3BYeY82",
                               "lns": "6Yxj5k8AiuBSuMAYVQFGrYKjJGUSSaWWgoB9D9XXN3gA", "registry_images": ["00"], "cli": "/opt/lezreg"});
        assert!(drop_rc3_settings(&mut saved));
        assert_eq!(saved, json!({"cli": "/opt/lezreg"}));
        // An rc3 registry id under another sequencer is dropped too.
        let mut saved = json!({"sequencer": "http://127.0.0.1:3062", "registry": "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN"});
        assert!(drop_rc3_settings(&mut saved));
        assert_eq!(saved, json!({}));
        // A person's own sequencer and registry stay.
        let mut saved = json!({"sequencer": "http://127.0.0.1:3062", "registry": "6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP"});
        assert!(!drop_rc3_settings(&mut saved));
        assert_eq!(saved["sequencer"], "http://127.0.0.1:3062");
        let mut saved = json!({});
        assert!(!drop_rc3_settings(&mut saved));
    }

    #[test]
    fn the_note_shows_only_after_a_move() {
        let mut m = ProgramRegistry::with_settings("https://testnet.lez.logos.co".into(), None, lezreg_sdk::storage::DEFAULT_API.into(), None, None);
        assert_eq!(m.shown()["note"], Value::Null);
        m.moved_from_rc3 = true;
        assert_eq!(m.shown()["note"], MOVED_NOTE);
    }
}
