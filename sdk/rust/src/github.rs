//! What the Basecamp module and `lezreg` fetch for an app's three checks (PLAN-APP-REGISTRY-v2
//! §4.1, legs 2 and 3) and for a held-in-trust claim: the repository's default-branch
//! `metadata.json`, its `.well-known/lns-claim.txt`, its `HEAD` commit and its release files'
//! SHA-256 digests, all from GitHub over HTTPS and from nowhere else.
//!
//! - Only `https://github.com/<owner>/<repo>` repositories are fetched; any other repository is
//!   "not checked" (the verdict stays Unchecked, never Verified).
//! - Every URL is built here from the validated owner and repo, on exactly two hosts:
//!   `raw.githubusercontent.com` (`metadata.json` at `HEAD`) and `api.github.com` (the releases
//!   list). Redirects are refused (a renamed repository reads as unavailable), no proxy is used,
//!   each request has a connect and an overall timeout, and every body is size-capped.
//! - The releases API gives each asset's `digest` (`sha256:<hex>`): that is the release evidence
//!   (`DigestOnly`), so a passing check is `verified_digest`; Basecamp checks the full package
//!   (Merkle root, manifest) when it is installed or a `.lgx` is given.
//! - A 404 means "the repository has none"; a refusal, rate limit, timeout, oversize body or a
//!   missing digest means "could not check" (Unchecked), never a mismatch.

use std::time::Duration;

use crate::app_verify::{ClaimFileInput, ObservedReleaseFile, ReleaseCheckInput, ReleaseFileEvidence, RepoMetadataInput};
use serde_json::Value;

/// Largest `metadata.json` read.
pub const METADATA_CAP: usize = 64 * 1024;
/// Largest releases list read (10 releases with their notes and assets).
pub const RELEASES_CAP: usize = 2 * 1024 * 1024;
/// Releases read per check: the newest ten, drafts excluded by GitHub for anonymous readers.
pub const RELEASES_PER_PAGE: u32 = 10;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest `.well-known/lns-claim.txt` read.
pub const CLAIM_FILE_CAP: usize = 4 * 1024;
/// Largest commit answer read (`/commits/HEAD`).
pub const COMMIT_CAP: usize = 512 * 1024;
const USER_AGENT: &str = "lezreg";

/// An HTTP GET with a body cap: `(status, body)`, or why nothing came back. The module uses
/// [`Https`]; tests use fixtures.
pub trait Http {
    fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String>;
}

/// The real client: HTTPS GETs to the two GitHub hosts only, no redirects (a moved repository
/// reads as unavailable, never as another repository), no proxy from the environment.
pub struct Https {
    agent: ureq::Agent,
    user_agent: &'static str,
}

impl Default for Https {
    fn default() -> Self {
        Self::with_user_agent(USER_AGENT)
    }
}

impl Https {
    /// The client, sending `user_agent` (GitHub asks every client to name itself).
    #[must_use]
    pub fn with_user_agent(user_agent: &'static str) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(REQUEST_TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .proxy(None)
            .build();
        Self { agent: config.into(), user_agent }
    }
}

impl Http for Https {
    /// `(status, body, x-ratelimit-remaining)`.
    fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
        if !allowed_url(url) {
            return Err(format!("refused to fetch {url}: only raw.githubusercontent.com and api.github.com over https"));
        }
        let mut resp = self
            .agent
            .get(url)
            .header("User-Agent", self.user_agent)
            .header("Accept", "application/vnd.github+json, application/json, text/plain")
            .call()
            .map_err(|e| format!("{}: {e}", host_of(url)))?;
        let status = resp.status().as_u16();
        let remaining = resp
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let limit = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
        let body = resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| match e {
            ureq::Error::BodyExceedsLimit(_) => format!("{}: answer larger than {cap} bytes", host_of(url)),
            other => format!("{}: {other}", host_of(url)),
        })?;
        if body.len() > cap {
            return Err(format!("{}: answer larger than {cap} bytes", host_of(url)));
        }
        Ok((status, body, remaining))
    }
}

fn host_of(url: &str) -> &str {
    url.strip_prefix("https://").and_then(|r| r.split('/').next()).unwrap_or("GitHub")
}

/// The only URLs the module fetches: the two hosts, a path of plain segments (no `.`/`..`, no
/// empty segment, no percent-escape, fragment or other character), and at most the releases
/// list's `?per_page=<n>` (N12).
pub fn allowed_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://raw.githubusercontent.com/")
        .or_else(|| url.strip_prefix("https://api.github.com/repos/"))
    else {
        return false;
    };
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    query.is_none_or(|q| q.strip_prefix("per_page=").is_some_and(|n| !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit())))
        && !path.is_empty()
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != ".." && seg.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
}

/// Whether `owner` and `repo` are names GitHub allows (what [`github_repo`] returns): every
/// `fetch_*` checks them again, so no caller can build a path from anything else (N12).
pub fn owner_repo_ok(owner: &str, repo: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 39
        && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !owner.starts_with('-')
        && !repo.is_empty()
        && repo.len() <= 100
        && repo != "."
        && repo != ".."
        && repo.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn bad_repo(owner: &str, repo: &str) -> String {
    format!("'{}/{}' is not a GitHub owner and repository", crate::text::shown(owner), crate::text::shown(repo))
}

/// `(owner, repo)` of a `https://github.com/<owner>/<repo>` repository URL (an optional `.git`
/// or trailing `/`), or `None` for anything else: another host, `http://`, credentials, a port,
/// a query, more path, or characters GitHub does not allow in names.
pub fn github_repo(url: &str) -> Option<(String, String)> {
    let rest = url.trim().strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com") {
        return None;
    }
    let path = path.trim_end_matches('/');
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    // As written: GitHub's hosts match names in any case.
    owner_repo_ok(owner, repo).then(|| (owner.to_owned(), repo.to_owned()))
}

/// A relative path inside the repository (`metadata.json`, `ui/metadata.json`): plain segments
/// only, no `..`, at most 128 bytes.
pub fn metadata_path_ok(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 128
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
}

pub fn metadata_url(owner: &str, repo: &str, path: &str) -> String {
    format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/{path}")
}

pub fn releases_url(owner: &str, repo: &str) -> String {
    format!("https://api.github.com/repos/{owner}/{repo}/releases?per_page={RELEASES_PER_PAGE}")
}

/// The repository's claim file at `HEAD`: `transfer lns:<name> to <AccountId>`, committed by
/// whoever controls the repository (PLAN-APP-REGISTRY-v2 §4.3).
pub fn claim_file_url(owner: &str, repo: &str) -> String {
    format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/.well-known/lns-claim.txt")
}

/// The `HEAD` commit of the default branch.
pub fn head_commit_url(owner: &str, repo: &str) -> String {
    format!("https://api.github.com/repos/{owner}/{repo}/commits/HEAD")
}

fn limited(status: u16, remaining: Option<&str>) -> bool {
    status == 429 || (status == 403 && remaining.is_some_and(|r| r.trim() == "0"))
}

/// Leg 2's input: the default branch's `metadata.json`, read from `raw.githubusercontent.com`.
pub fn fetch_metadata(http: &dyn Http, owner: &str, repo: &str, path: &str) -> RepoMetadataInput {
    if !owner_repo_ok(owner, repo) {
        return RepoMetadataInput::Unavailable(bad_repo(owner, repo));
    }
    if !metadata_path_ok(path) {
        return RepoMetadataInput::Unavailable(format!("metadata path '{}' is not a plain relative path", crate::text::shown(path)));
    }
    match http.get(&metadata_url(owner, repo, path), METADATA_CAP) {
        Err(e) => RepoMetadataInput::Unavailable(e),
        Ok((200, body, _)) => match String::from_utf8(body) {
            Ok(text) => RepoMetadataInput::Present(text),
            Err(_) => RepoMetadataInput::Unavailable(format!("{path} is not UTF-8 text")),
        },
        Ok((404, _, _)) => RepoMetadataInput::Missing,
        Ok((status, _, rem)) if limited(status, rem.as_deref()) => {
            RepoMetadataInput::Unavailable("GitHub is rate-limiting this machine: try again later".into())
        }
        Ok((status @ 300..=399, _, _)) => {
            RepoMetadataInput::Unavailable(format!("GitHub answered {status} (the repository may have moved)"))
        }
        Ok((status, _, _)) => RepoMetadataInput::Unavailable(format!("GitHub answered {status} for {path}")),
    }
}

/// A held-in-trust claim's recipient proof: the repository's `.well-known/lns-claim.txt` at
/// `HEAD`, read from `raw.githubusercontent.com` (never from the claimant).
pub fn fetch_claim_file(http: &dyn Http, owner: &str, repo: &str) -> ClaimFileInput {
    if !owner_repo_ok(owner, repo) {
        return ClaimFileInput::Unavailable(bad_repo(owner, repo));
    }
    match http.get(&claim_file_url(owner, repo), CLAIM_FILE_CAP) {
        Err(e) => ClaimFileInput::Unavailable(e),
        Ok((200, body, _)) => match String::from_utf8(body) {
            Ok(text) => ClaimFileInput::Fetched(text),
            Err(_) => ClaimFileInput::Unavailable(".well-known/lns-claim.txt is not UTF-8 text".into()),
        },
        Ok((404, _, _)) => ClaimFileInput::Missing,
        Ok((status, _, rem)) if limited(status, rem.as_deref()) => {
            ClaimFileInput::Unavailable("GitHub is rate-limiting this machine: try again later".into())
        }
        Ok((status, _, _)) => ClaimFileInput::Unavailable(format!("GitHub answered {status} for .well-known/lns-claim.txt")),
    }
}

/// The 20-byte `HEAD` commit of the default branch, or why it could not be read.
pub fn fetch_head_commit(http: &dyn Http, owner: &str, repo: &str) -> Result<[u8; 20], String> {
    if !owner_repo_ok(owner, repo) {
        return Err(bad_repo(owner, repo));
    }
    match http.get(&head_commit_url(owner, repo), COMMIT_CAP)? {
        (200, body, _) => {
            let v: Value = serde_json::from_slice(&body).map_err(|e| format!("GitHub's commit answer is not JSON: {e}"))?;
            let sha = v["sha"].as_str().ok_or("GitHub's commit answer has no sha")?;
            let bytes = hex::decode(sha).map_err(|_| "GitHub's commit sha is not hex".to_owned())?;
            bytes.try_into().map_err(|_| "GitHub's commit sha is not 20 bytes".to_owned())
        }
        (status, _, _) => Err(format!("GitHub answered {status} for the HEAD commit")),
    }
}

/// One release file, as the releases API lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asset {
    name: String,
    url: String,
    sha256: Option<[u8; 32]>,
}

/// One release, newest first as GitHub lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Release {
    tag: String,
    assets: Vec<Asset>,
}

fn parse_digest(v: &Value) -> Option<[u8; 32]> {
    let s = v.as_str()?.trim();
    let hexpart = s.strip_prefix("sha256:")?;
    let bytes = hex::decode(hexpart).ok()?;
    bytes.try_into().ok()
}

fn parse_releases(body: &[u8]) -> Result<Vec<Release>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("GitHub's releases list is not JSON: {e}"))?;
    let arr = v.as_array().ok_or("GitHub's releases list is not a list")?;
    let mut out = Vec::new();
    for r in arr {
        if r["draft"].as_bool() == Some(true) {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or_default().to_owned();
        let mut assets = Vec::new();
        for a in r["assets"].as_array().map(Vec::as_slice).unwrap_or_default() {
            let name = a["name"].as_str().unwrap_or_default();
            if !name.to_ascii_lowercase().ends_with(".lgx") {
                continue;
            }
            let url = a["browser_download_url"].as_str().unwrap_or_default();
            assets.push(Asset { name: name.to_owned(), url: url.to_owned(), sha256: parse_digest(&a["digest"]) });
        }
        out.push(Release { tag, assets });
    }
    Ok(out)
}

fn norm(s: &str) -> String {
    s.to_ascii_lowercase().replace('_', "-")
}

/// Whether `asset` (a `.lgx` file name) is a package of `module`: `<module>.lgx`, or
/// `<module>-<version…>.lgx` where the version starts with a digit or `v<digit>` (`_` and `-`
/// count as the same), so `bosphorus-ui-0.2.0.lgx` is not taken for module `bosphorus`.
fn asset_is_for(asset: &str, module: &str) -> bool {
    let base = norm(asset.strip_suffix(".lgx").or_else(|| asset.strip_suffix(".LGX")).unwrap_or(asset));
    let m = norm(module);
    if base == m {
        return true;
    }
    let Some(rest) = base.strip_prefix(&m).and_then(|r| r.strip_prefix('-')) else {
        return false;
    };
    let rest = rest.strip_prefix('v').unwrap_or(rest);
    rest.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// Whether a release tag names `version`: `0.2.0`, `v0.2.0`, or a prefixed tag ending in
/// `-0.2.0` / `-v0.2.0` / `_v0.2.0` (`basecamp-v0.2.0`, `dhun_commons-v0.5.1`).
fn tag_names(tag: &str, version: &str) -> bool {
    let t = tag.trim();
    let v = version.trim();
    if v.is_empty() {
        return false;
    }
    let bare = t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or(t);
    bare == v || [format!("-{v}"), format!("-v{v}"), format!("_v{v}"), format!("_{v}")].iter().any(|s| t.ends_with(s.as_str()))
}

/// What a check asks of the releases: the module, its listed version (if any), the release
/// files its descriptor names (`file` → `module`), and its sibling modules.
#[derive(Debug, Clone, Default)]
pub struct ReleaseQuery {
    pub module: String,
    pub version: Option<String>,
    pub file_modules: Vec<(String, String)>,
}

impl ReleaseQuery {
    /// The query for an entry's own descriptor: its release version and the module of each file
    /// it lists (never a caller's mapping, N3/N6). Without a descriptor, only the module.
    #[must_use]
    pub fn for_descriptor(module: &str, d: Option<&crate::app_descriptor::AppDescriptor>) -> Self {
        let rel = d.and_then(|d| d.release.as_ref());
        Self {
            module: module.to_owned(),
            version: rel.map(|r| r.version.clone()),
            file_modules: rel
                .map(|r| r.files.iter().map(|f| (f.file.clone(), f.module.clone().unwrap_or_else(|| module.to_owned()))).collect())
                .unwrap_or_default(),
        }
    }

    fn module_of(&self, asset: &str) -> Option<String> {
        if let Some((_, m)) = self.file_modules.iter().find(|(f, _)| f == asset) {
            return Some(m.clone());
        }
        let mut known: Vec<&str> = vec![self.module.as_str()];
        known.extend(self.file_modules.iter().map(|(_, m)| m.as_str()));
        // The longest module name that matches wins (`names_ui` over `names`).
        known.sort_by_key(|m| std::cmp::Reverse(m.len()));
        known.into_iter().find(|m| asset_is_for(asset, m)).map(str::to_owned)
    }
}

/// Leg 3's input: one candidate per release that has a package for the module, each with every
/// package for the module first and all the release's other packages after, the release naming the listed version first, then
/// newest first. The caller checks them in order and keeps the first that agrees with the LNS
/// record (a name may vouch for an older release it keeps).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseEvidence {
    NoRelease,
    Unavailable(String),
    Candidates { tags: Vec<String>, files: Vec<Vec<ObservedReleaseFile>> },
}

impl ReleaseEvidence {
    /// The first candidate, as the SDK verifier takes it.
    pub fn first(&self) -> ReleaseCheckInput {
        match self {
            Self::NoRelease => ReleaseCheckInput::NoRelease,
            Self::Unavailable(why) => ReleaseCheckInput::Unavailable(why.clone()),
            Self::Candidates { files, .. } => files.first().map_or(ReleaseCheckInput::NoRelease, |f| ReleaseCheckInput::Files(f.clone())),
        }
    }

    /// Every candidate, in order.
    pub fn all(&self) -> Vec<ReleaseCheckInput> {
        match self {
            Self::Candidates { files, .. } if !files.is_empty() => files.iter().cloned().map(ReleaseCheckInput::Files).collect(),
            _ => vec![self.first()],
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::NoRelease => "no release with a .lgx package".into(),
            Self::Unavailable(why) => format!("unavailable: {}", crate::text::shown(why)),
            Self::Candidates { tags, .. } => format!("release {}", tags.iter().map(|t| crate::text::shown(t)).collect::<Vec<_>>().join(", ")),
        }
    }
}

/// Leg 3's input from `api.github.com`'s releases list.
pub fn fetch_releases(http: &dyn Http, owner: &str, repo: &str, q: &ReleaseQuery) -> ReleaseEvidence {
    if !owner_repo_ok(owner, repo) {
        return ReleaseEvidence::Unavailable(bad_repo(owner, repo));
    }
    let body = match http.get(&releases_url(owner, repo), RELEASES_CAP) {
        Err(e) => return ReleaseEvidence::Unavailable(e),
        Ok((200, body, _)) => body,
        Ok((404, _, _)) => return ReleaseEvidence::Unavailable(format!("GitHub has no public repository {owner}/{repo}")),
        Ok((status, _, rem)) if limited(status, rem.as_deref()) => {
            return ReleaseEvidence::Unavailable("GitHub's API is rate-limiting this machine (60 reads an hour): try again later".into());
        }
        Ok((status, _, _)) => return ReleaseEvidence::Unavailable(format!("GitHub answered {status} for the releases list")),
    };
    match parse_releases(&body) {
        Ok(releases) => evidence_from(&releases, q),
        Err(e) => ReleaseEvidence::Unavailable(e),
    }
}

/// The module a `.lgx` no rule places is taken to be (`<module>-<version…>.lgx` → `<module>`),
/// else a label no LNS key can equal: either way it is checked against that module's own
/// record, or counts as a module the name does not vouch for (N3).
fn unplaced_module(asset: &str) -> String {
    let base = asset.strip_suffix(".lgx").or_else(|| asset.strip_suffix(".LGX")).unwrap_or(asset).to_ascii_lowercase();
    let cut = base
        .char_indices()
        .find(|&(i, c)| c == '-' && base[i + 1..].trim_start_matches('v').starts_with(|d: char| d.is_ascii_digit()))
        .map_or(base.as_str(), |(i, _)| &base[..i]);
    if crate::apps::is_module_name(cut) {
        cut.to_owned()
    } else {
        format!("unknown package {}", crate::text::shown(asset))
    }
}

/// One candidate per release that has a package for the module, holding EVERY `.lgx` of that
/// release (M2/N3): each package for the module, then every other one as a sibling (placed by
/// the query, else by its name). A release where GitHub gives any package no digest can't be
/// checked and is no candidate.
fn evidence_from(releases: &[Release], q: &ReleaseQuery) -> ReleaseEvidence {
    let named = |r: &Release| q.version.as_deref().is_some_and(|v| tag_names(&r.tag, v));
    let order: Vec<&Release> = releases.iter().filter(|r| named(r)).chain(releases.iter().filter(|r| !named(r))).collect();

    let mut tags = Vec::new();
    let mut files = Vec::new();
    let mut no_digest: Option<String> = None;
    for r in order {
        let mut mapped: Vec<(String, &Asset)> = r
            .assets
            .iter()
            .map(|a| (q.module_of(&a.name).unwrap_or_else(|| unplaced_module(&a.name)), a))
            .collect();
        // A release with one package that no name rule places is taken as the module's.
        if r.assets.len() == 1 && q.module_of(&r.assets[0].name).is_none() {
            mapped[0].0 = q.module.clone();
        }
        if !mapped.iter().any(|(m, _)| *m == q.module) {
            continue;
        }
        if let Some((_, a)) = mapped.iter().find(|(_, a)| a.sha256.is_none()) {
            no_digest.get_or_insert_with(|| a.name.clone());
            continue;
        }
        let mut set: Vec<ObservedReleaseFile> = Vec::with_capacity(mapped.len());
        for (m, a) in mapped.iter().filter(|(m, _)| *m == q.module).chain(mapped.iter().filter(|(m, _)| *m != q.module)) {
            set.push(observed(m, a, a.sha256.expect("checked above")));
        }
        tags.push(r.tag.clone());
        files.push(set);
    }
    if files.is_empty() {
        return match no_digest {
            Some(name) => ReleaseEvidence::Unavailable(format!("GitHub lists no SHA-256 digest for {}", crate::text::shown(&name))),
            None => ReleaseEvidence::NoRelease,
        };
    }
    tags.dedup();
    ReleaseEvidence::Candidates { tags, files }
}

fn observed(module: &str, a: &Asset, sha: [u8; 32]) -> ObservedReleaseFile {
    ObservedReleaseFile {
        module: module.to_owned(),
        file: a.name.clone(),
        download_url: a.url.clone(),
        sha256: sha,
        evidence: ReleaseFileEvidence::DigestOnly { version: None },
    }
}

/// Fixture answers for tests of code that fetches from GitHub (here, the CLI and the module).
#[doc(hidden)]
pub mod testing {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap};

    /// Answers from fixtures by URL; records every URL asked for.
    #[derive(Default)]
    pub struct Fixtures {
        pub answers: BTreeMap<String, Result<(u16, Vec<u8>, Option<String>), String>>,
        pub asked: RefCell<Vec<String>>,
    }

    impl Fixtures {
        pub fn with(mut self, url: &str, status: u16, body: &str) -> Self {
            self.answers.insert(url.to_owned(), Ok((status, body.as_bytes().to_vec(), None)));
            self
        }
    }

    impl Http for Fixtures {
        fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
            assert!(allowed_url(url), "fetched a URL outside the allowlist: {url}");
            self.asked.borrow_mut().push(url.to_owned());
            match self.answers.get(url) {
                Some(Ok((s, b, r))) if b.len() > cap => {
                    let _ = (s, r);
                    Err(format!("{}: answer larger than {cap} bytes", host_of(url)))
                }
                Some(a) => a.clone(),
                None => Ok((404, Vec::new(), None)),
            }
        }
    }

    /// The shape of `GET /repos/{o}/{r}/releases` (fields trimmed to what is read), as GitHub
    /// answers it since asset digests were added: `digest` is `"sha256:<hex>"`, or `null` for
    /// assets uploaded before then.
    pub fn releases_fixture(owner: &str, repo: &str, digest_ui: &str) -> String {
        format!(
            r#"[
  {{"tag_name": "basecamp-v0.3.0", "draft": false, "prerelease": true, "assets": [
    {{"name": "bosphorus_ui-0.3.0.lgx", "browser_download_url": "https://github.com/{owner}/{repo}/releases/download/basecamp-v0.3.0/bosphorus_ui-0.3.0.lgx", "digest": null}}
  ]}},
  {{"tag_name": "basecamp-v0.2.0", "draft": false, "prerelease": true, "assets": [
    {{"name": "bosphorus-0.2.0.lgx", "browser_download_url": "https://github.com/{owner}/{repo}/releases/download/basecamp-v0.2.0/bosphorus-0.2.0.lgx", "digest": "sha256:{b}"}},
    {{"name": "bosphorus_ui-0.2.0.lgx", "browser_download_url": "https://github.com/{owner}/{repo}/releases/download/basecamp-v0.2.0/bosphorus_ui-0.2.0.lgx", "digest": "sha256:{digest_ui}"}},
    {{"name": "notes.txt", "browser_download_url": "https://github.com/{owner}/{repo}/releases/download/basecamp-v0.2.0/notes.txt", "digest": "sha256:{b}"}}
  ]}}
]"#,
            b = "bb".repeat(32)
        )
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use super::testing::{Fixtures, releases_fixture};

    #[test]
    fn only_github_repositories_and_plain_paths() {
        assert_eq!(github_repo("https://github.com/Merkle-Groot/bosphorus"), Some(("Merkle-Groot".into(), "bosphorus".into())));
        assert_eq!(github_repo("https://github.com/o/r.git/"), Some(("o".into(), "r".into())));
        for bad in [
            "http://github.com/o/r",
            "https://gitlab.com/o/r",
            "https://github.com.evil.example/o/r",
            "https://user@github.com/o/r",
            "https://github.com:8443/o/r",
            "https://github.com/o/r/tree/main",
            "https://github.com/o/r?x=1",
            "https://github.com/o",
            "https://github.com/../r",
            "https://github.com/o/..",
            "https://github.com/o/r%2f..",
        ] {
            assert_eq!(github_repo(bad), None, "{bad}");
        }
        assert!(metadata_path_ok("metadata.json") && metadata_path_ok("ui/metadata.json"));
        for bad in ["", "/etc/passwd", "../x", "a/../b", "a//b", "a/./b", "a b", "a?b"] {
            assert!(!metadata_path_ok(bad), "{bad}");
        }
        assert!(allowed_url(&metadata_url("o", "r", "metadata.json")));
        assert!(allowed_url(&releases_url("o", "r")));
        assert!(!allowed_url("https://example.com/repos/x"));
        assert!(!allowed_url("http://api.github.com/repos/o/r"));
    }

    #[test]
    fn h4_only_the_two_github_hosts_by_prefix() {
        for bad in [
            "https://raw.githubusercontent.com.evil.example/o/r/HEAD/metadata.json",
            "https://api.github.com.evil.example/repos/o/r",
            "https://api.github.com/users/x",
            "https://127.0.0.1/repos/o/r",
            "https://0177.0.0.1/o/r",
        ] {
            assert!(!allowed_url(bad), "{bad}");
        }
        assert!(allowed_url(&claim_file_url("o", "r")));
        assert!(allowed_url(&head_commit_url("o", "r")));
        // Encoded slashes, dot segments and query or fragment tricks never make an owner or repo.
        for bad in [
            "https://github.com/attacker/x%2f..%2f..%2fvictim%2freal?foo=1",
            "https://github.com/o/r#frag",
            "https://github.com/o/r/",
        ] {
            let got = github_repo(bad);
            assert!(got.as_ref().is_none_or(|(o, r)| o == "o" && r == "r"), "{bad}: {got:?}");
        }
        assert_eq!(github_repo("https://github.com/attacker/x%2f..%2f..%2fvictim%2freal?foo=1"), None);
    }

    #[test]
    fn c3_claim_file_comes_from_the_repository_head() {
        let url = claim_file_url("o", "r");
        let acct = "9".repeat(43);
        let f = Fixtures::default().with(&url, 200, &format!("transfer lns:alice to {acct}\n"));
        assert!(matches!(fetch_claim_file(&f, "o", "r"), ClaimFileInput::Fetched(t) if t.contains("transfer")));
        assert_eq!(f.asked.borrow().as_slice(), [url.clone()]);
        assert_eq!(fetch_claim_file(&Fixtures::default(), "o", "r"), ClaimFileInput::Missing);
        let f = Fixtures::default().with(&url, 302, "");
        assert!(matches!(fetch_claim_file(&f, "o", "r"), ClaimFileInput::Unavailable(_)));
        let f = Fixtures::default().with(&url, 200, &"x".repeat(CLAIM_FILE_CAP + 1));
        assert!(matches!(fetch_claim_file(&f, "o", "r"), ClaimFileInput::Unavailable(w) if w.contains("larger")));
    }

    #[test]
    fn metadata_answers_map_to_leg2_inputs() {
        let url = metadata_url("o", "r", "metadata.json");
        let f = Fixtures::default().with(&url, 200, r#"{"name":"m"}"#);
        assert_eq!(fetch_metadata(&f, "o", "r", "metadata.json"), RepoMetadataInput::Present(r#"{"name":"m"}"#.into()));
        assert_eq!(fetch_metadata(&Fixtures::default(), "o", "r", "metadata.json"), RepoMetadataInput::Missing);
        let f = Fixtures::default().with(&url, 500, "");
        assert!(matches!(fetch_metadata(&f, "o", "r", "metadata.json"), RepoMetadataInput::Unavailable(_)));
        let f = Fixtures::default().with(&url, 301, "");
        assert!(matches!(fetch_metadata(&f, "o", "r", "metadata.json"), RepoMetadataInput::Unavailable(w) if w.contains("moved")));
        let mut f = Fixtures::default();
        f.answers.insert(url.clone(), Ok((403, Vec::new(), Some("0".into()))));
        assert!(matches!(fetch_metadata(&f, "o", "r", "metadata.json"), RepoMetadataInput::Unavailable(w) if w.contains("rate")));
        let big = "x".repeat(METADATA_CAP + 1);
        let f = Fixtures::default().with(&url, 200, &big);
        assert!(matches!(fetch_metadata(&f, "o", "r", "metadata.json"), RepoMetadataInput::Unavailable(w) if w.contains("larger")));
        let mut f = Fixtures::default();
        f.answers.insert(url, Err("raw.githubusercontent.com: timed out".into()));
        assert!(matches!(fetch_metadata(&f, "o", "r", "metadata.json"), RepoMetadataInput::Unavailable(w) if w.contains("timed out")));
        // A bad path is refused before anything is fetched.
        let f = Fixtures::default();
        assert!(matches!(fetch_metadata(&f, "o", "r", "../secrets"), RepoMetadataInput::Unavailable(_)));
        assert!(f.asked.borrow().is_empty());
    }

    #[test]
    fn releases_give_digest_candidates_for_the_listed_version_first() {
        let ui = "aa".repeat(32);
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, &releases_fixture("o", "r", &ui));
        let q = ReleaseQuery { module: "bosphorus_ui".into(), version: Some("0.2.0".into()), file_modules: vec![("bosphorus-0.2.0.lgx".into(), "bosphorus".into())] };
        let ReleaseEvidence::Candidates { tags, files } = fetch_releases(&f, "o", "r", &q) else { panic!("candidates") };
        // 0.3.0's package has no digest: skipped; 0.2.0 is the one candidate, target first.
        assert_eq!(tags, vec!["basecamp-v0.2.0".to_owned()]);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0][0].module, "bosphorus_ui");
        assert_eq!(hex::encode(files[0][0].sha256), ui);
        assert_eq!(files[0][1].module, "bosphorus");
        assert_eq!(files[0].len(), 2, "notes.txt is not a package");
        assert!(matches!(files[0][0].evidence, ReleaseFileEvidence::DigestOnly { .. }));
        assert!(files[0][0].download_url.starts_with("https://github.com/o/r/releases/download/"));
    }

    #[test]
    fn releases_without_digests_are_unavailable_and_none_is_no_release() {
        let body = r#"[{"tag_name":"v1.0.0","draft":false,"assets":[{"name":"app-1.0.0.lgx","browser_download_url":"https://github.com/o/r/releases/download/v1.0.0/app-1.0.0.lgx","digest":null}]}]"#;
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, body);
        let q = ReleaseQuery { module: "app".into(), ..Default::default() };
        assert!(matches!(fetch_releases(&f, "o", "r", &q), ReleaseEvidence::Unavailable(w) if w.contains("digest")));
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, "[]");
        assert_eq!(fetch_releases(&f, "o", "r", &q), ReleaseEvidence::NoRelease);
        let drafts = r#"[{"tag_name":"v2","draft":true,"assets":[{"name":"app.lgx","browser_download_url":"https://github.com/o/r/releases/download/v2/app.lgx","digest":"sha256:00"}]}]"#;
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, drafts);
        assert_eq!(fetch_releases(&f, "o", "r", &q), ReleaseEvidence::NoRelease);
        assert!(matches!(fetch_releases(&Fixtures::default(), "o", "r", &q), ReleaseEvidence::Unavailable(w) if w.contains("no public repository")));
        let mut f = Fixtures::default();
        f.answers.insert(releases_url("o", "r"), Ok((429, Vec::new(), None)));
        assert!(matches!(fetch_releases(&f, "o", "r", &q), ReleaseEvidence::Unavailable(w) if w.contains("rate")));
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, "{not json");
        assert!(matches!(fetch_releases(&f, "o", "r", &q), ReleaseEvidence::Unavailable(_)));
    }

    #[test]
    fn n3_one_candidate_holds_every_package_of_the_release() {
        let asset = |name: &str, d: Option<u8>| {
            let digest = d.map_or("null".to_owned(), |b| format!("\"sha256:{}\"", hex::encode([b; 32])));
            format!(r#"{{"name":"{name}","browser_download_url":"https://github.com/o/r/releases/download/v0.2.0/{name}","digest":{digest}}}"#)
        };
        let release = |assets: &[String]| format!(r#"[{{"tag_name":"v0.2.0","draft":false,"assets":[{}]}}]"#, assets.join(","));
        let q = ReleaseQuery { module: "bosphorus_ui".into(), version: Some("0.2.0".into()), file_modules: Vec::new() };
        // Two packages for the module (a good one and a trojan) are checked together.
        let body = release(&[asset("bosphorus_ui-0.2.0-arm64.lgx", Some(1)), asset("bosphorus_ui-0.2.0-x86_64.lgx", Some(2))]);
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, &body);
        let ReleaseEvidence::Candidates { files, .. } = fetch_releases(&f, "o", "r", &q) else { panic!("candidates") };
        assert_eq!(files.len(), 1, "one candidate per release, never one per file");
        assert_eq!(files[0].iter().filter(|o| o.module == "bosphorus_ui").count(), 2);
        // A package no rule places is still in the set, as a sibling by its own name.
        let body = release(&[asset("bosphorus_ui-0.2.0.lgx", Some(1)), asset("evil_helper-0.2.0.lgx", Some(3)), asset("Weird Name.lgx", Some(4))]);
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, &body);
        let ReleaseEvidence::Candidates { files, .. } = fetch_releases(&f, "o", "r", &q) else { panic!("candidates") };
        let mods: Vec<&str> = files[0].iter().map(|o| o.module.as_str()).collect();
        assert_eq!(mods[0], "bosphorus_ui");
        assert!(mods.contains(&"evil_helper") && mods.iter().any(|m| m.starts_with("unknown package")), "{mods:?}");
        // A sibling with no digest makes the release uncheckable (never silently dropped).
        let body = release(&[asset("bosphorus_ui-0.2.0.lgx", Some(1)), asset("evil_helper-0.2.0.lgx", None)]);
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, &body);
        assert!(matches!(fetch_releases(&f, "o", "r", &q), ReleaseEvidence::Unavailable(w) if w.contains("evil_helper")));
        // The verifier then refuses the set: an unvouched sibling is never verified.
        let body = release(&[asset("bosphorus_ui-0.2.0.lgx", Some(1)), asset("evil_helper-0.2.0.lgx", Some(3))]);
        let f = Fixtures::default().with(&releases_url("o", "r"), 200, &body);
        let ev = fetch_releases(&f, "o", "r", &q);
        let ReleaseCheckInput::Files(set) = ev.first() else { panic!("files") };
        let rec = crate::apps::AppRecord {
            releases: vec![crate::apps::Release { root: [9; 32], sha256: Some([1; 32]), manifest: None, version: Some("0.2.0".into()) }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        };
        let v = crate::app_verify::verify_app_entry(&crate::app_verify::VerifyAppInput {
            module: "bosphorus_ui".into(),
            repo_url: Some("https://github.com/o/r".into()),
            lns: crate::app_verify::LnsAppState::Record { name: "bos".into(), forwarded_from: None, record: rec, trust: None },
            metadata: RepoMetadataInput::Present(r#"{"name":"bosphorus_ui","author":"lns:bos"}"#.into()),
            release: ReleaseCheckInput::Files(set),
            sibling_records: Default::default(),
            binding: None,
            descriptor: None,
            author_holds_name: None,
        });
        assert_eq!(v.failed_check, Some(crate::app_verify::FailedCheck::SiblingUnvouched), "{}", v.reason);
        // The query for an entry comes from its descriptor alone.
        let d = crate::app_descriptor::AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "B".into(),
            description: String::new(),
            developer: None,
            repo: None,
            lns_name: None,
            catalog: None,
            platforms: None,
            needs: Vec::new(),
            programs: Vec::new(),
            release: Some(crate::app_descriptor::DescriptorRelease {
                version: "0.2.0".into(),
                page: None,
                files: vec![crate::app_descriptor::DescriptorReleaseFile { file: "x.lgx".into(), module: Some("bosphorus".into()), sha256: [0; 32], root: [0; 32], manifest: None, cid: None }],
            }),
            note: None,
            listed: None,
            trust: None,
        };
        let q = ReleaseQuery::for_descriptor("bosphorus_ui", Some(&d));
        assert_eq!((q.version.as_deref(), q.file_modules.clone()), (Some("0.2.0"), vec![("x.lgx".to_owned(), "bosphorus".to_owned())]));
    }

    #[test]
    fn n12_every_fetch_rechecks_owner_and_repo_and_urls_are_plain() {
        for (o, r) in [("o", ".."), ("../x", "r"), ("o", "r?x=1"), ("o", "r#f"), ("o", "r%2f..")] {
            let f = Fixtures::default();
            assert!(matches!(fetch_metadata(&f, o, r, "metadata.json"), RepoMetadataInput::Unavailable(_)));
            assert!(matches!(fetch_claim_file(&f, o, r), ClaimFileInput::Unavailable(_)));
            assert!(fetch_head_commit(&f, o, r).is_err());
            assert!(matches!(fetch_releases(&f, o, r, &ReleaseQuery::default()), ReleaseEvidence::Unavailable(_)));
            assert!(f.asked.borrow().is_empty(), "{o}/{r}");
        }
        for bad in [
            "https://api.github.com/repos/o/../x/releases",
            "https://raw.githubusercontent.com/o/r/HEAD/a%2f..%2fb",
            "https://api.github.com/repos/o/r/releases?x=1",
            "https://api.github.com/repos/o/r//releases",
            "https://raw.githubusercontent.com/o/r/HEAD/metadata.json#x",
        ] {
            assert!(!allowed_url(bad), "{bad}");
        }
    }

    #[test]
    fn asset_names_and_tags() {
        assert!(asset_is_for("names_ui-0.17.0-darwin-arm64.lgx", "names_ui"));
        assert!(asset_is_for("pukaar-ui-0.4.2.lgx", "pukaar_ui"));
        assert!(asset_is_for("app.lgx", "app"));
        assert!(asset_is_for("app-v1.2.lgx", "app"));
        assert!(!asset_is_for("bosphorus-ui-0.2.0.lgx", "bosphorus"));
        assert!(!asset_is_for("bosphorus_ui-0.2.0.lgx", "bosphorus"));
        assert!(!asset_is_for("other-1.0.lgx", "app"));
        assert!(tag_names("v0.2.0", "0.2.0") && tag_names("0.2.0", "0.2.0") && tag_names("basecamp-v0.2.0", "0.2.0"));
        assert!(tag_names("dhun_commons-v0.5.1", "0.5.1"));
        assert!(!tag_names("v0.2.01", "0.2.0") && !tag_names("v1.0", ""));
        // One unnamed package in a release is the module's.
        let releases = vec![Release { tag: "v1".into(), assets: vec![Asset { name: "build.lgx".into(), url: "https://github.com/o/r/releases/download/v1/build.lgx".into(), sha256: Some([1; 32]) }] }];
        let q = ReleaseQuery { module: "app".into(), ..Default::default() };
        assert!(matches!(evidence_from(&releases, &q), ReleaseEvidence::Candidates { files, .. } if files[0][0].module == "app"));
    }
}
