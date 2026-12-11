//! The git fallback for IDLs: when the cache, the caller's directories and Storage cannot
//! produce an entry's IDL, read it from the source repository the entry records.
//!
//! Git is a mirror, never an authority. Every entry records its repository, commit and docker
//! root; the IDL is found through the repository's project file, and the bytes are kept only
//! if they (or their RFC 8785 canonical form, which is what `publish` hashes and uploads)
//! match the on-chain sha256 and size. Anything else from the repository is discarded.
//!
//! - At each ref (the recorded commit first, then `HEAD` of the default branch) the project
//!   file is `<docker_root>/lezreg/<name>.toml` (one repository, several programs), else
//!   `<docker_root>/lezreg.toml` if its `[program] name` is the entry's name. Its
//!   `[program] idl` path is relative to the project file's directory.
//! - Paths come from untrusted places (the chain, the repository), so they are resolved
//!   lexically here: plain segments only, `..` may not climb above the repository root, no
//!   absolute paths, and no `..` ever reaches a URL.
//! - Hosts: GitHub (`raw.githubusercontent.com/<owner>/<repo>/<ref>/<path>`), GitLab
//!   (`<repo>/-/raw/<ref>/<path>`) and Gitea/Forgejo/Codeberg (`<repo>/raw/commit/<ref>/<path>`,
//!   the form those answer directly for a sha and for `HEAD`). HTTPS only, no redirects, no
//!   credentials, ports or IP-literal hosts, a connect and an overall timeout, bodies capped at
//!   [`MAX_IDL`]. Proxies from the environment are ignored unless `LEZREG_USE_PROXY=1`, as for
//!   the Storage node.

use std::time::Duration;

use lezreg_types::pda::sha256;
use lezreg_types::{ContentRef, Entry};

use crate::github::Http;
use crate::storage::MAX_IDL;

/// Largest project file (`lezreg.toml`) read.
pub const MAX_PROJECT_FILE: usize = 64 * 1024;
/// Longest repository path built (docker root, project file, IDL path).
const MAX_PATH: usize = 512;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = "lezreg";

/// A repository host this client knows how to read single files from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forge {
    /// `https://github.com/<owner>/<repo>`, read from `raw.githubusercontent.com`.
    GitHub { owner: String, repo: String },
    /// `https://gitlab.com/<group…>/<repo>` (or a `gitlab.` host): `<base>/-/raw/<ref>/<path>`.
    GitLab { base: String },
    /// Any other https host, read the Gitea/Forgejo way: `<base>/raw/commit/<ref>/<path>`.
    Gitea { base: String },
}

/// The forge of an entry's repository URL, or `None` if it is not one this client reads:
/// not `https://`, credentials, a port, a query or fragment, an IP-literal or dotless host,
/// fewer than two path segments, or segments other than plain names. A trailing `/` and
/// `.git` are dropped.
#[must_use]
pub fn forge_of(url: &str) -> Option<Forge> {
    let url = url.trim();
    let rest = url.strip_prefix("https://")?;
    if rest
        .bytes()
        .any(|b| matches!(b, b'?' | b'#' | b'@' | b'\\' | b'%') || b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    if !host_ok(&host) {
        return None;
    }
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let segs: Vec<&str> = path.split('/').collect();
    if segs.len() < 2 || !segs.iter().all(|s| segment_ok(s)) {
        return None;
    }
    if host == "github.com" || host == "www.github.com" {
        let (owner, repo) = crate::github::github_repo(url)?;
        return Some(Forge::GitHub { owner, repo });
    }
    let base = format!("https://{host}/{}", segs.join("/"));
    if host == "gitlab.com" || host.starts_with("gitlab.") {
        Some(Forge::GitLab { base })
    } else {
        Some(Forge::Gitea { base })
    }
}

/// A DNS name with at least one dot: no port, no IP literal, not `localhost`.
fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        // An all-numeric host is an IPv4 address in some notation.
        && !host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && !host.ends_with(".localhost")
        && host
            .rsplit('.')
            .next()
            .is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_alphabetic()))
}

/// A plain path segment: `[A-Za-z0-9._-]`, not `.` or `..`, at most 255 bytes.
fn segment_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s != "."
        && s != ".."
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A ref this client asks for: `HEAD`, or a 40- or 64-character lowercase hex object id.
pub(crate) fn ref_ok(r: &str) -> bool {
    r == "HEAD" || (matches!(r.len(), 40 | 64) && r.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// The URL of one file at one ref. `path` must come from [`resolve`] (plain segments).
#[must_use]
pub fn raw_url(forge: &Forge, git_ref: &str, path: &str) -> String {
    match forge {
        Forge::GitHub { owner, repo } => {
            format!("https://raw.githubusercontent.com/{owner}/{repo}/{git_ref}/{path}")
        }
        Forge::GitLab { base } => format!("{base}/-/raw/{git_ref}/{path}"),
        Forge::Gitea { base } => format!("{base}/raw/commit/{git_ref}/{path}"),
    }
}

/// Resolves `rel` against the directory `base` (segments from the repository root), lexically:
/// `.` and empty segments are skipped, `..` goes up one level but never above the root. An
/// absolute path, a backslash, a segment with any character outside `[A-Za-z0-9._-]`, or a
/// result that is empty or too long is refused.
pub fn resolve(base: &[String], rel: &str) -> Result<Vec<String>, String> {
    let shown = crate::text::shown(rel);
    if rel.is_empty() {
        return Err("empty path".into());
    }
    if rel.starts_with('/') || rel.contains('\\') || rel.contains(':') {
        return Err(format!("'{shown}' is not a relative path inside the repository"));
    }
    let mut out: Vec<String> = base.to_vec();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.pop().is_none() {
                    return Err(format!("'{shown}' leaves the repository"));
                }
            }
            s if segment_ok(s) => out.push(s.to_owned()),
            _ => return Err(format!("'{shown}' has a segment that is not a plain file name")),
        }
    }
    if out.is_empty() {
        return Err(format!("'{shown}' names no file"));
    }
    if out.iter().map(|s| s.len() + 1).sum::<usize>() > MAX_PATH {
        return Err(format!("'{shown}' is too long"));
    }
    Ok(out)
}

/// What the fallback needs from an entry.
#[derive(Debug, Clone, Copy)]
pub struct GitSource<'a> {
    pub repo: &'a str,
    /// The recorded commit (20 or 32 bytes); anything else is skipped and only `HEAD` is read.
    pub commit: &'a [u8],
    pub docker_root: &'a str,
    pub name: &'a str,
}

impl<'a> GitSource<'a> {
    #[must_use]
    pub fn of(e: &'a Entry) -> Self {
        Self {
            repo: &e.source.repo,
            commit: &e.source.commit,
            docker_root: &e.source.docker_root,
            name: &e.name,
        }
    }
}

/// Where a git copy that matched came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitServed {
    /// The repository URL as the entry records it.
    pub repo: String,
    /// The ref read: the recorded commit (hex) or `HEAD`.
    pub git_ref: String,
    /// The IDL's path in the repository.
    pub path: String,
}

impl std::fmt::Display for GitServed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let r = if self.git_ref.len() > 12 { &self.git_ref[..12] } else { &self.git_ref };
        write!(f, "{}@{r} {}", crate::text::shown(&self.repo), crate::text::shown(&self.path))
    }
}

/// The bytes the chain names, from what a repository holds: the file as is if it matches,
/// else its RFC 8785 canonical form (what `publish` uploads) if that matches. `None` if
/// neither is the content.
#[must_use]
pub fn matching(raw: &[u8], r: &ContentRef) -> Option<Vec<u8>> {
    let size = usize::try_from(r.size).ok()?;
    if raw.len() == size && sha256(raw) == r.sha256 {
        return Some(raw.to_vec());
    }
    let canon = crate::jcs::canonicalize(raw).ok()?;
    (canon.len() == size && sha256(&canon) == r.sha256).then_some(canon)
}

/// `[program] name` and `[program] idl` of a project file. Other keys are ignored: a newer
/// `lezreg.toml` must still be readable here.
pub fn project_idl(text: &[u8]) -> Result<(String, String), String> {
    let text = std::str::from_utf8(text).map_err(|_| "not UTF-8 text".to_owned())?;
    let table: toml::Table = text.parse().map_err(|_| "not valid TOML".to_owned())?;
    let program = table
        .get("program")
        .and_then(toml::Value::as_table)
        .ok_or("no [program] section")?;
    let name = program.get("name").and_then(toml::Value::as_str).unwrap_or_default();
    let idl = program
        .get("idl")
        .and_then(toml::Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("no [program] idl")?;
    Ok((name.to_owned(), idl.to_owned()))
}

/// A file's body: `Ok(Some)` on 200, `Ok(None)` on 404, `Err` for anything else.
pub(crate) fn get(http: &dyn Http, url: &str, cap: usize) -> Result<Option<Vec<u8>>, String> {
    match http.get(url, cap)? {
        (200, body, _) if body.len() <= cap => Ok(Some(body)),
        (200, _, _) => Err(format!("larger than {cap} bytes")),
        (404, _, _) => Ok(None),
        (status @ 300..=399, _, _) => Err(format!("HTTP {status} (redirects are not followed)")),
        (status, _, _) => Err(format!("HTTP {status}")),
    }
}

/// The IDL at one ref, through the project file; `Err` says why not (each candidate's reason).
fn idl_at(
    http: &dyn Http,
    forge: &Forge,
    git_ref: &str,
    root: &[String],
    name: &str,
    r: &ContentRef,
) -> Result<(Vec<u8>, String), String> {
    let mut why = Vec::new();
    let named = format!("lezreg/{name}.toml");
    for (rel, must_match_name) in [(named.as_str(), false), ("lezreg.toml", true)] {
        let segs = resolve(root, rel)?;
        let path = segs.join("/");
        let text = match get(http, &raw_url(forge, git_ref, &path), MAX_PROJECT_FILE) {
            Ok(Some(t)) => t,
            Ok(None) => {
                why.push(format!("no {path}"));
                continue;
            }
            Err(e) => {
                why.push(format!("{path}: {e}"));
                continue;
            }
        };
        let (pname, idl) = match project_idl(&text) {
            Ok(x) => x,
            Err(e) => {
                why.push(format!("{path}: {e}"));
                continue;
            }
        };
        if must_match_name && pname != name {
            why.push(format!("{path} is for '{}'", crate::text::shown(&pname)));
            continue;
        }
        let idl_segs = match resolve(&segs[..segs.len() - 1], &idl) {
            Ok(s) => s,
            Err(e) => {
                why.push(format!("{path}: idl {e}"));
                continue;
            }
        };
        let idl_path = idl_segs.join("/");
        match get(http, &raw_url(forge, git_ref, &idl_path), MAX_IDL) {
            Ok(Some(raw)) => match matching(&raw, r) {
                Some(bytes) => return Ok((bytes, idl_path)),
                None => why.push(format!("{idl_path} is not the IDL the chain names (sha256/size differ)")),
            },
            Ok(None) => why.push(format!("{path} names {idl_path}, which is not there")),
            Err(e) => why.push(format!("{idl_path}: {e}")),
        }
    }
    Err(why.join(", "))
}

/// Reads an entry's IDL from its repository: at the recorded commit, then at `HEAD`. Returns
/// the bytes the chain names (sha256 and size checked) and where they came from, or why not.
pub fn fetch(http: &dyn Http, src: &GitSource<'_>, r: &ContentRef) -> Result<(Vec<u8>, GitServed), String> {
    if usize::try_from(r.size).map_or(true, |s| s > MAX_IDL) {
        return Err(format!("the IDL is larger than {MAX_IDL} bytes"));
    }
    if src.repo.trim().is_empty() {
        return Err("the entry records no repository".into());
    }
    let forge = forge_of(src.repo).ok_or_else(|| {
        format!("'{}' is not an https repository URL this client reads", crate::text::shown(src.repo))
    })?;
    lezreg_types::validate::name(src.name).map_err(|e| format!("entry name: {e}"))?;
    let root = match src.docker_root {
        "" | "." | "./" => Vec::new(),
        dr => resolve(&[], dr).map_err(|e| format!("docker root {e}"))?,
    };
    let mut refs = Vec::new();
    if matches!(src.commit.len(), 20 | 32) {
        refs.push(hex::encode(src.commit));
    }
    refs.push("HEAD".to_owned());
    let mut notes = Vec::new();
    for git_ref in refs {
        debug_assert!(ref_ok(&git_ref));
        match idl_at(http, &forge, &git_ref, &root, src.name, r) {
            Ok((bytes, path)) => {
                return Ok((
                    bytes,
                    GitServed {
                        repo: src.repo.to_owned(),
                        git_ref,
                        path,
                    },
                ));
            }
            Err(e) => {
                let shown = if git_ref.len() > 12 { &git_ref[..12] } else { &git_ref };
                notes.push(format!("at {shown}: {e}"));
            }
        }
    }
    Err(notes.join("; "))
}

/// The real client: HTTPS GETs with no redirects, a connect and an overall timeout, and no
/// proxy unless `LEZREG_USE_PROXY=1`.
pub struct GitHttp {
    agent: ureq::Agent,
}

impl Default for GitHttp {
    fn default() -> Self {
        let proxy = if std::env::var("LEZREG_USE_PROXY").is_ok_and(|v| v == "1") {
            ureq::Proxy::try_from_env()
        } else {
            None
        };
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(REQUEST_TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .proxy(proxy)
            .build();
        Self { agent: config.into() }
    }
}

impl Http for GitHttp {
    fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
        let host = url
            .strip_prefix("https://")
            .and_then(|r| r.split('/').next())
            .filter(|h| host_ok(h))
            .ok_or_else(|| format!("refused to fetch {}: https URLs only", crate::text::shown(url)))?;
        let mut resp = self
            .agent
            .get(url)
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|e| format!("{host}: {e}"))?;
        let status = resp.status().as_u16();
        let limit = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
        let body = resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| match e {
            ureq::Error::BodyExceedsLimit(_) => format!("{host}: answer larger than {cap} bytes"),
            other => format!("{host}: {other}"),
        })?;
        if body.len() > cap {
            return Err(format!("{host}: answer larger than {cap} bytes"));
        }
        Ok((status, body, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// URL → (status, body); anything else is a 404. Records every URL asked for.
    #[derive(Default)]
    struct Fake {
        files: HashMap<String, (u16, Vec<u8>)>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn with(mut self, url: &str, body: &[u8]) -> Self {
            self.files.insert(url.to_owned(), (200, body.to_vec()));
            self
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
            self.asked.borrow_mut().push(url.to_owned());
            match self.files.get(url) {
                Some((_, b)) if b.len() > cap => Err("too large".into()),
                Some((s, b)) => Ok((*s, b.clone(), None)),
                None => Ok((404, Vec::new(), None)),
            }
        }
    }

    const PRETTY: &[u8] = b"{\n  \"version\": \"0.1.0\",\n  \"name\": \"toy\",\n  \"instructions\": []\n}\n";
    const CANON: &[u8] = br#"{"instructions":[],"name":"toy","version":"0.1.0"}"#;
    const COMMIT: [u8; 20] = [0xab; 20];

    fn reference(bytes: &[u8]) -> ContentRef {
        ContentRef {
            cid: crate::cid::raw_cid(bytes),
            sha256: sha256(bytes),
            size: bytes.len() as u32,
            peer_hint: None,
        }
    }

    fn src<'a>(repo: &'a str, docker_root: &'a str, name: &'a str) -> GitSource<'a> {
        GitSource {
            repo,
            commit: &COMMIT,
            docker_root,
            name,
        }
    }

    fn gh(git_ref: &str, path: &str) -> String {
        format!("https://raw.githubusercontent.com/o/r/{git_ref}/{path}")
    }

    fn commit() -> String {
        hex::encode(COMMIT)
    }

    #[test]
    fn urls_for_the_three_forges() {
        let g = forge_of("https://github.com/o/r.git/").unwrap();
        assert_eq!(g, Forge::GitHub { owner: "o".into(), repo: "r".into() });
        assert_eq!(raw_url(&g, "HEAD", "a/lezreg.toml"), "https://raw.githubusercontent.com/o/r/HEAD/a/lezreg.toml");
        let l = forge_of("https://gitlab.com/group/sub/r.git").unwrap();
        assert_eq!(l, Forge::GitLab { base: "https://gitlab.com/group/sub/r".into() });
        assert_eq!(raw_url(&l, "HEAD", "lezreg.toml"), "https://gitlab.com/group/sub/r/-/raw/HEAD/lezreg.toml");
        let c = forge_of("https://Codeberg.org/o/r/").unwrap();
        assert_eq!(c, Forge::Gitea { base: "https://codeberg.org/o/r".into() });
        assert_eq!(
            raw_url(&c, &"ab".repeat(20), "idl/x.json"),
            format!("https://codeberg.org/o/r/raw/commit/{}/idl/x.json", "ab".repeat(20))
        );
        assert!(matches!(forge_of("https://gitlab.example.org/o/r"), Some(Forge::GitLab { .. })));
        for bad in [
            "http://github.com/o/r",
            "git@github.com:o/r.git",
            "ssh://git@codeberg.org/o/r",
            "https://user@codeberg.org/o/r",
            "https://codeberg.org:8443/o/r",
            "https://codeberg.org/o",
            "https://codeberg.org/o/r?x=1",
            "https://codeberg.org/o/r#x",
            "https://codeberg.org/../r",
            "https://codeberg.org/o/%2e%2e",
            "https://127.0.0.1/o/r",
            "https://0177.0.0.1/o/r",
            "https://localhost/o/r",
            "https://[::1]/o/r",
            "https://github.com/o/r/tree/main",
            "",
        ] {
            assert_eq!(forge_of(bad), None, "{bad}");
        }
        assert!(ref_ok("HEAD") && ref_ok(&"0f".repeat(20)) && ref_ok(&"0f".repeat(32)));
        assert!(!ref_ok("main") && !ref_ok(&"0F".repeat(20)) && !ref_ok("../x"));
    }

    #[test]
    fn paths_stay_inside_the_repository() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(resolve(&[], "idl/x.json").unwrap(), s(&["idl", "x.json"]));
        assert_eq!(resolve(&s(&["a", "lezreg"]), "../idl/x.json").unwrap(), s(&["a", "idl", "x.json"]));
        assert_eq!(resolve(&s(&["a"]), "./idl//x.json").unwrap(), s(&["a", "idl", "x.json"]));
        assert_eq!(resolve(&s(&["a"]), "../x.json").unwrap(), s(&["x.json"]));
        for bad in ["", "/etc/passwd", "../x.json", "a/../../x", "a\\b", "C:x", "a b", "a?b", "a%2e", "x/.."] {
            assert!(resolve(&[], bad).is_err(), "{bad}");
        }
        assert!(resolve(&s(&["a"]), "../../x").is_err());
        let long = "a/".repeat(300) + "x";
        assert!(resolve(&[], &long).is_err());
    }

    #[test]
    fn raw_or_canonical_bytes_are_accepted_only_if_they_hash_to_the_reference() {
        let r = reference(CANON);
        assert_eq!(matching(PRETTY, &r).as_deref(), Some(CANON), "pretty → canonical");
        assert_eq!(matching(CANON, &r).as_deref(), Some(CANON));
        let raw_ref = reference(PRETTY);
        assert_eq!(matching(PRETTY, &raw_ref).as_deref(), Some(PRETTY), "registered as raw bytes");
        assert_eq!(matching(br#"{"name":"toz"}"#, &r), None);
        assert_eq!(matching(b"not json", &r), None);
        let mut wrong_size = r.clone();
        wrong_size.size += 1;
        assert_eq!(matching(CANON, &wrong_size), None);
    }

    #[test]
    fn project_files_are_read_leniently() {
        let t = b"# lezreg.toml\n[program]\nname = \"toy\"\nversion = \"1\"\nidl = \"idl/toy.json\"   # comment\nnew_key = 1\n[future]\nx = 2\n";
        assert_eq!(project_idl(t).unwrap(), ("toy".into(), "idl/toy.json".into()));
        assert!(project_idl(b"[program]\nname = \"toy\"\n").is_err());
        assert!(project_idl(b"name = \"toy\"\nidl = \"x\"\n").is_err());
        assert!(project_idl(b"[program\n").is_err());
    }

    #[test]
    fn the_commit_copy_is_used_and_canonicalized() {
        let toml = b"[program]\nname = \"toy\"\nidl = \"idl/toy.idl.json\"\n";
        let http = Fake::default()
            .with(&gh(&commit(), "lezreg.toml"), toml)
            .with(&gh(&commit(), "idl/toy.idl.json"), PRETTY);
        let (bytes, served) = fetch(&http, &src("https://github.com/o/r", ".", "toy"), &reference(CANON)).unwrap();
        assert_eq!(bytes, CANON);
        assert_eq!(served.git_ref, commit());
        assert_eq!(served.path, "idl/toy.idl.json");
        assert!(http.asked.borrow().iter().all(|u| !u.contains("/HEAD/")), "HEAD not needed");
    }

    #[test]
    fn a_wrong_hash_is_refused_at_every_ref() {
        let toml = b"[program]\nname = \"toy\"\nidl = \"idl/toy.idl.json\"\n";
        let other = br#"{"instructions":[],"name":"toy","version":"0.2.0"}"#;
        let http = Fake::default()
            .with(&gh(&commit(), "lezreg.toml"), toml)
            .with(&gh(&commit(), "idl/toy.idl.json"), other)
            .with(&gh("HEAD", "lezreg.toml"), toml)
            .with(&gh("HEAD", "idl/toy.idl.json"), other);
        let e = fetch(&http, &src("https://github.com/o/r", ".", "toy"), &reference(CANON)).unwrap_err();
        assert!(e.contains("not the IDL the chain names"), "{e}");
        assert!(e.contains("at HEAD"), "{e}");
    }

    #[test]
    fn head_is_read_when_the_commit_has_no_project_file() {
        let toml = b"[program]\nname = \"toy\"\nidl = \"toy.json\"\n";
        let http = Fake::default()
            .with(&gh("HEAD", "prog/lezreg.toml"), toml)
            .with(&gh("HEAD", "prog/toy.json"), CANON);
        let (bytes, served) = fetch(&http, &src("https://github.com/o/r", "prog", "toy"), &reference(CANON)).unwrap();
        assert_eq!((bytes.as_slice(), served.git_ref.as_str()), (CANON, "HEAD"));
        let asked = http.asked.borrow();
        assert_eq!(asked[0], gh(&commit(), "prog/lezreg/toy.toml"), "named project file first");
        assert_eq!(asked[1], gh(&commit(), "prog/lezreg.toml"));
    }

    #[test]
    fn several_programs_in_one_repository() {
        // vest and vest-token share docker root ".": lezreg/<name>.toml with `..` back to idl/,
        // and a root lezreg.toml for another name is not used.
        let root = b"[program]\nname = \"vest\"\nidl = \"idl/vest.json\"\n";
        let token = b"[program]\nname = \"vest-token\"\nidl = \"../idl/vest_token.json\"\n";
        let http = Fake::default()
            .with(&gh(&commit(), "lezreg.toml"), root)
            .with(&gh(&commit(), "lezreg/vest-token.toml"), token)
            .with(&gh(&commit(), "idl/vest_token.json"), CANON);
        let (_, served) = fetch(&http, &src("https://github.com/o/r", ".", "vest-token"), &reference(CANON)).unwrap();
        assert_eq!(served.path, "idl/vest_token.json");

        let only_root = Fake::default()
            .with(&gh(&commit(), "lezreg.toml"), root)
            .with(&gh(&commit(), "idl/vest.json"), CANON);
        let e = fetch(&only_root, &src("https://github.com/o/r", ".", "vest-token"), &reference(CANON)).unwrap_err();
        assert!(e.contains("is for 'vest'"), "{e}");
        assert!(!only_root.asked.borrow().iter().any(|u| u.ends_with("idl/vest.json")), "never fetched");
    }

    #[test]
    fn an_idl_path_leaving_the_repository_is_never_fetched() {
        for idl in ["../../other/r/HEAD/x.json", "/etc/passwd", "a/../../x.json", "x%2f..%2fy"] {
            let toml = format!("[program]\nname = \"toy\"\nidl = \"{idl}\"\n");
            let http = Fake::default()
                .with(&gh(&commit(), "lezreg.toml"), toml.as_bytes())
                .with(&gh("HEAD", "lezreg.toml"), toml.as_bytes());
            let e = fetch(&http, &src("https://github.com/o/r", ".", "toy"), &reference(CANON)).unwrap_err();
            assert!(e.contains("idl"), "{idl}: {e}");
            assert!(http.asked.borrow().iter().all(|u| u.ends_with(".toml")), "{idl}: only project files asked for");
        }
    }

    #[test]
    fn refusals_before_any_request() {
        let http = Fake::default();
        let r = reference(CANON);
        assert!(fetch(&http, &src("", ".", "toy"), &r).is_err());
        assert!(fetch(&http, &src("http://github.com/o/r", ".", "toy"), &r).is_err());
        assert!(fetch(&http, &src("https://github.com/o/r", "../x", "toy"), &r).is_err());
        assert!(fetch(&http, &src("https://github.com/o/r", "/abs", "toy"), &r).is_err());
        assert!(fetch(&http, &src("https://github.com/o/r", ".", "../x"), &r).is_err());
        let mut big = r.clone();
        big.size = (MAX_IDL + 1) as u32;
        assert!(fetch(&http, &src("https://github.com/o/r", ".", "toy"), &big).is_err());
        assert!(http.asked.borrow().is_empty());
    }

    #[test]
    fn no_commit_means_head_only() {
        let toml = b"[program]\nname = \"toy\"\nidl = \"toy.json\"\n";
        let http = Fake::default().with(&gh("HEAD", "lezreg.toml"), toml).with(&gh("HEAD", "toy.json"), CANON);
        let s = GitSource { commit: &[], ..src("https://github.com/o/r", ".", "toy") };
        let (_, served) = fetch(&http, &s, &reference(CANON)).unwrap();
        assert_eq!(served.git_ref, "HEAD");
        assert!(http.asked.borrow().iter().all(|u| u.contains("/HEAD/")));
    }

    #[test]
    fn the_real_client_refuses_plain_http() {
        let e = GitHttp::default().get("http://github.com/o/r", 10).unwrap_err();
        assert!(e.contains("https URLs only"), "{e}");
        assert!(GitHttp::default().get("https://127.0.0.1/x", 10).is_err());
    }
}
