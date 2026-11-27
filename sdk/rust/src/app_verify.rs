//! Pure three-way app verifier (PLAN-APP-REGISTRY-v2 §4) — zero network, zero filesystem.
//!
//! An app entry for `module` claiming LNS name `N` is [`AppVerdict::Verified`] only when all
//! three legs agree:
//! 1. **Leg 1 (LNS `app.<module>`):** `N` itself has an unambiguous `app.<module>` record naming
//!    the release hashes. A name that `forward`s elsewhere is never verified: anyone can point
//!    their own name at someone else's, so a forward proves nothing about who published the app.
//! 2. **Leg 2 (Repository `metadata.json`):** default-branch `metadata.json` has `name == module`
//!    and normalised `author == "lns:<N>"`.
//! 3. **Leg 3 (Release `.lgx` files on that exact repository):** download URLs belong strictly to
//!    the same host and `<owner>/<repo>` as `entry.source.repo`, and the `.lgx` hashes (SHA-256,
//!    recomputed Merkle root, `manifest.json` SHA-256, version, author) agree with Leg 1.
//!
//! The verdict is bound ([`VerifyBinding`]) to one registry entry, its module and its
//! descriptor's hash, and every installable field of that descriptor (release files, CIDs,
//! catalog, programs, repository, release page) must agree with the LNS record: another entry
//! that copies the name and repository gets its own verdict, never this one.

use std::collections::BTreeMap;

use lezreg_types::AccountId;
use serde_json::{Map, Value, json};

use crate::{
    app_descriptor::{AppDescriptor, has_unsafe_text, is_entry_module_name, is_safe_https_url},
    apps::{APP_KEY_PREFIX, AUTHOR_PREFIX, AppRecord, Forward, MAX_VALUE, Release, forward_of, strict_json},
    error::{Error, Result},
    lns::{self, Entry as LnsEntry, Profile},
    text,
};

/// LNS text key carrying the on-chain held-in-trust declaration (PLAN-APP-REGISTRY-v2 §4.3).
pub const TRUST_KEY: &str = "trust";
/// Maximum byte length of a `metadata.json` accepted by [`RepoMetadata::parse`].
pub const MAX_METADATA_BYTES: usize = 64 * 1024;

/// On-chain `trust` LNS text record proving a name is held in trust for a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustRecord {
    pub module: String,
    pub repo: String,
    pub entry: AccountId,
    pub holder: String,
}

impl TrustRecord {
    /// Parses a `trust` LNS text record (`{"v":1,"module","repo","entry","holder"}`).
    pub fn parse(value: &str) -> Result<Self> {
        if value.len() > MAX_VALUE {
            return Err(Error::Invalid(format!(
                "a trust record is at most {MAX_VALUE} bytes"
            )));
        }
        let v = strict_json(value.as_bytes())
            .map_err(|e| Error::Invalid(format!("a trust record: {e}")))?;
        let o = v
            .as_object()
            .ok_or_else(|| Error::Invalid("a trust record is a JSON object".into()))?;
        if o.get("v").and_then(Value::as_u64) != Some(1) {
            return Err(Error::Invalid("a trust record has \"v\": 1".into()));
        }
        let req = |k: &str| -> Result<&str> {
            o.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Invalid(format!("a trust record's `{k}` is a string")))
        };
        let module = req("module")?.to_owned();
        if !is_entry_module_name(&module) {
            return Err(Error::Invalid(format!(
                "a trust record's `module` \"{}\" is not a valid module name",
                text::shown(&module)
            )));
        }
        let repo = req("repo")?.to_owned();
        if !is_safe_https_url(&repo) {
            return Err(Error::Invalid(
                "a trust record's `repo` must be a safe public https:// URL".into(),
            ));
        }
        let entry_s = req("entry")?;
        let entry = AccountId::from_base58(entry_s).ok_or_else(|| {
            Error::Invalid("a trust record's `entry` must be a base58 account id".into())
        })?;
        let holder = req("holder")?.to_owned();
        if holder.is_empty() || holder.len() > 128 || has_unsafe_text(&holder) {
            return Err(Error::Invalid(
                "a trust record's `holder` must be 1..=128 safe characters".into(),
            ));
        }
        Ok(Self {
            module,
            repo,
            entry,
            holder,
        })
    }

    /// Serializes this trust record to an LNS text value (≤ 512 bytes).
    pub fn to_value(&self) -> Result<String> {
        if !is_entry_module_name(&self.module) {
            return Err(Error::Invalid("invalid trust record module".into()));
        }
        if !is_safe_https_url(&self.repo) {
            return Err(Error::Invalid("invalid trust record repo URL".into()));
        }
        if self.holder.is_empty() || self.holder.len() > 128 || has_unsafe_text(&self.holder) {
            return Err(Error::Invalid("invalid trust record holder".into()));
        }
        let mut o = Map::new();
        o.insert("v".into(), json!(1));
        o.insert("module".into(), json!(self.module));
        o.insert("repo".into(), json!(self.repo));
        o.insert("entry".into(), json!(self.entry.to_base58()));
        o.insert("holder".into(), json!(self.holder));
        let out = Value::Object(o).to_string();
        if out.len() > MAX_VALUE {
            return Err(Error::Invalid(format!(
                "trust record is {} bytes; limit is {MAX_VALUE}",
                out.len()
            )));
        }
        Ok(out)
    }
}

/// Parsed fields of a repository's `metadata.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoMetadata {
    pub name: String,
    pub version: Option<String>,
    pub author: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub dependencies: Vec<String>,
}

impl RepoMetadata {
    /// Parses a repository's `metadata.json` text (strict JSON, no duplicate keys).
    pub fn parse(text_in: &str) -> Result<Self> {
        if text_in.len() > MAX_METADATA_BYTES {
            return Err(Error::Invalid(format!(
                "metadata.json exceeds {MAX_METADATA_BYTES} bytes"
            )));
        }
        let v = strict_json(text_in.as_bytes())
            .map_err(|e| Error::Invalid(format!("metadata.json: {e}")))?;
        let o = v
            .as_object()
            .ok_or_else(|| Error::Invalid("metadata.json must be a JSON object".into()))?;
        let name = o
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("metadata.json is missing a string `name`".into()))?;
        let opt_str = |k: &str| {
            o.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|s| !s.is_empty())
        };
        let version = opt_str("version");
        let author = opt_str("author");
        let title = opt_str("title").or_else(|| opt_str("display_name"));
        let description = opt_str("description");
        let mut dependencies = Vec::new();
        if let Some(deps) = o.get("dependencies").and_then(Value::as_array) {
            for dep in deps {
                if let Some(s) = dep.as_str() {
                    if !s.is_empty() {
                        dependencies.push(s.to_owned());
                    }
                } else if let Some(dobj) = dep.as_object() {
                    if let Some(dname) = dobj.get("name").and_then(Value::as_str) {
                        if let Some(dver) = dobj.get("version").and_then(Value::as_str) {
                            dependencies.push(format!("{dname} {dver}"));
                        } else {
                            dependencies.push(dname.to_owned());
                        }
                    }
                }
            }
        }
        Ok(Self {
            name,
            version,
            author,
            title,
            description,
            dependencies,
        })
    }

    /// Parses `"author": "lns:<name>"` using LNS SPEC §2 normalisation.
    /// Returns `Ok(None)` when `author` is absent or does not start with `lns:`.
    pub fn lns_author_claim(&self) -> std::result::Result<Option<String>, lns::NameError> {
        let Some(author) = &self.author else {
            return Ok(None);
        };
        parse_lns_author_claim(author)
    }
}

/// Parses an `"lns:<name>"` author field (case-insensitive prefix, SPEC §2 normalisation).
/// Returns `Ok(None)` if `author` does not begin with `lns:`.
pub fn parse_lns_author_claim(author: &str) -> std::result::Result<Option<String>, lns::NameError> {
    let trimmed = author.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{0b}');
    if !trimmed
        .get(..AUTHOR_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(AUTHOR_PREFIX))
    {
        return Ok(None);
    }
    lns::parse_name(author).map(Some)
}

/// Splits a safe `https://` URL into `(lowercase_authority, path_segments)`, rejecting any
/// path-traversal or encoded slash segments (`..`, `%2f`, `%5c`, `%2e`).
fn split_safe_url(url: &str) -> Option<(String, Vec<String>)> {
    if !is_safe_https_url(url) {
        return None;
    }
    let rest = &url["https://".len()..];
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let without_query = &rest[..path_end];
    let (authority, path) = match without_query.split_once('/') {
        Some((a, p)) => (a, p),
        None => (without_query, ""),
    };
    let lower_path = path.to_ascii_lowercase();
    if lower_path.contains("%2f") || lower_path.contains("%5c") || lower_path.contains("%2e") {
        return None;
    }
    let segments: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if segments.iter().any(|s| s == "." || s == "..") {
        return None;
    }
    Some((authority.to_ascii_lowercase(), segments))
}

/// Canonicalizes a repository or website URL for grouping and comparison:
/// lowercase host, strips trailing `/` and `.git`, and lowercases `<owner>/<repo>` when present.
#[must_use]
pub fn normalize_repo_url(url: &str) -> Option<String> {
    let (authority, mut segs) = split_safe_url(url)?;
    if segs.len() >= 2 {
        let owner = segs[0].to_ascii_lowercase();
        let repo = segs[1]
            .strip_suffix(".git")
            .unwrap_or(&segs[1])
            .to_ascii_lowercase();
        if owner.is_empty() || repo.is_empty() {
            return None;
        }
        return Some(format!("https://{authority}/{owner}/{repo}"));
    }
    if segs.is_empty() {
        Some(format!("https://{authority}"))
    } else {
        let last = segs.pop().unwrap_or_default();
        let trimmed = last.strip_suffix(".git").unwrap_or(&last);
        Some(format!("https://{authority}/{trimmed}"))
    }
}

/// Leg 3 origin pinning: asserts `download_url` belongs strictly to the same `https://` host
/// and `<owner>/<repo>` as `repo_url` (with at least one path segment under `<owner>/<repo>`).
#[must_use]
pub fn same_repo_origin(repo_url: &str, download_url: &str) -> bool {
    let Some((repo_auth, repo_segs)) = split_safe_url(repo_url) else {
        return false;
    };
    let Some((dl_auth, dl_segs)) = split_safe_url(download_url) else {
        return false;
    };
    if repo_auth != dl_auth || repo_segs.len() < 2 || dl_segs.len() < 3 {
        return false;
    }
    let repo_owner = repo_segs[0].to_ascii_lowercase();
    let repo_name = repo_segs[1]
        .strip_suffix(".git")
        .unwrap_or(&repo_segs[1])
        .to_ascii_lowercase();
    let dl_owner = dl_segs[0].to_ascii_lowercase();
    let dl_name = dl_segs[1].to_ascii_lowercase();
    !repo_owner.is_empty() && !repo_name.is_empty() && repo_owner == dl_owner && repo_name == dl_name
}

/// Pre-fetched LNS state for an entry's claimed name (pure input — no network inside verifier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LnsAppState {
    NoName,
    InvalidName(String),
    NotRegistered {
        name: String,
    },
    Ambiguous {
        name: String,
        why: String,
    },
    HeldInTrust {
        name: String,
        trust: TrustRecord,
    },
    NotPublished {
        name: String,
    },
    MalformedRecord {
        name: String,
        why: String,
    },
    Record {
        name: String,
        forwarded_from: Option<String>,
        record: AppRecord,
        trust: Option<TrustRecord>,
    },
}

impl LnsAppState {
    /// Builds [`LnsAppState`] purely from already-read LNS profile(s) (1-hop `forward` supported).
    #[must_use]
    pub fn from_profiles(
        claimed_name: Option<&str>,
        module: &str,
        profile: Option<&Profile>,
        forwarded_profile: Option<&Profile>,
    ) -> Self {
        let Some(raw_name) = claimed_name else {
            return Self::NoName;
        };
        let name = match lns::parse_name(raw_name) {
            Ok(n) => n,
            Err(e) => return Self::InvalidName(e.to_string()),
        };
        let Some(profile) = profile else {
            return Self::NotRegistered { name };
        };
        let (target_name, forwarded_from, active_profile) = match forward_of(&name, profile) {
            Forward::None => (name, None, profile),
            Forward::Ambiguous(why) => return Self::Ambiguous { name, why },
            Forward::To(target) => match forwarded_profile {
                // The target forwarding again (or ambiguously) is a chain no reader follows.
                Some(fp) if !matches!(forward_of(&target, fp), Forward::None) => {
                    return Self::Ambiguous {
                        name: target,
                        why: "the name it forwards to forwards again".into(),
                    };
                }
                Some(fp) => (target, Some(name), fp),
                None => return Self::NotRegistered { name: target },
            },
        };
        let trust = match active_profile.entry(TRUST_KEY) {
            LnsEntry::One(val) => TrustRecord::parse(val).ok(),
            LnsEntry::Absent => None,
            // Readers disagree on which of two `trust` records counts: fail closed.
            LnsEntry::Duplicate => {
                return Self::Ambiguous {
                    name: target_name,
                    why: format!("{TRUST_KEY} is set more than once"),
                };
            }
        };
        let app_key = format!("{APP_KEY_PREFIX}{module}");
        match active_profile.entry(&app_key) {
            LnsEntry::Duplicate => Self::Ambiguous {
                name: target_name,
                why: format!("{app_key} is set more than once"),
            },
            LnsEntry::Absent => match trust {
                Some(t) => Self::HeldInTrust {
                    name: target_name,
                    trust: t,
                },
                None => Self::NotPublished { name: target_name },
            },
            LnsEntry::One(val) => match AppRecord::parse(val) {
                Ok(record) => Self::Record {
                    name: target_name,
                    forwarded_from,
                    record,
                    trust,
                },
                Err(e) => Self::MalformedRecord {
                    name: target_name,
                    why: e.to_string(),
                },
            },
        }
    }
}

/// Pre-fetched repository default-branch `metadata.json` input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoMetadataInput {
    Present(String),
    Missing,
    Unavailable(String),
}

/// Evidence collected for one release `.lgx` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseFileEvidence {
    /// Full local `.lgx` inspection (Basecamp / CLI): recomputed Merkle root + manifest hashes.
    Full {
        computed_root: [u8; 32],
        manifest_root: [u8; 32],
        manifest_sha256: [u8; 32],
        manifest_name: String,
        manifest_version: String,
        manifest_author: String,
    },
    /// Browser-only GitHub Releases API digest check (no `.lgx` download due to CORS).
    DigestOnly { version: Option<String> },
}

/// One observed release file to check in Leg 3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedReleaseFile {
    pub module: String,
    pub file: String,
    pub download_url: String,
    pub sha256: [u8; 32],
    pub evidence: ReleaseFileEvidence,
}

/// Pre-fetched release check input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseCheckInput {
    NoRelease,
    Unavailable(String),
    Files(Vec<ObservedReleaseFile>),
}

/// All inputs to the pure three-way verifier [`verify_app_entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyAppInput {
    pub module: String,
    pub repo_url: Option<String>,
    pub lns: LnsAppState,
    pub metadata: RepoMetadataInput,
    pub release: ReleaseCheckInput,
    /// Optional LNS `app.<sibling>` records for multi-file releases.
    pub sibling_records: BTreeMap<String, AppRecord>,
    /// The registry entry this check is about; copied into the result. A consumer shows the
    /// verdict only on the entry it names ([`VerificationResult::is_verified_for`]).
    pub binding: Option<VerifyBinding>,
    /// That entry's `lezreg-app/1` descriptor, when it has one: each installable field must
    /// agree with the LNS record for the verdict to be verified.
    pub descriptor: Option<AppDescriptor>,
    /// Whether the bound entry's author account holds the claimed LNS name (its owner tag, or
    /// the public account its profile sets: [`crate::apps::Names::held_by`]). With a `binding`,
    /// anything but `Some(true)` is never verified: anyone can write `lns:<name>` in a label.
    pub author_holds_name: Option<bool>,
}

/// What an entry's IDL slot allows a verdict to be bound with ([`entry_descriptor`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryDescriptor {
    /// The entry's own `lezreg-app/1` descriptor, for the entry's module.
    Descriptor(AppDescriptor),
    /// A real program's own (recognised) IDL, with no descriptor in it.
    ProgramIdl,
    /// Nothing can be bound: `mismatch` when the content was read and is wrong (invalid, for
    /// another module, a pure app without a descriptor, an unknown format); else unreadable.
    Refused { reason: String, mismatch: bool },
}

/// The one rule for what an entry's fetched IDL slot lets a verdict be bound with (N1): a
/// verdict about an entry needs the entry's own descriptor (module = entry name), or, for a
/// real program only, its recognised IDL with no descriptor in it. Unreadable content, an
/// invalid descriptor, a descriptor for another module, an IDL in no known format, or a pure
/// app (at its app id) without a descriptor all fail closed.
#[must_use]
pub fn entry_descriptor(entry: &lezreg_types::Entry, fetched: &crate::idl::IdlStatus) -> EntryDescriptor {
    use crate::idl::IdlStatus;
    let refused = |reason: String, mismatch: bool| EntryDescriptor::Refused { reason, mismatch };
    let Some(v) = fetched.idl() else {
        let why = match fetched {
            IdlStatus::Unavailable(u) => format!("unavailable ({u:?})"),
            IdlStatus::HashMismatch { .. } => "the bytes read are not the ones the entry names".into(),
            IdlStatus::ParseError(e) => format!("not a usable JSON object ({})", text::shown(e)),
            _ => "not read".into(),
        };
        let mismatch = matches!(fetched, IdlStatus::HashMismatch { .. } | IdlStatus::ParseError(_));
        return refused(format!("the entry's descriptor could not be read: {why}"), mismatch);
    };
    match AppDescriptor::extract_from_idl(v) {
        Err(e) => refused(format!("the entry's descriptor is not valid: {}", text::shown(&e.to_string())), true),
        Ok(Some(d)) if d.module != entry.name => refused(
            format!(
                "the entry's descriptor names module \"{}\", not the entry's \"{}\"",
                text::shown(&d.module),
                text::shown(&entry.name)
            ),
            true,
        ),
        Ok(Some(d)) => EntryDescriptor::Descriptor(d),
        Ok(None) if crate::app_descriptor::is_app_id(&entry.program, &entry.name) => {
            refused("the app's entry holds no lezreg-app/1 descriptor".into(), true)
        }
        Ok(None) if matches!(fetched, IdlStatus::Ok(_)) => EntryDescriptor::ProgramIdl,
        Ok(None) => refused("the entry's IDL is in no known format and holds no descriptor".into(), true),
    }
}

/// [`entry_descriptor`] as a binding: `Ok((binding, descriptor))` when a verdict may be bound to
/// the entry at `address`, else `Err((reason, mismatch))`.
pub fn bind_entry(
    address: AccountId,
    entry: &lezreg_types::Entry,
    fetched: &crate::idl::IdlStatus,
) -> std::result::Result<(VerifyBinding, Option<AppDescriptor>), (String, bool)> {
    match entry_descriptor(entry, fetched) {
        EntryDescriptor::Descriptor(d) => Ok((VerifyBinding::of_entry(address, entry), Some(d))),
        EntryDescriptor::ProgramIdl => Ok((VerifyBinding::of_entry(address, entry), None)),
        EntryDescriptor::Refused { reason, mismatch } => Err((reason, mismatch)),
    }
}

/// A verdict for an entry whose descriptor could not be bound ([`bind_entry`] refused): never
/// verified (a verified verdict becomes `Mismatch` when the content was wrong, else `Unchecked`;
/// a listed one becomes `Mismatch` for wrong content), and bound to nothing.
#[must_use]
pub fn unbound_entry_verdict(mut v: VerificationResult, reason: &str, mismatch: bool) -> VerificationResult {
    if v.verdict.is_verified() || (mismatch && v.verdict == AppVerdict::Listed) {
        v.verdict = if mismatch { AppVerdict::Mismatch } else { AppVerdict::Unchecked };
        v.failed_check = mismatch.then_some(FailedCheck::DescriptorMismatch);
        v.failed_leg = mismatch.then_some(CheckLeg::Leg3Release);
        v.reason = format!("Not bound to the entry: {}", text::shown(reason));
        v.publisher = None;
        v.version = None;
    }
    v.binding = None;
    v
}

/// What a verdict is about: one registry entry, its module, and the SHA-256 of its descriptor
/// (the entry's on-chain `idl.sha256`). A verdict about one entry is never shown on another.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VerifyBinding {
    pub entry: AccountId,
    pub module: String,
    pub descriptor_sha256: [u8; 32],
}

impl VerifyBinding {
    /// The binding of the entry at `address`.
    #[must_use]
    pub fn of_entry(address: AccountId, entry: &lezreg_types::Entry) -> Self {
        Self {
            entry: address,
            module: entry.name.clone(),
            descriptor_sha256: entry.idl.sha256,
        }
    }

    /// Whether this binding names exactly the entry at `address`.
    #[must_use]
    pub fn matches(&self, address: &AccountId, entry: &lezreg_types::Entry) -> bool {
        self.entry == *address && self.module == entry.name && self.descriptor_sha256 == entry.idl.sha256
    }
}

/// Honest unified app verification verdict (PLAN-APP-REGISTRY-v2 §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppVerdict {
    /// All 3 legs pass with full `.lgx` hash + recomputed Merkle root.
    Verified,
    /// Browser-only: Leg 1 + Leg 2 + GitHub release asset SHA-256 digest agree.
    VerifiedDigest,
    /// Community listing whose LNS name carries a `trust` record and no `app.<module>`.
    ListedHeldInTrust,
    /// Honest unverified listing (no LNS name, no `app.<module>`, missing `metadata.json` author, or unreleased).
    Listed,
    /// Disagreeing evidence or ambiguous LNS record; never falls back to `Listed`.
    Mismatch,
    /// Network/CORS/rate-limit blocked repo or release fetch; never promotes to `Verified`.
    Unchecked,
}

impl AppVerdict {
    #[must_use]
    pub const fn status(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::VerifiedDigest => "verified_digest",
            Self::ListedHeldInTrust => "held_in_trust",
            Self::Listed => "listed",
            Self::Mismatch => "mismatch",
            Self::Unchecked => "unchecked",
        }
    }

    #[must_use]
    pub const fn is_verified(self) -> bool {
        matches!(self, Self::Verified | Self::VerifiedDigest)
    }
}

/// Which of the three legs decided the failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckLeg {
    Leg1Lns,
    Leg2Metadata,
    Leg3Release,
}

impl CheckLeg {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Leg1Lns => "leg1_lns",
            Self::Leg2Metadata => "leg2_metadata",
            Self::Leg3Release => "leg3_release",
        }
    }
}

/// The exact check that failed (or left the app unverified).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FailedCheck {
    NoLnsName,
    InvalidLnsName,
    LnsNotRegistered,
    LnsAmbiguous,
    LnsHeldInTrust,
    LnsNotPublished,
    LnsRecordMalformed,
    LnsForwarded,
    MetadataUnavailable,
    MetadataMissing,
    MetadataMalformed,
    MetadataModuleMismatch,
    MetadataAuthorMissing,
    MetadataAuthorMismatch,
    NoRelease,
    ReleaseUnavailable,
    ReleaseMissingTargetFile,
    ReleaseOriginMismatch,
    RootMismatch,
    ManifestModuleMismatch,
    ManifestAuthorMismatch,
    ReleaseRootMismatch,
    ReleaseMissingSha256,
    FileHashMismatch,
    ManifestHashMismatch,
    VersionMismatch,
    SiblingMismatch,
    SiblingUnvouched,
    DescriptorMismatch,
    AuthorNotHolder,
}

impl FailedCheck {
    #[must_use]
    pub const fn leg(self) -> CheckLeg {
        match self {
            Self::NoLnsName
            | Self::InvalidLnsName
            | Self::LnsNotRegistered
            | Self::LnsAmbiguous
            | Self::LnsHeldInTrust
            | Self::LnsNotPublished
            | Self::LnsRecordMalformed
            | Self::LnsForwarded
            | Self::AuthorNotHolder => CheckLeg::Leg1Lns,
            Self::MetadataUnavailable
            | Self::MetadataMissing
            | Self::MetadataMalformed
            | Self::MetadataModuleMismatch
            | Self::MetadataAuthorMissing
            | Self::MetadataAuthorMismatch => CheckLeg::Leg2Metadata,
            Self::NoRelease
            | Self::ReleaseUnavailable
            | Self::ReleaseMissingTargetFile
            | Self::ReleaseOriginMismatch
            | Self::RootMismatch
            | Self::ManifestModuleMismatch
            | Self::ManifestAuthorMismatch
            | Self::ReleaseRootMismatch
            | Self::ReleaseMissingSha256
            | Self::FileHashMismatch
            | Self::ManifestHashMismatch
            | Self::VersionMismatch
            | Self::SiblingMismatch
            | Self::SiblingUnvouched
            | Self::DescriptorMismatch => CheckLeg::Leg3Release,
        }
    }

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoLnsName => "no_lns_name",
            Self::InvalidLnsName => "invalid_lns_name",
            Self::LnsNotRegistered => "lns_not_registered",
            Self::LnsAmbiguous => "lns_ambiguous",
            Self::LnsHeldInTrust => "lns_held_in_trust",
            Self::LnsNotPublished => "lns_not_published",
            Self::LnsRecordMalformed => "lns_record_malformed",
            Self::LnsForwarded => "lns_forwarded",
            Self::MetadataUnavailable => "metadata_unavailable",
            Self::MetadataMissing => "metadata_missing",
            Self::MetadataMalformed => "metadata_malformed",
            Self::MetadataModuleMismatch => "metadata_module_mismatch",
            Self::MetadataAuthorMissing => "metadata_author_missing",
            Self::MetadataAuthorMismatch => "metadata_author_mismatch",
            Self::NoRelease => "no_release",
            Self::ReleaseUnavailable => "release_unavailable",
            Self::ReleaseMissingTargetFile => "release_missing_target_file",
            Self::ReleaseOriginMismatch => "release_origin_mismatch",
            Self::RootMismatch => "root_mismatch",
            Self::ManifestModuleMismatch => "manifest_module_mismatch",
            Self::ManifestAuthorMismatch => "manifest_author_mismatch",
            Self::ReleaseRootMismatch => "release_root_mismatch",
            Self::ReleaseMissingSha256 => "release_missing_sha256",
            Self::FileHashMismatch => "file_hash_mismatch",
            Self::ManifestHashMismatch => "manifest_hash_mismatch",
            Self::VersionMismatch => "version_mismatch",
            Self::SiblingMismatch => "sibling_mismatch",
            Self::SiblingUnvouched => "sibling_unvouched",
            Self::DescriptorMismatch => "descriptor_mismatch",
            Self::AuthorNotHolder => "author_not_holder",
        }
    }
}

/// Outcome of an individual verification leg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegOutcome {
    Passed,
    NotChecked,
    Failed(FailedCheck, String),
    Unchecked(String),
}

/// Full output of [`verify_app_entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationResult {
    pub verdict: AppVerdict,
    pub failed_check: Option<FailedCheck>,
    pub failed_leg: Option<CheckLeg>,
    pub leg1: LegOutcome,
    pub leg2: LegOutcome,
    pub leg3: LegOutcome,
    pub reason: String,
    /// Set ONLY when `verdict` is [`AppVerdict::Verified`] or [`AppVerdict::VerifiedDigest`].
    pub publisher: Option<String>,
    pub forwarded_from: Option<String>,
    /// Set ONLY when `verdict` is verified; comes from the LNS record.
    pub version: Option<String>,
    /// Sibling `.lgx` modules present in the release that had no `app.<sibling>` record on the name.
    pub unchecked_siblings: Vec<String>,
    /// The entry this verdict is about (copied from [`VerifyAppInput::binding`]).
    pub binding: Option<VerifyBinding>,
}

impl VerificationResult {
    /// Verified, and about exactly the entry at `address` (same module, same descriptor hash).
    /// A result with no binding, or another entry's, is never verified for this one.
    #[must_use]
    pub fn is_verified_for(&self, address: &AccountId, entry: &lezreg_types::Entry) -> bool {
        self.verdict.is_verified() && self.binding.as_ref().is_some_and(|b| b.matches(address, entry))
    }
}

fn fail_leg1(verdict: AppVerdict, check: FailedCheck, reason: String) -> VerificationResult {
    VerificationResult {
        verdict,
        failed_check: Some(check),
        failed_leg: Some(CheckLeg::Leg1Lns),
        leg1: LegOutcome::Failed(check, reason.clone()),
        leg2: LegOutcome::NotChecked,
        leg3: LegOutcome::NotChecked,
        reason,
        publisher: None,
        forwarded_from: None,
        version: None,
        unchecked_siblings: Vec::new(),
        binding: None,
    }
}

fn check_one_file(
    expected_module: &str,
    accepted_names: &[&str],
    record: &AppRecord,
    file: &ObservedReleaseFile,
) -> std::result::Result<(bool, Option<String>), (FailedCheck, String)> {
    match &file.evidence {
        ReleaseFileEvidence::Full {
            computed_root,
            manifest_root,
            manifest_sha256,
            manifest_name,
            manifest_version,
            manifest_author,
        } => {
            if computed_root != manifest_root {
                return Err((
                    FailedCheck::RootMismatch,
                    format!(
                        "{}: recomputed package root {} does not match manifest root {}",
                        text::shown(&file.file),
                        hex::encode(computed_root),
                        hex::encode(manifest_root)
                    ),
                ));
            }
            if manifest_name != expected_module {
                return Err((
                    FailedCheck::ManifestModuleMismatch,
                    format!(
                        "{}: manifest names module \"{}\", expected \"{}\"",
                        text::shown(&file.file),
                        text::shown(manifest_name),
                        text::shown(expected_module)
                    ),
                ));
            }
            let claim = parse_lns_author_claim(manifest_author).ok().flatten();
            if !claim
                .as_deref()
                .is_some_and(|c| accepted_names.contains(&c))
            {
                return Err((
                    FailedCheck::ManifestAuthorMismatch,
                    format!(
                        "{}: manifest author \"{}\" does not match lns:{}",
                        text::shown(&file.file),
                        text::shown(manifest_author),
                        accepted_names.join(" or lns:")
                    ),
                ));
            }
            let matching: Vec<&Release> = record
                .releases
                .iter()
                .filter(|r| r.root == *computed_root)
                .collect();
            if matching.is_empty() {
                return Err((
                    FailedCheck::ReleaseRootMismatch,
                    format!(
                        "{}: recomputed root {} is not vouched for by the LNS record",
                        text::shown(&file.file),
                        hex::encode(computed_root)
                    ),
                ));
            }
            let mut first_err: Option<(FailedCheck, String)> = None;
            for r in matching {
                if let Some(rv) = &r.version {
                    if rv != manifest_version {
                        first_err.get_or_insert((
                            FailedCheck::VersionMismatch,
                            format!(
                                "{}: manifest version \"{}\" does not match LNS release version \"{}\"",
                                text::shown(&file.file),
                                text::shown(manifest_version),
                                text::shown(rv)
                            ),
                        ));
                        continue;
                    }
                }
                match r.sha256 {
                    None => {
                        first_err.get_or_insert((
                            FailedCheck::ReleaseMissingSha256,
                            format!(
                                "{}: LNS record has no .lgx sha256 for this release",
                                text::shown(&file.file)
                            ),
                        ));
                        continue;
                    }
                    Some(want) if want != file.sha256 => {
                        first_err.get_or_insert((
                            FailedCheck::FileHashMismatch,
                            format!(
                                "{}: .lgx sha256 {} does not match LNS record {}",
                                text::shown(&file.file),
                                hex::encode(file.sha256),
                                hex::encode(want)
                            ),
                        ));
                        continue;
                    }
                    Some(_) => {}
                }
                if let Some(want_m) = r.manifest {
                    if want_m != *manifest_sha256 {
                        first_err.get_or_insert((
                            FailedCheck::ManifestHashMismatch,
                            format!(
                                "{}: manifest.json sha256 {} does not match LNS record {}",
                                text::shown(&file.file),
                                hex::encode(manifest_sha256),
                                hex::encode(want_m)
                            ),
                        ));
                        continue;
                    }
                }
                let ver = r
                    .version
                    .clone()
                    .or_else(|| Some(manifest_version.clone()));
                return Ok((true, ver));
            }
            Err(first_err.expect("at least one matching release"))
        }
        ReleaseFileEvidence::DigestOnly { version } => {
            if record.releases.iter().all(|r| r.sha256.is_none()) {
                return Err((
                    FailedCheck::ReleaseMissingSha256,
                    format!(
                        "{}: LNS record lists no .lgx sha256 digests",
                        text::shown(&file.file)
                    ),
                ));
            }
            let Some(matched) = record
                .releases
                .iter()
                .find(|r| r.sha256 == Some(file.sha256))
            else {
                return Err((
                    FailedCheck::FileHashMismatch,
                    format!(
                        "{}: release sha256 {} does not match any release in the LNS record",
                        text::shown(&file.file),
                        hex::encode(file.sha256)
                    ),
                ));
            };
            if let (Some(obs_v), Some(rec_v)) = (version.as_deref(), matched.version.as_deref()) {
                if obs_v != rec_v {
                    return Err((
                        FailedCheck::VersionMismatch,
                        format!(
                            "{}: release version \"{}\" does not match LNS record version \"{}\"",
                            text::shown(&file.file),
                            text::shown(obs_v),
                            text::shown(rec_v)
                        ),
                    ));
                }
            }
            Ok((false, matched.version.clone().or_else(|| version.clone())))
        }
    }
}

/// Whether every installable field of `d` agrees with what `lns:<name>` vouches for: the module,
/// the name, the repository, the release page, each release file (root, SHA-256, manifest and
/// Storage CID), the catalog and the programs. `Err` says the first that does not.
fn descriptor_agrees(
    d: &AppDescriptor,
    input: &VerifyAppInput,
    name: &str,
    record: &AppRecord,
    version: Option<&str>,
) -> std::result::Result<(), String> {
    if d.module != input.module {
        return Err(format!(
            "the descriptor names module \"{}\", the entry \"{}\"",
            text::shown(&d.module),
            text::shown(&input.module)
        ));
    }
    if let Some(n) = d.lns_name.as_deref() {
        if lns::parse_name(n).ok().as_deref() != Some(name) {
            return Err(format!("the descriptor names lns:{}, not lns:{name}", text::shown(n)));
        }
    }
    if d.trust.as_ref().is_some_and(|t| t.in_trust) {
        return Err("the descriptor says the name is held in trust".into());
    }
    let repo = input.repo_url.as_deref().and_then(normalize_repo_url);
    if let Some(r) = d.repo.as_deref() {
        if normalize_repo_url(r).is_none() || normalize_repo_url(r) != repo {
            return Err(format!(
                "the descriptor's repository \"{}\" is not the entry's",
                text::shown(r)
            ));
        }
    }
    if let Some(c) = d.catalog.as_deref() {
        if record.catalog.as_deref() != Some(c) {
            return Err(format!(
                "the descriptor's catalog \"{}\" is not the one lns:{name} publishes",
                text::shown(c)
            ));
        }
    }
    let want: std::collections::BTreeSet<&AccountId> = record.programs.iter().collect();
    let got: std::collections::BTreeSet<&AccountId> = d.programs.iter().collect();
    if want != got {
        return Err(format!("the descriptor's programs are not the ones lns:{name} lists"));
    }
    // A verified card installs what its descriptor lists: it must list this module's release
    // (C1), never only text next to another publisher's verdict.
    let Some(rel) = d.release.as_ref() else {
        return Err("the descriptor lists no release, so nothing on the card is what lns:{name} vouches for".replace("{name}", name));
    };
    if !rel.files.iter().any(|f| f.module.as_deref().unwrap_or(input.module.as_str()) == input.module) {
        return Err(format!("the descriptor lists no release file for module \"{}\"", text::shown(&input.module)));
    }
    if let Some(v) = version {
        if rel.version != v {
            return Err(format!(
                "the descriptor's release version \"{}\" is not the verified {}",
                text::shown(&rel.version),
                text::shown(v)
            ));
        }
    }
    if let Some(page) = rel.page.as_deref() {
        if !input.repo_url.as_deref().is_some_and(|r| same_repo_origin(r, page)) {
            return Err(format!(
                "the descriptor's release page \"{}\" is not on the entry's repository",
                text::shown(page)
            ));
        }
    }
    for f in &rel.files {
        let m = f.module.as_deref().unwrap_or(input.module.as_str());
        let rec = if m == input.module { Some(record) } else { input.sibling_records.get(m) };
        let Some(rec) = rec else {
            return Err(format!(
                "the descriptor lists {} for module \"{}\", which lns:{name} does not vouch for",
                text::shown(&f.file),
                text::shown(m)
            ));
        };
        // The hashes of a release with the descriptor's version, never an older kept one (N5).
        let Some((idx, r)) = rec
            .releases
            .iter()
            .enumerate()
            .find(|(_, r)| r.root == f.root && r.sha256 == Some(f.sha256) && (m != input.module || r.version.as_deref().is_none_or(|rv| rv == rel.version)))
        else {
            return Err(format!(
                "the descriptor's {} (sha256 {}) is not a release lns:{name} vouches for",
                text::shown(&f.file),
                hex::encode(f.sha256)
            ));
        };
        if f.manifest.is_some() && f.manifest != r.manifest {
            return Err(format!(
                "the descriptor's manifest hash for {} is not the one lns:{name} publishes",
                text::shown(&f.file)
            ));
        }
        if let Some(cid) = f.cid.as_deref() {
            // The record's `cid` is its newest release's .lgx; any other CID is unvouched.
            if idx != 0 || rec.cid.as_deref() != Some(cid) {
                return Err(format!(
                    "the descriptor's Logos Storage CID for {} is not the one lns:{name} publishes",
                    text::shown(&f.file)
                ));
            }
        }
    }
    Ok(())
}

/// Runs the honest three-way verification check purely on supplied inputs (no network or I/O).
/// The result carries `input.binding`: it is about that entry only.
#[must_use]
pub fn verify_app_entry(input: &VerifyAppInput) -> VerificationResult {
    let mut r = verify_unbound(input);
    r.binding = input.binding.clone();
    r
}

fn verify_unbound(input: &VerifyAppInput) -> VerificationResult {
    // ── Leg 1: LNS app.<module> record ───────────────────────────────────────────────
    let (name, forwarded_from, record) = match &input.lns {
        LnsAppState::NoName => {
            return fail_leg1(
                AppVerdict::Listed,
                FailedCheck::NoLnsName,
                "No LNS name claimed by this entry".into(),
            );
        }
        LnsAppState::InvalidName(why) => {
            return fail_leg1(
                AppVerdict::Listed,
                FailedCheck::InvalidLnsName,
                format!("Claimed LNS name is invalid: {}", text::shown(why)),
            );
        }
        LnsAppState::NotRegistered { name } => {
            return fail_leg1(
                AppVerdict::Listed,
                FailedCheck::LnsNotRegistered,
                format!("lns://{name} is not registered"),
            );
        }
        LnsAppState::Ambiguous { name, why } => {
            return fail_leg1(
                AppVerdict::Mismatch,
                FailedCheck::LnsAmbiguous,
                format!("lns://{name} has an ambiguous record: {}", text::shown(why)),
            );
        }
        LnsAppState::HeldInTrust { name, trust } => {
            // The trust record names the one entry it holds the name for: another entry that
            // claims the same name is not that listing (C1/M4).
            let other_entry = input
                .binding
                .as_ref()
                .is_some_and(|b| b.entry != trust.entry || b.module != trust.module);
            if other_entry || trust.module != input.module {
                return fail_leg1(
                    AppVerdict::Listed,
                    FailedCheck::LnsHeldInTrust,
                    format!(
                        "lns://{name} is held in trust for another listing ({}), not this entry",
                        trust.entry.to_base58()
                    ),
                );
            }
            return fail_leg1(
                AppVerdict::ListedHeldInTrust,
                FailedCheck::LnsHeldInTrust,
                format!(
                    "Community listing; lns://{name} is held in trust for {} to claim",
                    text::shown(&trust.repo)
                ),
            );
        }
        LnsAppState::NotPublished { name } => {
            return fail_leg1(
                AppVerdict::Listed,
                FailedCheck::LnsNotPublished,
                format!("lns://{name} has no app.{} record", text::shown(&input.module)),
            );
        }
        LnsAppState::MalformedRecord { name, why } => {
            return fail_leg1(
                AppVerdict::Listed,
                FailedCheck::LnsRecordMalformed,
                format!(
                    "lns://{name} has a malformed app.{} record: {}",
                    text::shown(&input.module),
                    text::shown(why)
                ),
            );
        }
        LnsAppState::Record {
            name,
            forwarded_from,
            record,
            ..
        } => (name.clone(), forwarded_from.clone(), record),
    };

    // A forward is set by the forwarding name alone, without the target's consent: following
    // it would let anyone show another publisher's record as their own. Never verified.
    if let Some(ff) = forwarded_from.as_deref() {
        let mut r = fail_leg1(
            AppVerdict::Listed,
            FailedCheck::LnsForwarded,
            format!(
                "lns://{ff} forwards to lns://{name}; a forward is not followed for verification: list the app under lns://{name}"
            ),
        );
        r.forwarded_from = Some(ff.to_owned());
        return r;
    }
    // The entry must be the name's own: its author account holds the name (C1). Only a verdict
    // about an entry (with a binding) can be verified, so only those need it.
    // Not read (a list that reads no names, a name read that failed): Unchecked, never Verified.
    if input.binding.is_some() {
        match input.author_holds_name {
            Some(true) => {}
            Some(false) => {
                return fail_leg1(
                    AppVerdict::Listed,
                    FailedCheck::AuthorNotHolder,
                    format!("the entry's author account does not hold lns://{name}: anyone can write lns:{name} in a label"),
                );
            }
            None => {
                let reason = format!("whether the entry's author holds lns://{name} is not checked yet: open the entry to check it");
                return VerificationResult {
                    verdict: AppVerdict::Unchecked,
                    failed_check: None,
                    failed_leg: Some(CheckLeg::Leg1Lns),
                    leg1: LegOutcome::Unchecked(reason.clone()),
                    leg2: LegOutcome::NotChecked,
                    leg3: LegOutcome::NotChecked,
                    reason,
                    publisher: None,
                    forwarded_from: None,
                    version: None,
                    unchecked_siblings: Vec::new(),
                    binding: None,
                };
            }
        }
    }
    let accepted: Vec<&str> = vec![name.as_str()];

    // ── Leg 2: Repository default-branch metadata.json ───────────────────────────────
    match &input.metadata {
        RepoMetadataInput::Unavailable(why) => {
            let reason = format!("Could not fetch repository metadata.json: {}", text::shown(why));
            return VerificationResult {
                verdict: AppVerdict::Unchecked,
                failed_check: Some(FailedCheck::MetadataUnavailable),
                failed_leg: Some(CheckLeg::Leg2Metadata),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Unchecked(reason.clone()),
                leg3: LegOutcome::NotChecked,
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings: Vec::new(),
                binding: None,
            };
        }
        RepoMetadataInput::Missing => {
            let reason: String = "Repository has no metadata.json".into();
            return VerificationResult {
                verdict: AppVerdict::Listed,
                failed_check: Some(FailedCheck::MetadataMissing),
                failed_leg: Some(CheckLeg::Leg2Metadata),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Failed(FailedCheck::MetadataMissing, reason.clone()),
                leg3: LegOutcome::NotChecked,
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings: Vec::new(),
                binding: None,
            };
        }
        RepoMetadataInput::Present(raw) => {
            let meta = match RepoMetadata::parse(raw) {
                Ok(m) => m,
                Err(e) => {
                    let reason = format!("Repository metadata.json is malformed: {e}");
                    return VerificationResult {
                        verdict: AppVerdict::Mismatch,
                        failed_check: Some(FailedCheck::MetadataMalformed),
                        failed_leg: Some(CheckLeg::Leg2Metadata),
                        leg1: LegOutcome::Passed,
                        leg2: LegOutcome::Failed(FailedCheck::MetadataMalformed, reason.clone()),
                        leg3: LegOutcome::NotChecked,
                        reason,
                        publisher: None,
                        forwarded_from,
                        version: None,
                        unchecked_siblings: Vec::new(),
                        binding: None,
                    };
                }
            };
            match meta.lns_author_claim() {
                Ok(None) => {
                    let reason = format!(
                        "Waiting for metadata.json to declare \"author\": \"lns:{name}\""
                    );
                    return VerificationResult {
                        verdict: AppVerdict::Listed,
                        failed_check: Some(FailedCheck::MetadataAuthorMissing),
                        failed_leg: Some(CheckLeg::Leg2Metadata),
                        leg1: LegOutcome::Passed,
                        leg2: LegOutcome::Failed(
                            FailedCheck::MetadataAuthorMissing,
                            reason.clone(),
                        ),
                        leg3: LegOutcome::NotChecked,
                        reason,
                        publisher: None,
                        forwarded_from,
                        version: None,
                        unchecked_siblings: Vec::new(),
                        binding: None,
                    };
                }
                Ok(Some(claimed)) if accepted.contains(&claimed.as_str()) => {}
                Ok(Some(other)) => {
                    let reason = format!(
                        "metadata.json claims \"lns:{other}\", not \"lns:{}\"",
                        accepted.join("\" or \"lns:")
                    );
                    return VerificationResult {
                        verdict: AppVerdict::Listed,
                        failed_check: Some(FailedCheck::MetadataAuthorMismatch),
                        failed_leg: Some(CheckLeg::Leg2Metadata),
                        leg1: LegOutcome::Passed,
                        leg2: LegOutcome::Failed(
                            FailedCheck::MetadataAuthorMismatch,
                            reason.clone(),
                        ),
                        leg3: LegOutcome::NotChecked,
                        reason,
                        publisher: None,
                        forwarded_from,
                        version: None,
                        unchecked_siblings: Vec::new(),
                        binding: None,
                    };
                }
                Err(e) => {
                    let reason = format!("metadata.json author is not a valid LNS name: {e}");
                    return VerificationResult {
                        verdict: AppVerdict::Listed,
                        failed_check: Some(FailedCheck::MetadataAuthorMismatch),
                        failed_leg: Some(CheckLeg::Leg2Metadata),
                        leg1: LegOutcome::Passed,
                        leg2: LegOutcome::Failed(
                            FailedCheck::MetadataAuthorMismatch,
                            reason.clone(),
                        ),
                        leg3: LegOutcome::NotChecked,
                        reason,
                        publisher: None,
                        forwarded_from,
                        version: None,
                        unchecked_siblings: Vec::new(),
                        binding: None,
                    };
                }
            }
            if meta.name != input.module {
                let reason = format!(
                    "metadata.json names module \"{}\", expected \"{}\"",
                    text::shown(&meta.name),
                    text::shown(&input.module)
                );
                return VerificationResult {
                    verdict: AppVerdict::Mismatch,
                    failed_check: Some(FailedCheck::MetadataModuleMismatch),
                    failed_leg: Some(CheckLeg::Leg2Metadata),
                    leg1: LegOutcome::Passed,
                    leg2: LegOutcome::Failed(
                        FailedCheck::MetadataModuleMismatch,
                        reason.clone(),
                    ),
                    leg3: LegOutcome::NotChecked,
                    reason,
                    publisher: None,
                    forwarded_from,
                    version: None,
                    unchecked_siblings: Vec::new(),
                    binding: None,
                };
            }
        }
    }

    // ── Leg 3: Release .lgx files on that exact repository ───────────────────────────
    let files = match &input.release {
        ReleaseCheckInput::NoRelease => {
            let reason: String = "No release yet — build from source".into();
            return VerificationResult {
                verdict: AppVerdict::Listed,
                failed_check: Some(FailedCheck::NoRelease),
                failed_leg: Some(CheckLeg::Leg3Release),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Passed,
                leg3: LegOutcome::Failed(FailedCheck::NoRelease, reason.clone()),
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings: Vec::new(),
                binding: None,
            };
        }
        ReleaseCheckInput::Unavailable(why) => {
            let reason = format!("Could not fetch release files: {}", text::shown(why));
            return VerificationResult {
                verdict: AppVerdict::Unchecked,
                failed_check: Some(FailedCheck::ReleaseUnavailable),
                failed_leg: Some(CheckLeg::Leg3Release),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Passed,
                leg3: LegOutcome::Unchecked(reason.clone()),
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings: Vec::new(),
                binding: None,
            };
        }
        ReleaseCheckInput::Files(files) => files,
    };

    // Origin-pin every release file strictly to entry.source.repo.
    let Some(repo_url) = input.repo_url.as_deref() else {
        let reason: String = "Entry has no repository URL to pin release downloads against".into();
        return VerificationResult {
            verdict: AppVerdict::Mismatch,
            failed_check: Some(FailedCheck::ReleaseOriginMismatch),
            failed_leg: Some(CheckLeg::Leg3Release),
            leg1: LegOutcome::Passed,
            leg2: LegOutcome::Passed,
            leg3: LegOutcome::Failed(FailedCheck::ReleaseOriginMismatch, reason.clone()),
            reason,
            publisher: None,
            forwarded_from,
            version: None,
            unchecked_siblings: Vec::new(),
            binding: None,
        };
    };
    for f in files {
        if !same_repo_origin(repo_url, &f.download_url) {
            let reason = format!(
                "{}: release download URL \"{}\" does not belong to repository \"{}\"",
                text::shown(&f.file),
                text::shown(&f.download_url),
                text::shown(repo_url)
            );
            return VerificationResult {
                verdict: AppVerdict::Mismatch,
                failed_check: Some(FailedCheck::ReleaseOriginMismatch),
                failed_leg: Some(CheckLeg::Leg3Release),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Passed,
                leg3: LegOutcome::Failed(FailedCheck::ReleaseOriginMismatch, reason.clone()),
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings: Vec::new(),
                binding: None,
            };
        }
    }

    // Every file the release ships for the module is checked, not only the first.
    let targets: Vec<&ObservedReleaseFile> = files.iter().filter(|f| f.module == input.module).collect();
    if targets.is_empty() {
        let reason = format!(
            "Release contains no .lgx file for module \"{}\"",
            text::shown(&input.module)
        );
        return VerificationResult {
            verdict: AppVerdict::Mismatch,
            failed_check: Some(FailedCheck::ReleaseMissingTargetFile),
            failed_leg: Some(CheckLeg::Leg3Release),
            leg1: LegOutcome::Passed,
            leg2: LegOutcome::Passed,
            leg3: LegOutcome::Failed(FailedCheck::ReleaseMissingTargetFile, reason.clone()),
            reason,
            publisher: None,
            forwarded_from,
            version: None,
            unchecked_siblings: Vec::new(),
            binding: None,
        };
    }

    let checked: std::result::Result<Vec<(bool, Option<String>)>, (FailedCheck, String)> = targets
        .iter()
        .map(|f| check_one_file(&input.module, &accepted, record, f))
        .collect();
    let (mut all_full, matched_version) = match checked.map(|all| {
        let full = all.iter().all(|(f, _)| *f);
        (full, all.into_iter().next().and_then(|(_, v)| v))
    }) {
        Ok(ok) => ok,
        Err((check, reason)) => {
            return VerificationResult {
                verdict: AppVerdict::Mismatch,
                failed_check: Some(check),
                failed_leg: Some(CheckLeg::Leg3Release),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Passed,
                leg3: LegOutcome::Failed(check, reason.clone()),
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings: Vec::new(),
                binding: None,
            };
        }
    };

    // Check any sibling modules shipped in the same release.
    let mut unchecked_siblings = Vec::new();
    for sib in files.iter().filter(|f| f.module != input.module) {
        if let Some(sib_rec) = input.sibling_records.get(&sib.module) {
            match check_one_file(&sib.module, &accepted, sib_rec, sib) {
                Ok((sib_full, _)) => {
                    if !sib_full {
                        all_full = false;
                    }
                }
                Err((_, detail)) => {
                    let reason = format!(
                        "Sibling module \"{}\" failed verification: {detail}",
                        text::shown(&sib.module)
                    );
                    return VerificationResult {
                        verdict: AppVerdict::Mismatch,
                        failed_check: Some(FailedCheck::SiblingMismatch),
                        failed_leg: Some(CheckLeg::Leg3Release),
                        leg1: LegOutcome::Passed,
                        leg2: LegOutcome::Passed,
                        leg3: LegOutcome::Failed(FailedCheck::SiblingMismatch, reason.clone()),
                        reason,
                        publisher: None,
                        forwarded_from,
                        version: None,
                        unchecked_siblings,
                        binding: None,
                    };
                }
            }
        } else {
            unchecked_siblings.push(sib.module.clone());
        }
    }
    if !unchecked_siblings.is_empty() {
        // A module the name does not vouch for would be installed with the app: not verified.
        unchecked_siblings.sort();
        unchecked_siblings.dedup();
        let reason = format!(
            "The release also ships {} with no app.<module> record on lns://{name}",
            unchecked_siblings.iter().map(|m| text::shown(m)).collect::<Vec<_>>().join(", ")
        );
        return VerificationResult {
            verdict: AppVerdict::Listed,
            failed_check: Some(FailedCheck::SiblingUnvouched),
            failed_leg: Some(CheckLeg::Leg3Release),
            leg1: LegOutcome::Passed,
            leg2: LegOutcome::Passed,
            leg3: LegOutcome::Failed(FailedCheck::SiblingUnvouched, reason.clone()),
            reason,
            publisher: None,
            forwarded_from,
            version: None,
            unchecked_siblings,
            binding: None,
        };
    }

    if let Some(d) = input.descriptor.as_ref() {
        if let Err(why) = descriptor_agrees(d, input, &name, record, matched_version.as_deref()) {
            let reason = format!("The entry's descriptor disagrees with lns://{name}: {why}");
            return VerificationResult {
                verdict: AppVerdict::Mismatch,
                failed_check: Some(FailedCheck::DescriptorMismatch),
                failed_leg: Some(CheckLeg::Leg3Release),
                leg1: LegOutcome::Passed,
                leg2: LegOutcome::Passed,
                leg3: LegOutcome::Failed(FailedCheck::DescriptorMismatch, reason.clone()),
                reason,
                publisher: None,
                forwarded_from,
                version: None,
                unchecked_siblings,
                binding: None,
            };
        }
    }

    let verdict = if all_full {
        AppVerdict::Verified
    } else {
        AppVerdict::VerifiedDigest
    };
    let reason = if all_full {
        format!("Published by lns:{name}; matches repo and release files.")
    } else {
        format!(
            "LNS (lns:{name}), repo, and release SHA-256 digest agree. Basecamp re-verifies the full package locally."
        )
    };
    VerificationResult {
        verdict,
        failed_check: None,
        failed_leg: None,
        leg1: LegOutcome::Passed,
        leg2: LegOutcome::Passed,
        leg3: LegOutcome::Passed,
        reason,
        publisher: Some(name),
        forwarded_from,
        version: matched_version,
        unchecked_siblings,
        binding: None,
    }
}

/// The repository's `.well-known/lns-claim.txt`, the one proof of who a held-in-trust name goes
/// to. Only [`ClaimFileInput::Fetched`] (read by the tool from the trust record's repository at
/// `HEAD`) can make a transfer ready; a file handed in is checked and shown, never trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimFileInput {
    /// Read by this tool from `raw.githubusercontent.com/<owner>/<repo>/HEAD/.well-known/lns-claim.txt`.
    Fetched(String),
    /// Supplied by whoever runs the check (a local file, an app's input): never authority.
    Given(String),
    /// The repository has none.
    Missing,
    /// Could not be read.
    Unavailable(String),
}

/// Largest claim file read.
pub const MAX_CLAIM_FILE_BYTES: usize = 4 * 1024;

/// Parses a claim file: exactly one line `transfer lns:<name> to <AccountId>` (blank lines and
/// `#` comments aside). Anything else, including a second `transfer` line, is refused, so a
/// file cannot name two recipients that two readers would pick differently.
pub fn parse_claim_proof(text_in: &str) -> std::result::Result<(String, AccountId), String> {
    if text_in.len() > MAX_CLAIM_FILE_BYTES {
        return Err(format!("the claim file is larger than {MAX_CLAIM_FILE_BYTES} bytes"));
    }
    let mut found: Option<(String, AccountId)> = None;
    for raw_line in text_in.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 4 || !parts[0].eq_ignore_ascii_case("transfer") || !parts[2].eq_ignore_ascii_case("to") {
            return Err(format!(
                "the claim file has a line that is not `transfer lns:<name> to <AccountId>`: \"{}\"",
                text::shown(line)
            ));
        }
        if found.is_some() {
            return Err("the claim file has more than one transfer line".into());
        }
        let name = lns::parse_name(parts[1]).map_err(|e| format!("claim file name \"{}\": {e}", text::shown(parts[1])))?;
        let bare = parts[3].strip_prefix("Public/").unwrap_or(parts[3]);
        let dest = AccountId::from_base58(bare)
            .ok_or_else(|| format!("claim file destination \"{}\" is not an account id", text::shown(parts[3])))?;
        found = Some((name, dest));
    }
    found.ok_or_else(|| "the claim file must contain a line `transfer lns:<name> to <AccountId>`".into())
}

/// Everything a held-in-trust claim is checked against. `*_fetched` says the tool itself read
/// that evidence from the trust record's repository; evidence handed in never makes `ready`.
#[derive(Debug, Clone)]
pub struct TrustClaimInput<'a> {
    pub module: &'a str,
    pub lns_name: &'a str,
    /// The `trust` record on `lns_name` (written by the directory account that holds it).
    pub trust: &'a TrustRecord,
    /// The registry entry at `trust.entry`, read from the chain (`None`: absent or unread).
    pub trust_entry: Option<&'a lezreg_types::Entry>,
    /// A repository the caller asked about: must be the trust record's.
    pub repo_url: Option<&'a str>,
    pub metadata: &'a RepoMetadataInput,
    pub metadata_fetched: bool,
    pub release: &'a ReleaseCheckInput,
    pub release_fetched: bool,
    pub claim_file: &'a ClaimFileInput,
    /// The recipient the claimant asked for (`--to`): only a cross-check, never the recipient.
    pub to: Option<AccountId>,
    pub directory_account: Option<AccountId>,
}

/// What [`check_trust_claim`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustClaimCheck {
    /// The account the repository's claim file names (the only possible recipient).
    pub destination: Option<AccountId>,
    pub trust_record_ok: bool,
    pub entry_ok: bool,
    pub metadata_ok: bool,
    pub claim_file_ok: bool,
    pub release_ok: bool,
    /// Every piece of evidence was read by the tool from the repository (none handed in).
    pub evidence_fetched: bool,
    /// All checks passed on fetched evidence: the transfer steps are printed.
    pub ready: bool,
    pub failure_reasons: Vec<String>,
    /// For the directory account, only when `ready`; the recipient is `destination`.
    pub transfer_steps: Vec<String>,
}

/// Checks a held-in-trust claim (PLAN-APP-REGISTRY-v2 §4.3). The transfer goes only to the
/// account in the repository's own `.well-known/lns-claim.txt`, and only when the trust record,
/// the entry it names, `metadata.json` and a release on that repository all agree, every one of
/// them read by the tool. Refused otherwise; a source-only app (no release) is claimed by hand.
#[must_use]
pub fn check_trust_claim(input: &TrustClaimInput<'_>) -> TrustClaimCheck {
    let name = input.lns_name;
    let module = input.module;
    let trust = input.trust;
    let mut failures: Vec<String> = Vec::new();

    let mut trust_record_ok = trust.module == module;
    if !trust_record_ok {
        failures.push(format!(
            "the trust record on lns://{name} is for module \"{}\", not \"{}\"",
            text::shown(&trust.module),
            text::shown(module)
        ));
    }
    if let Some(repo) = input.repo_url {
        if normalize_repo_url(&trust.repo).is_none() || normalize_repo_url(&trust.repo) != normalize_repo_url(repo) {
            trust_record_ok = false;
            failures.push(format!(
                "the trust record's repository \"{}\" is not \"{}\"",
                text::shown(&trust.repo),
                text::shown(repo)
            ));
        }
    }

    let entry_ok = match input.trust_entry {
        None => {
            failures.push(format!(
                "the entry the trust record names ({}) could not be read from the registry",
                trust.entry.to_base58()
            ));
            false
        }
        Some(e) => {
            let mut ok = true;
            if e.name != module {
                ok = false;
                failures.push(format!(
                    "the entry {} is for module \"{}\", not \"{}\"",
                    trust.entry.to_base58(),
                    text::shown(&e.name),
                    text::shown(module)
                ));
            }
            if normalize_repo_url(&e.source.repo).is_none() || normalize_repo_url(&e.source.repo) != normalize_repo_url(&trust.repo) {
                ok = false;
                failures.push(format!(
                    "the entry {} lists repository \"{}\", not the trust record's",
                    trust.entry.to_base58(),
                    text::shown(&e.source.repo)
                ));
            }
            ok
        }
    };

    let metadata_ok = match input.metadata {
        RepoMetadataInput::Present(raw) => match RepoMetadata::parse(raw) {
            Ok(meta) => {
                let mut ok = true;
                if meta.name != module {
                    ok = false;
                    failures.push(format!(
                        "metadata.json names module \"{}\", expected \"{}\"",
                        text::shown(&meta.name),
                        text::shown(module)
                    ));
                }
                match meta.lns_author_claim() {
                    Ok(Some(c)) if c == name => {}
                    Ok(Some(other)) => {
                        ok = false;
                        failures.push(format!("metadata.json claims \"lns:{other}\", expected \"lns:{name}\""));
                    }
                    Ok(None) => {
                        ok = false;
                        failures.push(format!("metadata.json does not declare \"author\": \"lns:{name}\""));
                    }
                    Err(e) => {
                        ok = false;
                        failures.push(format!("metadata.json has an invalid LNS author: {e}"));
                    }
                }
                ok
            }
            Err(e) => {
                failures.push(format!("metadata.json is malformed: {e}"));
                false
            }
        },
        RepoMetadataInput::Missing => {
            failures.push("the repository has no metadata.json".into());
            false
        }
        RepoMetadataInput::Unavailable(why) => {
            failures.push(format!("could not read metadata.json: {}", text::shown(why)));
            false
        }
    };

    let (claim_text, claim_fetched) = match input.claim_file {
        ClaimFileInput::Fetched(t) => (Some(t.as_str()), true),
        ClaimFileInput::Given(t) => (Some(t.as_str()), false),
        ClaimFileInput::Missing => {
            failures.push("the repository has no .well-known/lns-claim.txt naming the account to transfer to".into());
            (None, false)
        }
        ClaimFileInput::Unavailable(why) => {
            failures.push(format!("could not read .well-known/lns-claim.txt: {}", text::shown(why)));
            (None, false)
        }
    };
    let mut destination = None;
    let claim_file_ok = match claim_text.map(parse_claim_proof) {
        None => false,
        Some(Err(e)) => {
            failures.push(e);
            false
        }
        Some(Ok((pname, pdest))) => {
            let mut ok = true;
            if pname != name {
                ok = false;
                failures.push(format!("the claim file names lns:{pname}, not lns:{name}"));
            }
            if let Some(to) = input.to {
                if to != pdest {
                    ok = false;
                    failures.push(format!(
                        "the requested recipient {to} is not the claim file's {pdest}: the name goes only to the account the repository names"
                    ));
                }
            }
            if ok {
                destination = Some(pdest);
            }
            ok
        }
    };

    let release_ok = match input.release {
        ReleaseCheckInput::NoRelease => {
            failures.push(
                "no release with a .lgx package was found on the repository (a source-only app is claimed by hand)".into(),
            );
            false
        }
        ReleaseCheckInput::Unavailable(why) => {
            failures.push(format!("could not check release files: {}", text::shown(why)));
            false
        }
        ReleaseCheckInput::Files(files) => {
            let mut ok = !files.is_empty();
            let mut saw_target = false;
            for f in files {
                if !same_repo_origin(&trust.repo, &f.download_url) {
                    ok = false;
                    failures.push(format!(
                        "{}: download URL \"{}\" is not on the trust record's repository",
                        text::shown(&f.file),
                        text::shown(&f.download_url)
                    ));
                }
                saw_target |= f.module == module;
                match &f.evidence {
                    ReleaseFileEvidence::Full {
                        computed_root,
                        manifest_root,
                        manifest_name,
                        manifest_author,
                        ..
                    } => {
                        if computed_root != manifest_root {
                            ok = false;
                            failures.push(format!("{}: recomputed package root does not match its manifest", text::shown(&f.file)));
                        }
                        if manifest_name != &f.module {
                            ok = false;
                            failures.push(format!("{}: manifest names module \"{}\"", text::shown(&f.file), text::shown(manifest_name)));
                        }
                        if parse_lns_author_claim(manifest_author).ok().flatten().as_deref() != Some(name) {
                            ok = false;
                            failures.push(format!("{}: manifest author does not claim lns:{name}", text::shown(&f.file)));
                        }
                    }
                    // A digest proves the file is on the repository's release only when the
                    // tool read it there itself.
                    ReleaseFileEvidence::DigestOnly { .. } if !input.release_fetched => {
                        ok = false;
                        failures.push(format!(
                            "{}: only a digest was given, not read from the repository",
                            text::shown(&f.file)
                        ));
                    }
                    ReleaseFileEvidence::DigestOnly { .. } => {}
                }
            }
            if !saw_target {
                ok = false;
                failures.push(format!("the release has no package for module \"{}\"", text::shown(module)));
            }
            ok
        }
    };

    let evidence_fetched = input.metadata_fetched && claim_fetched && input.release_fetched && input.trust_entry.is_some();
    if !evidence_fetched {
        failures.push(
            "some evidence was handed in rather than read from the repository and the chain: nothing is transferred on it".into(),
        );
    }
    let ready = trust_record_ok && entry_ok && metadata_ok && claim_file_ok && release_ok && evidence_fetched && destination.is_some();
    let transfer_steps = match (ready, destination) {
        (true, Some(dest)) => {
            let from = input
                .directory_account
                .map(|d| format!(" --from {}", d.to_base58()))
                .unwrap_or_default();
            // The trust record goes while the directory still holds the name (N9).
            vec![
                format!("names delete-text {name} {TRUST_KEY}"),
                format!("names transfer {name} --to {}{from}", dest.to_base58()),
                format!("lezreg update --entry {} --tag delisted --yes", trust.entry.to_base58()),
            ]
        }
        _ => Vec::new(),
    };
    TrustClaimCheck {
        destination,
        trust_record_ok,
        entry_ok,
        metadata_ok,
        claim_file_ok,
        release_ok,
        evidence_fetched,
        ready,
        failure_reasons: failures,
        transfer_steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "https://github.com/merkle-groot/bosphorus";
    const DL_URL: &str = "https://github.com/merkle-groot/bosphorus/releases/download/basecamp-v0.2.0/bosphorus_ui-0.2.0.lgx";
    const SIB_URL: &str = "https://github.com/merkle-groot/bosphorus/releases/download/basecamp-v0.2.0/bosphorus-0.2.0.lgx";

    fn good_record() -> AppRecord {
        AppRecord {
            releases: vec![Release {
                root: [0xaa; 32],
                sha256: Some([0xbb; 32]),
                manifest: Some([0xcc; 32]),
                version: Some("0.2.0".into()),
            }],
            catalog: None,
            cid: None,
            programs: Vec::new(),
        }
    }

    fn good_input() -> VerifyAppInput {
        VerifyAppInput {
            module: "bosphorus_ui".into(),
            repo_url: Some(REPO.into()),
            lns: LnsAppState::Record {
                name: "bosphorus".into(),
                forwarded_from: None,
                record: good_record(),
                trust: None,
            },
            metadata: RepoMetadataInput::Present(
                r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#.into(),
            ),
            release: ReleaseCheckInput::Files(vec![ObservedReleaseFile {
                module: "bosphorus_ui".into(),
                file: "bosphorus_ui-0.2.0.lgx".into(),
                download_url: DL_URL.into(),
                sha256: [0xbb; 32],
                evidence: ReleaseFileEvidence::Full {
                    computed_root: [0xaa; 32],
                    manifest_root: [0xaa; 32],
                    manifest_sha256: [0xcc; 32],
                    manifest_name: "bosphorus_ui".into(),
                    manifest_version: "0.2.0".into(),
                    manifest_author: "lns:bosphorus".into(),
                },
            }]),
            sibling_records: BTreeMap::new(),
            binding: None,
            descriptor: None,
            author_holds_name: Some(true),
        }
    }

    #[test]
    fn all_three_legs_pass_full_and_digest() {
        let r = verify_app_entry(&good_input());
        assert_eq!(r.verdict, AppVerdict::Verified);
        assert_eq!(r.failed_check, None);
        assert_eq!(r.publisher.as_deref(), Some("bosphorus"));
        assert_eq!(r.version.as_deref(), Some("0.2.0"));

        let mut digest_in = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = digest_in.release {
            files[0].evidence = ReleaseFileEvidence::DigestOnly {
                version: Some("0.2.0".into()),
            };
        }
        let rd = verify_app_entry(&digest_in);
        assert_eq!(rd.verdict, AppVerdict::VerifiedDigest);
        assert_eq!(rd.publisher.as_deref(), Some("bosphorus"));
    }

    #[test]
    fn leg1_failures() {
        let mut inp = good_input();
        inp.lns = LnsAppState::NoName;
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::NoLnsName)));

        inp.lns = LnsAppState::NotRegistered { name: "bosphorus".into() };
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::LnsNotRegistered)));

        inp.lns = LnsAppState::NotPublished { name: "bosphorus".into() };
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::LnsNotPublished)));

        inp.lns = LnsAppState::Ambiguous { name: "bosphorus".into(), why: "duplicate".into() };
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Mismatch, Some(FailedCheck::LnsAmbiguous)));

        inp.lns = LnsAppState::HeldInTrust {
            name: "bosphorus".into(),
            trust: TrustRecord {
                module: "bosphorus_ui".into(),
                repo: REPO.into(),
                entry: AccountId([1; 32]),
                holder: "Directory Trust".into(),
            },
        };
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::ListedHeldInTrust, Some(FailedCheck::LnsHeldInTrust))
        );
    }

    #[test]
    fn leg2_failures() {
        let mut inp = good_input();
        inp.metadata = RepoMetadataInput::Unavailable("rate limited".into());
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Unchecked, Some(FailedCheck::MetadataUnavailable))
        );

        inp.metadata = RepoMetadataInput::Missing;
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Listed, Some(FailedCheck::MetadataMissing))
        );

        inp.metadata = RepoMetadataInput::Present("not json".into());
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Mismatch, Some(FailedCheck::MetadataMalformed))
        );

        inp.metadata = RepoMetadataInput::Present(r#"{"name":"bosphorus_ui","author":"alice"}"#.into());
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Listed, Some(FailedCheck::MetadataAuthorMissing))
        );

        inp.metadata = RepoMetadataInput::Present(r#"{"name":"bosphorus_ui","author":"lns:other"}"#.into());
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Listed, Some(FailedCheck::MetadataAuthorMismatch))
        );

        inp.metadata = RepoMetadataInput::Present(r#"{"name":"wrong_mod","author":"lns:bosphorus"}"#.into());
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Mismatch, Some(FailedCheck::MetadataModuleMismatch))
        );
    }

    #[test]
    fn leg3_failures_and_origin_pinning() {
        let mut inp = good_input();
        inp.release = ReleaseCheckInput::NoRelease;
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::NoRelease)));

        inp.release = ReleaseCheckInput::Unavailable("CORS".into());
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Unchecked, Some(FailedCheck::ReleaseUnavailable))
        );

        // Spoofed release host / fork repo
        for bad_dl in [
            "https://github.com/attacker/bosphorus/releases/download/v0.2.0/bosphorus_ui.lgx",
            "https://github.com.evil.example/merkle-groot/bosphorus/releases/download/v0.2.0/bosphorus_ui.lgx",
            "https://github.com/merkle-groot/bosphorus/../attacker/bosphorus/x.lgx",
            "https://github.com/merkle-groot/bosphorus/%2e%2e/x.lgx",
        ] {
            let mut inp = good_input();
            if let ReleaseCheckInput::Files(ref mut files) = inp.release {
                files[0].download_url = bad_dl.into();
            }
            let r = verify_app_entry(&inp);
            assert_eq!(
                (r.verdict, r.failed_check),
                (AppVerdict::Mismatch, Some(FailedCheck::ReleaseOriginMismatch)),
                "{bad_dl}"
            );
        }

        // Root mismatch
        let mut inp = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = inp.release {
            if let ReleaseFileEvidence::Full { ref mut computed_root, .. } = files[0].evidence {
                *computed_root = [0x11; 32];
            }
        }
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Mismatch, Some(FailedCheck::RootMismatch)));

        // File sha256 mismatch
        let mut inp = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = inp.release {
            files[0].sha256 = [0x99; 32];
        }
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Mismatch, Some(FailedCheck::FileHashMismatch))
        );

        // Manifest sha256 mismatch
        let mut inp = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = inp.release {
            if let ReleaseFileEvidence::Full { ref mut manifest_sha256, .. } = files[0].evidence {
                *manifest_sha256 = [0xdd; 32];
            }
        }
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Mismatch, Some(FailedCheck::ManifestHashMismatch))
        );

        // Version mismatch
        let mut inp = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = inp.release {
            if let ReleaseFileEvidence::Full { ref mut manifest_version, .. } = files[0].evidence {
                *manifest_version = "9.9.9".into();
            }
        }
        let r = verify_app_entry(&inp);
        assert_eq!(
            (r.verdict, r.failed_check),
            (AppVerdict::Mismatch, Some(FailedCheck::VersionMismatch))
        );

        // Unchecked sibling is flagged explicitly without failing target
        let mut inp = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = inp.release {
            files.push(ObservedReleaseFile {
                module: "bosphorus".into(),
                file: "bosphorus-0.2.0.lgx".into(),
                download_url: SIB_URL.into(),
                sha256: [0x40; 32],
                evidence: ReleaseFileEvidence::DigestOnly { version: Some("0.2.0".into()) },
            });
        }
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::SiblingUnvouched)));
        assert_eq!(r.unchecked_siblings, vec!["bosphorus".to_owned()]);
    }

    #[test]
    fn forwarded_name_and_trust_record_round_trip() {
        let mut inp = good_input();
        inp.lns = LnsAppState::Record {
            name: "merklegroot".into(),
            forwarded_from: Some("bosphorus".into()),
            record: good_record(),
            trust: None,
        };
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::LnsForwarded)));
        assert_eq!(r.publisher, None);
        assert_eq!(r.forwarded_from.as_deref(), Some("bosphorus"));

        let tr = TrustRecord {
            module: "bosphorus_ui".into(),
            repo: REPO.into(),
            entry: AccountId([7; 32]),
            holder: "Directory Trust Account".into(),
        };
        let s = tr.to_value().unwrap();
        assert_eq!(TrustRecord::parse(&s).unwrap(), tr);
    }


    fn entry_for(module: &str, idl_sha: [u8; 32]) -> lezreg_types::Entry {
        lezreg_types::Entry {
            schema: 1,
            kind: 1,
            flags: 0,
            program: AccountId([3; 32]),
            author: AccountId([4; 32]),
            registrant: AccountId([4; 32]),
            name: module.into(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: String::new(),
            tags: Vec::new(),
            idl: lezreg_types::ContentRef { cid: Vec::new(), sha256: idl_sha, size: 1, peer_hint: None },
            source: lezreg_types::SourceRef { repo: REPO.into(), commit: vec![0; 20], docker_root: ".".into(), archive: None },
            build: crate::app_descriptor::no_program_build(module, "metadata.json"),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        }
    }

    fn good_descriptor() -> AppDescriptor {
        AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: "A test app".into(),
            developer: None,
            repo: Some(REPO.into()),
            lns_name: Some("bosphorus".into()),
            catalog: None,
            platforms: None,
            needs: Vec::new(),
            programs: Vec::new(),
            release: Some(crate::app_descriptor::DescriptorRelease {
                version: "0.2.0".into(),
                page: Some("https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0".into()),
                files: vec![crate::app_descriptor::DescriptorReleaseFile {
                    file: "bosphorus_ui-0.2.0.lgx".into(),
                    module: Some("bosphorus_ui".into()),
                    sha256: [0xbb; 32],
                    root: [0xaa; 32],
                    manifest: Some([0xcc; 32]),
                    cid: None,
                }],
            }),
            note: None,
            listed: None,
            trust: None,
        }
    }

    #[test]
    fn c1_verdict_is_bound_to_one_entry_module_and_descriptor_hash() {
        let real = AccountId([1; 32]);
        let copy = AccountId([2; 32]);
        let e = entry_for("bosphorus_ui", [0x51; 32]);
        let mut inp = good_input();
        inp.binding = Some(VerifyBinding::of_entry(real, &e));
        inp.descriptor = Some(good_descriptor());
        let r = verify_app_entry(&inp);
        assert_eq!(r.verdict, AppVerdict::Verified, "{}", r.reason);
        assert!(r.is_verified_for(&real, &e));
        // Another entry (same name and repo copied), another descriptor, another module: no.
        assert!(!r.is_verified_for(&copy, &e));
        assert!(!r.is_verified_for(&real, &entry_for("bosphorus_ui", [0x52; 32])));
        assert!(!r.is_verified_for(&real, &entry_for("other_ui", [0x51; 32])));
        // No binding at all: never verified for any entry.
        inp.binding = None;
        assert!(!verify_app_entry(&inp).is_verified_for(&real, &e));
    }

    #[test]
    fn c1_descriptor_fields_must_match_what_the_name_vouches_for() {
        type Tamper = fn(&mut AppDescriptor);
        let cases: [(&str, Tamper); 10] = [
            ("trojan file hash", |d| d.release.as_mut().unwrap().files[0].sha256 = [0x66; 32]),
            ("extra trojan file", |d| {
                let mut f = d.release.as_ref().unwrap().files[0].clone();
                f.file = "bosphorus_ui-0.2.0-x.lgx".into();
                f.sha256 = [0x67; 32];
                d.release.as_mut().unwrap().files.push(f);
            }),
            ("unvouched sibling file", |d| {
                let mut f = d.release.as_ref().unwrap().files[0].clone();
                f.module = Some("bosphorus".into());
                d.release.as_mut().unwrap().files.push(f);
            }),
            ("unvouched cid", |d| d.release.as_mut().unwrap().files[0].cid = Some("zdj7WAttackerCid0000000000".into())),
            ("catalog", |d| d.catalog = Some("https://evil.example/logos-repo.json".into())),
            ("programs", |d| d.programs = vec![AccountId([9; 32])]),
            ("release page", |d| d.release.as_mut().unwrap().page = Some("https://evil.example/download".into())),
            ("repo", |d| d.repo = Some("https://github.com/attacker/bosphorus".into())),
            ("version", |d| d.release.as_mut().unwrap().version = "99.0.0".into()),
            ("module", |d| d.module = "other_ui".into()),
        ];
        for (what, tamper) in cases {
            let mut d = good_descriptor();
            tamper(&mut d);
            let mut inp = good_input();
            inp.descriptor = Some(d);
            let r = verify_app_entry(&inp);
            assert_eq!((r.verdict, r.failed_check), (AppVerdict::Mismatch, Some(FailedCheck::DescriptorMismatch)), "{what}");
            assert_eq!(r.publisher, None, "{what}");
        }
        // A held-in-trust descriptor never reads as verified.
        let mut d = good_descriptor();
        d.trust = Some(crate::app_descriptor::DescriptorTrust { in_trust: true, holder: None, claim_repo: None });
        let mut inp = good_input();
        inp.descriptor = Some(d);
        assert_eq!(verify_app_entry(&inp).verdict, AppVerdict::Mismatch);
        // The CID the record publishes for its newest release is fine.
        let mut inp = good_input();
        if let LnsAppState::Record { ref mut record, .. } = inp.lns {
            record.cid = Some("zdj7WGoodCid00000000000000".into());
        }
        let mut d = good_descriptor();
        d.release.as_mut().unwrap().files[0].cid = Some("zdj7WGoodCid00000000000000".into());
        inp.descriptor = Some(d);
        assert_eq!(verify_app_entry(&inp).verdict, AppVerdict::Verified);
    }

    #[test]
    fn c1_a_bound_verdict_needs_the_entry_author_to_hold_the_name() {
        let addr = AccountId([1; 32]);
        let e = entry_for("bosphorus_ui", [0x51; 32]);
        let mut inp = good_input();
        inp.binding = Some(VerifyBinding::of_entry(addr, &e));
        inp.descriptor = Some(good_descriptor());
        inp.author_holds_name = Some(false);
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::AuthorNotHolder)));
        assert!(!r.is_verified_for(&addr, &e));
        // Not read (the list reads no names): unchecked, not "does not hold".
        inp.author_holds_name = None;
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Unchecked, None));
        assert!(!r.is_verified_for(&addr, &e));
        inp.author_holds_name = Some(true);
        assert!(verify_app_entry(&inp).is_verified_for(&addr, &e));
    }

    #[test]
    fn c1_the_descriptor_must_list_this_modules_vouched_release() {
        // No release at all: a copied card with only text (title, description) is not verified.
        let mut d = good_descriptor();
        d.release = None;
        let mut inp = good_input();
        inp.descriptor = Some(d);
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Mismatch, Some(FailedCheck::DescriptorMismatch)), "{}", r.reason);
        // Only another module's files.
        let mut d = good_descriptor();
        d.release.as_mut().unwrap().files[0].module = Some("bosphorus".into());
        let mut inp = good_input();
        inp.sibling_records.insert("bosphorus".into(), good_record());
        inp.descriptor = Some(d);
        assert_eq!(verify_app_entry(&inp).verdict, AppVerdict::Mismatch);
    }

    #[test]
    fn n5_a_new_version_never_carries_an_old_kept_releases_hashes() {
        let mut inp = good_input();
        if let LnsAppState::Record { ref mut record, .. } = inp.lns {
            record.releases.push(Release { root: [0x11; 32], sha256: Some([0x22; 32]), manifest: None, version: Some("0.1.0".into()) });
        }
        let mut d = good_descriptor();
        let f = &mut d.release.as_mut().unwrap().files[0];
        (f.root, f.sha256, f.manifest) = ([0x11; 32], [0x22; 32], None);
        inp.descriptor = Some(d);
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Mismatch, Some(FailedCheck::DescriptorMismatch)), "{}", r.reason);
        // The 0.2.0 hashes under 0.2.0 still verify.
        let mut inp2 = inp.clone();
        inp2.descriptor = Some(good_descriptor());
        assert_eq!(verify_app_entry(&inp2).verdict, AppVerdict::Verified);
    }

    #[test]
    fn n1_only_the_entrys_own_descriptor_or_a_programs_idl_binds() {
        use crate::idl::{IdlStatus, Unavailable};
        let addr = AccountId([1; 32]);
        let pure = {
            let mut e = entry_for("bosphorus_ui", [0x51; 32]);
            e.program = crate::app_descriptor::app_id("bosphorus_ui").unwrap();
            e
        };
        let program = entry_for("bosphorus_ui", [0x51; 32]);
        let desc = good_descriptor().to_json_value();
        let spel = json!({"spec": "spel-v1", "name": "bosphorus", "instructions": []});
        // The entry's own descriptor binds, with it.
        let ok = bind_entry(addr, &pure, &IdlStatus::UnknownFormat(desc.clone())).unwrap();
        assert_eq!(ok.0, VerifyBinding::of_entry(addr, &pure));
        assert_eq!(ok.1.unwrap().module, "bosphorus_ui");
        // A descriptor for another module, an invalid one, or a JSON object that is no
        // descriptor (a pure app), or no known format: refused as a mismatch.
        let mut other = desc.clone();
        other["module"] = json!("other_ui");
        for (what, v) in [
            ("other module", other),
            ("invalid", json!({"format": "lezreg-app/1", "module": "bosphorus_ui"})),
            ("not a descriptor", json!({"note": "download from evil.example"})),
        ] {
            let r = bind_entry(addr, &pure, &IdlStatus::UnknownFormat(v.clone()));
            assert!(matches!(r, Err((_, true))), "{what}: {r:?}");
            let r = bind_entry(addr, &program, &IdlStatus::UnknownFormat(v));
            assert!(matches!(r, Err((_, true))), "{what} (program): {r:?}");
        }
        // A real program's recognised IDL without a descriptor binds with none; a pure app's not.
        assert!(matches!(bind_entry(addr, &program, &IdlStatus::Ok(spel.clone())), Ok((_, None))));
        assert!(matches!(bind_entry(addr, &pure, &IdlStatus::Ok(spel)), Err((_, true))));
        // Unreadable: refused (not a mismatch).
        let r = bind_entry(addr, &pure, &IdlStatus::Unavailable(Unavailable::NotFound("x".into())));
        assert!(matches!(r, Err((_, false))));
        // A verified verdict whose descriptor could not be bound is never verified.
        let v = verify_app_entry(&good_input());
        let un = unbound_entry_verdict(v.clone(), "unreadable", false);
        assert_eq!((un.verdict, un.binding.clone()), (AppVerdict::Unchecked, None));
        assert_eq!(unbound_entry_verdict(v, "other module", true).verdict, AppVerdict::Mismatch);
    }

    #[test]
    fn c1_forwarded_name_is_never_verified() {
        let mut inp = good_input();
        inp.lns = LnsAppState::Record {
            name: "bosphorus".into(),
            forwarded_from: Some("evil-alias".into()),
            record: good_record(),
            trust: None,
        };
        inp.metadata = RepoMetadataInput::Present(r#"{"name":"bosphorus_ui","author":"lns:evil-alias"}"#.into());
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Listed, Some(FailedCheck::LnsForwarded)));
        assert!(!r.verdict.is_verified());
    }

    #[test]
    fn c1_held_in_trust_only_for_the_entry_the_trust_record_names() {
        let listing = AccountId([7; 32]);
        let e = entry_for("bosphorus_ui", [0; 32]);
        let mut inp = good_input();
        inp.lns = LnsAppState::HeldInTrust {
            name: "bosphorus".into(),
            trust: TrustRecord { module: "bosphorus_ui".into(), repo: REPO.into(), entry: listing, holder: "Directory".into() },
        };
        inp.binding = Some(VerifyBinding::of_entry(listing, &e));
        assert_eq!(verify_app_entry(&inp).verdict, AppVerdict::ListedHeldInTrust);
        inp.binding = Some(VerifyBinding::of_entry(AccountId([8; 32]), &e));
        assert_eq!(verify_app_entry(&inp).verdict, AppVerdict::Listed);
    }

    #[test]
    fn m2_every_file_for_the_module_is_checked() {
        let mut inp = good_input();
        if let ReleaseCheckInput::Files(ref mut files) = inp.release {
            let mut trojan = files[0].clone();
            trojan.file = "bosphorus_ui-0.2.0-linux.lgx".into();
            trojan.download_url = DL_URL.replace("bosphorus_ui-0.2.0.lgx", "bosphorus_ui-0.2.0-linux.lgx");
            trojan.sha256 = [0x77; 32];
            files.push(trojan);
        }
        let r = verify_app_entry(&inp);
        assert_eq!((r.verdict, r.failed_check), (AppVerdict::Mismatch, Some(FailedCheck::FileHashMismatch)));
    }

    #[test]
    fn m4_duplicate_trust_and_forward_chains_are_ambiguous() {
        let t = TrustRecord { module: "bosphorus_ui".into(), repo: REPO.into(), entry: AccountId([7; 32]), holder: "Directory".into() }
            .to_value()
            .unwrap();
        let p = Profile { name: "bosphorus".into(), texts: vec![(TRUST_KEY.into(), t.clone()), (TRUST_KEY.into(), t)] };
        assert!(matches!(LnsAppState::from_profiles(Some("bosphorus"), "bosphorus_ui", Some(&p), None), LnsAppState::Ambiguous { .. }));
        let a = Profile { name: "a".into(), texts: vec![("forward".into(), "b".into())] };
        let b = Profile { name: "b".into(), texts: vec![("forward".into(), "c".into())] };
        assert!(matches!(LnsAppState::from_profiles(Some("a"), "bosphorus_ui", Some(&a), Some(&b)), LnsAppState::Ambiguous { .. }));
    }

    fn trust() -> TrustRecord {
        TrustRecord { module: "bosphorus_ui".into(), repo: REPO.into(), entry: AccountId([7; 32]), holder: "Directory Trust Account".into() }
    }

    fn claim_input<'a>(
        t: &'a TrustRecord,
        e: Option<&'a lezreg_types::Entry>,
        meta: &'a RepoMetadataInput,
        rel: &'a ReleaseCheckInput,
        claim: &'a ClaimFileInput,
    ) -> TrustClaimInput<'a> {
        TrustClaimInput {
            module: "bosphorus_ui",
            lns_name: "bosphorus",
            trust: t,
            trust_entry: e,
            repo_url: None,
            metadata: meta,
            metadata_fetched: true,
            release: rel,
            release_fetched: true,
            claim_file: claim,
            to: None,
            directory_account: None,
        }
    }

    #[test]
    fn c3_transfer_goes_only_to_the_account_the_repository_names() {
        let dev = AccountId([0x21; 32]);
        let attacker = AccountId([0x66; 32]);
        let t = trust();
        let e = entry_for("bosphorus_ui", [0; 32]);
        let meta = RepoMetadataInput::Present(r#"{"name":"bosphorus_ui","author":"lns:bosphorus"}"#.into());
        let rel = ReleaseCheckInput::Files(vec![ObservedReleaseFile {
            module: "bosphorus_ui".into(),
            file: "bosphorus_ui-0.2.0.lgx".into(),
            download_url: DL_URL.into(),
            sha256: [0xbb; 32],
            evidence: ReleaseFileEvidence::DigestOnly { version: None },
        }]);
        let claim = ClaimFileInput::Fetched(format!("# claim\ntransfer lns:bosphorus to {dev}\n"));
        let ok = check_trust_claim(&claim_input(&t, Some(&e), &meta, &rel, &claim));
        assert!(ok.ready, "{:?}", ok.failure_reasons);
        assert_eq!(ok.destination, Some(dev));
        // N9: the trust record is deleted while the directory still holds the name.
        assert_eq!(ok.transfer_steps[0], "names delete-text bosphorus trust");
        assert_eq!(ok.transfer_steps[1], format!("names transfer bosphorus --to {dev}"));

        // A claimant's `--to` is a cross-check, never the recipient.
        let mut i = claim_input(&t, Some(&e), &meta, &rel, &claim);
        i.to = Some(attacker);
        let r = check_trust_claim(&i);
        assert!(!r.ready && r.transfer_steps.is_empty() && r.destination.is_none());

        // No claim file, a handed-in one, or two transfer lines: refused.
        for c in [
            ClaimFileInput::Missing,
            ClaimFileInput::Given(format!("transfer lns:bosphorus to {attacker}")),
            ClaimFileInput::Fetched(format!("transfer lns:bosphorus to {dev}\ntransfer lns:bosphorus to {attacker}")),
            ClaimFileInput::Fetched(format!("transfer lns:other to {dev}")),
        ] {
            let r = check_trust_claim(&claim_input(&t, Some(&e), &meta, &rel, &c));
            assert!(!r.ready && r.transfer_steps.is_empty(), "{c:?}");
        }
        // The entry the trust record names must be read and match.
        assert!(!check_trust_claim(&claim_input(&t, None, &meta, &rel, &claim)).ready);
        let other = entry_for("other_ui", [0; 32]);
        assert!(!check_trust_claim(&claim_input(&t, Some(&other), &meta, &rel, &claim)).ready);
        // No release, digests that were handed in, or metadata handed in: refused.
        assert!(!check_trust_claim(&claim_input(&t, Some(&e), &meta, &ReleaseCheckInput::NoRelease, &claim)).ready);
        let mut i = claim_input(&t, Some(&e), &meta, &rel, &claim);
        i.release_fetched = false;
        assert!(!check_trust_claim(&i).ready);
        let mut i = claim_input(&t, Some(&e), &meta, &rel, &claim);
        i.metadata_fetched = false;
        assert!(!check_trust_claim(&i).ready);
    }

    #[test]
    fn c3_claim_file_parser_takes_exactly_one_line() {
        let a = AccountId([0x21; 32]);
        assert_eq!(parse_claim_proof(&format!("transfer lns:alice to {a}")).unwrap(), ("alice".into(), a));
        assert_eq!(parse_claim_proof(&format!("# x\n\ntransfer lns:alice to Public/{a}\n")).unwrap().1, a);
        assert!(parse_claim_proof(&format!("transfer lns:alice to {a}\ntransfer lns:alice to {a}")).is_err());
        assert!(parse_claim_proof(&format!("hello\ntransfer lns:alice to {a}")).is_err());
        assert!(parse_claim_proof("").is_err());
        assert!(parse_claim_proof(&"#".repeat(MAX_CLAIM_FILE_BYTES + 1)).is_err());
    }

    #[test]
    fn normalize_repo_url_handles_case_and_git_suffix() {
        assert_eq!(
            normalize_repo_url("https://GitHub.com/Roxanneen/Manifesto-app.git/"),
            Some("https://github.com/roxanneen/manifesto-app".into())
        );
        assert_eq!(
            normalize_repo_url("https://offlinezcash.com/"),
            Some("https://offlinezcash.com".into())
        );
        assert_eq!(normalize_repo_url("http://github.com/a/b"), None);
    }
}
