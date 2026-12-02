//! Events (DESIGN §2.5), for an optional self-hosted indexer. No client depends on them.
//! Selector: `sha256("lez_program_registry::<Name>")[..8]`; data is borsh.

use borsh::{BorshDeserialize, BorshSerialize};

use crate::AccountId;

pub const REGISTERED: &str = "lez_program_registry::Registered";
pub const UPDATED: &str = "lez_program_registry::Updated";
pub const AUTHOR_TRANSFERRED: &str = "lez_program_registry::AuthorTransferred";
pub const FROZEN: &str = "lez_program_registry::Frozen";

/// SPEL v0.8's IDL v2 generator finds the events as the impls of the trait marked `#[event]`
/// (`impl Event for <Struct> { const NAME }`), and needs the structs written out (it does not
/// expand macros). The marker is behind feature `idl`, so the guest never builds `spel-attrs`.
#[cfg_attr(feature = "idl", spel_attrs::event)]
pub trait Event {
    /// The short name; the selector is `sha256("lez_program_registry::<NAME>")[..8]`.
    const NAME: &'static str;
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub entry: AccountId,
    pub program: AccountId,
    pub kind: u8,
    pub author: AccountId,
    pub name: String,
    pub seq: u64,
    pub image_id: [u8; 32],
    pub idl_sha256: [u8; 32],
    pub born_with_deploy: bool,
}
impl Event for Registered {
    const NAME: &'static str = "Registered";
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Updated {
    pub entry: AccountId,
    pub revision: u32,
    pub version: String,
    pub image_id: [u8; 32],
    pub idl_sha256: [u8; 32],
    pub build_hash: [u8; 32],
}
impl Event for Updated {
    const NAME: &'static str = "Updated";
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct AuthorTransferred {
    pub entry: AccountId,
    pub from: AccountId,
    pub to: AccountId,
}
impl Event for AuthorTransferred {
    const NAME: &'static str = "AuthorTransferred";
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Frozen {
    pub entry: AccountId,
}
impl Event for Frozen {
    const NAME: &'static str = "Frozen";
}

macro_rules! fields_only {
    ($name:ident, [$(($f:literal, $t:literal)),* $(,)?]) => {
        impl $name {
            /// `(field, Rust type)` in borsh order (duplicated from the struct; spike).
            pub const FIELDS: &'static [(&'static str, &'static str)] = &[$(($f, $t)),*];
        }
    };
}
fields_only!(Registered, [("entry", "AccountId"), ("program", "AccountId"), ("kind", "u8"), ("author", "AccountId"), ("name", "String"), ("seq", "u64"), ("image_id", "[u8; 32]"), ("idl_sha256", "[u8; 32]"), ("born_with_deploy", "bool")]);
fields_only!(Updated, [("entry", "AccountId"), ("revision", "u32"), ("version", "String"), ("image_id", "[u8; 32]"), ("idl_sha256", "[u8; 32]"), ("build_hash", "[u8; 32]")]);
fields_only!(AuthorTransferred, [("entry", "AccountId"), ("from", "AccountId"), ("to", "AccountId")]);
fields_only!(Frozen, [("entry", "AccountId")]);

/// Every event: `(short name, full selector name, FIELDS)`.
pub const ALL: [(&str, &str, &[(&str, &str)]); 4] = [
    ("Registered", REGISTERED, Registered::FIELDS),
    ("Updated", UPDATED, Updated::FIELDS),
    ("AuthorTransferred", AUTHOR_TRANSFERRED, AuthorTransferred::FIELDS),
    ("Frozen", FROZEN, Frozen::FIELDS),
];

/// `sha256(name)[..8]`.
#[must_use]
pub fn selector(name: &str) -> [u8; 8] {
    crate::pda::sha256(name.as_bytes())[..8].try_into().expect("8 bytes")
}
