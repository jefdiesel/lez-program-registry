//! Unified read model for apps and programs in `lez_program_registry` (PLAN-APP-REGISTRY-v2 §2.4).
//!
//! Apps and programs share one list item type ([`UnifiedEntry`]): an entry simply may or may not
//! have a live on-chain `ProgramHeader` behind it. [`resolve_unified_list`] implements the shared
//! canonical resolution and deduplication rules across every client.

use std::{cmp::Ordering, collections::{BTreeMap, HashMap, HashSet}};

use lezreg_types::{AccountId, Entry};

use crate::{
    app_descriptor::{AppDescriptor, TAG_DELISTED, TAG_IN_TRUST, TAG_UNRELEASED, is_app_id},
    app_verify::{AppVerdict, VerificationResult, normalize_repo_url, parse_lns_author_claim},
    read::{Freshness, Header, Kind},
};

/// Program-side status of a unified entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramStatus {
    /// Synthetic `app_id(module)`: an app with no on-chain LEZ program of its own.
    PureApp,
    /// Real program whose live `ProgramHeader.image_id` matches `entry.image_id`.
    Fresh,
    /// Real program whose live `ProgramHeader.image_id` differs from `entry.image_id`.
    Stale { live: [u8; 32] },
    /// Real (non-synthetic) program ID with no `ProgramHeader` deployed.
    NoProgram,
}

impl ProgramStatus {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PureApp => "pure-app",
            Self::Fresh => "fresh",
            Self::Stale { .. } => "stale",
            Self::NoProgram => "no-program",
        }
    }
}

/// One item in the unified app + program registry list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedEntry {
    pub address: AccountId,
    pub seq: u64,
    pub entry: Entry,
    pub kind: Kind,
    pub header: Option<Header>,
    pub freshness: Freshness,
    /// True when `entry.program == app_id(entry.name)`.
    pub is_pure_app: bool,
    /// Parsed `lezreg-app/1` descriptor (or IDL `metadata.app`), when available.
    pub descriptor: Option<AppDescriptor>,
    /// Normalised bare LNS name from the descriptor or `entry.author_label` (`"lns:<name>"`).
    pub lns_name: Option<String>,
    /// Three-way verification result when evaluated for an app/LNS entry.
    pub verification: Option<VerificationResult>,
    /// Lower-ranked or superseded entries collapsed into this canonical card.
    pub alternatives: Vec<UnifiedEntry>,
}

impl UnifiedEntry {
    /// Constructs a [`UnifiedEntry`] from an on-chain entry and optional off-chain enrichments.
    #[must_use]
    pub fn from_parts(
        address: AccountId,
        seq: u64,
        entry: Entry,
        kind: Kind,
        header: Option<Header>,
        descriptor: Option<AppDescriptor>,
        verification: Option<VerificationResult>,
    ) -> Self {
        let is_pure_app = is_app_id(&entry.program, &entry.name);
        let freshness = Freshness::of(&entry, header.as_ref());
        let lns_name = descriptor
            .as_ref()
            .and_then(|d| d.lns_name.clone())
            .or_else(|| parse_lns_author_claim(&entry.author_label).ok().flatten());
        Self {
            address,
            seq,
            entry,
            kind,
            header,
            freshness,
            is_pure_app,
            descriptor,
            lns_name,
            verification,
            alternatives: Vec::new(),
        }
    }

    /// Display title: descriptor title if present, else on-chain `entry.name`.
    #[must_use]
    pub fn title(&self) -> &str {
        self.descriptor
            .as_ref()
            .map(|d| d.title.as_str())
            .unwrap_or(self.entry.name.as_str())
    }

    /// Program-side status, distinguishing synthetic pure apps from undeployed programs.
    #[must_use]
    pub fn program_status(&self) -> ProgramStatus {
        if self.is_pure_app {
            ProgramStatus::PureApp
        } else {
            match self.freshness {
                Freshness::Fresh => ProgramStatus::Fresh,
                Freshness::Stale { live } => ProgramStatus::Stale { live },
                Freshness::NoProgram => ProgramStatus::NoProgram,
            }
        }
    }

    /// Whether this entry targets a real LEZ program account (not a synthetic `app_id`).
    #[must_use]
    pub const fn has_program(&self) -> bool {
        !self.is_pure_app
    }

    /// Whether this entry was soft-retired via the `"delisted"` tag.
    #[must_use]
    pub fn is_delisted(&self) -> bool {
        self.entry.tags.iter().any(|t| t == TAG_DELISTED)
    }

    /// Whether this entry is marked or verified as held in trust.
    #[must_use]
    pub fn is_in_trust(&self) -> bool {
        self.entry.tags.iter().any(|t| t == TAG_IN_TRUST)
            || self
                .descriptor
                .as_ref()
                .and_then(|d| d.trust.as_ref())
                .is_some_and(|t| t.in_trust)
            || self.verdict() == Some(AppVerdict::ListedHeldInTrust)
    }

    /// Whether this entry ships installable `.lgx` release files or a catalog URL.
    #[must_use]
    pub fn is_installable(&self) -> bool {
        self.descriptor.as_ref().is_some_and(|d| {
            d.release.as_ref().is_some_and(|r| !r.files.is_empty()) || d.catalog.is_some()
        })
    }

    /// Whether this entry is backed by a live `ProgramHeader`, a Deployer registration, or an LNS name.
    #[must_use]
    pub fn is_backed(&self) -> bool {
        self.kind == Kind::Deployer || self.header.is_some() || self.lns_name.is_some()
    }

    /// The app verification verdict, if evaluated.
    #[must_use]
    pub fn verdict(&self) -> Option<AppVerdict> {
        self.verification.as_ref().map(|v| v.verdict)
    }

    /// Whether the entry passed the three-way check (`Verified` or `VerifiedDigest`).
    #[must_use]
    pub fn is_verified(&self) -> bool {
        self.verdict().is_some_and(AppVerdict::is_verified)
    }

    /// Normalised repository URL from the descriptor or `entry.source.repo`.
    #[must_use]
    pub fn normalized_repo(&self) -> Option<String> {
        self.descriptor
            .as_ref()
            .and_then(|d| d.repo.as_deref())
            .and_then(normalize_repo_url)
            .or_else(|| normalize_repo_url(&self.entry.source.repo))
    }

    /// Effective version string used for ranking (descriptor release version, else `entry.version`).
    #[must_use]
    pub fn effective_version(&self) -> &str {
        self.descriptor
            .as_ref()
            .and_then(|d| d.release.as_ref())
            .map(|r| r.version.as_str())
            .unwrap_or(self.entry.version.as_str())
    }
}

/// Options controlling [`resolve_unified_list`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolveOptions {
    /// Include entries carrying the `"delisted"` tag (default `false`).
    pub include_delisted: bool,
    /// Include bare third-party entries with neither an LNS name nor a live program header (default `true`).
    pub include_unbacked: bool,
}

impl Default for ResolveOptions {
    fn default() -> Self {
        Self {
            include_delisted: false,
            include_unbacked: true,
        }
    }
}

/// Filter pills for the single unified registry view (PLAN-APP-REGISTRY-v2 §5.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnifiedFilter {
    All,
    Verified,
    HasProgram,
    Installable,
    Mine(AccountId),
}

/// Compares two version strings (released outranks `"unreleased"`; SemVer compares numerically
/// with stable > pre-release for the same core tuple).
#[must_use]
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let a_unrel = a.is_empty() || a == TAG_UNRELEASED;
    let b_unrel = b.is_empty() || b == TAG_UNRELEASED;
    match (a_unrel, b_unrel) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        (false, false) => {}
    }
    match (parse_semver_key(a), parse_semver_key(b)) {
        (Some(ka), Some(kb)) => ka.cmp(&kb),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

#[derive(PartialEq, Eq)]
struct SemverKey {
    major: u64,
    minor: u64,
    patch: u64,
    /// `None` (stable) sorts greater than `Some(pre)` (pre-release).
    pre: Option<String>,
}

impl Ord for SemverKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemverKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    for (pa, pb) in a.split('.').zip(b.split('.')) {
        let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
            (Ok(na), Ok(nb)) => na.cmp(&nb),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => pa.cmp(pb),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.split('.').count().cmp(&b.split('.').count())
}

fn parse_semver_key(s: &str) -> Option<SemverKey> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let without_build = s.split_once('+').map_or(s, |(r, _)| r);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p.to_owned())),
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemverKey {
        major,
        minor,
        patch,
        pre,
    })
}

/// Ranks two competing entries within the same canonical group; returns `Ordering::Greater` if
/// `a` outranks `b`.
fn rank_entries(a: &UnifiedEntry, b: &UnifiedEntry) -> Ordering {
    // 1. Verified > unverified
    a.is_verified()
        .cmp(&b.is_verified())
        // 2. Full Verified > VerifiedDigest
        .then_with(|| {
            (a.verdict() == Some(AppVerdict::Verified))
                .cmp(&(b.verdict() == Some(AppVerdict::Verified)))
        })
        // 3. Deployer > ThirdParty
        .then_with(|| (a.kind == Kind::Deployer).cmp(&(b.kind == Kind::Deployer)))
        // 4. Newest release version wins
        .then_with(|| compare_versions(a.effective_version(), b.effective_version()))
        // 5. Tie-broken by oldest registered_at (smaller timestamp wins)
        .then_with(|| b.entry.registered_at.cmp(&a.entry.registered_at))
        // 6. Final deterministic tie-breaker: lowest seq
        .then_with(|| b.seq.cmp(&a.seq))
}

fn collapse_group(mut group: Vec<UnifiedEntry>) -> UnifiedEntry {
    group.sort_by(|a, b| rank_entries(b, a));
    let mut winner = group.remove(0);
    winner.alternatives.extend(group);
    winner
}

/// Applies the PLAN-APP-REGISTRY-v2 §2.4 canonical resolution and deduplication rules:
/// 1. Hide `"delisted"` entries by default.
/// 2. Optionally hide unbacked third-party entries.
/// 3. For real programs (`!is_pure_app`), a Deployer entry outranks third-party entries for the
///    same `program` ID.
/// 4. For a `module` (`entry.name`), any `Verified` entry supersedes unverified community /
///    held-in-trust entries for that module; two distinct `Verified` repos stay separate.
/// 5. Multiple unverified listings for the same `(module, normalized_repo)` collapse into one
///    card (newest release version, tie-broken by oldest `registered_at`); different repos stay
///    separate so forks/spoofs never silently impersonate each other.
#[must_use]
pub fn resolve_unified_list(
    items: Vec<UnifiedEntry>,
    opts: &ResolveOptions,
) -> Vec<UnifiedEntry> {
    let filtered: Vec<UnifiedEntry> = items
        .into_iter()
        .filter(|i| opts.include_delisted || !i.is_delisted())
        .filter(|i| opts.include_unbacked || i.is_backed())
        .collect();

    // First pass: collapse multiple entries targeting the same real (non-synthetic) program ID
    // (Deployer always outranks third-party on the same program ID).
    let mut by_real_program: BTreeMap<AccountId, Vec<UnifiedEntry>> = BTreeMap::new();
    let mut pure_apps: Vec<UnifiedEntry> = Vec::new();
    for item in filtered {
        if item.is_pure_app {
            pure_apps.push(item);
        } else {
            by_real_program
                .entry(item.entry.program)
                .or_default()
                .push(item);
        }
    }

    let mut stage1: Vec<UnifiedEntry> = by_real_program
        .into_values()
        .map(collapse_group)
        .collect();
    stage1.extend(pure_apps);

    // Identify modules that have at least one Verified entry.
    let mut verified_modules: HashSet<String> = HashSet::new();
    for item in &stage1 {
        if item.is_verified() {
            verified_modules.insert(item.entry.name.clone());
        }
    }

    // Group by module name to apply §2.4 superseding and repo-based deduplication.
    let mut by_module: HashMap<String, Vec<UnifiedEntry>> = HashMap::new();
    for item in stage1 {
        by_module
            .entry(item.entry.name.clone())
            .or_default()
            .push(item);
    }

    let mut out: Vec<UnifiedEntry> = Vec::new();
    for (module, group) in by_module {
        if verified_modules.contains(&module) {
            let (verified, unverified): (Vec<UnifiedEntry>, Vec<UnifiedEntry>) =
                group.into_iter().partition(UnifiedEntry::is_verified);

            // Two distinct verified repos sharing a module name stay separate (§2.4 rule 4).
            let mut verified_by_repo: BTreeMap<Option<String>, Vec<UnifiedEntry>> = BTreeMap::new();
            for v in verified {
                verified_by_repo
                    .entry(v.normalized_repo())
                    .or_default()
                    .push(v);
            }
            let mut winners: Vec<UnifiedEntry> = verified_by_repo
                .into_values()
                .map(collapse_group)
                .collect();
            winners.sort_by(|a, b| rank_entries(b, a));

            // Attach superseded unverified app entries to the matching verified winner.
            // Keep unrelated deployed real programs (different repo, non-pure-app, non-in-trust) visible.
            for u in unverified {
                let u_repo = u.normalized_repo();
                let same_repo_idx = u_repo
                    .as_ref()
                    .and_then(|r| winners.iter().position(|w| w.normalized_repo().as_deref() == Some(r.as_str())));
                if let Some(idx) = same_repo_idx {
                    winners[idx].alternatives.push(u);
                } else if u.is_pure_app || u.is_in_trust() || u.kind != Kind::Deployer {
                    winners[0].alternatives.push(u);
                } else {
                    out.push(u);
                }
            }
            out.extend(winners);
        } else {
            // No verified entry for this module: collapse same normalized repo, keep different repos separate.
            let mut by_repo: BTreeMap<String, Vec<UnifiedEntry>> = BTreeMap::new();
            let mut no_repo: BTreeMap<AccountId, Vec<UnifiedEntry>> = BTreeMap::new();
            for item in group {
                if let Some(repo) = item.normalized_repo() {
                    by_repo.entry(repo).or_default().push(item);
                } else {
                    no_repo.entry(item.entry.program).or_default().push(item);
                }
            }
            for repo_group in by_repo.into_values() {
                out.push(collapse_group(repo_group));
            }
            for bare_group in no_repo.into_values() {
                out.push(collapse_group(bare_group));
            }
        }
    }

    // Newest seq first (global registry order), deterministic tie-break on address.
    out.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| a.address.cmp(&b.address)));
    out
}

/// Filters a resolved unified list according to one of the standard UI filter pills.
#[must_use]
pub fn filter_unified_list<'a>(
    items: &'a [UnifiedEntry],
    filter: &UnifiedFilter,
) -> Vec<&'a UnifiedEntry> {
    items
        .iter()
        .filter(|i| match filter {
            UnifiedFilter::All => true,
            UnifiedFilter::Verified => i.is_verified(),
            UnifiedFilter::HasProgram => i.has_program(),
            UnifiedFilter::Installable => i.is_installable(),
            UnifiedFilter::Mine(me) => i.entry.author == *me || i.entry.registrant == *me,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_descriptor::{app_id, no_program_build},
        app_verify::{AppVerdict, LegOutcome, VerificationResult},
    };
    use lezreg_types::{ContentRef, SourceRef};

    fn make_entry(
        program: AccountId,
        author: AccountId,
        kind: u8,
        name: &str,
        version: &str,
        repo: &str,
        tags: &[&str],
        author_label: &str,
        registered_at: u64,
    ) -> Entry {
        Entry {
            schema: 1,
            kind,
            flags: 0,
            program,
            author,
            registrant: author,
            name: name.into(),
            version: version.into(),
            author_label: author_label.into(),
            description: "desc".into(),
            tags: tags.iter().map(|s| (*s).to_owned()).collect(),
            idl: ContentRef {
                cid: vec![1, 0x55, 0x12, 0x20, 0, 1],
                sha256: [1; 32],
                size: 100,
                peer_hint: None,
            },
            source: SourceRef {
                repo: repo.into(),
                commit: vec![0xaa; 20],
                docker_root: ".".into(),
                archive: None,
            },
            build: no_program_build(name, "metadata.json"),
            image_id: [0; 32],
            registered_at,
            updated_at: registered_at,
            revision: 1,
        }
    }

    fn ver(verdict: AppVerdict, pub_name: Option<&str>) -> VerificationResult {
        VerificationResult {
            verdict,
            failed_check: None,
            failed_leg: None,
            leg1: LegOutcome::Passed,
            leg2: LegOutcome::Passed,
            leg3: LegOutcome::Passed,
            reason: "ok".into(),
            publisher: pub_name.map(str::to_owned),
            forwarded_from: None,
            version: Some("0.2.0".into()),
            unchecked_siblings: Vec::new(),
        }
    }

    #[test]
    fn delisted_entries_are_hidden_by_default() {
        let p = app_id("bosphorus_ui").unwrap();
        let e = make_entry(p, AccountId([1; 32]), 1, "bosphorus_ui", "0.2.0", "https://github.com/a/b", &["app", "delisted"], "lns:bosphorus", 10);
        let item = UnifiedEntry::from_parts(AccountId([9; 32]), 1, e, Kind::ThirdParty { publisher: AccountId([1; 32]) }, None, None, None);

        assert!(resolve_unified_list(vec![item.clone()], &ResolveOptions::default()).is_empty());
        assert_eq!(
            resolve_unified_list(vec![item], &ResolveOptions { include_delisted: true, include_unbacked: true }).len(),
            1
        );
    }

    #[test]
    fn verified_supersedes_held_in_trust_and_community_entries() {
        let p = app_id("bosphorus_ui").unwrap();
        let trustee = AccountId([1; 32]);
        let dev = AccountId([2; 32]);
        let e_trust = make_entry(p, trustee, 1, "bosphorus_ui", "0.2.0", "https://github.com/merkle-groot/bosphorus", &["app", "in-trust"], "lns:bosphorus", 100);
        let e_dev = make_entry(p, dev, 1, "bosphorus_ui", "0.2.0", "https://github.com/merkle-groot/bosphorus", &["app"], "lns:bosphorus", 200);

        let u_trust = UnifiedEntry::from_parts(
            AccountId([11; 32]),
            1,
            e_trust,
            Kind::ThirdParty { publisher: trustee },
            None,
            None,
            Some(ver(AppVerdict::ListedHeldInTrust, None)),
        );
        let u_dev = UnifiedEntry::from_parts(
            AccountId([12; 32]),
            2,
            e_dev,
            Kind::ThirdParty { publisher: dev },
            None,
            None,
            Some(ver(AppVerdict::Verified, Some("bosphorus"))),
        );

        let resolved = resolve_unified_list(vec![u_trust, u_dev], &ResolveOptions::default());
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].entry.author, dev);
        assert_eq!(resolved[0].alternatives.len(), 1);
        assert_eq!(resolved[0].alternatives[0].entry.author, trustee);
    }

    #[test]
    fn multiple_unverified_same_repo_collapse_by_version_then_oldest() {
        let p = app_id("bosphorus_ui").unwrap();
        let a = AccountId([1; 32]);
        let b = AccountId([2; 32]);
        let c = AccountId([3; 32]);
        let repo = "https://github.com/merkle-groot/bosphorus";
        // Newer version beats older version; same version tie-broken by oldest registered_at.
        let i1 = UnifiedEntry::from_parts(
            AccountId([11; 32]),
            1,
            make_entry(p, a, 1, "bosphorus_ui", "0.1.0", repo, &["app"], "lns:a", 10),
            Kind::ThirdParty { publisher: a },
            None,
            None,
            Some(ver(AppVerdict::Listed, None)),
        );
        let i2 = UnifiedEntry::from_parts(
            AccountId([12; 32]),
            2,
            make_entry(p, b, 1, "bosphorus_ui", "0.2.0", "https://GitHub.com/merkle-groot/Bosphorus.git", &["app"], "lns:b", 50),
            Kind::ThirdParty { publisher: b },
            None,
            None,
            Some(ver(AppVerdict::Listed, None)),
        );
        let i3 = UnifiedEntry::from_parts(
            AccountId([13; 32]),
            3,
            make_entry(p, c, 1, "bosphorus_ui", "0.2.0", repo, &["app"], "lns:c", 30),
            Kind::ThirdParty { publisher: c },
            None,
            None,
            Some(ver(AppVerdict::Listed, None)),
        );

        let resolved = resolve_unified_list(vec![i1, i2, i3], &ResolveOptions::default());
        assert_eq!(resolved.len(), 1);
        // c has version 0.2.0 and earlier registered_at (30 < 50).
        assert_eq!(resolved[0].entry.author, c);
        assert_eq!(resolved[0].alternatives.len(), 2);
    }

    #[test]
    fn different_repos_and_two_verified_repos_stay_separate() {
        let p = app_id("chat_ui").unwrap();
        let a = AccountId([1; 32]);
        let b = AccountId([2; 32]);
        let fork1 = UnifiedEntry::from_parts(
            AccountId([21; 32]),
            1,
            make_entry(p, a, 1, "chat_ui", "1.0.0", "https://github.com/alice/chat", &["app"], "lns:alice", 10),
            Kind::ThirdParty { publisher: a },
            None,
            None,
            Some(ver(AppVerdict::Listed, None)),
        );
        let fork2 = UnifiedEntry::from_parts(
            AccountId([22; 32]),
            2,
            make_entry(p, b, 1, "chat_ui", "1.0.0", "https://github.com/bob/chat", &["app"], "lns:bob", 20),
            Kind::ThirdParty { publisher: b },
            None,
            None,
            Some(ver(AppVerdict::Listed, None)),
        );
        assert_eq!(resolve_unified_list(vec![fork1.clone(), fork2.clone()], &ResolveOptions::default()).len(), 2);

        let mut v1 = fork1;
        v1.verification = Some(ver(AppVerdict::Verified, Some("alice")));
        let mut v2 = fork2;
        v2.verification = Some(ver(AppVerdict::Verified, Some("bob")));
        assert_eq!(resolve_unified_list(vec![v1, v2], &ResolveOptions::default()).len(), 2);
    }

    #[test]
    fn deployer_outranks_third_party_for_real_program() {
        let prog = AccountId([7; 32]);
        let dep_auth = AccountId([8; 32]);
        let tp_auth = AccountId([9; 32]);
        let hdr = Header { image_id: [0; 32], first_segment: AccountId([5; 32]), immutable: false };

        let dep = UnifiedEntry::from_parts(
            prog,
            1,
            make_entry(prog, dep_auth, 0, "token", "1.0.0", "https://github.com/acme/token", &[], "Acme", 10),
            Kind::Deployer,
            Some(hdr),
            None,
            None,
        );
        let tp = UnifiedEntry::from_parts(
            AccountId([77; 32]),
            2,
            make_entry(prog, tp_auth, 1, "token", "2.0.0", "https://github.com/other/token", &[], "Other", 20),
            Kind::ThirdParty { publisher: tp_auth },
            Some(hdr),
            None,
            None,
        );

        let resolved = resolve_unified_list(vec![tp, dep], &ResolveOptions::default());
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].kind, Kind::Deployer);
        assert_eq!(resolved[0].program_status(), ProgramStatus::Fresh);
        assert_eq!(resolved[0].alternatives.len(), 1);
    }
}
