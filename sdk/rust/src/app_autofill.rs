//! Pure auto-fill builder for unified app + program entries (PLAN-APP-REGISTRY-v2 §5.1).
//!
//! Takes already-fetched repository metadata (`metadata.json`) and release information in,
//! and produces a validated `lezreg-app/1` descriptor draft, canonical bytes + `ContentRef`,
//! and an on-chain [`EntryDraft`] verified against `lezreg_types::validate::entry_fields`.
//! Zero network or filesystem calls.

use lezreg_types::{
    AccountId, BuildConfig, ContentRef, SourceRef,
    pda::addr,
    validate,
};

use crate::{
    app_descriptor::{
        AppDescriptor, DescriptorRelease, DescriptorReleaseFile, DescriptorTrust,
        NO_PROGRAM_COMMIT, NO_PROGRAM_IMAGE_ID, PreparedDescriptor, TAG_APP, TAG_IN_TRUST,
        TAG_UNRELEASED, app_id, clean_inline_text, is_entry_module_name, is_safe_https_url,
        no_program_build,
    },
    app_verify::RepoMetadata,
    error::{Error, Result},
    lns,
};

/// One release `.lgx` file fed into [`autofill_app`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutofillReleaseFile {
    pub file: String,
    pub module: Option<String>,
    pub sha256: [u8; 32],
    pub root: [u8; 32],
    pub manifest: Option<[u8; 32]>,
    pub cid: Option<String>,
    /// Variant directories inside the `.lgx` (e.g. `darwin-arm64`, `linux-amd64`).
    pub variants: Vec<String>,
}

/// Release information fed into [`autofill_app`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutofillReleaseInput {
    pub version: String,
    pub page: Option<String>,
    pub is_prerelease: bool,
    pub files: Vec<AutofillReleaseFile>,
}

/// Pure input to [`autofill_app`]: pre-fetched repo metadata, release info, and optional overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoInspectInput {
    pub repo_url: Option<String>,
    /// 20-byte SHA-1 or 32-byte SHA-256 commit; if `None` with `repo_url`, uses the zero sentinel.
    pub commit: Option<Vec<u8>>,
    /// Raw text of the repository's `metadata.json`, if present.
    pub metadata_json: Option<String>,
    /// Relative path to `metadata.json` (defaults to `"metadata.json"`).
    pub metadata_path: Option<String>,
    pub module_override: Option<String>,
    pub title_override: Option<String>,
    pub description_override: Option<String>,
    pub developer_override: Option<String>,
    pub lns_name_override: Option<String>,
    pub catalog_url: Option<String>,
    pub platforms_override: Option<String>,
    pub needs_override: Option<Vec<String>>,
    pub note: Option<String>,
    pub listed: Option<String>,
    /// On-chain LEZ programs this app calls.
    pub programs: Vec<AccountId>,
    /// Optional deployed LEZ program ID owned by this project (`None` → pure app via `app_id`).
    pub program_id: Option<AccountId>,
    pub trust: Option<DescriptorTrust>,
    pub release: Option<AutofillReleaseInput>,
    pub extra_tags: Vec<String>,
}

/// Ready-to-register on-chain `Entry` fields, validated against `lezreg_types::validate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryDraft {
    pub program: AccountId,
    pub name: String,
    pub version: String,
    pub author_label: String,
    pub description: String,
    pub tags: Vec<String>,
    pub idl: ContentRef,
    pub source: SourceRef,
    pub build: BuildConfig,
    pub image_id: [u8; 32],
}

/// Output of [`autofill_app`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutofillDraft {
    pub descriptor: AppDescriptor,
    pub prepared: PreparedDescriptor,
    pub entry: EntryDraft,
    pub is_pure_app: bool,
    pub suggested_lns_name: String,
    /// Copyable JSON snippet to place in the repo's `metadata.json`.
    pub metadata_author_snippet: String,
    /// Non-blocking callouts for the user (missing `lns:` author, pre-release, zero commit, etc.).
    pub warnings: Vec<String>,
}

/// Suggests a valid normalised LNS name from a Basecamp module name
/// (e.g. `bosphorus_ui` → `bosphorus`, `dhun_commons` → `dhun-commons`).
#[must_use]
pub fn suggest_lns_name(module: &str) -> String {
    let base = module
        .strip_suffix("_ui")
        .or_else(|| module.strip_suffix("-ui"))
        .filter(|s| !s.is_empty())
        .unwrap_or(module);
    let mut out = String::new();
    let mut prev_dash = false;
    for b in base.bytes() {
        let c = b.to_ascii_lowercase() as char;
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 32 {
        out.truncate(32);
        while out.ends_with('-') {
            out.pop();
        }
    }
    if lns::parse_name(&out).is_ok() {
        out
    } else {
        "app".into()
    }
}

/// Turns a module name into a human-friendly title
/// (`bosphorus_ui` → `"Bosphorus"`, `dhun_commons` → `"Dhun Commons"`).
#[must_use]
pub fn prettify_title(module: &str) -> String {
    let base = module
        .strip_suffix("_ui")
        .or_else(|| module.strip_suffix("-ui"))
        .filter(|s| !s.is_empty())
        .unwrap_or(module);
    base.split(['_', '-', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Derives a readable platforms summary from `.lgx` variant directory names.
#[must_use]
pub fn format_platforms(variants: &[String]) -> Option<String> {
    let mut labels: Vec<String> = Vec::new();
    for v in variants {
        let lower = v.to_ascii_lowercase();
        let label = match lower.as_str() {
            "darwin-arm64" | "darwin-aarch64" | "macos-arm64" => "macOS (Apple Silicon)".to_owned(),
            "darwin-amd64" | "darwin-x86_64" | "macos-x86_64" => "macOS (Intel)".to_owned(),
            "linux-amd64" | "linux-x86_64" => "Linux x86_64".to_owned(),
            "linux-arm64" | "linux-aarch64" => "Linux ARM64".to_owned(),
            "windows-amd64" | "windows-x86_64" => "Windows x86_64".to_owned(),
            other if !other.is_empty() => clean_inline_text(other),
            _ => continue,
        };
        if !label.is_empty() && !labels.contains(&label) {
            labels.push(label);
        }
    }
    if labels.is_empty() {
        None
    } else {
        Some(labels.join(", "))
    }
}

/// Extracts `<owner>` from a forge URL (`https://github.com/<owner>/<repo>`), or falls back to host.
fn developer_from_repo_url(url: &str) -> Option<String> {
    if !is_safe_https_url(url) {
        return None;
    }
    let rest = &url["https://".len()..];
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, p),
        None => (rest, ""),
    };
    let mut segs = path.split('/').filter(|s| !s.is_empty());
    if let Some(owner) = segs.next() {
        if segs.next().is_some() {
            return Some(owner.to_owned());
        }
    }
    Some(host.to_ascii_lowercase())
}

/// Normalises a release tag/version like `"v0.2.0"` or `"basecamp-v0.2.0"` to `"0.2.0"` when possible.
fn clean_version(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('v') {
        if rest.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return rest.to_owned();
        }
    }
    if let Some((_, tail)) = trimmed.rsplit_once("-v") {
        if tail.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return tail.to_owned();
        }
    }
    trimmed.to_owned()
}

/// Computes the deterministic registry entry address before submitting any transaction:
/// `target_program` for a deployer entry, or `pda["lezreg/v1/tp", target_program, publisher]`
/// for a third-party entry.
#[must_use]
pub fn deterministic_entry_address(
    registry: &AccountId,
    target_program: &AccountId,
    publisher: &AccountId,
    is_deployer: bool,
) -> AccountId {
    if is_deployer {
        *target_program
    } else {
        addr::third_party_entry(registry, target_program, publisher)
    }
}

/// Pure auto-fill from pre-fetched repo metadata + release info into a validated descriptor draft
/// and on-chain `EntryDraft`.
pub fn autofill_app(input: &RepoInspectInput) -> Result<AutofillDraft> {
    let mut warnings = Vec::new();
    let meta = match &input.metadata_json {
        Some(raw) => Some(RepoMetadata::parse(raw)?),
        None => None,
    };

    let module = input
        .module_override
        .clone()
        .or_else(|| meta.as_ref().map(|m| m.name.clone()))
        .ok_or_else(|| {
            Error::Invalid(
                "could not determine module name: provide metadata.json or module_override".into(),
            )
        })?;
    if !is_entry_module_name(&module) {
        return Err(Error::Invalid(format!(
            "module name \"{}\" is invalid for an on-chain registry entry",
            crate::text::shown(&module)
        )));
    }

    let title = input
        .title_override
        .clone()
        .or_else(|| meta.as_ref().and_then(|m| m.title.clone()))
        .map(|s| clean_inline_text(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| prettify_title(&module));

    let description = input
        .description_override
        .clone()
        .or_else(|| meta.as_ref().and_then(|m| m.description.clone()))
        .map(|s| clean_inline_text(&s))
        .unwrap_or_default();

    let meta_lns = meta
        .as_ref()
        .and_then(|m| m.lns_author_claim().ok().flatten());

    let lns_name = match &input.lns_name_override {
        Some(raw) if raw.trim().is_empty() => None,
        Some(raw) => Some(
            lns::parse_name(raw)
                .map_err(|e| Error::Invalid(format!("lns_name_override: {e}")))?,
        ),
        None => meta_lns.clone().or_else(|| Some(suggest_lns_name(&module))),
    };
    let suggested_lns_name = lns_name
        .clone()
        .unwrap_or_else(|| suggest_lns_name(&module));
    let metadata_author_snippet = format!(r#""author": "lns:{suggested_lns_name}""#);

    if meta_lns.as_deref() != Some(suggested_lns_name.as_str()) {
        warnings.push(format!(
            "metadata.json does not yet declare {metadata_author_snippet}; entry will appear as Listed until added"
        ));
    }

    let developer = input
        .developer_override
        .clone()
        .or_else(|| {
            meta.as_ref()
                .and_then(|m| m.author.clone())
                .filter(|a| !a.to_ascii_lowercase().starts_with("lns:"))
        })
        .or_else(|| {
            input
                .repo_url
                .as_deref()
                .and_then(developer_from_repo_url)
        })
        .map(|s| clean_inline_text(&s))
        .filter(|s| !s.is_empty());

    let needs: Vec<String> = input
        .needs_override
        .clone()
        .or_else(|| meta.as_ref().map(|m| m.dependencies.clone()))
        .unwrap_or_default()
        .into_iter()
        .map(|s| clean_inline_text(&s))
        .filter(|s| !s.is_empty())
        .collect();

    let mut all_variants = Vec::new();
    let release = match &input.release {
        None => {
            warnings.push("No release yet; entry will be tagged \"unreleased\"".into());
            None
        }
        Some(rel) => {
            if rel.is_prerelease {
                warnings.push("Marked as a pre-release by its repository".into());
            }
            let version = clean_version(&rel.version);
            let files: Vec<DescriptorReleaseFile> = rel
                .files
                .iter()
                .map(|f| {
                    all_variants.extend(f.variants.iter().cloned());
                    DescriptorReleaseFile {
                        file: f.file.clone(),
                        module: f.module.clone(),
                        sha256: f.sha256,
                        root: f.root,
                        manifest: f.manifest,
                        cid: f.cid.clone(),
                    }
                })
                .collect();
            Some(DescriptorRelease {
                version,
                page: rel.page.clone(),
                files,
            })
        }
    };

    let platforms = input
        .platforms_override
        .clone()
        .map(|s| clean_inline_text(&s))
        .filter(|s| !s.is_empty())
        .or_else(|| format_platforms(&all_variants));

    let note = input
        .note
        .as_deref()
        .map(clean_inline_text)
        .filter(|s| !s.is_empty());

    let descriptor = AppDescriptor {
        module: module.clone(),
        title,
        description: description.clone(),
        developer,
        repo: input.repo_url.clone(),
        lns_name: lns_name.clone(),
        catalog: input.catalog_url.clone(),
        platforms,
        needs,
        programs: input.programs.clone(),
        release: release.clone(),
        note,
        listed: input.listed.clone(),
        trust: input.trust.clone(),
    };

    let prepared = descriptor.prepare()?;
    let idl = descriptor.raw_content_ref()?;

    let (target_program, is_pure_app) = match input.program_id {
        Some(id) => (id, false),
        None => (app_id(&module)?, true),
    };

    let entry_version = release
        .as_ref()
        .map(|r| r.version.clone())
        .unwrap_or_else(|| TAG_UNRELEASED.to_owned());

    let author_label = lns_name
        .as_deref()
        .map(|n| format!("lns:{n}"))
        .unwrap_or_default();

    let mut tags: Vec<String> = vec![TAG_APP.to_owned()];
    if input.trust.as_ref().is_some_and(|t| t.in_trust) {
        tags.push(TAG_IN_TRUST.to_owned());
    }
    if release.is_none() {
        tags.push(TAG_UNRELEASED.to_owned());
    }
    for extra in &input.extra_tags {
        let t = extra.trim().to_ascii_lowercase();
        if tags.len() < lezreg_types::limits::TAGS
            && !t.is_empty()
            && !tags.contains(&t)
            && validate::tags(std::slice::from_ref(&t)).is_ok()
        {
            tags.push(t);
        }
    }

    let source = match &input.repo_url {
        Some(repo) => {
            let commit = match &input.commit {
                Some(c) if matches!(c.len(), 20 | 32) => c.clone(),
                Some(c) => {
                    return Err(Error::Invalid(format!(
                        "commit must be 20 or 32 bytes (got {})",
                        c.len()
                    )));
                }
                None => {
                    warnings.push(
                        "No git commit supplied; using 20-byte zero sentinel commit".into(),
                    );
                    NO_PROGRAM_COMMIT.to_vec()
                }
            };
            SourceRef {
                repo: repo.clone(),
                commit,
                docker_root: ".".into(),
                archive: None,
            }
        }
        None => SourceRef {
            repo: String::new(),
            commit: Vec::new(),
            docker_root: ".".into(),
            archive: Some(idl.clone()),
        },
    };

    let manifest_path = input
        .metadata_path
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("metadata.json");
    let build = no_program_build(&module, manifest_path);

    let entry = EntryDraft {
        program: target_program,
        name: module,
        version: entry_version,
        author_label,
        description,
        tags,
        idl,
        source,
        build,
        image_id: NO_PROGRAM_IMAGE_ID,
    };

    validate::entry_fields(
        &entry.name,
        &entry.version,
        &entry.author_label,
        &entry.description,
        &entry.tags,
        &entry.idl,
        &entry.source,
        &entry.build,
    )
    .map_err(|m| Error::Invalid(format!("auto-filled entry failed on-chain validation: {m}")))?;

    Ok(AutofillDraft {
        descriptor,
        prepared,
        entry,
        is_pure_app,
        suggested_lns_name,
        metadata_author_snippet,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggest_lns_and_prettify_title() {
        assert_eq!(suggest_lns_name("bosphorus_ui"), "bosphorus");
        assert_eq!(suggest_lns_name("dhun_commons"), "dhun-commons");
        assert_eq!(suggest_lns_name("manifesto_ui"), "manifesto");
        assert_eq!(prettify_title("bosphorus_ui"), "Bosphorus");
        assert_eq!(prettify_title("dhun_commons"), "Dhun Commons");
        assert_eq!(prettify_title("offline_zcash"), "Offline Zcash");
        assert_eq!(
            format_platforms(&["darwin-arm64".into(), "linux-amd64".into(), "darwin-arm64".into()]),
            Some("macOS (Apple Silicon), Linux x86_64".into())
        );
    }

    #[test]
    fn autofill_from_repo_metadata_and_release() {
        let draft = autofill_app(&RepoInspectInput {
            repo_url: Some("https://github.com/merkle-groot/bosphorus".into()),
            commit: Some(vec![0xab; 20]),
            metadata_json: Some(
                r#"{"name":"bosphorus_ui","version":"0.2.0","description":"Private wallet and lending.","dependencies":["bosphorus"]}"#
                    .into(),
            ),
            listed: Some("2026-11-26".into()),
            release: Some(AutofillReleaseInput {
                version: "basecamp-v0.2.0".into(),
                page: Some(
                    "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0".into(),
                ),
                is_prerelease: true,
                files: vec![AutofillReleaseFile {
                    file: "bosphorus_ui-0.2.0.lgx".into(),
                    module: Some("bosphorus_ui".into()),
                    sha256: [0x46; 32],
                    root: [0xb5; 32],
                    manifest: None,
                    cid: None,
                    variants: vec!["darwin-arm64".into()],
                }],
            }),
            ..Default::default()
        })
        .unwrap();

        assert!(draft.is_pure_app);
        assert_eq!(draft.entry.program, app_id("bosphorus_ui").unwrap());
        assert_eq!(draft.descriptor.title, "Bosphorus");
        assert_eq!(draft.descriptor.developer.as_deref(), Some("merkle-groot"));
        assert_eq!(draft.descriptor.lns_name.as_deref(), Some("bosphorus"));
        assert_eq!(
            draft.descriptor.platforms.as_deref(),
            Some("macOS (Apple Silicon)")
        );
        assert_eq!(draft.entry.version, "0.2.0");
        assert_eq!(draft.entry.author_label, "lns:bosphorus");
        assert_eq!(draft.entry.tags, vec!["app"]);
        assert!(draft.warnings.iter().any(|w| w.contains(r#""author": "lns:bosphorus""#)));
        assert!(draft.warnings.iter().any(|w| w.contains("pre-release")));
    }

    #[test]
    fn autofill_handles_unreleased_and_website_only_apps() {
        let draft = autofill_app(&RepoInspectInput {
            repo_url: Some("https://offlinezcash.com/".into()),
            module_override: Some("offline_zcash".into()),
            title_override: Some("Offline Zcash".into()),
            description_override: Some("Private mesh Zcash wallet.".into()),
            lns_name_override: Some("offlinezcash".into()),
            trust: Some(DescriptorTrust {
                in_trust: true,
                holder: Some("Directory Trust Account".into()),
                claim_repo: Some("https://offlinezcash.com/".into()),
            }),
            ..Default::default()
        })
        .unwrap();

        assert_eq!(draft.entry.version, "unreleased");
        assert_eq!(draft.entry.tags, vec!["app", "in-trust", "unreleased"]);
        assert_eq!(draft.entry.source.commit, vec![0u8; 20]);
    }
}
