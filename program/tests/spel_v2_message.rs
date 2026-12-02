//! Spike (SPEL #301): the hand-written `lezreg_types::message::Instruction`, which SPEL's IDL v2
//! generator reads, is Borsh-identical to the enum `spel04-shim` generates, for every variant,
//! in `wire-tags.lock` order. Event selectors equal SPEL v2's `sha256("<namespace>::<NAME>")`.

use lezreg_program::{INSTRUCTION_NAMES, Instruction as Shim};
use lezreg_types::events::{self, Event};
use lezreg_types::message::Instruction as V2;
use lezreg_types::{self as t, pda};

fn content(n: u8) -> t::ContentRef {
    t::ContentRef { cid: vec![1, 0x55, n], sha256: [n; 32], size: 77 + u32::from(n), peer_hint: Some(vec![9, n]) }
}
fn source() -> t::SourceRef {
    t::SourceRef { repo: "https://x.example/r".into(), commit: vec![0xC0; 20], docker_root: "sub".into(), archive: Some(content(4)) }
}
fn build() -> t::BuildConfig {
    t::BuildConfig {
        schema: 1,
        builder: 1,
        image_digest: [0xD1; 32],
        image_tag: "r0.1.91.1".into(),
        risc0_build: "3.0.5".into(),
        host_risc0_rust: "1.91.1".into(),
        manifest_path: "m/Cargo.toml".into(),
        binary: "g".into(),
        features: vec!["f1".into()],
        lock_sha256: [0x10; 32],
        docker_env: vec![t::EnvVar { key: "K".into(), value: "v".into() }],
    }
}

fn samples() -> Vec<Shim> {
    let rs = pda::revision_seed;
    vec![
        Shim::RegisterDeployer {
            name: "token".into(), version: "1.0.0".into(), author_label: "Acme".into(), description: "d".into(),
            tags: vec!["t1".into(), "t2".into()], idl: content(1), source: source(), build: build(), image_id: [0x33; 32],
            author_id: [0x22; 32], revision: 1, revision_seed: rs(1), now: 1_800_000_000_000, via_pda_seed: Some([0x44; 32]),
        },
        Shim::RegisterThirdParty {
            program: [0x11; 32], name: "tp".into(), version: "0.1".into(), author_label: String::new(), description: String::new(),
            tags: vec![], idl: content(2), source: source(), build: build(), image_id: [0x55; 32], revision: 1, revision_seed: rs(1), now: 5,
        },
        Shim::Update {
            entry_id: [0x11; 32], revision: 3, revision_seed: rs(3), version: Some("3".into()), description: None,
            tags: Some(vec!["z".into()]), author_label: None, idl: Some(content(3)), source: None, build: Some(build()),
            image_id: Some([0x66; 32]), now: 6, via_pda_seed: None,
        },
        Shim::TransferAuthor { entry_id: [0x11; 32], new_author_id: [0x77; 32], now: 7, via_pda_seed: None },
        Shim::Freeze { entry_id: [0x11; 32], now: 8, via_pda_seed: Some([0x88; 32]) },
        Shim::DeployAndRegister {
            first_segment: [0x99; 32], immutable: true, name: "dar".into(), version: "1".into(), author_label: "L".into(),
            description: String::new(), tags: vec![], idl: content(5), source: source(), build: build(), image_id: [0xAA; 32],
            author_id: [0x11; 32], revision: 1, revision_seed: rs(1), now: 9,
        },
    ]
}

fn v2_name(m: &V2) -> &'static str {
    match m {
        V2::RegisterDeployer { .. } => "register_deployer",
        V2::RegisterThirdParty { .. } => "register_third_party",
        V2::Update { .. } => "update",
        V2::TransferAuthor { .. } => "transfer_author",
        V2::Freeze { .. } => "freeze",
        V2::DeployAndRegister { .. } => "deploy_and_register",
    }
}

#[test]
fn v2_message_enum_is_borsh_identical_to_the_shim_enum() {
    let samples = samples();
    assert_eq!(samples.len(), INSTRUCTION_NAMES.len(), "a sample per instruction");
    for (i, shim) in samples.iter().enumerate() {
        let bytes = borsh::to_vec(shim).unwrap();
        assert_eq!(usize::from(bytes[0]), i, "tag = position");
        // from_slice consumes every byte, so field count, order and types must all agree.
        let v2: V2 = borsh::from_slice(&bytes).unwrap_or_else(|e| panic!("{}: shim bytes don't decode as V2: {e}", shim.name()));
        assert_eq!(v2_name(&v2), shim.name(), "same variant at tag {i}");
        assert_eq!(v2_name(&v2), INSTRUCTION_NAMES[i]);
        assert_eq!(borsh::to_vec(&v2).unwrap(), bytes, "{}: V2 re-encodes differently", shim.name());
        // And the reverse direction.
        let back: Shim = borsh::from_slice(&borsh::to_vec(&v2).unwrap()).unwrap();
        assert_eq!(&back, shim);
    }
}

#[test]
fn event_selectors_follow_the_spel_v2_rule() {
    fn sel(ns: &str, name: &str) -> [u8; 8] {
        events::selector(&format!("{ns}::{name}"))
    }
    let ns = t::PROGRAM_NAME;
    assert_eq!(events::selector(events::REGISTERED), sel(ns, events::Registered::NAME));
    assert_eq!(events::selector(events::UPDATED), sel(ns, events::Updated::NAME));
    assert_eq!(events::selector(events::AUTHOR_TRANSFERRED), sel(ns, events::AuthorTransferred::NAME));
    assert_eq!(events::selector(events::FROZEN), sel(ns, events::Frozen::NAME));
}

/// Prints sample hex for the shell check against `spel encode` (`--nocapture`).
#[test]
fn print_sample_hex() {
    for s in samples() {
        println!("SAMPLE {} {}", s.name(), hex::encode(borsh::to_vec(&s).unwrap()));
    }
}
