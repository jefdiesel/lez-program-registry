//! LEZ Program Registry SDK (DESIGN §7.1).
//!
//! **Reads** ([`Registry`]) talk only to a LEZ sequencer the caller chooses, with two JSON-RPC
//! methods (`getAccount`, `getAccountView`), and need no LEZ crates:
//! - [`Registry::resolve`]: the deployer entry, the live program header and fresh/stale, in
//!   **one** `getAccount`;
//! - [`Registry::third_party`], [`Registry::third_party_entry`]: community entries;
//! - [`Registry::list`]: the global list, newest first, page by page; `Link`s are write-once
//!   and cached (on disk with [`LinkCache::at`]);
//! - [`Registry::by_name`], [`Registry::search_name`], [`Registry::by_author`] (proven),
//!   [`Registry::search_label`] (unproven), [`Registry::search_tag`].
//!
//! **Writes** (feature `tx`, [`tx::Writer`]) build every registry instruction, simulate it
//! against the chain with the on-chain registry bytecode, send it with a gas limit of 1.5× the
//! simulated cycles, and read the change back.
//!
//! ```no_run
//! use lezreg_sdk::{HttpRpc, Registry};
//! use lezreg_types::AccountId;
//! let reg = AccountId::from_base58("…registry id…").unwrap();
//! let r = Registry::new(HttpRpc::new("http://127.0.0.1:3062"), reg);
//! let program = AccountId::from_base58("…program id…").unwrap();
//! let resolved = r.resolve(&program)?;
//! if let Some(e) = &resolved.deployer {
//!     println!("{} {} ({:?})", e.name, e.version, resolved.freshness());
//! }
//! # Ok::<(), lezreg_sdk::Error>(())
//! ```

pub mod app_autofill;
pub mod app_descriptor;
pub mod app_stub;
pub mod app_verify;
pub mod apps;
pub mod cid;
pub mod error;
pub mod git_idl;
pub mod github;
pub mod idl;
pub mod idl_codec;
pub mod idl_format;
pub mod jcs;
pub mod json;
pub mod lgx;
pub mod lns;
pub mod network_file;
pub mod read;
pub mod repo_link;
pub mod rpc;
pub mod storage;
pub mod text;
pub mod unified;
#[cfg(feature = "tx")]
pub mod tx;
#[cfg(feature = "tx")]
pub mod verify;

use std::path::PathBuf;

pub use app_autofill::{AutofillDraft, EntryDraft, RepoInspectInput, autofill_app};
pub use app_descriptor::{
    AppDescriptor, DESCRIPTOR_FORMAT, DescriptorRelease, DescriptorReleaseFile, DescriptorTrust,
    MAX_DESCRIPTOR_BYTES, PreparedDescriptor, app_id, app_id_unchecked, is_app_id,
    no_commit_source, no_program_build,
};
pub use app_stub::{MAX_STUB_HTML_BYTES, StubInput, StubStatus, generate_stub_html, verified_stub_allowed};
pub use app_verify::{
    AppVerdict, CheckLeg, ClaimFileInput, FailedCheck, LegOutcome, LnsAppState,
    ObservedReleaseFile, ReleaseCheckInput, ReleaseFileEvidence, RepoMetadata, RepoMetadataInput,
    TrustClaimCheck, TrustClaimInput, TrustRecord, VerificationResult, VerifyAppInput,
    VerifyBinding, EntryDescriptor, bind_entry, check_trust_claim, entry_descriptor, parse_claim_proof,
    unbound_entry_verdict, verify_app_entry,
};
pub use error::{Error, Result};
pub use idl::{FetchConfig, IdlFetch, IdlSource, IdlStatus, Peer, Unavailable};
pub use idl_format::{IdlCall, IdlFormat, IdlInfo};
pub use lezreg_types as types;
pub use read::{
    Found, Freshness, Header, Kind, LOADER, LinkCache, Listed, Located, Page, Registry, Resolved,
};
pub use repo_link::{ProjectDeploy, ProjectFetch, RepoLink, RepoLinkAt, repo_link};
pub use rpc::{AccountStates, HttpRpc, MockRpc, Rpc};
pub use storage::StorageClient;
pub use unified::{
    ProgramStatus, ResolveOptions, UnifiedEntry, UnifiedFilter, filter_unified_list,
    resolve_unified_list,
};

/// The image id of the registry program this repository builds reproducibly
/// (`artifacts/lez_program_registry.imageid`; `tests/registry_image.rs` keeps them equal): the
/// code a writer signs registry calls for by default. A literal, not `include_str!`: crates that
/// take this SDK by git rev get only its own directory.
pub const REGISTRY_IMAGE_HEX: &str =
    "b234bacfc4b8bd52b83334ab682e50f84d0be20f619e9560ffb19bf44474850f";
pub const REGISTRY_IMAGE: [u8; 32] = parse_image(REGISTRY_IMAGE_HEX);

const fn parse_image(text: &str) -> [u8; 32] {
    const fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("artifacts/lez_program_registry.imageid is not lowercase hex"),
        }
    }
    let b = text.as_bytes();
    assert!(
        b.len() >= 64,
        "artifacts/lez_program_registry.imageid is not 64 hex characters"
    );
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = nibble(b[2 * i]) << 4 | nibble(b[2 * i + 1]);
        i += 1;
    }
    out
}

/// A network: a sequencer and the registry's program id on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    pub rpc: Option<String>,
    pub registry: Option<lezreg_types::AccountId>,
}

/// The built-in networks. `local` is a standalone sequencer on this machine (its registry id
/// is whatever `chain/deploy.sh` deployed). `testnet` is Logos's official LEZ testnet; its RPC
/// and registry come from the built-in network file (`network_file::BUILTIN_RAW`).
#[must_use]
pub fn builtin_network(name: &str) -> Option<Network> {
    match name {
        "local" => Some(Network {
            name: "local".into(),
            rpc: Some("http://127.0.0.1:3062".into()),
            registry: None,
        }),
        "testnet" => Some(Network {
            name: "testnet".into(),
            rpc: None,
            registry: None,
        }),
        _ => None,
    }
}

/// Where a `LinkCache` for `registry` on `rpc` lives: `$XDG_CACHE_HOME/lez-registry/` (or
/// `~/.cache/lez-registry/`), one file per registry and sequencer.
#[must_use]
pub fn default_cache_path(registry: &lezreg_types::AccountId, rpc: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    let host = hex::encode(&lezreg_types::pda::sha256(rpc.as_bytes())[..6]);
    Some(
        base.join("lez-registry")
            .join(format!("links-{}-{host}.bin", registry.to_base58())),
    )
}
