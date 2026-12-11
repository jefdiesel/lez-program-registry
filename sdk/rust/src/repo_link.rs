//! Is an entry's source repository linked to its proven author?
//!
//! The repository's project file (`<docker_root>/lezreg/<name>.toml`, else
//! `<docker_root>/lezreg.toml` for this entry's name; at the recorded commit, then at `HEAD`)
//! must name the entry's proven author under `[deploy] author`. Only someone who can push to that
//! repository can write that file, and only the author's key can sign the entry, so a match links
//! the two without any login or server.
//!
//! Uses the same forge, path and HTTP rules as [`crate::git_idl`] (https only, no redirects, no
//! credentials, size cap [`MAX_PROJECT_FILE`], lexical paths inside the repository). Reading a
//! forge is optional: `git_on == false` or `LEZREG_NO_GIT=1` returns [`RepoLink::Off`] and
//! fetches nothing.

use lezreg_types::{AccountId, Entry};

use crate::git_idl::{self, MAX_PROJECT_FILE};
use crate::github::Http;

/// Where the project file that answered the check was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoLinkAt {
    /// The repository URL as the entry records it.
    pub repo: String,
    /// The ref read: the recorded commit (hex) or `HEAD`.
    pub git_ref: String,
    /// The project file's path in the repository.
    pub path: String,
}

impl RepoLinkAt {
    /// First 12 characters of the ref (or `HEAD`).
    #[must_use]
    pub fn short_ref(&self) -> &str {
        if self.git_ref.len() > 12 {
            &self.git_ref[..12]
        } else {
            &self.git_ref
        }
    }

    /// `github.com/owner/repo` (scheme, trailing `/` and `.git` stripped), safe for display.
    #[must_use]
    pub fn repo_slug(&self) -> String {
        repo_slug(&self.repo)
    }
}

/// `github.com/owner/repo` from an `https://` repository URL, safe for display.
#[must_use]
pub fn repo_slug(url: &str) -> String {
    let s = url.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    let s = s.trim_end_matches('/');
    let s = s.strip_suffix(".git").unwrap_or(s);
    crate::text::shown(s)
}

/// Outcome of checking whether an entry's repository links back to its proven author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoLink {
    /// The project file names this entry's author (and this program, if it names one).
    Linked(RepoLinkAt),
    /// The project file names this entry's author, but another `[deploy] program`.
    OtherProgram { at: RepoLinkAt, named: String },
    /// The project file names another `[deploy] author` (for example, a community entry).
    OtherAuthor { at: RepoLinkAt, named: String },
    /// The project file exists for this name, but has no `[deploy] author`.
    NoAuthor(RepoLinkAt),
    /// No project file for this entry's name was found at the recorded commit or at `HEAD`.
    NoFile,
    /// No readable repository URL, invalid project file, or the forge could not be read.
    Unchecked { reason: String },
    /// An app entry (`program = sha256("lns-app:" || name)`); its own checks apply.
    App,
    /// Git reads are turned off (`git_on == false` or `LEZREG_NO_GIT=1`).
    Off,
}

impl RepoLink {
    /// Stable status string, matching the JS SDK (`sdk/js/lezreg.js` `repoLink`).
    #[must_use]
    pub const fn status(&self) -> &'static str {
        match self {
            Self::Linked(_) => "linked",
            Self::OtherProgram { .. } => "other-program",
            Self::OtherAuthor { .. } => "other-author",
            Self::NoAuthor(_) => "no-author",
            Self::NoFile => "no-file",
            Self::Unchecked { .. } => "unchecked",
            Self::App => "app",
            Self::Off => "off",
        }
    }

    /// Where the project file was found, if one answered the check.
    #[must_use]
    pub const fn location(&self) -> Option<&RepoLinkAt> {
        match self {
            Self::Linked(at)
            | Self::OtherProgram { at, .. }
            | Self::OtherAuthor { at, .. }
            | Self::NoAuthor(at) => Some(at),
            Self::NoFile | Self::Unchecked { .. } | Self::App | Self::Off => None,
        }
    }

    /// The other author or other program named in the project file, if any.
    #[must_use]
    pub fn named(&self) -> Option<&str> {
        match self {
            Self::OtherProgram { named, .. } | Self::OtherAuthor { named, .. } => Some(named),
            _ => None,
        }
    }

    /// Why the check could not run, for [`RepoLink::Unchecked`].
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Unchecked { reason } => Some(reason),
            _ => None,
        }
    }

    /// Whether the repository links back to this entry's author and program.
    #[must_use]
    pub const fn is_linked(&self) -> bool {
        matches!(self, Self::Linked(_))
    }
}

/// Fields read from a repository's project file (`lezreg.toml` or `lezreg/<name>.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectDeploy {
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
    pub program: Option<String>,
}

/// Parses an account as `lezreg.toml` may write it (`Public/<base58>` or bare base58).
#[must_use]
pub fn parse_project_account(s: &str) -> Option<AccountId> {
    let trimmed = s.trim();
    if trimmed.starts_with("Private/") {
        return None;
    }
    let bare = trimmed.strip_prefix("Public/").unwrap_or(trimmed);
    AccountId::from_base58(bare)
}

/// Reads `[program] name` (plus optional `version` and `description`) and `[deploy] author` /
/// `[deploy] program` from a project file's bytes. Other keys and tables are ignored; duplicate
/// keys or non-string values for those keys are rejected.
pub fn project_deploy(bytes: &[u8]) -> Result<ProjectDeploy, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8 text".to_owned())?;
    let table: toml::Table = text.parse().map_err(|_| "not valid TOML".to_owned())?;
    let (name, version, description) = match table.get("program") {
        Some(v) => {
            let Some(t) = v.as_table() else {
                return Err("[program] is not a table".into());
            };
            let name = match t.get("name") {
                Some(n) => n
                    .as_str()
                    .ok_or_else(|| "[program] name is not a plain TOML string".to_owned())?
                    .to_owned(),
                None => String::new(),
            };
            let version = t
                .get("version")
                .and_then(toml::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let description = t
                .get("description")
                .and_then(toml::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            (name, version, description)
        }
        None => (String::new(), String::new(), String::new()),
    };
    let (author, program) = match table.get("deploy") {
        Some(v) => {
            let Some(t) = v.as_table() else {
                return Err("[deploy] is not a table".into());
            };
            let author = match t.get("author") {
                Some(a) => Some(
                    a.as_str()
                        .ok_or_else(|| "[deploy] author is not a plain TOML string".to_owned())?
                        .to_owned(),
                ),
                None => None,
            };
            let program = match t.get("program") {
                Some(p) => Some(
                    p.as_str()
                        .ok_or_else(|| "[deploy] program is not a plain TOML string".to_owned())?
                        .to_owned(),
                ),
                None => None,
            };
            (author, program)
        }
        None => (None, None),
    };
    Ok(ProjectDeploy {
        name,
        version,
        description,
        author: author.filter(|s| !s.is_empty()),
        program: program.filter(|s| !s.is_empty()),
    })
}

/// Checks whether `entry`'s repository links back to its proven author through `lezreg.toml`.
///
/// Tries the recorded commit first, then `HEAD`; at each ref tries
/// `<docker_root>/lezreg/<name>.toml`, then `<docker_root>/lezreg.toml` (only if its
/// `[program] name` equals `entry.name`). `git_on == false` (or `LEZREG_NO_GIT=1`) returns
/// [`RepoLink::Off`] without making any HTTP request.
#[must_use]
pub fn repo_link(entry: &Entry, http: &dyn Http, git_on: bool) -> RepoLink {
    if !git_on || crate::idl::no_git_env() {
        return RepoLink::Off;
    }
    if let Err(e) = lezreg_types::validate::name(&entry.name) {
        return RepoLink::Unchecked {
            reason: format!("the entry name is not a registry name ({e})"),
        };
    }
    if entry.program == crate::app_descriptor::app_id_unchecked(&entry.name) {
        return RepoLink::App;
    }
    if entry.source.repo.trim().is_empty() {
        return RepoLink::Unchecked {
            reason: "the entry records no repository".into(),
        };
    }
    let Some(forge) = git_idl::forge_of(&entry.source.repo) else {
        return RepoLink::Unchecked {
            reason: format!(
                "'{}' is not an https repository URL this client reads",
                crate::text::shown(&entry.source.repo)
            ),
        };
    };
    let root = match entry.source.docker_root.as_str() {
        "" | "." | "./" => Vec::new(),
        dr => match git_idl::resolve(&[], dr) {
            Ok(r) => r,
            Err(e) => {
                return RepoLink::Unchecked {
                    reason: format!("docker root {e}"),
                };
            }
        },
    };
    let mut refs = Vec::new();
    if matches!(entry.source.commit.len(), 20 | 32) {
        refs.push(hex::encode(&entry.source.commit));
    }
    refs.push("HEAD".to_owned());

    let named_rel = format!("lezreg/{}.toml", entry.name);
    let mut other: Option<(RepoLinkAt, String)> = None;
    let mut no_author: Option<RepoLinkAt> = None;
    let mut errors: Vec<String> = Vec::new();

    for git_ref in refs {
        debug_assert!(git_idl::ref_ok(&git_ref));
        let short_ref = if git_ref.len() > 12 {
            &git_ref[..12]
        } else {
            &git_ref
        };
        for (rel, must_match) in [(named_rel.as_str(), false), ("lezreg.toml", true)] {
            let segs = match git_idl::resolve(&root, rel) {
                Ok(s) => s,
                Err(e) => {
                    errors.push(format!("{rel} at {short_ref}: {e}"));
                    continue;
                }
            };
            let path = segs.join("/");
            let raw = match git_idl::get(
                http,
                &git_idl::raw_url(&forge, &git_ref, &path),
                MAX_PROJECT_FILE,
            ) {
                Ok(Some(b)) => b,
                Ok(None) => continue,
                Err(e) => {
                    errors.push(format!("{path} at {short_ref}: {e}"));
                    continue;
                }
            };
            let project = match project_deploy(&raw) {
                Ok(p) => p,
                Err(e) => {
                    errors.push(format!("{path} at {short_ref}: {e}"));
                    continue;
                }
            };
            if must_match && project.name != entry.name {
                continue;
            }
            let at = RepoLinkAt {
                repo: entry.source.repo.clone(),
                git_ref: git_ref.clone(),
                path,
            };
            let Some(author_str) = project.author else {
                if no_author.is_none() {
                    no_author = Some(at);
                }
                break;
            };
            let parsed_author = parse_project_account(&author_str);
            if parsed_author != Some(entry.author) {
                if other.is_none() {
                    let named = parsed_author.map_or(author_str, |id| id.to_base58());
                    other = Some((at, named));
                }
                break;
            }
            if let Some(program_str) = project.program {
                let parsed_program = parse_project_account(&program_str);
                if parsed_program != Some(entry.program) {
                    let named = parsed_program.map_or(program_str, |id| id.to_base58());
                    return RepoLink::OtherProgram { at, named };
                }
            }
            return RepoLink::Linked(at);
        }
    }

    if let Some((at, named)) = other {
        return RepoLink::OtherAuthor { at, named };
    }
    if let Some(at) = no_author {
        return RepoLink::NoAuthor(at);
    }
    if !errors.is_empty() {
        return RepoLink::Unchecked {
            reason: errors.join("; "),
        };
    }
    RepoLink::NoFile
}

/// Outcome of reading a repository's project file (`lezreg.toml`) at `HEAD` for form auto-fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectFetch {
    /// Git reads are turned off (`git_on == false` or `LEZREG_NO_GIT=1`).
    Off,
    /// Found and parsed a project file at `path`.
    Found { path: String, project: ProjectDeploy },
    /// No project file at `HEAD`.
    Missing,
    /// Invalid repository URL, invalid TOML, or HTTP error.
    Error(String),
}

/// Reads a repository's `lezreg.toml` (or `lezreg/<module>.toml` first when `module` is a valid
/// registry name) at `HEAD`, reusing the same forge, path and HTTP rules as [`repo_link`].
#[must_use]
pub fn fetch_project_at_head(
    repo_url: &str,
    module: Option<&str>,
    http: &dyn Http,
    git_on: bool,
) -> ProjectFetch {
    if !git_on || crate::idl::no_git_env() {
        return ProjectFetch::Off;
    }
    let Some(forge) = git_idl::forge_of(repo_url) else {
        return ProjectFetch::Error(format!(
            "'{}' is not an https repository URL this client reads",
            crate::text::shown(repo_url)
        ));
    };
    let mut candidates = Vec::new();
    if let Some(m) = module.map(str::trim).filter(|s| lezreg_types::validate::name(s).is_ok()) {
        candidates.push(format!("lezreg/{m}.toml"));
    }
    candidates.push("lezreg.toml".to_owned());

    let mut errors = Vec::new();
    for rel in candidates {
        let segs = match git_idl::resolve(&[], &rel) {
            Ok(s) => s,
            Err(e) => {
                errors.push(format!("{rel}: {e}"));
                continue;
            }
        };
        let path = segs.join("/");
        match git_idl::get(http, &git_idl::raw_url(&forge, "HEAD", &path), MAX_PROJECT_FILE) {
            Ok(Some(raw)) => match project_deploy(&raw) {
                Ok(project) => return ProjectFetch::Found { path, project },
                Err(e) => errors.push(format!("{path}: {e}")),
            },
            Ok(None) => {}
            Err(e) => errors.push(format!("{path}: {e}")),
        }
    }
    if errors.is_empty() {
        ProjectFetch::Missing
    } else {
        ProjectFetch::Error(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use lezreg_types::{BuildConfig, ContentRef, SourceRef};

    #[derive(Default)]
    struct Fake {
        files: HashMap<String, (u16, Vec<u8>)>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn with(mut self, url: &str, status: u16, body: &[u8]) -> Self {
            self.files.insert(url.to_owned(), (status, body.to_vec()));
            self
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str, cap: usize) -> Result<(u16, Vec<u8>, Option<String>), String> {
            self.asked.borrow_mut().push(url.to_owned());
            match self.files.get(url) {
                Some((_, b)) if b.len() > cap => Err(format!("larger than {cap} bytes")),
                Some((s, b)) => Ok((*s, b.clone(), None)),
                None => Ok((404, Vec::new(), None)),
            }
        }
    }

    fn sample_entry(repo: &str) -> Entry {
        let author = AccountId::from_base58("4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi").unwrap();
        let program = AccountId::from_base58("CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8").unwrap();
        Entry {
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
            idl: ContentRef::default(),
            source: SourceRef {
                repo: repo.into(),
                commit: vec![0xcd; 20],
                docker_root: ".".into(),
                archive: None,
            },
            build: BuildConfig::default(),
            image_id: [0u8; 32],
            registered_at: 0,
            updated_at: 0,
            revision: 1,
        }
    }

    #[test]
    fn parse_project_account_handles_public_bare_and_rejects_private() {
        let a = "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi";
        let expected = AccountId::from_base58(a).unwrap();
        assert_eq!(parse_project_account(a), Some(expected));
        assert_eq!(parse_project_account(&format!("Public/{a}")), Some(expected));
        assert_eq!(parse_project_account(&format!("  Public/{a}  ")), Some(expected));
        assert_eq!(parse_project_account(&format!("Private/{a}")), None);
        assert_eq!(parse_project_account("alice"), None);
    }

    #[test]
    fn gitlab_and_codeberg_forges_link() {
        let toml = b"[program]\nname = \"toy\"\n[deploy]\nauthor = \"Public/4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi\"\n";
        let commit = "cd".repeat(20);
        let gl = Fake::default().with(
            &format!("https://gitlab.com/org/r/-/raw/{commit}/lezreg.toml"),
            200,
            toml,
        );
        assert!(repo_link(&sample_entry("https://gitlab.com/org/r"), &gl, true).is_linked());

        let cb = Fake::default().with(
            &format!("https://codeberg.org/org/r/raw/commit/{commit}/lezreg.toml"),
            200,
            toml,
        );
        assert!(repo_link(&sample_entry("https://codeberg.org/org/r"), &cb, true).is_linked());
    }

    #[test]
    fn redirects_and_oversized_files_are_refused() {
        let commit = "cd".repeat(20);
        let url = format!("https://raw.githubusercontent.com/o/r/{commit}/lezreg.toml");
        let redir = Fake::default().with(&url, 302, b"");
        assert_eq!(repo_link(&sample_entry("https://github.com/o/r"), &redir, true).status(), "unchecked");

        let big = Fake::default().with(&url, 200, &vec![b'a'; MAX_PROJECT_FILE + 1]);
        assert_eq!(repo_link(&sample_entry("https://github.com/o/r"), &big, true).status(), "unchecked");
    }

    #[test]
    fn fetch_project_at_head_reads_fields_and_respects_git_off() {
        let toml = b"[program]\nname = \"vest\"\nversion = \"0.2.0\"\ndescription = \"Token vesting\"\n[deploy]\nprogram = \"CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8\"\nauthor = \"Public/4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi\"\n";
        let http = Fake::default().with("https://raw.githubusercontent.com/o/r/HEAD/lezreg.toml", 200, toml);
        assert_eq!(fetch_project_at_head("https://github.com/o/r", None, &http, false), ProjectFetch::Off);
        assert!(http.asked.borrow().is_empty());

        match fetch_project_at_head("https://github.com/o/r", None, &http, true) {
            ProjectFetch::Found { path, project } => {
                assert_eq!(path, "lezreg.toml");
                assert_eq!(project.name, "vest");
                assert_eq!(project.version, "0.2.0");
                assert_eq!(project.description, "Token vesting");
                assert_eq!(project.program.as_deref(), Some("CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8"));
                assert_eq!(project.author.as_deref(), Some("Public/4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi"));
            }
            other => panic!("expected Found, got {other:?}"),
        }
    }
}
