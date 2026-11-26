//! Pure three-way app verifier (PLAN-APP-REGISTRY-v2 §4) — zero network, zero filesystem.
//!
//! An app entry for `module` claiming LNS name `N` is [`AppVerdict::Verified`] only when all
//! three legs agree:
//! 1. **Leg 1 (LNS `app.<module>`):** `N` (following at most one unambiguous `forward`) has an
//!    unambiguous `app.<module>` record naming the release hashes.
//! 2. **Leg 2 (Repository `metadata.json`):** default-branch `metadata.json` has `name == module`
//!    and normalised `author == "lns:<N>"` (matching `N` or the forwarded-from name).
//! 3. **Leg 3 (Release `.lgx` files on that exact repository):** download URLs belong strictly to
//!    the same host and `<owner>/<repo>` as `entry.source.repo`, and the `.lgx` hashes (SHA-256,
//!    recomputed Merkle root, `manifest.json` SHA-256, version, author) agree with Leg 1.

use std::collections::BTreeMap;

use lezreg_types::AccountId;
use serde_json::{Map, Value, json};

use crate::{
    app_descriptor::{has_unsafe_text, is_entry_module_name, is_safe_https_url},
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
                Some(fp) => (target, Some(name), fp),
                None => return Self::NotRegistered { name: target },
            },
        };
        let trust = match active_profile.entry(TRUST_KEY) {
            LnsEntry::One(val) => TrustRecord::parse(val).ok(),
            LnsEntry::Absent | LnsEntry::Duplicate => None,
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
            | Self::LnsRecordMalformed => CheckLeg::Leg1Lns,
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
            | Self::SiblingMismatch => CheckLeg::Leg3Release,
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

/// Runs the honest three-way verification check purely on supplied inputs (no network or I/O).
#[must_use]
pub fn verify_app_entry(input: &VerifyAppInput) -> VerificationResult {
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

    let mut accepted: Vec<&str> = vec![name.as_str()];
    if let Some(ff) = forwarded_from.as_deref() {
        if ff != name.as_str() {
            accepted.push(ff);
        }
    }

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
            };
        }
    }

    let Some(target) = files.iter().find(|f| f.module == input.module) else {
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
        };
    };

    let (mut all_full, matched_version) = match check_one_file(&input.module, &accepted, record, target)
    {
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
                    };
                }
            }
        } else {
            unchecked_siblings.push(sib.module.clone());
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
        assert_eq!(r.verdict, AppVerdict::Verified);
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
        assert_eq!(r.verdict, AppVerdict::Verified);
        assert_eq!(r.publisher.as_deref(), Some("merklegroot"));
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
