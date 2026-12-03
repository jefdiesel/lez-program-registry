# Cycles, gas and fees of the LEZ Program Registry (LEZ v0.4.1)

This document gives the cycle count of every on-chain operation of the registry, and the gas and
fee a real transaction pays for it on LEZ v0.4.1 (`3478211`), the official LEZ testnet's version. The LP-0023 spec asks for it
("Document cycle count usage for each on-chain operation (register, update)"). Every number
below was measured, not estimated. The last section says how to reproduce each one.

## What an author pays, in plain words

Registry operations are cheap and flat. A registration costs 181k to 365k execution gas
(about 1.4M to 2.9M native units at minimum base fees). An update costs 73k to 242k
(0.6M to 1.9M). A transfer costs about 119k and a freeze 30k to 51k. These costs depend only
on the size of the metadata, not on the program. The program's size is paid once, when it is
deployed, and since rc3 it is paid twice per byte:

- **Segment writes.** Every byte of the program is sent in a `WriteSegment` transaction and
  pays storage gas.
- **The loader's reads.** The loader now charges 1 execution gas per byte it reads (LEZ #943).
  Each `WriteSegment` that links to a next segment reads that segment, about 98k gas. The
  `CreateHeader` inside `DeployAndRegister` reads the whole chain to compute the image id,
  about one gas per byte of the program.

At base fees of 8, a deploy therefore costs about 24 native units per byte of program plus about
1.5M for the registration. That is about 11.2M for a 430 KB program, 14.3M for the registry's
own 587 KB binary and 25.4M for a 1 MB program. The registration part (`DeployAndRegister`'s
registry transitions, 217,209 cycles; 42 more for the 1 MB program) does not grow with size. Updating metadata never
touches the program, so an update costs the same for a 10 KB program as for a 2 MB one.
Upgrading the code (`UpdateHeader`, outside the registry) costs the program's size in gas
again, plus the new segments.

## Gas and fees since rc3 (what the numbers mean)

- **Execution gas** of a public transaction is the cycles settlement charges, `ExecutionCharge::cycles`:
  - the risc0 user cycles of every guest transition (each delivery of the root message, and of
    every message it sends), plus
  - since rc3, `LOADER_CYCLES_PER_BYTE` = 1 per loader actor state byte the loader reads, its
    own pre-state included (`lee/state_machine/src/validated_state_diff/mod.rs`, `run_program_loader`).
  The client's simulation charges the same (`Simulator::handle_message`), so lezreg's gas limit
  (simulated × 1.5) covers the loader.
- **Storage gas** is the transaction's borsh size as a `LeeTransaction` (`lez/chain_state/src/classify.rs`).
  We call it "data bytes"; it is the `PublicTransaction` size + 1.
- **Fee** = `min(execution gas, gas limit) × base_fee_exec + data bytes × base_fee_stor + tip`
  (`fee_core::assess::fee_actual_base`, `lez/chain_state/src/apply.rs`). Both base fees start, and
  stay on a quiet chain, at their minimum of 8 (`lez/programs/fee/core/src/market.rs`). lezreg
  sends tip 0. The "fee" columns below are at 8/8.
- **Reserve.** Before the action runs, settlement holds `gas limit × base_fee_exec + data bytes ×
  base_fee_stor` from the payer and refunds the rest afterwards. The payer must hold at least
  this, not just the fee. lezreg checks it before sending, priced at the next block's ceiling
  base fees.
- **A revert** is charged its whole declared gas limit when the guest panics, which is how the
  registry refuses (rc3 `charged_cycles`: a panic or a session-limit bail pays the full budget).
  Measured on chain below.

## Every operation

Measured on the committed registry binary `artifacts/lez_program_registry.bin` (image
`b234bacf…850f`, 587,032 B, the code deployed on the official testnet). Every transaction declares a fee, as a real client's does. The
transition cells give the user cycles of each guest transition, in execution order
(`cargo run --release -p lezreg-engine-test --bin lezreg-cycles` prints this table).

Field sets:

- **min:** every field at its smallest valid value.
- **typical** and **worst:** the §2.3 size-table fixtures (DESIGN.md). Typical is a 13-character
  name, one sentence, two tags, a 38-byte CID and a source archive. Worst is every field at
  its limit.

Every registration uses a new name and a new author, so it creates both index heads, which is
the most a registration writes. The exception is the row marked "taken name".

| Operation | Case | Transitions (user cycles) | Registry guest cycles | Loader gas | Execution gas | Data bytes | Fee at base fees 8/8 |
|---|---|---|---:|---:|---:|---:|---:|
| RegisterDeployer | the registry's own entry at launch (REG signs), typical fields | registry 57570 + registry 30019 + registry 26529 + registry 27270 + registry 27158 + registry 23643 | 192189 | 0 | 192189 | 1438 | 1549016 |
| RegisterDeployer | min fields, author = X (one signature) | registry 48347 + registry 26585 + registry 27573 + registry 27354 + registry 27258 + registry 23993 | 181110 | 0 | 181110 | 1123 | 1457864 |
| RegisterDeployer | typical fields, author ≠ X (two signatures) | registry 61955 + registry 30019 + registry 27879 + registry 27823 + registry 27716 + registry 24323 + registry 11287 | 211002 | 0 | 211002 | 1742 | 1701952 |
| RegisterDeployer | worst-case fields, author ≠ X | registry 114068 + registry 47590 + registry 28093 + registry 28209 + registry 28090 + registry 24655 + registry 11287 | 281992 | 0 | 281992 | 3468 | 2283680 |
| RegisterDeployer | typical fields, taken name, author = X | registry 57413 + registry 30019 + registry 27879 + registry 29376 + registry 28448 + registry 25066 | 198201 | 0 | 198201 | 1431 | 1597056 |
| RegisterDeployer | via_pda_seed through an owner program, typical fields | forwarder 18318 + registry 61010 + registry 30019 + registry 27601 + registry 28072 + registry 27963 + registry 24105 | 198770 | 0 | 217088 | 1601 | 1749512 |
| RegisterThirdParty | min fields | registry 52580 + registry 29455 + registry 26585 + registry 27389 + registry 27581 + registry 27436 + registry 27457 + registry 23986 | 242469 | 0 | 242469 | 1253 | 1949776 |
| RegisterThirdParty | typical fields | registry 62260 + registry 34657 + registry 30019 + registry 27881 + registry 27997 + registry 27846 + registry 27867 + registry 24335 | 262862 | 0 | 262862 | 1563 | 2115400 |
| RegisterThirdParty | worst-case fields | registry 115069 + registry 63712 + registry 47590 + registry 28093 + registry 28209 + registry 28046 + registry 29466 + registry 25374 | 365559 | 0 | 365559 | 3286 | 2950760 |
| Update | one field (version), author ≠ X (PatchEntry) | registry 21329 + registry 48674 + registry 30019 | 100022 | 0 | 100022 | 665 | 805496 |
| Update | typical (version, description, IDL), author ≠ X | registry 23596 + registry 50865 + registry 30019 | 104480 | 0 | 104480 | 820 | 842400 |
| Update | every field at its limit, author ≠ X | registry 64826 + registry 130161 + registry 47590 | 242577 | 0 | 242577 | 2901 | 1963824 |
| Update | one field (version), author = X (inline) | registry 47313 + registry 26585 | 73898 | 0 | 73898 | 596 | 595952 |
| Update | third-party entry, one field (version) | registry 21328 + registry 49880 + registry 30019 | 101227 | 0 | 101227 | 665 | 815136 |
| TransferAuthor | alice → carol, both sign | registry 29329 + registry 36897 + registry 23759 + registry 17838 + registry 11287 | 119110 | 0 | 119110 | 987 | 960776 |
| Freeze | author ≠ X (PatchEntry) | registry 15659 + registry 35573 | 51232 | 0 | 51232 | 547 | 414232 |
| Freeze | author = X (inline) | registry 30871 | 30871 | 0 | 30871 | 482 | 250824 |

The `via_pda_seed` row runs the forwarder, a test guest built on the measuring machine, so its
cycles (and that row's totals) can differ by a few cycles elsewhere. The registry rows do not.

What the transitions are:

- **The root delivery** validates and writes the entry, or the patch. It is the largest
  transition and the one that grows with the field sizes.
- **Then one transition each** for the release snapshot, the global head, the name head, the
  author head and the link.
- **The co-signer probe.** Its 11,287 cycles appear only when someone other than the root must
  also sign.
- **Third-party entries** add the `IndexProgram` hop.
- **Update and Freeze by a non-root author** go through `PatchEntry` at the entry: one more
  transition than the inline path (3 instead of 2 for Update, 2 instead of 1 for Freeze).

### Deploys, by program size

A deploy is one `WriteSegment` per 96 KiB of the program's user ELF, written tail first, then
one `DeployAndRegister` (or a plain loader `CreateHeader`, then `RegisterDeployer`).

- **`WriteSegment`** runs no guest. Its execution gas is the loader reading the next segment:
  98,342 for a full one, 0 for the tail. Its data bytes are the segment plus about 436 bytes of
  transaction.
- **`DeployAndRegister`** is the registry part above plus the loader's `CreateHeader`, which
  reads every segment: user ELF bytes + 38 per segment − 32.

| Program | Binary | User ELF | Segments | `WriteSegment` gas / fee (all) | `DeployAndRegister` gas | loader part | `DeployAndRegister` fee | **Deploy + register, total fee at 8/8** |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| forwarder (test guest) ² | 348,540 | 316,116 | 4 | 217,894 / 4,288,176 | 533,445 | 316,236 | 4,282,272 | **8,570,448** |
| ~430 KB (`lezreg_ballast_430k`) ² | 459,348 | 426,924 | 5 | 328,740 / 6,065,496 | 644,291 | 427,082 | 5,169,040 | **11,234,536** |
| the registry itself (`artifacts/`) | 587,032 | 554,608 | 6 | 456,462 / 8,112,832 | 772,013 | 554,804 | 6,190,816 | **14,303,648** |
| ~1 MB (`lezreg_ballast_1m`) ² | 1,049,132 | 1,016,708 | 11 | 918,752 / 15,528,392 | 1,234,345 | 1,017,094 | 9,889,472 | **25,417,864** |

² Built on the measuring machine from `tools/engine-test/helper-methods/guest`. The ballast
programs embed 128 KiB and 704 KiB of fixed bytes. Their sizes, and so their gas, can differ by
a few bytes with another toolchain. The loader's charge is checked against the formula above on
every run, whatever the size.

The plain loader path on the registry's chain, for comparison: `CreateHeader` costs 554,804 gas
and 507 data bytes (4,442,488). `UpdateHeader`, which repoints a program at new code, costs
554,870: the chain plus the 66-byte header.

## On the official LEZ testnet (v0.4.1), 2026-12-02

The real deploy (deploy/RUNBOOK.md "Deployed"): `spel deploy` of the 587,032 B binary (6 segments
plus the header) and the self-entry `RegisterDeployer` at (R, R) (simulated 189,324 cycles, gas
limit 283,986, fee 1,527,552, 1,619 bytes). The local v0.4.1 rehearsal of the same steps spent
13,225,936 in total (deploy/rehearsal-results.txt).

## On chain (rc3 standalone sequencer; the earlier build, kept for the record)

`tools/cycle-bench/chain-costs.sh` ran on a fresh local v0.4.0-rc3 sequencer. It deployed the
registry from `artifacts/` with `chain/deploy.sh`, then sent each operation with lezreg. The
payer was LEZ's local-test genesis account, and the base fees stayed at 8/8 throughout.

- **"Spent"** is the payer's balance before minus after.
- **"Must hold"** is the reserve lezreg's `--dry-run` reports and refuses to go below. For a
  deploy it covers every segment write plus the final transaction, priced at the next blocks'
  ceiling base fees. Settlement refunds the unused part, so the payer needs this much while the
  command runs but spends only the "spent" column.

| Operation (lezreg command) | Gas (simulated = charged) | Data bytes | Spent | Must hold |
|---|---:|---:|---:|---:|
| Deploy the registry itself (`chain/deploy.sh`: 6 segments, `CreateHeader`, self-entry) | | | 13,181,752 | |
| Plain deploy, ~430 KB (`deploy --no-register`: 5 segments + `CreateHeader`) | 406,114 (`CreateHeader`) | 608 | 8,987,824 | 14,780,529 |
| **(a)** `RegisterDeployer` of that deployed program (`register`, typical, author ≠ X) | 187,190 | 1,587 | **1,510,216** | **2,550,726** |
| **(b)** Deploy + register ~430 KB (`deploy`: 5 segments + `DeployAndRegister`) | 598,337 | 1,683 | **10,534,208** | **17,381,187** |
| **(b)** Deploy + register the registry's 555 KB binary | 715,267 | 1,683 | 13,345,120 | 21,136,986 |
| **(b)** Deploy + register ~1 MB | 1,188,381 | 1,683 | **24,722,816** | **37,406,421** |
| **(c)** `Update`, one field (`update --version`) | 92,716 | 621 | **746,696** | **1,270,521** |
| **(c)** `Update`, version, description and IDL | 98,543 | 774 | 794,536 | 1,350,567 |
| `RegisterThirdParty`, typical (publisher Q signs, P pays) | 245,784 | 1,650 | 1,979,472 | 3,341,736 |
| `TransferAuthor` (both sign) | 103,467 | 904 | 834,968 | 1,415,475 |
| `Freeze` | 47,484 | 504 | 383,904 | 659,412 |
| Forced revert: a duplicate `RegisterDeployer` sent with `--force-send --gas-limit 300000` | 300,000 (whole limit) | 1,763 | 2,414,104 | |

What the run confirmed:

- **The fee identity.** Every applied transaction paid exactly 8 × simulated gas + 8 × data
  bytes. lezreg's simulation therefore includes the loader's per-byte charge, and the data
  bytes are the `PublicTransaction` + 1.
- **The revert rule.** The forced revert paid its whole 300,000 gas limit, not the cycles it
  used (2,414,104 = 8 × 300,000 + 8 × 1,763).

Why the chain differs slightly from the engine table:

- The CLI's IDL and archive CIDs are 36 bytes, not 38.
- On chain the payer had registered before and every registration reused the name
  `token-program`, so its author and name heads already existed: about +4,400 cycles in
  `DeployAndRegister`.
- Every segment write also carries the payer's signature, about +176 bytes each.

## How each number was produced

**Machine-independent.** Every number in the "Every operation" table, and the registry row of
the deploy table, comes from the fixed bytes of `artifacts/lez_program_registry.bin` and fixed
inputs. The same command gives the same numbers on any machine: risc0 user cycles are
deterministic for a given binary and input. The forwarder and ballast rows depend on a locally
built guest (notes ¹ and ²).

**The method is LEZ's `cycle_bench`.** `cycle_bench`
(`tools/cycle_bench/src/main.rs` at v0.4.0-rc3) measures an operation as all its transitions:

- it drives `WholeExecution::execute` with its own `ExecutionEnvironment` (`Meter`);
- it runs each guest transition through `risc0_zkvm::default_executor()`;
- each transition's `info.cycles()` is one row.

As released, it can't measure the registry. Its guests (`guest()`) and inputs (`cases()`) are
hard-coded, and its `Meter` has no branch for the program loader. So:

1. **Our harness, `tools/engine-test/src/bench.rs`**, runs the same method in our workspace.
   - Actor states come from a live engine state (`V03State`, LEZ's real state machine), not
     fixtures.
   - Guests come from the committed binary.
   - Loader transitions run `program_loader_core::handle_message` at 1 gas per byte read, as
     settlement's `run_program_loader` does.
   - Every operation is then applied to the real state machine, and **the per-transition rows
     plus the loader's bytes must equal the charged gas** (`ExecutionCharge::cycles`), or the
     run fails. So the cycle_bench method and the engine test agree exactly, on every row of
     this document.

   ```sh
   cargo run --release -p lezreg-engine-test --bin lezreg-cycles -- --json cycles.json --cases cases
   ```

   Run on branch `cycles` (based on main `ca7c8bf`; the registry binary is that commit's `artifacts/`) on the Mac mini (aarch64, macOS) with the risc0 3.0.5 executor.
2. **LEZ's own tool, patched.** `tools/cycle-bench/cycle_bench-external-cases.patch` adds
   `--elf`, `--case` and a loader branch to LEZ's `cycle_bench`. Run on the case files from
   step 1, it reproduced all 113 guest transitions of the 21 cases that run a guest, cycle for cycle, and all 32 loader transitions byte for byte. That is every row of this document; we compared its `cycle_bench.json` with `lezreg-cycles --json` (`tools/cycle-bench/README.md` has the commands).
3. **CI keeps this document honest.** `tools/engine-test/tests/cycles.rs` (run by `ci.yml`)
   checks:
   - the execution gas and data bytes of every artifact-only row, exactly;
   - the loader's charge against the formula, for every deploy size;
   - that `DeployAndRegister`'s registry part does not change with program size.

   A change to the program, to LEZ or to these fixtures that moves a number fails CI until
   this document is updated.
4. **On chain** is `tools/cycle-bench/chain-costs.sh` against a fresh standalone sequencer built
   from v0.4.0-rc3 (`--features standalone`, as `e2e.yml`), with lezreg built from this branch before its rebase onto `74a0010`. That rebase changed only
   how the CLI reports an IDL's format, not what it sends, so the chain run was not repeated.
   - Each fee there is the payer's balance before and after.
   - Each reserve is what lezreg's `--dry-run` printed.
   - The chain's own state, account ids and clock differ from the engine run, so its cycles
     can differ slightly from the table. The identity `fee = 8 × gas + 8 × data bytes` held
     for every transaction.

Not measured: prover cycles and proving time (`cycle_bench --prove`). Public transactions are
executed, not proven, by the sequencer. The Mini this was run on must not run unthrottled
proofs.
