//! docs/CYCLES.md, checked: every operation is measured with LEZ's cycle_bench method on the
//! committed registry binary and must match the documented numbers exactly (the cycles of a
//! given binary and input do not depend on the machine). `bench::measure` also checks, for
//! every operation, that its per-transition cycles plus the loader's per-byte charge equal what
//! the real state machine charges. A change to the program or to LEZ that moves a number fails
//! here until CYCLES.md (and this table) are updated.

use program_loader_core::{LoaderActorState as _, ProgramSegment};
use lezreg_engine_test::cycles::{self, Op};

/// `(operation, case, execution gas, data bytes)` for every case whose bytes come from
/// `artifacts/` alone. Same numbers as docs/CYCLES.md.
const EXPECTED: &[(&str, &str, u64, u64)] = &[
    ("RegisterDeployer", "the registry's own entry at launch (REG signs), typical fields", 192189, 1438),
    ("RegisterDeployer", "min fields, author = X (one signature)", 181110, 1123),
    ("RegisterDeployer", "typical fields, author ≠ X (two signatures)", 211002, 1742),
    ("RegisterDeployer", "worst-case fields, author ≠ X", 281992, 3468),
    ("RegisterDeployer", "typical fields, taken name, author = X", 198201, 1431),
    ("RegisterThirdParty", "min fields", 242469, 1253),
    ("RegisterThirdParty", "typical fields", 262862, 1563),
    ("RegisterThirdParty", "worst-case fields", 365559, 3286),
    ("Update", "one field (version), author ≠ X (PatchEntry)", 100022, 665),
    ("Update", "typical (version, description, IDL), author ≠ X", 104480, 820),
    ("Update", "every field at its limit, author ≠ X", 242577, 2901),
    ("Update", "one field (version), author = X (inline)", 73898, 596),
    ("Update", "third-party entry, one field (version)", 101227, 665),
    ("TransferAuthor", "alice → carol, both sign", 119110, 987),
    ("Freeze", "author ≠ X (PatchEntry)", 51232, 547),
    ("Freeze", "author = X (inline)", 30871, 482),
    ("WriteSegment", "lez_program_registry, segment 6/6 (63088 bytes, the tail)", 0, 63567),
    ("WriteSegment", "lez_program_registry, segment 5/6 (98304 bytes, links the next)", 63094, 98815),
    ("WriteSegment", "lez_program_registry, segment 4/6 (98304 bytes, links the next)", 98342, 98815),
    ("WriteSegment", "lez_program_registry, segment 3/6 (98304 bytes, links the next)", 98342, 98815),
    ("WriteSegment", "lez_program_registry, segment 2/6 (98304 bytes, links the next)", 98342, 98815),
    ("WriteSegment", "lez_program_registry, segment 1/6 (98304 bytes, links the next)", 98342, 98815),
    ("DeployAndRegister", "lez_program_registry: 587032 B binary, 554608 B user ELF", 772013, 1839),
    ("CreateHeader", "lez_program_registry (554608 B user ELF), plain loader", 554804, 507),
    ("UpdateHeader", "lez_program_registry (554608 B user ELF), plain loader", 554870, 474),
];

/// Cases that run a guest built on this machine (the forwarder and the ballast programs):
/// only their registry part and the loader's byte count are checked.
fn local(o: &Op) -> bool {
    o.case.contains("forwarder") || o.case.contains("ballast") || o.case.contains("via_pda_seed")
}

/// Bytes the loader reads to walk `user_elf`'s segment chain: every segment's loader state.
fn chain_bytes(user_elf_len: usize) -> u64 {
    let n = user_elf_len.div_ceil(program_loader_core::MAX_SEGMENT_DATA_LEN);
    (0..n)
        .map(|i| {
            let len = (user_elf_len - i * program_loader_core::MAX_SEGMENT_DATA_LEN).min(program_loader_core::MAX_SEGMENT_DATA_LEN);
            let next = (i + 1 < n).then(|| lee_core::account::AccountId::new([0; 32]));
            ProgramSegment { bytecode: vec![0; len], next_segment: next }.to_loader_actor_state().len() as u64
        })
        .sum()
}

/// `artifacts/` is a build for the LEZ tag Cargo.toml names (`artifacts/build.json` `lez_tag`).
/// After a LEZ bump the committed binary is the old version's and cannot run on the new state
/// machine; `deploy/pin-image.sh` replaces it from a `repro.yml` run, and this test then applies.
fn artifact_is_for_this_lez() -> bool {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cargo = std::fs::read_to_string(root.join("Cargo.toml")).expect("Cargo.toml");
    let want = cargo
        .lines()
        .find(|l| l.starts_with("lee_core = "))
        .and_then(|l| l.split("tag = \"").nth(1))
        .and_then(|t| t.split('"').next())
        .expect("lee_core tag in Cargo.toml");
    let build = std::fs::read_to_string(root.join("artifacts/build.json")).expect("artifacts/build.json");
    let got: serde_json::Value = serde_json::from_str(&build).expect("build.json");
    let ok = got["lez_tag"].as_str() == Some(want);
    if !ok {
        eprintln!(
            "SKIPPED: artifacts/ is a build for LEZ {:?}, Cargo.toml names {want}: pin the new build (deploy/pin-image.sh)",
            got["lez_tag"].as_str()
        );
    }
    ok
}

#[test]
fn cycles_match_docs_cycles_md() {
    if !artifact_is_for_this_lez() {
        return;
    }
    let ops = cycles::run();
    print!("{}", cycles::markdown(&ops));

    // The documented numbers.
    let mut seen = 0;
    for (op, case, gas, data) in EXPECTED {
        let o = ops.iter().find(|o| o.op == *op && o.case == *case).unwrap_or_else(|| panic!("no case {op} / {case}"));
        assert_eq!((o.m.charged, o.data_bytes()), (*gas, *data), "{op} / {case}: (execution gas, data bytes) moved; update docs/CYCLES.md");
        seen += 1;
    }
    assert_eq!(seen, ops.iter().filter(|o| !local(o)).count(), "every artifact-only case is documented");

    // The loader charges exactly the bytes it reads (LOADER_CYCLES_PER_BYTE = 1).
    for o in &ops {
        match o.op.as_str() {
            "CreateHeader" | "DeployAndRegister" => {
                let (_, user) = o.program_bytes.expect("deploy cases carry sizes");
                assert_eq!(o.m.loader_cycles(), chain_bytes(user), "{}: the loader reads the whole chain", o.case);
            }
            "UpdateHeader" => {
                let (_, user) = o.program_bytes.expect("deploy cases carry sizes");
                assert_eq!(o.m.loader_cycles(), chain_bytes(user) + 66, "{}: the chain and the 66-byte header", o.case);
            }
            "WriteSegment" if o.case.contains("the tail") => assert_eq!(o.m.loader_cycles(), 0, "{}", o.case),
            "WriteSegment" => assert!(o.m.loader_cycles() > 0, "{}: reads the next segment", o.case),
            _ => assert_eq!(o.m.loader_cycles(), 0, "{} {}: no loader", o.op, o.case),
        }
    }

    // DeployAndRegister's registry part does not grow with the program's size. On LEZ v0.4.1 the
    // root delivery differs by a few dozen cycles between programs (42 for the 1 MB ballast,
    // measured 2026-12-02): its input carries each program's own ids, not its bytes.
    let dar: Vec<u64> = ops.iter().filter(|o| o.op == "DeployAndRegister").map(|o| o.m.guest_cycles()).collect();
    assert_eq!(dar.len(), 4);
    let (lo, hi) = (dar.iter().min().unwrap(), dar.iter().max().unwrap());
    assert!(hi - lo <= 256, "registry cycles of DeployAndRegister vary with size: {dar:?}");
}
