//! The registry's external messages, written out as a plain Borsh enum.
//!
//! SPEL v0.8's IDL v2 generator (`spel generate-idl`, configured in the repository's `spel.toml`)
//! reads the enum marked `#[message]` from this crate's source with `syn`. `spel04-shim` generates its `Instruction` enum
//! inside `#[lez_program]`, where no syntactic tool can see it, so this file states the same
//! enum by hand: variants in `wire-tags.lock` order, fields in the `#[instruction]` fns' non-account
//! arg order. `program/tests/spel_v2_message.rs` checks it is Borsh-identical to the shim's enum
//! for every variant. Account parameters are not message fields (they never were on the wire).

use borsh::{BorshDeserialize, BorshSerialize};

use crate::{BuildConfig, ContentRef, SourceRef};

/// What a client sends to a registry actor as the transaction's root message. The variant index
/// is the wire tag (0..=5); internal effects (tags 0xC0..) and the signer probe (0xFF) are only
/// sent by the registry's own actors and are not part of this enum.
#[cfg_attr(feature = "idl", spel_attrs::message)]
#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub enum Instruction {
    /// Deployer entry for program `X`, at the root actor `(X, registry)`. `X` must authorize it:
    /// its signature, or (via `via_pda_seed`) the owner program of a PDA header. The author
    /// co-signs and may equal `X`.
    RegisterDeployer {
        name: String,
        version: String,
        author_label: String,
        description: String,
        tags: Vec<String>,
        idl: ContentRef,
        source: SourceRef,
        build: BuildConfig,
        image_id: [u8; 32],
        /// The co-signing author's account id.
        author_id: [u8; 32],
        /// Must be 1.
        revision: u32,
        /// `revision` as 32 little-endian bytes (the release PDA seed).
        revision_seed: [u8; 32],
        /// Block timestamp lower bound, ms; valid for 10 minutes.
        now: u64,
        via_pda_seed: Option<[u8; 32]>,
    },
    /// Third-party entry for `program`, at `pda["lezreg/v1/tp", program, publisher]`. The
    /// publisher is the root actor and the author; one entry per (program, publisher).
    RegisterThirdParty {
        program: [u8; 32],
        name: String,
        version: String,
        author_label: String,
        description: String,
        tags: Vec<String>,
        idl: ContentRef,
        source: SourceRef,
        build: BuildConfig,
        image_id: [u8; 32],
        revision: u32,
        revision_seed: [u8; 32],
        now: u64,
    },
    /// Update by the entry's author, rooted at the author's own actor. Writes a write-once
    /// release snapshot; `revision` must be the stored revision + 1.
    Update {
        entry_id: [u8; 32],
        revision: u32,
        revision_seed: [u8; 32],
        version: Option<String>,
        description: Option<String>,
        tags: Option<Vec<String>>,
        author_label: Option<String>,
        idl: Option<ContentRef>,
        source: Option<SourceRef>,
        build: Option<BuildConfig>,
        image_id: Option<[u8; 32]>,
        now: u64,
        via_pda_seed: Option<[u8; 32]>,
    },
    /// Hands the entry to the new author. Both sign.
    TransferAuthor { entry_id: [u8; 32], new_author_id: [u8; 32], now: u64, via_pda_seed: Option<[u8; 32]> },
    /// Irreversibly freezes the entry.
    Freeze { entry_id: [u8; 32], now: u64, via_pda_seed: Option<[u8; 32]> },
    /// Deploys program `X` (loader `CreateHeader`, sent first) and writes its deployer entry in
    /// one transaction.
    DeployAndRegister {
        first_segment: [u8; 32],
        immutable: bool,
        name: String,
        version: String,
        author_label: String,
        description: String,
        tags: Vec<String>,
        idl: ContentRef,
        source: SourceRef,
        build: BuildConfig,
        image_id: [u8; 32],
        author_id: [u8; 32],
        revision: u32,
        revision_seed: [u8; 32],
        now: u64,
    },
}
