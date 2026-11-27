//! Unified read model for apps and programs in `lez_program_registry` (PLAN-APP-REGISTRY-v2 §2.4).
//!
//! Apps and programs share one list item type ([`UnifiedEntry`]): an entry simply may or may not
//! have a live on-chain `ProgramHeader` behind it. [`resolve_unified_list`] implements the shared
//! canonical resolution rules across every client.
//!
//! No entry can hide or replace another. Anyone can register an entry that copies another app's
//! module, title, LNS name, repository and any version number, so none of those is a key two
//! entries may be merged on. The one merge: a real program's Deployer entry (written with the
//! program's own key, so nobody else can) carries the third-party entries about that same
//! program as attributed alternatives. Every other entry is its own card, and cards that share a
//! module name say how many others do ([`UnifiedEntry::same_module_listings`]).

use std::{cmp::Ordering, collections::{BTreeMap, HashMap}};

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
    /// Third-party entries about the same real program, under its Deployer entry (attributed
    /// by their own address and author); empty for every other card.
    pub alternatives: Vec<UnifiedEntry>,
    /// How many other cards in the resolved list use the same module name (look-alikes, forks
    /// or copies): a UI says so on the card. Set by [`resolve_unified_list`].
    pub same_module_listings: usize,
    /// Why a descriptor was not used (it names another module than the entry), if one was.
    pub descriptor_rejected: Option<String>,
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
        // A descriptor speaks for the entry's own module only.
        let (descriptor, descriptor_rejected) = match descriptor {
            Some(d) if d.module != entry.name => (
                None,
                Some(format!(
                    "the descriptor names module \"{}\", not the entry's \"{}\"",
                    crate::text::shown(&d.module),
                    crate::text::shown(&entry.name)
                )),
            ),
            other => (other, None),
        };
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
            same_module_listings: 0,
            descriptor_rejected,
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

    /// Whether this entry is held in trust: only when the name's own `trust` record names this
    /// entry (a bound `ListedHeldInTrust` verdict). The entry's own `in-trust` tag or descriptor
    /// is its claim, never the badge (see [`Self::claims_in_trust`]).
    #[must_use]
    pub fn is_in_trust(&self) -> bool {
        self.verification.as_ref().is_some_and(|v| {
                v.verdict == AppVerdict::ListedHeldInTrust
                    && v.binding.as_ref().is_some_and(|b| b.matches(&self.address, &self.entry))
            })
    }

    /// Whether the entry says of itself that it is held in trust (its tag or descriptor).
    #[must_use]
    pub fn claims_in_trust(&self) -> bool {
        self.entry.tags.iter().any(|t| t == TAG_IN_TRUST)
            || self.descriptor.as_ref().and_then(|d| d.trust.as_ref()).is_some_and(|t| t.in_trust)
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

    /// The app verification verdict, if evaluated. A verified verdict about another entry (or
    /// about none) reads as `Unchecked` here: it never shows on this card.
    #[must_use]
    pub fn verdict(&self) -> Option<AppVerdict> {
        self.verification.as_ref().map(|v| {
            if v.verdict.is_verified() && !self.is_verified() {
                AppVerdict::Unchecked
            } else {
                v.verdict
            }
        })
    }

    /// Whether the entry passed the three-way check (`Verified` or `VerifiedDigest`) in a
    /// verdict bound to exactly this entry, module and descriptor hash.
    #[must_use]
    pub fn is_verified(&self) -> bool {
        // A card whose descriptor was refused (another module), or an app with no descriptor
        // to show what is installed, never shows a verdict as verified (N1).
        let descriptor_ok = self.descriptor_rejected.is_none() && (!self.is_pure_app || self.descriptor.is_some());
        descriptor_ok
            && self
                .verification
                .as_ref()
                .is_some_and(|v| v.is_verified_for(&self.address, &self.entry))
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

/// Applies the PLAN-APP-REGISTRY-v2 §2.4 resolution rules, with no entry able to hide another:
/// 1. Hide `"delisted"` entries by default (an entry delists only itself).
/// 2. Optionally hide unbacked third-party entries.
/// 3. A real program's Deployer entry carries the third-party entries for the same program id
///    as `alternatives`; without a Deployer entry each stays its own card.
/// 4. Every other entry (every pure app among them) is its own card, whatever its module, title,
///    repository, version or verdict; `same_module_listings` counts the others sharing a module.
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

    let mut by_real_program: BTreeMap<AccountId, Vec<UnifiedEntry>> = BTreeMap::new();
    let mut out: Vec<UnifiedEntry> = Vec::new();
    for item in filtered {
        if item.is_pure_app {
            out.push(item);
        } else {
            by_real_program.entry(item.entry.program).or_default().push(item);
        }
    }
    for (_, mut group) in by_real_program {
        // Only the program's own key writes its Deployer entry (one per program).
        match group.iter().position(|i| i.kind == Kind::Deployer) {
            Some(idx) => {
                let mut dep = group.remove(idx);
                group.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| a.address.cmp(&b.address)));
                dep.alternatives.extend(group);
                out.push(dep);
            }
            None => out.extend(group),
        }
    }

    let mut per_module: HashMap<String, usize> = HashMap::new();
    for item in &out {
        *per_module.entry(item.entry.name.clone()).or_default() += 1;
    }
    for item in &mut out {
        item.same_module_listings = per_module.get(&item.entry.name).copied().unwrap_or(1).saturating_sub(1);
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
        app_descriptor::{AppDescriptor, app_id, no_program_build},
        app_verify::{AppVerdict, LegOutcome, VerificationResult, VerifyBinding},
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
            binding: None,
        }
    }

    /// A unified entry whose verdict is bound to itself.
    fn bound(address: AccountId, seq: u64, e: Entry, kind: Kind, v: VerificationResult) -> UnifiedEntry {
        let mut v = v;
        v.binding = Some(VerifyBinding::of_entry(address, &e));
        UnifiedEntry::from_parts(address, seq, e, kind, None, None, Some(v))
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
    fn c2_a_verified_entry_never_hides_another_app() {
        let p = app_id("bosphorus_ui").unwrap();
        let trustee = AccountId([1; 32]);
        let dev = AccountId([2; 32]);
        let attacker = AccountId([3; 32]);
        let e_trust = make_entry(p, trustee, 1, "bosphorus_ui", "0.2.0", "https://github.com/merkle-groot/bosphorus", &["app", "in-trust"], "lns:bosphorus", 100);
        let e_dev = make_entry(p, dev, 1, "bosphorus_ui", "0.2.0", "https://github.com/merkle-groot/bosphorus", &["app"], "lns:bosphorus", 200);
        // A self-verified look-alike from another repository and name.
        let e_evil = make_entry(p, attacker, 1, "bosphorus_ui", "9.9.9", "https://github.com/attacker/bosphorus", &["app"], "lns:b0sphorus", 300);

        let u_trust = bound(AccountId([11; 32]), 1, e_trust, Kind::ThirdParty { publisher: trustee }, ver(AppVerdict::ListedHeldInTrust, None));
        let u_dev = bound(AccountId([12; 32]), 2, e_dev, Kind::ThirdParty { publisher: dev }, ver(AppVerdict::Verified, Some("bosphorus")));
        let u_evil = bound(AccountId([13; 32]), 3, e_evil, Kind::ThirdParty { publisher: attacker }, ver(AppVerdict::Verified, Some("b0sphorus")));

        let resolved = resolve_unified_list(vec![u_trust, u_dev, u_evil], &ResolveOptions::default());
        assert_eq!(resolved.len(), 3, "every entry keeps its own card");
        assert!(resolved.iter().all(|u| u.alternatives.is_empty()));
        assert!(resolved.iter().all(|u| u.same_module_listings == 2), "each card says two others share the module");
        let authors: Vec<AccountId> = resolved.iter().map(|u| u.entry.author).collect();
        assert!(authors.contains(&trustee) && authors.contains(&dev) && authors.contains(&attacker));
    }

    #[test]
    fn c1_a_copied_entry_does_not_inherit_another_entrys_verdict() {
        let p = app_id("bosphorus_ui").unwrap();
        let dev = AccountId([2; 32]);
        let attacker = AccountId([3; 32]);
        let repo = "https://github.com/merkle-groot/bosphorus";
        let e_dev = make_entry(p, dev, 1, "bosphorus_ui", "0.2.0", repo, &["app"], "lns:bosphorus", 200);
        let e_copy = make_entry(p, attacker, 1, "bosphorus_ui", "99.0.0", repo, &["app"], "lns:bosphorus", 300);
        let real_addr = AccountId([12; 32]);
        let mut v = ver(AppVerdict::Verified, Some("bosphorus"));
        v.binding = Some(VerifyBinding::of_entry(real_addr, &e_dev));
        let d = crate::app_descriptor::AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: String::new(),
            developer: None,
            repo: None,
            lns_name: None,
            catalog: None,
            platforms: None,
            needs: Vec::new(),
            programs: Vec::new(),
            release: None,
            note: None,
            listed: None,
            trust: None,
        };
        // N1: an app with no descriptor to show, or a refused one, is never shown verified.
        let bare = UnifiedEntry::from_parts(real_addr, 2, e_dev.clone(), Kind::ThirdParty { publisher: dev }, None, None, Some(v.clone()));
        assert!(!bare.is_verified() && bare.verdict() == Some(AppVerdict::Unchecked));
        let other = crate::app_descriptor::AppDescriptor { module: "other_ui".into(), ..d.clone() };
        let refused = UnifiedEntry::from_parts(real_addr, 2, e_dev.clone(), Kind::ThirdParty { publisher: dev }, None, Some(other), Some(v.clone()));
        assert!(refused.descriptor_rejected.is_some() && !refused.is_verified());
        let u_dev = UnifiedEntry::from_parts(real_addr, 2, e_dev, Kind::ThirdParty { publisher: dev }, None, Some(d), Some(v.clone()));
        // The copy carries the genuine entry's verdict (a shared cache, a copied JSON): not its own.
        let u_copy = UnifiedEntry::from_parts(AccountId([13; 32]), 3, e_copy, Kind::ThirdParty { publisher: attacker }, None, None, Some(v));
        assert!(u_dev.is_verified());
        assert!(!u_copy.is_verified());
        assert_eq!(u_copy.verdict(), Some(AppVerdict::Unchecked));
        // An unbound verdict is not verified either.
        let mut unbound = u_dev.clone();
        unbound.verification.as_mut().unwrap().binding = None;
        assert!(!unbound.is_verified());
        // M4: an entry's own in-trust tag is a claim, not the held-in-trust badge.
        let tagged = UnifiedEntry::from_parts(
            AccountId([14; 32]),
            4,
            make_entry(p, attacker, 1, "bosphorus_ui", "0.2.0", repo, &["app", "in-trust"], "lns:bosphorus", 400),
            Kind::ThirdParty { publisher: attacker },
            None,
            None,
            None,
        );
        assert!(!tagged.is_in_trust() && tagged.claims_in_trust());
        let resolved = resolve_unified_list(vec![u_dev, u_copy], &ResolveOptions::default());
        assert_eq!(resolved.len(), 2);
        assert_eq!(filter_unified_list(&resolved, &UnifiedFilter::Verified).len(), 1);
    }

    #[test]
    fn h1_a_higher_version_never_replaces_another_entry() {
        let p = app_id("bosphorus_ui").unwrap();
        let repo = "https://github.com/merkle-groot/bosphorus";
        let a = AccountId([1; 32]);
        let b = AccountId([2; 32]);
        let i1 = UnifiedEntry::from_parts(
            AccountId([11; 32]),
            1,
            make_entry(p, a, 1, "bosphorus_ui", "0.2.0", repo, &["app", "in-trust"], "lns:bosphorus", 10),
            Kind::ThirdParty { publisher: a },
            None,
            None,
            None,
        );
        let i2 = UnifiedEntry::from_parts(
            AccountId([12; 32]),
            2,
            make_entry(p, b, 1, "bosphorus_ui", "99.0.0", "https://GitHub.com/merkle-groot/Bosphorus.git", &["app"], "lns:bosphorus", 50),
            Kind::ThirdParty { publisher: b },
            None,
            None,
            None,
        );
        let resolved = resolve_unified_list(vec![i1, i2], &ResolveOptions::default());
        assert_eq!(resolved.len(), 2);
        assert!(resolved.iter().any(|u| u.entry.author == a && u.alternatives.is_empty()));
    }

    #[test]
    fn h3_a_descriptor_for_another_module_is_not_used() {
        let p = app_id("unrelated_app").unwrap();
        let e = make_entry(p, AccountId([1; 32]), 1, "unrelated_app", "1.0.0", "https://github.com/a/b", &["app"], "", 10);
        let d = AppDescriptor::from_json_value(&serde_json::json!({
            "format": "lezreg-app/1", "module": "bosphorus_ui", "title": "Bosphorus", "description": "x"
        }));
        if let Ok(d) = d {
            let u = UnifiedEntry::from_parts(AccountId([9; 32]), 1, e, Kind::ThirdParty { publisher: AccountId([1; 32]) }, None, Some(d), None);
            assert!(u.descriptor.is_none());
            assert!(u.descriptor_rejected.is_some());
            assert_eq!(u.title(), "unrelated_app");
        }
    }

    #[test]
    fn different_repos_and_two_verified_repos_stay_separate() {
        let p = app_id("chat_ui").unwrap();
        let a = AccountId([1; 32]);
        let b = AccountId([2; 32]);
        let fork1 = make_entry(p, a, 1, "chat_ui", "1.0.0", "https://github.com/alice/chat", &["app"], "lns:alice", 10);
        let fork2 = make_entry(p, b, 1, "chat_ui", "1.0.0", "https://github.com/bob/chat", &["app"], "lns:bob", 20);
        let v1 = bound(AccountId([21; 32]), 1, fork1, Kind::ThirdParty { publisher: a }, ver(AppVerdict::Verified, Some("alice")));
        let v2 = bound(AccountId([22; 32]), 2, fork2, Kind::ThirdParty { publisher: b }, ver(AppVerdict::Verified, Some("bob")));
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
