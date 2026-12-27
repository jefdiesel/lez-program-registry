//! IDLs on Logos Storage: publish, and the fetch ladder with graceful degradation
//! (DESIGN §5.2–5.4).
//!
//! Every transport is untrusted. Bytes from any source (cache, a directory the caller trusts,
//! the user's Storage node) are kept only if their sha256 and size match the on-chain
//! [`ContentRef`]; anything else is discarded unparsed. `resolve` never fails because of an
//! IDL: callers get an [`IdlStatus`] instead.
//!
//! The hash check is on the raw bytes, before any parsing, so it is the same for every IDL
//! format; [`crate::idl_format`] classifies the JSON afterwards.
//!
//! When the ladder fails, [`fetch_entry_idl`] also tries the entry's source repository
//! ([`crate::git_idl`]): a mirror whose bytes are kept only if they hash to the same reference.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lezreg_types::pda::sha256;
use lezreg_types::{ContentRef, Entry};
use serde_json::Value;

use crate::cid;
pub use crate::idl_format::{IdlArg, IdlCall, IdlFormat, IdlInfo};
use crate::storage::{MAX_IDL, StorageClient, StorageError};

/// Deepest JSON nesting an IDL may have. SPEL IDLs nest a handful of levels; this only stops
/// a hostile file from exhausting the parser's stack.
pub const MAX_DEPTH: usize = 64;

/// What became of an entry's IDL.
///
/// [`IdlStatus::Ok`] and [`IdlStatus::UnknownFormat`] both mean the IDL is available (the
/// right bytes, a JSON object); [`IdlStatus::info`] says which format it is in and
/// [`IdlStatus::calls`] lists its calls. Don't assume the SPEL v1 shape (`instructions`).
#[derive(Debug, Clone, PartialEq)]
pub enum IdlStatus {
    /// Fetched, hash-checked and parsed, in a format this SDK knows (SPEL v1 or v2; see
    /// [`IdlFormat`]). The value is the IDL JSON.
    Ok(Value),
    /// Fetched, hash-checked and a JSON object, but in no format this SDK knows. The value is
    /// the IDL JSON. Show it as "available, format not recognised", not as unavailable.
    UnknownFormat(Value),
    /// Not fetched by anything yet (a caller that fetches in the background shows this first).
    Pending,
    Unavailable(Unavailable),
    /// Bytes arrived but were not the content the chain names. They were discarded unparsed.
    HashMismatch {
        expected: [u8; 32],
        got: [u8; 32],
    },
    /// The content is the right bytes but not a usable IDL: not JSON, not a JSON object, or
    /// over the size or nesting limits.
    ParseError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unavailable {
    /// No Storage node is configured or it does not answer.
    NoStorageNode(String),
    /// The node is up but could not find the content.
    NotFound(String),
    Timeout(String),
    /// The on-chain size, or what arrived, is over [`MAX_IDL`].
    TooLarge,
    /// The entry's CID is not one this client can ask a node for.
    BadCid(String),
}

impl std::fmt::Display for IdlStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ok(_) => write!(f, "ok"),
            Self::UnknownFormat(_) => write!(f, "available, format not recognised"),
            Self::Pending => write!(f, "pending"),
            Self::Unavailable(u) => match u {
                Unavailable::NoStorageNode(m) => write!(f, "unavailable: no Storage node ({m})"),
                Unavailable::NotFound(m) => write!(f, "unavailable: not found ({m})"),
                Unavailable::Timeout(m) => write!(f, "unavailable: timed out ({m})"),
                Unavailable::TooLarge => write!(f, "unavailable: larger than {MAX_IDL} bytes"),
                Unavailable::BadCid(m) => write!(f, "unavailable: {m}"),
            },
            Self::HashMismatch { expected, got } => {
                write!(
                    f,
                    "hash mismatch: the chain names {}, the bytes hash to {}",
                    hex::encode(expected),
                    hex::encode(got)
                )
            }
            Self::ParseError(m) => write!(f, "not a usable IDL: {m}"),
        }
    }
}

impl IdlStatus {
    /// The IDL JSON, if it is available (in a known format or not).
    #[must_use]
    pub fn idl(&self) -> Option<&Value> {
        match self {
            Self::Ok(v) | Self::UnknownFormat(v) => Some(v),
            _ => None,
        }
    }

    /// The IDL's format, its version and the name it states, if it is available.
    #[must_use]
    pub fn info(&self) -> Option<IdlInfo> {
        self.idl().and_then(|v| crate::idl_format::detect(v).ok())
    }

    /// The calls the IDL lists (empty unless it is in a known format).
    #[must_use]
    pub fn calls(&self) -> Vec<IdlCall> {
        self.idl().map(crate::idl_format::calls).unwrap_or_default()
    }

    /// A stable one-word status for JSON output: `ok`, `unknown-format`, `pending`,
    /// `unavailable`, `hash-mismatch` or `unparseable`.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Ok(_) => "ok",
            Self::UnknownFormat(_) => "unknown-format",
            Self::Pending => "pending",
            Self::Unavailable(_) => "unavailable",
            Self::HashMismatch { .. } => "hash-mismatch",
            Self::ParseError(_) => "unparseable",
        }
    }
}

/// A peer to dial when a fetch stalls: a pinning node, written as its libp2p id and addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub id: String,
    pub addrs: Vec<String>,
}

/// Where and how to look for content. [`FetchConfig::default`] is DESIGN §5.3's ladder against
/// Storage's default local API, with no pin peers and no extra directories.
#[derive(Debug, Clone)]
pub struct FetchConfig {
    /// The user's Storage node API, or `None` for cache and directories only.
    pub storage_api: Option<String>,
    /// HTTPS blob mirror base URLs (each ending in `/`; URL = base + lowercase hex sha256),
    /// tried after cache, own directories and the Storage node. Bytes are hash-checked and
    /// size-checked like any other source.
    pub mirrors: Vec<String>,
    /// Blob cache directory (`<dir>/<sha256 hex>`); `None` disables it.
    pub cache_dir: Option<PathBuf>,
    /// Directories whose files may hold the content (bring-your-own bytes); hash-checked.
    pub byo_dirs: Vec<PathBuf>,
    /// Pinning nodes to dial after the entry's own `peer_hint`. Works empty.
    pub pin_peers: Vec<Peer>,
    /// Pauses between attempts against the node; its length plus one is the attempt count.
    pub backoff: Vec<Duration>,
    pub timeouts: crate::storage::Timeouts,
    /// After everything above fails, read the IDL from the entry's source repository
    /// ([`fetch_entry_idl`] only: [`fetch_idl`] has no entry). Default: on, unless
    /// `LEZREG_NO_GIT=1`.
    pub git_fallback: bool,
}

impl Default for FetchConfig {
    fn default() -> Self {
        Self {
            storage_api: Some(crate::storage::DEFAULT_API.to_owned()),
            mirrors: Vec::new(),
            cache_dir: default_blob_dir(),
            byo_dirs: Vec::new(),
            pin_peers: Vec::new(),
            backoff: vec![
                Duration::from_secs(2),
                Duration::from_secs(8),
                Duration::from_secs(20),
            ],
            timeouts: crate::storage::Timeouts::default(),
            git_fallback: !no_git_env(),
        }
    }
}

/// `LEZREG_NO_GIT=1` turns the git fallback off in [`FetchConfig::default`].
#[must_use]
pub fn no_git_env() -> bool {
    std::env::var("LEZREG_NO_GIT").is_ok_and(|v| v == "1")
}

/// Where an IDL's bytes came from (all of them hash-checked the same way).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdlSource {
    /// The local blob cache.
    Cache,
    /// One of the caller's directories.
    Dir(PathBuf),
    /// The user's Storage node.
    Storage,
    /// An HTTPS blob mirror (its base URL).
    Mirror(String),
    /// The entry's source repository ([`crate::git_idl`]).
    Git(crate::git_idl::GitServed),
}

impl IdlSource {
    /// A stable one-word label for JSON output: `cache`, `dir`, `storage`, `mirror` or `git`.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::Dir(_) => "dir",
            Self::Storage => "storage",
            Self::Mirror(_) => "mirror",
            Self::Git(_) => "git",
        }
    }
}

impl std::fmt::Display for IdlSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cache => write!(f, "cache"),
            Self::Dir(d) => write!(f, "directory {}", d.display()),
            Self::Storage => write!(f, "Storage"),
            Self::Mirror(u) => write!(f, "mirror {u}"),
            Self::Git(g) => write!(f, "git: {g}"),
        }
    }
}

/// What [`fetch_entry_idl`] found: the status, where the bytes came from (if they came), and
/// why the git fallback did not serve them (if it was tried and failed).
#[derive(Debug, Clone, PartialEq)]
pub struct IdlFetch {
    pub status: IdlStatus,
    pub source: Option<IdlSource>,
    pub git_note: Option<String>,
}

/// `$XDG_CACHE_HOME/lez-registry/blobs` (or `~/.cache/lez-registry/blobs`).
#[must_use]
pub fn default_blob_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("lez-registry").join("blobs"))
}

const MIRROR_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const MIRROR_TOTAL_TIMEOUT: Duration = Duration::from_secs(5);

/// HTTPS client for blob mirrors: 2 s connect, 5 s overall, no redirects, proxy ignored
/// unless `LEZREG_USE_PROXY=1` (same transport rules as [`StorageClient`]).
struct MirrorHttp {
    agent: ureq::Agent,
}

impl Default for MirrorHttp {
    fn default() -> Self {
        let proxy = if std::env::var("LEZREG_USE_PROXY").is_ok_and(|v| v == "1") {
            ureq::Proxy::try_from_env()
        } else {
            None
        };
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(MIRROR_CONNECT_TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .proxy(proxy)
            .build();
        Self {
            agent: config.into(),
        }
    }
}

impl MirrorHttp {
    fn fetch_raw(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>), String> {
        let mut resp = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(MIRROR_TOTAL_TIMEOUT))
            .build()
            .call()
            .map_err(|e| e.to_string())?;
        let code = resp.status().as_u16();
        if !(200..300).contains(&code) {
            return Ok((code, Vec::new()));
        }
        let limit_u64 = u64::try_from(cap).unwrap_or(u64::MAX);
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(limit_u64.saturating_add(1))
            .read_to_vec()
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => format!("content is larger than {cap} bytes"),
                other => other.to_string(),
            })?;
        if bytes.len() > cap {
            return Err(format!("content is larger than {cap} bytes"));
        }
        Ok((code, bytes))
    }
}

impl crate::github::Http for MirrorHttp {
    fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
        if !url.starts_with("https://") {
            return Err(format!("refused to fetch {url}: mirrors must use https://"));
        }
        let (code, bytes) = self.fetch_raw(url, cap)?;
        Ok((code, bytes, None))
    }
}

/// A mirror base URL this client will fetch from: `https://`, ending in `/`, no credentials,
/// query, fragment, spaces or control characters, and a plain host (with optional port).
fn usable_mirror_base(url: &str) -> bool {
    if !url.starts_with("https://") || !url.ends_with('/') || url.len() > 256 {
        return false;
    }
    if !url.bytes().all(|b| b.is_ascii_graphic()) || url.contains(['?', '#']) {
        return false;
    }
    let rest = &url["https://".len()..];
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    !authority.contains('@')
        && !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !host.starts_with(['.', '-'])
        && port.is_none_or(|p| !p.is_empty() && p.parse::<u16>().is_ok())
}

/// Gets the bytes `r` names, trying in order: the cache, the caller's directories, the user's
/// Storage node (with retries, dialing `peer_hint` and the pin peers between attempts), and any
/// configured HTTPS mirrors. Bytes are returned only if they match `r.sha256` and `r.size`; a
/// match from the network is cached.
pub fn fetch_content(r: &ContentRef, cfg: &FetchConfig) -> Result<Vec<u8>, IdlStatus> {
    ladder(r, cfg).map(|(bytes, _)| bytes)
}

/// [`fetch_content`] with where the bytes came from.
fn ladder(r: &ContentRef, cfg: &FetchConfig) -> Result<(Vec<u8>, IdlSource), IdlStatus> {
    ladder_with(r, cfg, &MirrorHttp::default())
}

/// [`ladder`] with an injected HTTP client for the mirror step (tests pass a fake).
fn ladder_with(
    r: &ContentRef,
    cfg: &FetchConfig,
    mirror_http: &dyn crate::github::Http,
) -> Result<(Vec<u8>, IdlSource), IdlStatus> {
    if usize::try_from(r.size).map_or(true, |s| s > MAX_IDL) {
        return Err(IdlStatus::Unavailable(Unavailable::TooLarge));
    }
    if let Some(bytes) = cfg.cache_dir.as_deref().and_then(|d| from_cache(d, r)) {
        return Ok((bytes, IdlSource::Cache));
    }
    for dir in &cfg.byo_dirs {
        if let Some(bytes) = from_dir(dir, r) {
            remember(cfg, r, &bytes);
            return Ok((bytes, IdlSource::Dir(dir.clone())));
        }
    }
    let node_err = match try_storage_node(r, cfg) {
        Ok(bytes) => {
            remember(cfg, r, &bytes);
            return Ok((bytes, IdlSource::Storage));
        }
        Err(e) => e,
    };
    if !cfg.mirrors.is_empty() {
        let sha_hex = hex::encode(r.sha256);
        let mut mirror_mismatch: Option<IdlStatus> = None;
        for base in &cfg.mirrors {
            if !usable_mirror_base(base) {
                continue;
            }
            let url = format!("{base}{sha_hex}");
            let Ok((code, bytes, _)) = mirror_http.get(&url, MAX_IDL) else {
                continue;
            };
            if !(200..300).contains(&code) || bytes.len() > MAX_IDL {
                continue;
            }
            let got = sha256(&bytes);
            if got != r.sha256 || bytes.len() != r.size as usize {
                mirror_mismatch = Some(IdlStatus::HashMismatch {
                    expected: r.sha256,
                    got,
                });
                continue;
            }
            remember(cfg, r, &bytes);
            return Ok((bytes, IdlSource::Mirror(base.clone())));
        }
        if let Some(mismatch) = mirror_mismatch {
            return Err(mismatch);
        }
    }
    Err(node_err)
}

fn try_storage_node(r: &ContentRef, cfg: &FetchConfig) -> Result<Vec<u8>, IdlStatus> {
    let Some(api) = cfg.storage_api.as_deref() else {
        return Err(IdlStatus::Unavailable(Unavailable::NoStorageNode(
            "none configured".into(),
        )));
    };
    let node = StorageClient::with_timeouts(api, cfg.timeouts);
    let cid_text = cid::parts(&r.cid)
        .map(|_| cid::to_string(&r.cid))
        .map_err(|e| IdlStatus::Unavailable(Unavailable::BadCid(e)))?;
    let mut peers: Vec<Peer> = Vec::new();
    if let Some(hint) = r.peer_hint.as_deref().filter(|h| !h.is_empty()) {
        peers.push(Peer {
            id: bs58::encode(hint).into_string(),
            addrs: Vec::new(),
        });
    }
    peers.extend(cfg.pin_peers.iter().cloned());

    let attempts = cfg.backoff.len() + 1;
    let mut last = StorageError::Unreachable("not tried".into());
    for attempt in 0..attempts {
        if attempt > 0 {
            std::thread::sleep(cfg.backoff[attempt - 1]);
            // A stalled lookup is often cleared by dialing a known provider (kill-check, §5.3).
            for p in &peers {
                let _ = node.connect(&p.id, &p.addrs);
            }
        }
        match node.fetch(&cid_text, MAX_IDL, false) {
            Ok(bytes) => {
                let got = sha256(&bytes);
                if got != r.sha256 || bytes.len() != r.size as usize {
                    return Err(IdlStatus::HashMismatch {
                        expected: r.sha256,
                        got,
                    });
                }
                return Ok(bytes);
            }
            // Refusals that retrying won't change.
            Err(StorageError::TooLarge { .. }) => {
                return Err(IdlStatus::Unavailable(Unavailable::TooLarge));
            }
            // Unreachable node (connection refused or no reply on the first try): when retries
            // are configured, probe once and stop without sleeping on backoff so mirrors can
            // answer immediately. With a single attempt there is no backoff to skip.
            Err(e @ (StorageError::Unreachable(_) | StorageError::Timeout { .. }))
                if attempt == 0 && attempts > 1 && node.info().is_err() =>
            {
                let msg = e.to_string();
                return Err(IdlStatus::Unavailable(
                    if matches!(e, StorageError::Timeout { .. }) {
                        Unavailable::Timeout(msg)
                    } else {
                        Unavailable::NoStorageNode(msg)
                    },
                ));
            }
            Err(e) => last = e,
        }
    }
    Err(IdlStatus::Unavailable(match last {
        StorageError::Timeout { .. } => Unavailable::Timeout(format!("{attempts} tries")),
        StorageError::Unreachable(m) => Unavailable::NoStorageNode(m),
        other => Unavailable::NotFound(format!("{other} after {attempts} tries")),
    }))
}

/// Fetches and checks an entry's IDL. Never fails: the outcome is the status.
///
/// This knows only the reference, so it never reads git; prefer [`fetch_entry_idl`] when the
/// entry is at hand.
#[must_use]
pub fn fetch_idl(r: &ContentRef, cfg: &FetchConfig) -> IdlStatus {
    match fetch_content(r, cfg) {
        Ok(bytes) => parse_idl(&bytes),
        Err(status) => status,
    }
}

/// [`fetch_content`] for an entry, then (if `cfg.git_fallback`) its source repository: at the
/// recorded commit, then at `HEAD` ([`crate::git_idl`]). Git bytes are kept only if they hash
/// to `e.idl`, and are then cached like Storage's. On failure the ladder's status is returned
/// (the git fallback does not change what went wrong with Storage) with git's reason beside it.
pub fn fetch_entry_content(
    e: &Entry,
    cfg: &FetchConfig,
) -> Result<(Vec<u8>, IdlSource), (IdlStatus, Option<String>)> {
    fetch_entry_content_with(e, cfg, &crate::git_idl::GitHttp::default())
}

/// [`fetch_entry_content`] with the HTTP client the git fallback uses (tests pass a fake).
pub fn fetch_entry_content_with(
    e: &Entry,
    cfg: &FetchConfig,
    http: &dyn crate::github::Http,
) -> Result<(Vec<u8>, IdlSource), (IdlStatus, Option<String>)> {
    let status = match ladder(&e.idl, cfg) {
        Ok(found) => return Ok(found),
        Err(s @ IdlStatus::Unavailable(Unavailable::TooLarge)) => return Err((s, None)),
        Err(s) if !cfg.git_fallback => return Err((s, None)),
        Err(s) => s,
    };
    match crate::git_idl::fetch(http, &crate::git_idl::GitSource::of(e), &e.idl) {
        Ok((bytes, served)) => {
            remember(cfg, &e.idl, &bytes);
            Ok((bytes, IdlSource::Git(served)))
        }
        Err(note) => Err((status, Some(note))),
    }
}

/// Fetches, checks and parses an entry's IDL, with the git fallback. Never fails.
#[must_use]
pub fn fetch_entry_idl(e: &Entry, cfg: &FetchConfig) -> IdlFetch {
    fetch_entry_idl_with(e, cfg, &crate::git_idl::GitHttp::default())
}

/// [`fetch_entry_idl`] with the HTTP client the git fallback uses (tests pass a fake).
#[must_use]
pub fn fetch_entry_idl_with(e: &Entry, cfg: &FetchConfig, http: &dyn crate::github::Http) -> IdlFetch {
    match fetch_entry_content_with(e, cfg, http) {
        Ok((bytes, source)) => IdlFetch {
            status: parse_idl(&bytes),
            source: Some(source),
            git_note: None,
        },
        Err((status, git_note)) => IdlFetch {
            status,
            source: None,
            git_note,
        },
    }
}

/// Parses IDL bytes (already hash-checked) and classifies them: `Ok` for a known format,
/// `UnknownFormat` for any other JSON object, `ParseError` for anything else.
#[must_use]
pub fn parse_idl(bytes: &[u8]) -> IdlStatus {
    let v = match parse_limited(bytes) {
        Ok(v) => v,
        Err(e) => return IdlStatus::ParseError(e),
    };
    match crate::idl_format::detect(&v) {
        Err(e) => IdlStatus::ParseError(e),
        Ok(i) if i.format.is_known() => IdlStatus::Ok(v),
        Ok(_) => IdlStatus::UnknownFormat(v),
    }
}

/// Parses JSON of at most [`MAX_IDL`] bytes and [`MAX_DEPTH`] levels, refusing duplicate keys.
pub fn parse_limited(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_IDL {
        return Err(format!("larger than {MAX_IDL} bytes"));
    }
    let depth = max_depth(bytes);
    if depth > MAX_DEPTH {
        return Err(format!("nested {depth} levels deep (limit {MAX_DEPTH})"));
    }
    // Each key once: readers that keep the first and readers that keep the last of two equal
    // keys would see two different descriptors in one file.
    crate::apps::strict_json(bytes).map_err(|e| e.to_string())
}

/// Bracket nesting outside strings, without parsing.
fn max_depth(bytes: &[u8]) -> usize {
    let (mut depth, mut max, mut in_str, mut esc) = (0usize, 0usize, false, false);
    for &b in bytes {
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// Reads an entry's IDL from the on-disk blob cache only (zero network I/O).
/// Verifies size (`<= MAX_IDL` and `== r.size`) and SHA-256 against `r`; a cached file
/// that fails the check is dropped from disk and `None` is returned.
#[must_use]
pub fn fetch_cached_idl(r: &ContentRef, cache_dir: &Path) -> Option<IdlStatus> {
    if usize::try_from(r.size).map_or(true, |s| s > MAX_IDL) {
        return None;
    }
    let bytes = from_cache(cache_dir, r)?;
    Some(parse_idl(&bytes))
}

fn from_cache(dir: &Path, r: &ContentRef) -> Option<Vec<u8>> {
    let path = dir.join(hex::encode(r.sha256));
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() <= MAX_IDL && bytes.len() == r.size as usize && sha256(&bytes) == r.sha256 {
        Some(bytes)
    } else {
        let _ = std::fs::remove_file(&path);
        None
    }
}

fn from_dir(dir: &Path, r: &ContentRef) -> Option<Vec<u8>> {
    for item in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(meta) = item.metadata() else { continue };
        if !meta.is_file() || meta.len() != u64::from(r.size) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(item.path())
            && sha256(&bytes) == r.sha256
        {
            return Some(bytes);
        }
    }
    None
}

/// Caches content by its hash. Best effort: a cache that can't be written costs a refetch.
fn remember(cfg: &FetchConfig, r: &ContentRef, bytes: &[u8]) {
    let Some(dir) = cfg.cache_dir.as_deref() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(hex::encode(r.sha256));
    let tmp = dir.join(format!(".{}.tmp", hex::encode(r.sha256)));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// An IDL ready to upload: canonical bytes and the name Storage will hold them under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedIdl {
    pub bytes: Vec<u8>,
    pub filename: String,
    pub sha256: [u8; 32],
    /// Its format. `IdlFormat::Unknown` is accepted (callers may warn): a registry that
    /// refused formats it doesn't know would refuse the next one.
    pub info: IdlInfo,
}

/// Canonicalizes (RFC 8785) an IDL file's bytes and checks it is a JSON object within the
/// limits, in any format. The canonical form and the hash do not depend on the format.
///
/// The upload name, which goes into the CID, is fixed by the content so identical IDLs get
/// identical CIDs (DESIGN §5.2): `<name>-<version>.idl.json` for a known format (v1: the
/// program version; v2: the format version `2`), `idl-<first 16 hex of sha256>.idl.json` for
/// an unknown one, whose fields are not checked.
pub fn prepare_idl(raw: &[u8]) -> Result<PreparedIdl, String> {
    let bytes = crate::jcs::canonicalize(raw)?;
    if bytes.len() > MAX_IDL {
        return Err(format!(
            "the IDL is {} bytes canonicalized; the limit is {MAX_IDL}",
            bytes.len()
        ));
    }
    let status = parse_idl(&bytes);
    let Some(info) = status.info() else {
        return Err(match status {
            IdlStatus::ParseError(e) => e,
            other => other.to_string(),
        });
    };
    let sha256 = sha256(&bytes);
    let filename = if info.format.is_known() {
        let part = |k: &str, s: Option<&str>| -> Result<String, String> {
            let s = s.unwrap_or_default();
            if s.is_empty()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
                || s.len() > 64
            {
                return Err(format!(
                    "the IDL's `{k}` must be 1–64 characters of a-z, 0-9, '-', '_' or '.'"
                ));
            }
            Ok(s.to_owned())
        };
        let version = match info.format {
            IdlFormat::SpelV2 => info.format_version.as_deref(),
            _ => info.program_version.as_deref(),
        };
        format!(
            "{}-{}.idl.json",
            part("name", info.name.as_deref())?,
            part("version", version)?
        )
    } else {
        format!("idl-{}.idl.json", &hex::encode(sha256)[..16])
    };
    Ok(PreparedIdl {
        bytes,
        filename,
        sha256,
        info,
    })
}

/// Uploads a prepared IDL to the user's node, waits for the node to have an address and
/// re-announces, and returns the on-chain reference (with the node as `peer_hint`).
pub fn publish(
    node: &StorageClient,
    idl: &PreparedIdl,
    reachable_within: Duration,
) -> Result<ContentRef, String> {
    let cid_text = node
        .upload(&idl.filename, &idl.bytes)
        .map_err(|e| e.to_string())?;
    let cid_bytes = cid::parse(&cid_text)?;
    let info = node
        .wait_reachable(reachable_within)
        .map_err(|e| e.to_string())?;
    node.reannounce(&cid_text).map_err(|e| e.to_string())?;
    let peer_hint = bs58::decode(&info.id)
        .into_vec()
        .ok()
        .filter(|p| !p.is_empty() && p.len() <= lezreg_types::limits::PEER_HINT);
    Ok(ContentRef {
        cid: cid_bytes,
        sha256: idl.sha256,
        size: u32::try_from(idl.bytes.len()).map_err(|_| "too large")?,
        peer_hint,
    })
}

impl PreparedIdl {
    /// This IDL's Logos Storage address, computed without a node: the CID a Logos Storage
    /// v0.5.3 node returns when it is uploaded the way [`publish`] uploads it (its canonical
    /// bytes, its [`filename`](Self::filename), [`IDL_MIME`](crate::storage::IDL_MIME)). A
    /// pinning node that later reads the same file from the author's repository and uploads it
    /// serves it at exactly this address.
    #[must_use]
    pub fn storage_cid(&self) -> Vec<u8> {
        cid::storage_manifest_cid_v053(&self.bytes, &self.filename, crate::storage::IDL_MIME)
            .expect("a prepared IDL is a non-empty JSON object")
    }

    /// The on-chain reference for registering [`storage_cid`](Self::storage_cid) with no
    /// upload (and so no pinning peer to name).
    pub fn local_ref(&self) -> Result<ContentRef, String> {
        Ok(ContentRef {
            cid: self.storage_cid(),
            sha256: self.sha256,
            size: u32::try_from(self.bytes.len()).map_err(|_| "the IDL is too large")?,
            peer_hint: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lezreg-idl-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn reference(bytes: &[u8]) -> ContentRef {
        ContentRef {
            cid: cid::raw_cid(bytes),
            sha256: sha256(bytes),
            size: bytes.len() as u32,
            peer_hint: None,
        }
    }

    fn offline(cache: Option<PathBuf>, byo: Vec<PathBuf>) -> FetchConfig {
        FetchConfig {
            storage_api: None,
            mirrors: vec![],
            cache_dir: cache,
            byo_dirs: byo,
            pin_peers: vec![],
            backoff: vec![],
            timeouts: Default::default(),
            git_fallback: false,
        }
    }

    const IDL: &[u8] = br#"{"version":"0.1.0","name":"toy","instructions":[{"name":"go","accounts":[],"args":[]}]}"#;
    const OURS: &[u8] = include_bytes!("../../../idl/lez_program_registry.idl.json");
    const V2: &[u8] = include_bytes!("../../fixtures/idl/spel-v2-state-entry.json");
    const V2_NO_STATE: &[u8] = include_bytes!("../../fixtures/idl/spel-v2-no-state.json");
    const UNKNOWN: &[u8] = include_bytes!("../../fixtures/idl/unknown-object.json");

    /// The registry's own v2 IDL, uploaded by `lezreg idl push` to a Logos Storage v0.5.3 node
    /// (2026-12-27): the address computed here is the one the node gave.
    #[test]
    fn storage_cid_is_the_v053_nodes() {
        let p = prepare_idl(include_bytes!("../../../idl/lez_program_registry.v2.json")).unwrap();
        assert_eq!(p.filename, "lez_program_registry-2.idl.json");
        assert_eq!(p.bytes.len(), 10_292);
        assert_eq!(
            cid::to_string(&p.storage_cid()),
            "zDvZRwzkzu2ZDtuSGmxvz63hWZBcDmidGKvADKtsUZL8rwLXb5ee"
        );
        let r = p.local_ref().unwrap();
        assert_eq!((r.sha256, r.size, r.peer_hint), (p.sha256, 10_292, None));
    }
    const GARBAGE: &[u8] = include_bytes!("../../fixtures/idl/garbage.json");

    #[test]
    fn a_directory_copy_is_used_only_if_its_hash_matches_and_is_then_cached() {
        let byo = tmpdir("byo");
        let cache = tmpdir("cache");
        std::fs::write(byo.join("decoy.json"), br#"{"version":"0.1.0","name":"toz","instructions":[{"name":"go","accounts":[],"args":[]}]}"#).unwrap();
        let r = reference(IDL);
        assert!(matches!(
            fetch_idl(&r, &offline(Some(cache.clone()), vec![byo.clone()])),
            IdlStatus::Unavailable(Unavailable::NoStorageNode(_))
        ));
        std::fs::write(byo.join("toy.idl.json"), IDL).unwrap();
        assert!(matches!(
            fetch_idl(&r, &offline(Some(cache.clone()), vec![byo.clone()])),
            IdlStatus::Ok(_)
        ));
        std::fs::remove_dir_all(&byo).unwrap();
        assert!(
            matches!(
                fetch_idl(&r, &offline(Some(cache), vec![])),
                IdlStatus::Ok(_)
            ),
            "served from the cache"
        );
    }

    #[test]
    fn a_tampered_cache_file_is_ignored() {
        let cache = tmpdir("tamper");
        let r = reference(IDL);
        let path = cache.join(hex::encode(r.sha256));
        std::fs::write(&path, b"{\"evil\":1}").unwrap();
        assert!(matches!(
            fetch_idl(&r, &offline(Some(cache), vec![])),
            IdlStatus::Unavailable(_)
        ));
        assert!(!path.exists(), "a cache entry that fails hash/size check is dropped");
    }

    #[test]
    fn an_oversized_reference_is_refused_without_fetching() {
        let mut r = reference(IDL);
        r.size = (MAX_IDL + 1) as u32;
        assert_eq!(
            fetch_idl(&r, &offline(None, vec![])),
            IdlStatus::Unavailable(Unavailable::TooLarge)
        );
    }

    #[test]
    fn parse_checks_shape_and_depth() {
        assert!(matches!(parse_idl(b"[]"), IdlStatus::ParseError(_)));
        assert!(matches!(parse_idl(GARBAGE), IdlStatus::ParseError(_)));
        // A JSON object in no known format is available, not unparseable.
        let s = parse_idl(br#"{"name":"x","version":"1"}"#);
        assert!(matches!(s, IdlStatus::UnknownFormat(_)));
        assert_eq!(s.label(), "unknown-format");
        assert_eq!(s.to_string(), "available, format not recognised");
        assert!(s.calls().is_empty());
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(
            matches!(parse_idl(deep.as_bytes()), IdlStatus::ParseError(e) if e.contains("nested"))
        );
        assert!(matches!(parse_idl(IDL), IdlStatus::Ok(_)));
    }

    #[test]
    fn prepare_canonicalizes_and_names_the_file() {
        let pretty =
            b"{\n  \"name\": \"toy\",\n  \"version\": \"0.1.0\",\n  \"instructions\": []\n}";
        let p = prepare_idl(pretty).unwrap();
        assert_eq!(p.filename, "toy-0.1.0.idl.json");
        assert_eq!(
            p.bytes,
            br#"{"instructions":[],"name":"toy","version":"0.1.0"}"#
        );
        assert_eq!(
            prepare_idl(&p.bytes).unwrap(),
            p,
            "canonical input is a fixed point"
        );
        assert!(prepare_idl(br#"{"name":"../x","version":"1","instructions":[]}"#).is_err());
    }

    #[test]
    fn every_format_is_classified_and_reported() {
        for (bytes, label, format, version) in [
            (OURS, "ok", IdlFormat::SpelV1, Some("0.1.0")),
            (V2, "ok", IdlFormat::SpelV2, Some("2")),
            (V2_NO_STATE, "ok", IdlFormat::SpelV2, Some("2")),
            (UNKNOWN, "unknown-format", IdlFormat::Unknown, None),
        ] {
            let s = parse_idl(bytes);
            assert_eq!(s.label(), label);
            let i = s.info().unwrap();
            assert_eq!((i.format, i.format_version.as_deref()), (format, version));
            assert_eq!(s.calls().is_empty(), !format.is_known());
            assert!(s.idl().is_some());
        }
        let g = parse_idl(GARBAGE);
        assert_eq!((g.label(), g.info(), g.idl()), ("unparseable", None, None));
        assert!(g.to_string().starts_with("not a usable IDL"));
        assert!(prepare_idl(GARBAGE).is_err());
    }

    /// RFC 8785 canonicalization, the sha256 and the CID check don't depend on the format:
    /// a reformatted copy canonicalizes to the same bytes, and the fetch ladder keeps exactly
    /// the bytes the reference names, whatever they are.
    #[test]
    fn canonical_form_hash_and_fetch_check_are_format_independent() {
        for (tag, raw, filename) in [
            ("v1", OURS, Some("lez_program_registry-0.1.0.idl.json")),
            ("v2", V2, Some("lez_program_registry-2.idl.json")),
            ("v2n", V2_NO_STATE, Some("lez_program_registry-2.idl.json")),
            ("unk", UNKNOWN, None),
        ] {
            let p = prepare_idl(raw).unwrap();
            let pretty = serde_json::to_vec_pretty(&parse_limited(raw).unwrap()).unwrap();
            assert_ne!(pretty, p.bytes);
            assert_eq!(
                prepare_idl(&pretty).unwrap(),
                p,
                "{tag}: reformatting changes nothing"
            );
            assert_eq!(
                prepare_idl(&p.bytes).unwrap(),
                p,
                "{tag}: canonical is a fixed point"
            );
            assert_eq!(p.sha256, sha256(&p.bytes));
            let want = filename.map_or_else(
                || format!("idl-{}.idl.json", &hex::encode(p.sha256)[..16]),
                str::to_owned,
            );
            assert_eq!(p.filename, want, "{tag}");

            let r = reference(&p.bytes);
            assert_eq!(cid::raw_sha256(&r.cid), Some(p.sha256));
            let byo = tmpdir(&format!("fmt-{tag}"));
            std::fs::write(byo.join("pretty.json"), &pretty).unwrap();
            assert!(
                matches!(
                    fetch_idl(&r, &offline(None, vec![byo.clone()])),
                    IdlStatus::Unavailable(_)
                ),
                "{tag}: the same IDL in other bytes is not the content"
            );
            std::fs::write(byo.join("canonical.json"), &p.bytes).unwrap();
            let got = fetch_idl(&r, &offline(None, vec![byo]));
            assert_eq!(got.info(), Some(p.info.clone()), "{tag}");
        }
    }

    /// GitHub raw URLs → bodies; anything else 404. Counts requests.
    struct RawFake(Vec<(String, Vec<u8>)>, std::cell::Cell<usize>);

    impl crate::github::Http for RawFake {
        fn get(&self, url: &str, _cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
            self.1.set(self.1.get() + 1);
            Ok(self
                .0
                .iter()
                .find(|(u, _)| u == url)
                .map_or((404, Vec::new(), None), |(_, b)| (200, b.clone(), None)))
        }
    }

    fn entry(idl: ContentRef) -> Entry {
        Entry {
            schema: 1,
            kind: 0,
            flags: 0,
            program: lezreg_types::AccountId([1; 32]),
            author: lezreg_types::AccountId([2; 32]),
            registrant: lezreg_types::AccountId([2; 32]),
            name: "toy".into(),
            version: "0.1.0".into(),
            author_label: String::new(),
            description: String::new(),
            tags: Vec::new(),
            idl,
            source: lezreg_types::SourceRef {
                repo: "https://github.com/o/r".into(),
                commit: vec![0xcd; 20],
                docker_root: ".".into(),
                archive: None,
            },
            build: Default::default(),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        }
    }

    #[test]
    fn git_serves_a_matching_copy_after_storage_and_it_is_cached() {
        let canon = prepare_idl(IDL).unwrap().bytes;
        let pretty = serde_json::to_vec_pretty(&parse_limited(IDL).unwrap()).unwrap();
        let at = |p: &str| format!("https://raw.githubusercontent.com/o/r/{}/{p}", "cd".repeat(20));
        let http = RawFake(
            vec![
                (at("lezreg.toml"), b"[program]\nname = \"toy\"\nidl = \"idl/toy.json\"\n".to_vec()),
                (at("idl/toy.json"), pretty),
            ],
            Default::default(),
        );
        let e = entry(reference(&canon));
        let cache = tmpdir("git-cache");
        let mut cfg = offline(Some(cache.clone()), vec![]);

        // Off: nothing is asked, the ladder's status stands.
        let f = fetch_entry_idl_with(&e, &cfg, &http);
        assert!(matches!(f.status, IdlStatus::Unavailable(Unavailable::NoStorageNode(_))));
        assert_eq!((f.source, f.git_note, http.1.get()), (None, None, 0));

        cfg.git_fallback = true;
        let f = fetch_entry_idl_with(&e, &cfg, &http);
        assert!(matches!(f.status, IdlStatus::Ok(_)), "{:?}", f.status);
        let Some(IdlSource::Git(served)) = &f.source else { panic!("{:?}", f.source) };
        assert_eq!((served.git_ref.as_str(), served.path.as_str()), (&*"cd".repeat(20), "idl/toy.json"));
        assert_eq!(f.source.as_ref().unwrap().label(), "git");
        assert_eq!(std::fs::read(cache.join(hex::encode(e.idl.sha256))).unwrap(), canon, "canonical bytes cached");

        // Next time the cache answers, before git.
        let asked = http.1.get();
        let f = fetch_entry_idl_with(&e, &cfg, &http);
        assert_eq!((f.source, http.1.get()), (Some(IdlSource::Cache), asked));
    }

    #[test]
    fn a_failed_git_fallback_keeps_the_ladder_status_and_says_why() {
        let other = entry(reference(br#"{"name":"other","version":"1","instructions":[]}"#));
        let at = |p: &str| format!("https://raw.githubusercontent.com/o/r/HEAD/{p}");
        let http = RawFake(
            vec![
                (at("lezreg.toml"), b"[program]\nname = \"toy\"\nidl = \"toy.json\"\n".to_vec()),
                (at("toy.json"), IDL.to_vec()),
            ],
            Default::default(),
        );
        let cfg = FetchConfig { git_fallback: true, ..offline(None, vec![]) };
        let f = fetch_entry_idl_with(&other, &cfg, &http);
        assert!(matches!(f.status, IdlStatus::Unavailable(Unavailable::NoStorageNode(_))));
        assert_eq!(f.source, None);
        assert!(f.git_note.unwrap().contains("not the IDL the chain names"));

        let mut big = other.clone();
        big.idl.size = (MAX_IDL + 1) as u32;
        let before = http.1.get();
        let f = fetch_entry_idl_with(&big, &cfg, &http);
        assert_eq!(f.status, IdlStatus::Unavailable(Unavailable::TooLarge));
        assert_eq!((f.git_note, http.1.get()), (None, before), "too large: git not tried");
    }

    #[test]
    fn h3_fetched_idls_refuse_duplicate_keys_and_deep_nesting() {
        assert!(parse_limited(br#"{"format":"lezreg-app/1","release":{"version":"1.0.0"},"release":{"version":"9.9.9"}}"#).is_err());
        let deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
        assert!(parse_limited(deep.as_bytes()).is_err());
        assert!(parse_limited(br#"{"a":{"b":1},"c":2}"#).is_ok());
    }

    #[test]
    fn mirror_match_is_used_and_cached() {
        let r = reference(IDL);
        let cache = tmpdir("mirror-ok");
        let base = "https://mirror.example/blob/";
        let url = format!("{base}{}", hex::encode(r.sha256));
        let http = RawFake(vec![(url, IDL.to_vec())], Default::default());
        let mut cfg = offline(Some(cache.clone()), vec![]);
        cfg.mirrors = vec![base.to_owned()];

        let (bytes, src) = ladder_with(&r, &cfg, &http).expect("mirror match");
        assert_eq!(bytes, IDL);
        assert_eq!(src, IdlSource::Mirror(base.to_owned()));
        assert_eq!(src.label(), "mirror");
        assert_eq!(http.1.get(), 1);
        assert_eq!(std::fs::read(cache.join(hex::encode(r.sha256))).unwrap(), IDL);

        // Next fetch hits the cache and does not ask the mirror again.
        let (bytes2, src2) = ladder_with(&r, &cfg, &http).expect("cache hit");
        assert_eq!(bytes2, IDL);
        assert_eq!(src2, IdlSource::Cache);
        assert_eq!(http.1.get(), 1);
    }

    #[test]
    fn mirror_wrong_bytes_are_refused_and_not_cached() {
        let r = reference(IDL);
        let cache = tmpdir("mirror-bad");
        let bad_base = "https://bad.mirror.example/blob/";
        let good_base = "https://good.mirror.example/blob/";
        let hex_hash = hex::encode(r.sha256);
        let tampered = br#"{"version":"0.1.0","name":"evil","instructions":[]}"#;

        // Single mirror with wrong bytes: refused and nothing cached.
        let http_bad = RawFake(
            vec![(format!("{bad_base}{hex_hash}"), tampered.to_vec())],
            Default::default(),
        );
        let mut cfg = offline(Some(cache.clone()), vec![]);
        cfg.mirrors = vec![
            "http://insecure.example/blob/".into(),
            "https://no-slash.example/blob".into(),
            bad_base.to_owned(),
        ];
        let err = ladder_with(&r, &cfg, &http_bad).unwrap_err();
        assert!(matches!(err, IdlStatus::HashMismatch { expected, got } if expected == r.sha256 && got == sha256(tampered)));
        assert_eq!(http_bad.1.get(), 1, "insecure and no-slash mirrors are skipped");
        assert!(!cache.join(&hex_hash).exists(), "mismatched bytes are never cached");

        // Bad mirror followed by a good mirror: bad bytes refused, good mirror used and cached.
        let http_both = RawFake(
            vec![
                (format!("{bad_base}{hex_hash}"), tampered.to_vec()),
                (format!("{good_base}{hex_hash}"), IDL.to_vec()),
            ],
            Default::default(),
        );
        cfg.mirrors = vec![bad_base.to_owned(), good_base.to_owned()];
        let (bytes, src) = ladder_with(&r, &cfg, &http_both).expect("falls through to good mirror");
        assert_eq!(bytes, IDL);
        assert_eq!(src, IdlSource::Mirror(good_base.to_owned()));
        assert_eq!(std::fs::read(cache.join(&hex_hash)).unwrap(), IDL);
    }

    #[test]
    fn mirror_is_used_at_once_when_node_is_down_without_waiting_on_backoff() {
        let r = reference(IDL);
        let base = "https://mirror.example/blob/";
        let hex_hash = hex::encode(r.sha256);
        let http = RawFake(vec![(format!("{base}{hex_hash}"), IDL.to_vec())], Default::default());

        // Case 1: connection refused (nothing listening on port 1).
        let cfg_refused = FetchConfig {
            storage_api: Some("http://127.0.0.1:1/api/storage/v1".into()),
            mirrors: vec![base.to_owned()],
            cache_dir: None,
            byo_dirs: vec![],
            pin_peers: vec![],
            backoff: vec![Duration::from_secs(30), Duration::from_secs(60)],
            timeouts: crate::storage::Timeouts {
                manifest: Duration::from_millis(200),
                stream: Duration::from_millis(200),
                dial: Duration::from_millis(200),
            },
            git_fallback: false,
        };
        let t0 = std::time::Instant::now();
        let (bytes, src) = ladder_with(&r, &cfg_refused, &http).expect("mirror after refused node");
        assert_eq!(bytes, IDL);
        assert_eq!(src, IdlSource::Mirror(base.to_owned()));
        assert!(t0.elapsed() < Duration::from_secs(5), "did not sleep on backoff: {:?}", t0.elapsed());

        // Case 2: node accepts TCP and sends no reply (timeout on fetch + info, no backoff sleep).
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let _silent = std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten().take(4) {
                held.push(stream);
            }
            std::thread::sleep(Duration::from_secs(2));
        });
        let cfg_silent = FetchConfig {
            storage_api: Some(format!("http://{addr}/api/storage/v1")),
            ..cfg_refused
        };
        let t1 = std::time::Instant::now();
        let (bytes2, src2) = ladder_with(&r, &cfg_silent, &http).expect("mirror after silent node");
        assert_eq!(bytes2, IDL);
        assert_eq!(src2, IdlSource::Mirror(base.to_owned()));
        assert!(t1.elapsed() < Duration::from_secs(5), "did not sleep on backoff: {:?}", t1.elapsed());
    }

    #[test]
    fn mirror_http_client_reads_limits_and_refuses_http_and_redirects() {
        use std::io::{Read as _, Write as _};
        use crate::github::Http as _;

        let client = MirrorHttp::default();
        assert!(client.get("http://127.0.0.1:1/blob/aa", MAX_IDL).is_err(), "Http::get refuses plain http");

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp: Vec<u8> = if req.starts_with("GET /ok ") {
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", IDL.len())
                        .into_bytes()
                        .into_iter()
                        .chain(IDL.iter().copied())
                        .collect()
                } else if req.starts_with("GET /redirect ") {
                    b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                } else if req.starts_with("GET /big ") {
                    let big = vec![b'x'; MAX_IDL + 16];
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", big.len())
                        .into_bytes()
                        .into_iter()
                        .chain(big)
                        .collect()
                } else {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                };
                let _ = stream.write_all(&resp);
            }
        });

        let (code, bytes) = client.fetch_raw(&format!("http://{addr}/ok"), MAX_IDL).unwrap();
        assert_eq!((code, bytes.as_slice()), (200, IDL));
        let (code404, body404) = client.fetch_raw(&format!("http://{addr}/missing"), MAX_IDL).unwrap();
        assert_eq!((code404, body404.is_empty()), (404, true));
        let (code302, body302) = client.fetch_raw(&format!("http://{addr}/redirect"), MAX_IDL).unwrap();
        assert_eq!((code302, body302.is_empty()), (302, true), "redirects are not followed");
        assert!(client.fetch_raw(&format!("http://{addr}/big"), MAX_IDL).is_err(), "bodies over MAX_IDL are refused");
    }

    #[test]
    fn single_attempt_skips_extra_node_info_probe_on_hung_node() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let r = reference(IDL);
        let base = "https://mirror.example/blob/";
        let hex_hash = hex::encode(r.sha256);
        let http = RawFake(vec![(format!("{base}{hex_hash}"), IDL.to_vec())], Default::default());

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_bg = Arc::clone(&accepted);
        let _silent = std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten().take(4) {
                accepted_bg.fetch_add(1, Ordering::SeqCst);
                held.push(stream);
            }
            std::thread::sleep(Duration::from_secs(2));
        });

        let cfg = FetchConfig {
            storage_api: Some(format!("http://{addr}/api/storage/v1")),
            mirrors: vec![base.to_owned()],
            cache_dir: None,
            byo_dirs: vec![],
            pin_peers: vec![],
            backoff: Vec::new(),
            timeouts: crate::storage::Timeouts {
                manifest: Duration::from_millis(150),
                stream: Duration::from_millis(150),
                dial: Duration::from_millis(150),
            },
            git_fallback: false,
        };
        let (bytes, src) = ladder_with(&r, &cfg, &http).expect("falls through to mirror");
        assert_eq!(bytes, IDL);
        assert_eq!(src, IdlSource::Mirror(base.to_owned()));
        assert_eq!(
            accepted.load(Ordering::SeqCst),
            1,
            "single attempt (empty backoff) must not make an extra node.info() probe"
        );
    }

    #[test]
    fn r043_2_warm_disk_cache_serves_idl_with_zero_network_fetches() {
        let cache = tmpdir("warm-disk");
        let desc = br#"{"format":"lezreg-app/1","module":"vesting_ui","title":"Vest","description":"vesting"}"#;
        let r = reference(desc);
        let base = "https://mirror.example/blob/";
        let url = format!("{base}{}", hex::encode(r.sha256));

        // Cold read: populates the on-disk cache via the mirror (1 network call).
        let cold_http = RawFake(vec![(url.clone(), desc.to_vec())], Default::default());
        let cfg = FetchConfig {
            storage_api: None,
            mirrors: vec![base.to_owned()],
            cache_dir: Some(cache.clone()),
            byo_dirs: vec![],
            pin_peers: vec![],
            backoff: Vec::new(),
            timeouts: Default::default(),
            git_fallback: false,
        };
        let (bytes, src) = ladder_with(&r, &cfg, &cold_http).expect("cold fetch hits mirror");
        assert_eq!(bytes, desc);
        assert_eq!(src, IdlSource::Mirror(base.to_owned()));
        assert_eq!(cold_http.1.get(), 1);

        // Warm read after restart: fetch_cached_idl and ladder_with both serve from disk with 0 network calls.
        let cached = fetch_cached_idl(&r, &cache).expect("warm cache hit");
        assert!(cached.idl().is_some());

        let warm_http = RawFake(vec![(url, desc.to_vec())], Default::default());
        let (bytes2, src2) = ladder_with(&r, &cfg, &warm_http).expect("warm fetch hits cache");
        assert_eq!(bytes2, desc);
        assert_eq!(src2, IdlSource::Cache);
        assert_eq!(warm_http.1.get(), 0, "warm disk cache must make zero network fetches");

        // Corrupting the cached file causes it to be rejected and dropped from disk.
        let path = cache.join(hex::encode(r.sha256));
        std::fs::write(&path, b"corrupted").unwrap();
        assert!(fetch_cached_idl(&r, &cache).is_none());
        assert!(!path.exists(), "corrupt cached blob must be dropped");
        let _ = std::fs::remove_dir_all(&cache);
    }
}
