//! Unified app identifiers, Part 0 no-program sentinels, and the `lezreg-app/1` descriptor
//! (PLAN-APP-REGISTRY-v2 §2.2, §2.3).
//!
//! Apps with no LEZ program of their own live at `T(app_id(module), publisher)` on the unchanged
//! `lez_program_registry` program, where `app_id(module) = sha256("lns-app:" || utf8(module))`.
//! Rich app metadata that does not fit `Entry`'s fixed columns is stored as RFC 8785 canonical
//! JSON (`"format": "lezreg-app/1"`) on Logos Storage and hash-pinned by `Entry.idl`.

use lezreg_types::{
    AccountId, BUILDER_RISC0_DOCKER, BuildConfig, ContentRef, SCHEMA, SourceRef, pda::sha256,
    validate,
};
use serde_json::{Map, Value, json};

use crate::{
    apps::{MAX_MODULE, MAX_PROGRAMS, is_cid, strict_json},
    cid,
    error::{Error, Result},
    idl::MAX_DEPTH,
    jcs, lns,
    storage::MAX_IDL,
    text,
};

/// Domain-separation prefix for synthetic program IDs of program-less apps.
pub const APP_ID_PREFIX: &str = "lns-app:";
/// Format tag of an off-chain app descriptor pointed to by `Entry.idl`.
pub const DESCRIPTOR_FORMAT: &str = "lezreg-app/1";
/// Maximum canonical or raw byte size of a `lezreg-app/1` descriptor (matches `Entry.idl`).
pub const MAX_DESCRIPTOR_BYTES: usize = MAX_IDL;
/// Maximum number of dependency strings in `needs`.
pub const MAX_NEEDS: usize = 32;
/// Maximum number of `.lgx` files listed in one release.
pub const MAX_RELEASE_FILES: usize = 16;

/// Sentinel `Entry.image_id` for a program-less app entry.
pub const NO_PROGRAM_IMAGE_ID: [u8; 32] = [0u8; 32];
/// Sentinel `SourceRef.commit` for a website-only app without a public git repository.
pub const NO_PROGRAM_COMMIT: [u8; 20] = [0u8; 20];
/// Fallback `BuildConfig.manifest_path` / `binary` when no path or module is supplied.
pub const NO_PROGRAM_SENTINEL: &str = "none";

/// Reserved on-chain tags for app entries.
pub const TAG_APP: &str = "app";
pub const TAG_IN_TRUST: &str = "in-trust";
pub const TAG_UNRELEASED: &str = "unreleased";
pub const TAG_DELISTED: &str = "delisted";

/// Whether `module` is valid as both an on-chain `Entry.name` (`[a-z0-9][a-z0-9._-]*`)
/// and an LNS `app.<module>` key (1..=28 bytes).
#[must_use]
pub fn is_entry_module_name(module: &str) -> bool {
    !module.is_empty() && module.len() <= MAX_MODULE && validate::name(module).is_ok()
}

/// Deterministic synthetic `program` account ID for a program-less app:
/// `sha256("lns-app:" || utf8(module))`.
///
/// Does not validate `module`; use [`app_id`] for untrusted input.
#[must_use]
pub fn app_id_unchecked(module: &str) -> AccountId {
    let mut preimage = Vec::with_capacity(APP_ID_PREFIX.len() + module.len());
    preimage.extend_from_slice(APP_ID_PREFIX.as_bytes());
    preimage.extend_from_slice(module.as_bytes());
    AccountId(sha256(&preimage))
}

/// Validates `module` and computes `sha256("lns-app:" || utf8(module))` as an [`AccountId`].
pub fn app_id(module: &str) -> Result<AccountId> {
    if !is_entry_module_name(module) {
        return Err(Error::Invalid(format!(
            "module name \"{}\" must be 1..={MAX_MODULE} bytes of [a-z0-9._-] starting with [a-z0-9]",
            text::shown(module)
        )));
    }
    Ok(app_id_unchecked(module))
}

/// Whether `program` is the synthetic `app_id(module)` of a program-less app.
#[must_use]
pub fn is_app_id(program: &AccountId, module: &str) -> bool {
    is_entry_module_name(module) && *program == app_id_unchecked(module)
}

/// Minimal `BuildConfig` that passes `lezreg_types::validate::build_config` on the unchanged
/// live registry program while being clearly recognisable as "no on-chain program".
///
/// `validate::build_config` allows empty `image_tag`, `risc0_build`, `host_risc0_rust`, empty
/// `features` / `docker_env`, and all-zero `image_digest` / `lock_sha256`, while requiring
/// `schema == 1`, `builder == 1`, and non-empty printable-ASCII `manifest_path` and `binary`.
#[must_use]
pub fn no_program_build(module: &str, manifest_path: &str) -> BuildConfig {
    let manifest_path = if manifest_path.is_empty() {
        NO_PROGRAM_SENTINEL.to_owned()
    } else {
        manifest_path.to_owned()
    };
    let binary = if module.is_empty() {
        NO_PROGRAM_SENTINEL.to_owned()
    } else {
        module.to_owned()
    };
    BuildConfig {
        schema: SCHEMA,
        builder: BUILDER_RISC0_DOCKER,
        image_digest: [0u8; 32],
        image_tag: String::new(),
        risc0_build: String::new(),
        host_risc0_rust: String::new(),
        manifest_path,
        binary,
        features: Vec::new(),
        lock_sha256: [0u8; 32],
        docker_env: Vec::new(),
    }
}

/// Whether `b` carries the no-program sentinel pattern produced by [`no_program_build`].
#[must_use]
pub fn is_no_program_build(b: &BuildConfig) -> bool {
    b.image_digest == [0u8; 32]
        && b.lock_sha256 == [0u8; 32]
        && b.image_tag.is_empty()
        && b.risc0_build.is_empty()
        && b.host_risc0_rust.is_empty()
        && b.features.is_empty()
        && b.docker_env.is_empty()
}

/// `SourceRef` for a website-only app with no public git commit (`commit = [0u8; 20]`).
#[must_use]
pub fn no_commit_source(repo: &str) -> SourceRef {
    SourceRef {
        repo: repo.to_owned(),
        commit: NO_PROGRAM_COMMIT.to_vec(),
        docker_root: ".".to_owned(),
        archive: None,
    }
}

/// Whether `commit` is the 20-byte all-zero sentinel indicating no git commit.
#[must_use]
pub fn is_zero_commit(commit: &[u8]) -> bool {
    commit.len() == NO_PROGRAM_COMMIT.len() && commit.iter().all(|&b| b == 0)
}

/// Whether `c` is a control, bidi, zero-width, or invisible formatting character.
#[must_use]
pub fn is_disallowed_text_char(c: char) -> bool {
    text::is_unsafe_char(c) || matches!(c, '\u{00AD}' | '\u{180E}')
}

/// Whether `s` contains any control, bidi, zero-width, or invisible formatting character.
#[must_use]
pub fn has_unsafe_text(s: &str) -> bool {
    s.chars().any(is_disallowed_text_char)
}

/// Cleans untrusted text into a single inert line: line breaks/tabs become spaces and all
/// control, bidi, and invisible characters are removed.
#[must_use]
pub fn clean_inline_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}') {
            out.push(' ');
        } else if !is_disallowed_text_char(c) {
            out.push(c);
        }
    }
    out.trim().to_owned()
}

/// Whether `url` is a plain public `https://` URL (no credentials, no loopback/private host,
/// no quotes, spaces, angle brackets, backticks, or control characters).
#[must_use]
pub fn is_safe_https_url(url: &str) -> bool {
    if url.len() > 256 || !url.starts_with("https://") {
        return false;
    }
    if !url
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!&()*+,;=%".contains(&b))
    {
        return false;
    }
    let rest = &url["https://".len()..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    // Reject IPv6 literals (including loopback [::1]) and malformed brackets.
    if authority.contains('[') || authority.contains(']') {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if let Some(p) = port {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().is_err() {
            return false;
        }
    }
    if host.is_empty()
        || !host.contains('.')
        || host.starts_with(['.', '-'])
        || host.ends_with(['.', '-'])
        || host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return false;
    }
    // A host whose last label is a number (`127.1`, `0177.0.0.1`, `0x7f.0.0.1`, `2130706433`)
    // is an IPv4 literal to resolvers and browsers: only a canonical dotted quad of a public
    // address passes.
    let last = lower.rsplit('.').next().unwrap_or("");
    if last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
        return parse_ipv4(&lower).is_some_and(|o| !is_non_public_ipv4(o));
    }
    true
}

/// A canonical dotted-quad IPv4 address: four decimal octets, no leading zeros.
fn parse_ipv4(host: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut out = [0u8; 4];
    for (o, p) in out.iter_mut().zip(parts) {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
            return None;
        }
        *o = p.parse().ok()?;
    }
    Some(out)
}

/// Loopback, private, link-local, shared (CGNAT), benchmarking, protocol, multicast and
/// reserved ranges: nothing a public app should be served from.
fn is_non_public_ipv4(o: [u8; 4]) -> bool {
    o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 198 && (18..=19).contains(&o[1]))
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 224
}

/// `s` as one POSIX shell word: unchanged when it holds only characters no shell treats
/// specially (`A-Z a-z 0-9 . _ - / : @ % + = ,`, and not starting with `-`), else in single
/// quotes with each `'` written `'\''`. Every untrusted value in a printed command goes
/// through it.
#[must_use]
pub fn shell_quote(s: &str) -> String {
    let plain = !s.is_empty()
        && !s.starts_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/:@%+=,".contains(&b));
    if plain {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Whether `s` is an ISO calendar date `YYYY-MM-DD`.
#[must_use]
pub fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let Ok(year) = s[0..4].parse::<u16>() else {
        return false;
    };
    let Ok(month) = s[5..7].parse::<u8>() else {
        return false;
    };
    let Ok(day) = s[8..10].parse::<u8>() else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1970..=9999).contains(&year) && (1..=days).contains(&day)
}

/// Whether `s` is a safe single filename: 1–128 of `A-Z a-z 0-9 . _ - +`, not starting with
/// `.` or `-`, no `..` (so never a path, an option, or anything a shell or HTML reads specially).
#[must_use]
pub fn is_safe_filename(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.contains("..")
        && !s.starts_with(['.', '-'])
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
}

fn parse_lower_hex32(s: &str, field: &str) -> Result<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(Error::Invalid(format!(
            "{field} must be 64 lowercase hex characters"
        )));
    }
    let bytes = hex::decode(s)
        .map_err(|_| Error::Invalid(format!("{field} must be 64 lowercase hex characters")))?;
    bytes
        .try_into()
        .map_err(|_| Error::Invalid(format!("{field} must be 32 bytes")))
}

fn json_max_depth(bytes: &[u8]) -> usize {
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

/// One `.lgx` file shipped in an app's release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptorReleaseFile {
    pub file: String,
    pub module: Option<String>,
    pub sha256: [u8; 32],
    pub root: [u8; 32],
    pub manifest: Option<[u8; 32]>,
    pub cid: Option<String>,
}

/// Release metadata inside a `lezreg-app/1` descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptorRelease {
    pub version: String,
    pub page: Option<String>,
    pub files: Vec<DescriptorReleaseFile>,
}

/// Held-in-trust disclosure metadata inside a `lezreg-app/1` descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptorTrust {
    pub in_trust: bool,
    pub holder: Option<String>,
    pub claim_repo: Option<String>,
}

/// Off-chain canonical JSON descriptor (`"format": "lezreg-app/1"`) referenced by `Entry.idl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDescriptor {
    pub module: String,
    pub title: String,
    pub description: String,
    pub developer: Option<String>,
    pub repo: Option<String>,
    pub lns_name: Option<String>,
    pub catalog: Option<String>,
    pub platforms: Option<String>,
    pub needs: Vec<String>,
    pub programs: Vec<AccountId>,
    pub release: Option<DescriptorRelease>,
    pub note: Option<String>,
    pub listed: Option<String>,
    pub trust: Option<DescriptorTrust>,
}

/// A canonicalized `lezreg-app/1` descriptor ready for upload and `ContentRef` hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedDescriptor {
    pub bytes: Vec<u8>,
    pub sha256: [u8; 32],
    pub size: u32,
    pub raw_cid: Vec<u8>,
    pub filename: String,
}

fn validate_text_field(value: &str, min: usize, max: usize, field: &str) -> Result<()> {
    if value.len() < min || value.len() > max {
        return Err(Error::Invalid(format!(
            "descriptor `{field}` must be {min}..={max} bytes (got {})",
            value.len()
        )));
    }
    if has_unsafe_text(value) {
        return Err(Error::Invalid(format!(
            "descriptor `{field}` contains disallowed control, bidi, or invisible characters"
        )));
    }
    Ok(())
}

impl AppDescriptor {
    /// Checks every field against the `lezreg-app/1` schema and safety rules.
    pub fn validate(&self) -> Result<()> {
        if !is_entry_module_name(&self.module) {
            return Err(Error::Invalid(format!(
                "descriptor `module` \"{}\" must be 1..={MAX_MODULE} bytes of [a-z0-9._-] starting with [a-z0-9]",
                text::shown(&self.module)
            )));
        }
        validate_text_field(&self.title, 1, 128, "title")?;
        validate_text_field(&self.description, 0, 512, "description")?;
        if let Some(dev) = &self.developer {
            validate_text_field(dev, 1, 128, "developer")?;
        }
        if let Some(repo) = &self.repo {
            if !is_safe_https_url(repo) {
                return Err(Error::Invalid(format!(
                    "descriptor `repo` must be a safe public https:// URL (got \"{}\")",
                    text::shown(repo)
                )));
            }
        }
        if let Some(name) = &self.lns_name {
            let parsed = lns::parse_name(name).map_err(|e| {
                Error::Invalid(format!(
                    "descriptor `lns_name` \"{}\" is invalid: {e}",
                    text::shown(name)
                ))
            })?;
            if parsed != *name {
                return Err(Error::Invalid(format!(
                    "descriptor `lns_name` must be a normalised bare LNS name (expected \"{parsed}\", got \"{}\")",
                    text::shown(name)
                )));
            }
        }
        if let Some(cat) = &self.catalog {
            if !is_safe_https_url(cat) {
                return Err(Error::Invalid(format!(
                    "descriptor `catalog` must be a safe public https:// URL (got \"{}\")",
                    text::shown(cat)
                )));
            }
        }
        if let Some(p) = &self.platforms {
            validate_text_field(p, 0, 256, "platforms")?;
        }
        if self.needs.len() > MAX_NEEDS {
            return Err(Error::Invalid(format!(
                "descriptor `needs` allows at most {MAX_NEEDS} items (got {})",
                self.needs.len()
            )));
        }
        for (i, n) in self.needs.iter().enumerate() {
            validate_text_field(n, 1, 128, &format!("needs[{i}]"))?;
        }
        if self.programs.len() > MAX_PROGRAMS {
            return Err(Error::Invalid(format!(
                "descriptor `programs` allows at most {MAX_PROGRAMS} items (got {})",
                self.programs.len()
            )));
        }
        if let Some(rel) = &self.release {
            validate::version(&rel.version).map_err(|m| {
                Error::Invalid(format!("descriptor `release.version`: {m}"))
            })?;
            if rel.version == TAG_UNRELEASED {
                return Err(Error::Invalid(
                    "descriptor `release.version` cannot be \"unreleased\" when release is present"
                        .into(),
                ));
            }
            if let Some(page) = &rel.page {
                if !is_safe_https_url(page) {
                    return Err(Error::Invalid(format!(
                        "descriptor `release.page` must be a safe public https:// URL (got \"{}\")",
                        text::shown(page)
                    )));
                }
            }
            if rel.files.is_empty() || rel.files.len() > MAX_RELEASE_FILES {
                return Err(Error::Invalid(format!(
                    "descriptor `release.files` must have 1..={MAX_RELEASE_FILES} entries (got {})",
                    rel.files.len()
                )));
            }
            for (i, f) in rel.files.iter().enumerate() {
                if !is_safe_filename(&f.file) {
                    return Err(Error::Invalid(format!(
                        "descriptor `release.files[{i}].file` \"{}\" is not a safe filename",
                        text::shown(&f.file)
                    )));
                }
                if let Some(m) = &f.module {
                    if !is_entry_module_name(m) {
                        return Err(Error::Invalid(format!(
                            "descriptor `release.files[{i}].module` \"{}\" is not a valid module name",
                            text::shown(m)
                        )));
                    }
                }
                if let Some(c) = &f.cid {
                    if !is_cid(c) {
                        return Err(Error::Invalid(format!(
                            "descriptor `release.files[{i}].cid` is not a valid Logos Storage CID"
                        )));
                    }
                }
            }
        }
        if let Some(note) = &self.note {
            validate_text_field(note, 0, 2048, "note")?;
        }
        if let Some(listed) = &self.listed {
            if !is_iso_date(listed) {
                return Err(Error::Invalid(format!(
                    "descriptor `listed` must be YYYY-MM-DD (got \"{}\")",
                    text::shown(listed)
                )));
            }
        }
        if let Some(t) = &self.trust {
            if let Some(holder) = &t.holder {
                validate_text_field(holder, 1, 128, "trust.holder")?;
            }
            if let Some(claim_repo) = &t.claim_repo {
                if !is_safe_https_url(claim_repo) {
                    return Err(Error::Invalid(format!(
                        "descriptor `trust.claim_repo` must be a safe public https:// URL (got \"{}\")",
                        text::shown(claim_repo)
                    )));
                }
            }
        }
        Ok(())
    }

    /// Parses and validates a `lezreg-app/1` descriptor from raw UTF-8 JSON bytes.
    ///
    /// Enforces the byte size cap, bracket nesting depth limit, and duplicate-key rejection
    /// before checking field schemas.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_DESCRIPTOR_BYTES {
            return Err(Error::Invalid(format!(
                "descriptor is {} bytes; limit is {MAX_DESCRIPTOR_BYTES}",
                bytes.len()
            )));
        }
        let depth = json_max_depth(bytes);
        if depth > MAX_DEPTH {
            return Err(Error::Invalid(format!(
                "descriptor nested {depth} levels deep (limit {MAX_DEPTH})"
            )));
        }
        let v = strict_json(bytes).map_err(|e| Error::Invalid(format!("descriptor: {e}")))?;
        Self::from_json_value(&v)
    }

    /// Verifies raw bytes against an on-chain [`ContentRef`] (size and SHA-256) before parsing.
    pub fn verify_against_ref(bytes: &[u8], content_ref: &ContentRef) -> Result<Self> {
        if bytes.len() > MAX_DESCRIPTOR_BYTES
            || usize::try_from(content_ref.size).map_or(true, |s| s > MAX_DESCRIPTOR_BYTES)
        {
            return Err(Error::Invalid(format!(
                "descriptor exceeds the {MAX_DESCRIPTOR_BYTES}-byte limit"
            )));
        }
        if bytes.len() != content_ref.size as usize {
            return Err(Error::Invalid(format!(
                "descriptor size mismatch: expected {} bytes, got {}",
                content_ref.size,
                bytes.len()
            )));
        }
        let got = sha256(bytes);
        if got != content_ref.sha256 {
            return Err(Error::Invalid(format!(
                "descriptor sha256 mismatch: expected {}, got {}",
                hex::encode(content_ref.sha256),
                hex::encode(got)
            )));
        }
        Self::parse(bytes)
    }

    /// Parses a `lezreg-app/1` descriptor from an already-parsed JSON [`Value`].
    pub fn from_json_value(v: &Value) -> Result<Self> {
        let o = v
            .as_object()
            .ok_or_else(|| Error::Invalid("descriptor must be a JSON object".into()))?;
        match o.get("format").and_then(Value::as_str) {
            Some(DESCRIPTOR_FORMAT) => {}
            Some(other) => {
                return Err(Error::Invalid(format!(
                    "descriptor `format` must be \"{DESCRIPTOR_FORMAT}\", got \"{}\"",
                    text::shown(other)
                )));
            }
            None => {
                return Err(Error::Invalid(format!(
                    "descriptor is missing required `format`: \"{DESCRIPTOR_FORMAT}\""
                )));
            }
        }
        let req_str = |key: &str| -> Result<String> {
            o.get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| Error::Invalid(format!("descriptor `{key}` must be a string")))
        };
        let opt_str = |obj: &Map<String, Value>, key: &str| -> Result<Option<String>> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(Error::Invalid(format!(
                    "descriptor `{key}` must be a string or null"
                ))),
            }
        };

        let module = req_str("module")?;
        let title = req_str("title")?;
        let description = opt_str(o, "description")?.unwrap_or_default();
        let developer = opt_str(o, "developer")?;
        let repo = opt_str(o, "repo")?;
        let lns_name = opt_str(o, "lns_name")?;
        let catalog = opt_str(o, "catalog")?;
        let platforms = opt_str(o, "platforms")?;

        let mut needs = Vec::new();
        if let Some(val) = o.get("needs") {
            if !val.is_null() {
                let arr = val.as_array().ok_or_else(|| {
                    Error::Invalid("descriptor `needs` must be an array of strings".into())
                })?;
                for (i, item) in arr.iter().enumerate() {
                    let s = item.as_str().ok_or_else(|| {
                        Error::Invalid(format!("descriptor `needs[{i}]` must be a string"))
                    })?;
                    needs.push(s.to_owned());
                }
            }
        }

        let mut programs = Vec::new();
        if let Some(val) = o.get("programs") {
            if !val.is_null() {
                let arr = val.as_array().ok_or_else(|| {
                    Error::Invalid("descriptor `programs` must be an array of base58 ids".into())
                })?;
                for (i, item) in arr.iter().enumerate() {
                    let s = item.as_str().ok_or_else(|| {
                        Error::Invalid(format!("descriptor `programs[{i}]` must be a base58 string"))
                    })?;
                    let id = AccountId::from_base58(s).ok_or_else(|| {
                        Error::Invalid(format!(
                            "descriptor `programs[{i}]` \"{}\" is not a valid 32-byte base58 account id",
                            text::shown(s)
                        ))
                    })?;
                    programs.push(id);
                }
            }
        }

        let release = match o.get("release") {
            None | Some(Value::Null) => None,
            Some(Value::Object(ro)) => {
                let version = ro
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        Error::Invalid("descriptor `release.version` must be a string".into())
                    })?;
                let page = opt_str(ro, "page")?;
                let files_val = ro.get("files").and_then(Value::as_array).ok_or_else(|| {
                    Error::Invalid("descriptor `release.files` must be an array".into())
                })?;
                let mut files = Vec::with_capacity(files_val.len());
                for (i, fv) in files_val.iter().enumerate() {
                    let fo = fv.as_object().ok_or_else(|| {
                        Error::Invalid(format!("descriptor `release.files[{i}]` must be an object"))
                    })?;
                    let file = fo
                        .get("file")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            Error::Invalid(format!(
                                "descriptor `release.files[{i}].file` must be a string"
                            ))
                        })?;
                    let f_module = opt_str(fo, "module")?;
                    let sha_s = fo.get("sha256").and_then(Value::as_str).ok_or_else(|| {
                        Error::Invalid(format!(
                            "descriptor `release.files[{i}].sha256` must be a hex string"
                        ))
                    })?;
                    let root_s = fo.get("root").and_then(Value::as_str).ok_or_else(|| {
                        Error::Invalid(format!(
                            "descriptor `release.files[{i}].root` must be a hex string"
                        ))
                    })?;
                    let manifest = match opt_str(fo, "manifest")? {
                        Some(m) => {
                            Some(parse_lower_hex32(&m, &format!("release.files[{i}].manifest"))?)
                        }
                        None => None,
                    };
                    let f_cid = opt_str(fo, "cid")?;
                    files.push(DescriptorReleaseFile {
                        file,
                        module: f_module,
                        sha256: parse_lower_hex32(sha_s, &format!("release.files[{i}].sha256"))?,
                        root: parse_lower_hex32(root_s, &format!("release.files[{i}].root"))?,
                        manifest,
                        cid: f_cid,
                    });
                }
                Some(DescriptorRelease {
                    version,
                    page,
                    files,
                })
            }
            Some(_) => {
                return Err(Error::Invalid(
                    "descriptor `release` must be an object or null".into(),
                ));
            }
        };

        let note = opt_str(o, "note")?;
        let listed = opt_str(o, "listed")?;

        let trust = match o.get("trust") {
            None | Some(Value::Null) => None,
            Some(Value::Object(to)) => {
                let in_trust = to.get("in_trust").and_then(Value::as_bool).ok_or_else(|| {
                    Error::Invalid("descriptor `trust.in_trust` must be a boolean".into())
                })?;
                let holder = opt_str(to, "holder")?;
                let claim_repo = opt_str(to, "claim_repo")?;
                Some(DescriptorTrust {
                    in_trust,
                    holder,
                    claim_repo,
                })
            }
            Some(_) => {
                return Err(Error::Invalid(
                    "descriptor `trust` must be an object or null".into(),
                ));
            }
        };

        let desc = Self {
            module,
            title,
            description,
            developer,
            repo,
            lns_name,
            catalog,
            platforms,
            needs,
            programs,
            release,
            note,
            listed,
            trust,
        };
        desc.validate()?;
        Ok(desc)
    }

    /// Extracts a `lezreg-app/1` descriptor from either a standalone descriptor JSON object
    /// or a SPEL IDL object carrying an embedded `metadata.app` object.
    pub fn extract_from_idl(v: &Value) -> Result<Option<Self>> {
        let Some(o) = v.as_object() else {
            return Ok(None);
        };
        if o.get("format").and_then(Value::as_str) == Some(DESCRIPTOR_FORMAT) {
            return Self::from_json_value(v).map(Some);
        }
        if let Some(app_val) = v.pointer("/metadata/app") {
            if !app_val.is_null() {
                return Self::from_json_value(app_val).map(Some);
            }
        }
        Ok(None)
    }

    /// Converts this descriptor to a structured JSON object (omitting absent optional fields).
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        let mut o = Map::new();
        o.insert("format".into(), json!(DESCRIPTOR_FORMAT));
        o.insert("module".into(), json!(self.module));
        o.insert("title".into(), json!(self.title));
        if !self.description.is_empty() {
            o.insert("description".into(), json!(self.description));
        }
        if let Some(dev) = &self.developer {
            o.insert("developer".into(), json!(dev));
        }
        if let Some(repo) = &self.repo {
            o.insert("repo".into(), json!(repo));
        }
        if let Some(lns) = &self.lns_name {
            o.insert("lns_name".into(), json!(lns));
        }
        if let Some(cat) = &self.catalog {
            o.insert("catalog".into(), json!(cat));
        }
        if let Some(p) = &self.platforms {
            if !p.is_empty() {
                o.insert("platforms".into(), json!(p));
            }
        }
        if !self.needs.is_empty() {
            o.insert("needs".into(), json!(self.needs));
        }
        if !self.programs.is_empty() {
            o.insert(
                "programs".into(),
                json!(
                    self.programs
                        .iter()
                        .map(AccountId::to_base58)
                        .collect::<Vec<_>>()
                ),
            );
        }
        if let Some(rel) = &self.release {
            let mut ro = Map::new();
            ro.insert("version".into(), json!(rel.version));
            if let Some(page) = &rel.page {
                ro.insert("page".into(), json!(page));
            }
            let files: Vec<Value> = rel
                .files
                .iter()
                .map(|f| {
                    let mut fo = Map::new();
                    fo.insert("file".into(), json!(f.file));
                    if let Some(m) = &f.module {
                        fo.insert("module".into(), json!(m));
                    }
                    fo.insert("sha256".into(), json!(hex::encode(f.sha256)));
                    fo.insert("root".into(), json!(hex::encode(f.root)));
                    if let Some(m) = &f.manifest {
                        fo.insert("manifest".into(), json!(hex::encode(m)));
                    }
                    if let Some(c) = &f.cid {
                        fo.insert("cid".into(), json!(c));
                    }
                    Value::Object(fo)
                })
                .collect();
            ro.insert("files".into(), Value::Array(files));
            o.insert("release".into(), Value::Object(ro));
        }
        if let Some(note) = &self.note {
            if !note.is_empty() {
                o.insert("note".into(), json!(note));
            }
        }
        if let Some(listed) = &self.listed {
            o.insert("listed".into(), json!(listed));
        }
        if let Some(t) = &self.trust {
            let mut to = Map::new();
            to.insert("in_trust".into(), json!(t.in_trust));
            if let Some(h) = &t.holder {
                to.insert("holder".into(), json!(h));
            }
            if let Some(r) = &t.claim_repo {
                to.insert("claim_repo".into(), json!(r));
            }
            o.insert("trust".into(), Value::Object(to));
        }
        Value::Object(o)
    }

    /// Validates and serializes to RFC 8785 canonical JSON bytes, enforcing [`MAX_DESCRIPTOR_BYTES`].
    pub fn to_canonical_bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes = jcs::canonical(&self.to_json_value()).map_err(Error::Invalid)?;
        if bytes.len() > MAX_DESCRIPTOR_BYTES {
            return Err(Error::Invalid(format!(
                "canonical descriptor is {} bytes; limit is {MAX_DESCRIPTOR_BYTES}",
                bytes.len()
            )));
        }
        Ok(bytes)
    }

    /// Canonicalizes, hashes, and names the descriptor for Logos Storage upload.
    pub fn prepare(&self) -> Result<PreparedDescriptor> {
        let bytes = self.to_canonical_bytes()?;
        let digest = sha256(&bytes);
        let size = u32::try_from(bytes.len())
            .map_err(|_| Error::Invalid("descriptor exceeds u32 size".into()))?;
        let raw_cid = cid::raw_cid(&bytes);
        let ver = self
            .release
            .as_ref()
            .map(|r| r.version.as_str())
            .unwrap_or(TAG_UNRELEASED);
        let safe_ver: String = ver
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let filename = format!("{}-{safe_ver}.app.json", self.module);
        Ok(PreparedDescriptor {
            bytes,
            sha256: digest,
            size,
            raw_cid,
            filename,
        })
    }

    /// Builds an on-chain [`ContentRef`] from this descriptor's canonical bytes and a CID.
    pub fn content_ref(
        &self,
        cid_bytes: Vec<u8>,
        peer_hint: Option<Vec<u8>>,
    ) -> Result<ContentRef> {
        let prep = self.prepare()?;
        let c = ContentRef {
            cid: cid_bytes,
            sha256: prep.sha256,
            size: prep.size,
            peer_hint,
        };
        validate::content_ref(&c).map_err(|m| Error::Invalid(m.into()))?;
        Ok(c)
    }

    /// Builds an on-chain [`ContentRef`] using the deterministic raw-codec SHA-256 CID.
    pub fn raw_content_ref(&self) -> Result<ContentRef> {
        let prep = self.prepare()?;
        Ok(ContentRef {
            cid: prep.raw_cid,
            sha256: prep.sha256,
            size: prep.size,
            peer_hint: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_descriptor() -> AppDescriptor {
        AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: "A wallet and lending app.".into(),
            developer: Some("merkle-groot".into()),
            repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            lns_name: Some("bosphorus".into()),
            catalog: None,
            platforms: Some("macOS (Apple chip)".into()),
            needs: vec!["bosphorus".into()],
            programs: vec![AccountId([7; 32])],
            release: Some(DescriptorRelease {
                version: "0.2.0".into(),
                page: Some(
                    "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0".into(),
                ),
                files: vec![DescriptorReleaseFile {
                    file: "bosphorus_ui-0.2.0.lgx".into(),
                    module: Some("bosphorus_ui".into()),
                    sha256: [0x46; 32],
                    root: [0xb5; 32],
                    manifest: None,
                    cid: None,
                }],
            }),
            note: Some("Pre-release.".into()),
            listed: Some("2026-11-26".into()),
            trust: Some(DescriptorTrust {
                in_trust: true,
                holder: Some("Directory Trust Account".into()),
                claim_repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            }),
        }
    }

    #[test]
    fn sha256_primitive_matches_nist_vectors() {
        assert_eq!(
            hex::encode(sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex::encode(sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn app_id_derivation_and_domain_separation() {
        let modules = [
            "manifesto_ui",
            "bubble",
            "bosphorus_ui",
            "dhun_commons",
            "pukaar_ui",
            "offline_zcash",
        ];
        let mut seen = std::collections::HashSet::new();
        for m in modules {
            let id = app_id(m).unwrap();
            let expected = AccountId(sha256(format!("lns-app:{m}").as_bytes()));
            assert_eq!(id, expected, "{m}");
            assert_ne!(id, AccountId(sha256(m.as_bytes())), "domain separated: {m}");
            assert!(is_app_id(&id, m));
            assert!(!is_app_id(&id, "other_mod"));
            assert!(seen.insert(id), "unique id for {m}");
            assert_eq!(AccountId::from_base58(&id.to_base58()), Some(id));
        }
        // Invalid module names are refused.
        for bad in ["", "_leading", "-dash", "Upper", "a/b", &"a".repeat(29)] {
            assert!(app_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn descriptor_round_trip_canonical_and_content_ref() {
        let desc = sample_descriptor();
        let prep = desc.prepare().unwrap();
        assert_eq!(prep.filename, "bosphorus_ui-0.2.0.app.json");
        assert_eq!(prep.sha256, sha256(&prep.bytes));
        assert_eq!(prep.size as usize, prep.bytes.len());

        let cref = desc.raw_content_ref().unwrap();
        assert!(validate::content_ref(&cref).is_ok());
        assert_eq!(cid::raw_sha256(&cref.cid), Some(prep.sha256));

        let parsed = AppDescriptor::verify_against_ref(&prep.bytes, &cref).unwrap();
        assert_eq!(parsed, desc);
        assert_eq!(
            parsed.to_canonical_bytes().unwrap(),
            prep.bytes,
            "canonical bytes are a fixed point"
        );

        // Tampered bytes fail ContentRef hash check.
        let mut tampered = prep.bytes.clone();
        tampered[1] ^= 1;
        assert!(AppDescriptor::verify_against_ref(&tampered, &cref).is_err());
    }

    #[test]
    fn descriptor_rejects_hostile_inputs() {
        // Duplicate keys
        let dup = br#"{"format":"lezreg-app/1","module":"a","module":"b","title":"T"}"#;
        assert!(AppDescriptor::parse(dup).is_err());

        // Over size cap
        let huge = vec![b' '; MAX_DESCRIPTOR_BYTES + 1];
        assert!(AppDescriptor::parse(&huge).is_err());

        // Excessive nesting
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(AppDescriptor::parse(deep.as_bytes()).is_err());

        // Wrong format / non-object
        assert!(AppDescriptor::parse(b"[]").is_err());
        assert!(AppDescriptor::parse(br#"{"format":"other/1","module":"a","title":"T"}"#).is_err());

        // Bidi override / ANSI escape in title or description
        let mut d = sample_descriptor();
        d.title = "Bosphorus\u{202E}evil".into();
        assert!(d.validate().is_err());

        let mut d = sample_descriptor();
        d.description = "ok\u{1b}[2Kfake".into();
        assert!(d.validate().is_err());

        // Unsafe URLs (javascript:, http:, localhost, private IP, credentials)
        for bad_url in [
            "javascript:alert(1)",
            "http://github.com/a/b",
            "https://localhost/a/b",
            "https://127.0.0.1/a/b",
            "https://192.168.1.1/a/b",
            "https://user:pass@github.com/a/b",
            "https://github.com@evil.com/a/b",
            "https://github.com/a/b\" onclick=\"x",
        ] {
            let mut d = sample_descriptor();
            d.repo = Some(bad_url.into());
            assert!(d.validate().is_err(), "repo should reject {bad_url}");
        }

        // Path traversal in release filename
        let mut d = sample_descriptor();
        d.release.as_mut().unwrap().files[0].file = "../evil.lgx".into();
        assert!(d.validate().is_err());

        // Non-normalised LNS name
        let mut d = sample_descriptor();
        d.lns_name = Some("lns:Bosphorus".into());
        assert!(d.validate().is_err());

        // Uppercase hex in JSON rejected
        let upper_hex = format!(
            r#"{{"format":"lezreg-app/1","module":"a","title":"A","release":{{"version":"1.0.0","files":[{{"file":"a.lgx","sha256":"{}","root":"{}"}}]}}}}"#,
            "AA".repeat(32),
            "bb".repeat(32)
        );
        assert!(AppDescriptor::parse(upper_hex.as_bytes()).is_err());
    }

    #[test]
    fn extract_from_idl_handles_standalone_and_embedded() {
        let desc = sample_descriptor();
        let standalone = desc.to_json_value();
        assert_eq!(AppDescriptor::extract_from_idl(&standalone).unwrap(), Some(desc.clone()));

        let embedded = json!({
            "version": "2",
            "name": "bosphorus",
            "messages": [],
            "metadata": { "app": standalone }
        });
        assert_eq!(AppDescriptor::extract_from_idl(&embedded).unwrap(), Some(desc));

        let plain_idl = json!({"version": "2", "name": "token", "messages": []});
        assert_eq!(AppDescriptor::extract_from_idl(&plain_idl).unwrap(), None);
    }

    #[test]
    fn no_program_sentinels_pass_chain_validation() {
        let b = no_program_build("bosphorus_ui", "metadata.json");
        assert!(validate::build_config(&b).is_ok());
        assert!(is_no_program_build(&b));

        let s = no_commit_source("https://offlinezcash.com/");
        assert!(validate::source_ref(&s).is_ok());
        assert!(is_zero_commit(&s.commit));
    }

    #[test]
    fn h4_ip_literals_only_as_public_canonical_quads() {
        for bad in [
            "https://0177.0.0.1/x",
            "https://0x7f.0.0.1/x",
            "https://127.1/x",
            "https://127.0.1/x",
            "https://2130706433/x",
            "https://100.64.0.1/x",
            "https://169.254.169.254/latest",
            "https://10.0.0.1/",
            "https://192.168.1.96/",
            "https://224.0.0.1/",
            "https://01.2.3.4/",
            "https://a.0x10/",
        ] {
            assert!(!is_safe_https_url(bad), "{bad}");
        }
        for good in ["https://8.8.8.8/x", "https://github.com/o/r", "https://a1.example.com/", "https://x.io:8443/a?b=1"] {
            assert!(is_safe_https_url(good), "{good}");
        }
    }

    #[test]
    fn h2_filenames_are_plain_and_commands_are_quoted() {
        for bad in ["a.lgx;id", "a|b.lgx", "$(id).lgx", "a b.lgx", "-rf.lgx", ".hidden", "a/b.lgx", "a&b.lgx", "a(1).lgx", "x*.lgx", "a\u{202e}.lgx"] {
            assert!(!is_safe_filename(bad), "{bad}");
        }
        for good in ["bosphorus_ui-0.2.0.lgx", "names_ui-0.17.0-darwin-arm64.lgx", "app-1.0.0+build.1.lgx"] {
            assert!(is_safe_filename(good), "{good}");
        }
        assert_eq!(shell_quote("bosphorus_ui-0.2.0.lgx"), "bosphorus_ui-0.2.0.lgx");
        assert_eq!(shell_quote("https://github.com/o/r"), "https://github.com/o/r");
        assert_eq!(shell_quote("https://x.io/a?b=1&c=$(id)"), "'https://x.io/a?b=1&c=$(id)'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote("-n"), "'-n'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn l5_iso_dates_are_real_calendar_days() {
        assert!(is_iso_date("2026-02-28") && is_iso_date("2024-02-29") && is_iso_date("2000-02-29"));
        for bad in ["2026-02-29", "2026-02-31", "2026-04-31", "1900-02-29", "2026-13-01", "2026-00-10"] {
            assert!(!is_iso_date(bad), "{bad}");
        }
    }
}
