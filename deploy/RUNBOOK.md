# LEZ Program Registry on the official LEZ v0.4.1 testnet: deploy runbook

Branch `lez-041-spel08`. The registry builds against LEZ v0.4.1 (the official testnet's version)
and is built, deployed and checked with SPEL v0.8 (section 6). This kit prepares and dry-runs the
deploy; **Jef runs every send** and holds the wallet.

Measured numbers (fees, timings) are from the local v0.4.1 rehearsal: `deploy/rehearsal-results.txt`.

## Deployed (2026-12-02)

| | |
|---|---|
| Registry (program id = header account) | `6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP` |
| Image | `b234bacfc4b8bd52b83334ab682e50f84d0be20f619e9560ffb19bf44474850f` (repro run 46983019681, `deploy/expected-image-ids.txt`) |
| Source | commit `094d1f293861254552f0c20f894bf8f7fa0ca13e` |
| Deployed with | spel from logos-co/spel PR #309 at `ad0e023` (binary sha256 `af7c205f…686f`), lezreg from 094d1f2 |
| Transactions | 6 segments + header, blocks 2553–2563 (header tx `9f0f8353…6b8a`); self-entry `RegisterDeployer` at (R, R), block 2564, tx `3b6b7ae0…c93df`, fee 1,527,552 |
| Payer | `57czQWjjPiHNYmuaxKnL5MmCuFmgdvpMCo2kDEYQBukD`: funded 60,000,000, left 44,884,456 (15.1 M spent, two stalled attempts included) |
| Upgrade key | in the deploy wallet (backed up twice, off this repository) |

The first two `--send` attempts stopped at "Transaction not found in preconfigured amount of
blocks": the official sequencer can take longer than the wallet's default polling to include a
transaction. Raise `seq_tx_poll_max_blocks` and `seq_poll_max_retries` to 15 in the deploy
wallet's `wallet_config.json` before sending.

## 0. Rules

- No key, recovery phrase or password goes into `params.toml`, a log, a commit or a chat. Keys
  live in the deploy wallet folder (`LEE_WALLET_HOME_DIR`, mode 700); its password, if any, in
  `LEE_WALLET_PASSWORD`, typed by hand. `deploy/lib.py` refuses a params file with a key-like field.
- The registry is **upgradeable** on testnet: its program id is its header account, and that
  account's key, which `spel deploy` creates in the deploy wallet, is its upgrade key. Back the
  wallet folder up (and its password, separately) right after the deploy.
- `deploy.sh --send` refuses: an unpinned or different binary (image gate), a chain whose channel
  or zone is not the params', a checkout that is not `[self_entry].commit` with a clean tree, and
  params without every `[confirmed_by_jef]` entry set to `true`.
- The live params file is a copy kept outside the repository (next to the wallet), not
  `deploy/params.toml`, which stays the template (`deploy/test-dry-run.sh` checks it).

## 1. Before the deploy (once)

1. **Push the branch, run the reproducible build, pin it.** The guest's image id changes with
   every LEZ tag, and the canonical build is the Docker one (`repro.yml`: two runners, byte-identical,
   plus an offline rebuild), so this needs GitHub Actions (or any linux/amd64 Docker host):
   ```
   git -C ~/logos/lez-program-registry push origin lez-041-spel08
   ```
   ```
   gh workflow run repro.yml -R jefdiesel/lez-program-registry --ref lez-041-spel08
   ```
   ```
   gh run list -R jefdiesel/lez-program-registry -w repro -b lez-041-spel08 -L 1
   ```
   When it is green (its `stable` job compares the two builds):
   ```
   deploy/pin-image.sh <run id>
   ```
   That writes `artifacts/` (bin, imageid, build.json with `lez_tag`), the SDK's
   `REGISTRY_IMAGE_HEX`, the module's `KNOWN_REGISTRY_IMAGES` and `deploy/expected-image-ids.txt`.
   Then the cycles test wakes up (it skips while `artifacts/` is another LEZ version's build) with
   rc3 numbers: rerun `cargo test --release -p lezreg-engine-test --test cycles`, put the new
   numbers in `EXPECTED` (`tools/engine-test/tests/cycles.rs`) and `docs/CYCLES.md`, and commit, push. The pin commit changes
   nothing the guest compiles (artifacts/, the SDK constant, the module, deploy/), so `repro.yml` on
   it rebuilds the same binary and now *compares* it with `artifacts/`: use that pin commit, once its
   repro run is green, as `[self_entry].commit` and as the checkout the kit runs from.
   A native build gave the candidate in section 7; it is not canonical and the gate
   does not accept it.
2. **Tools on the deploy machine** (release builds, on a disk with room for the LEZ dependency tree):
   - `spel` from **logos-co/spel PR #309** (`jz/lez-v0.4.1`, commit `ad0e023`): SPEL v0.8.0 moved to
     LEZ v0.4.1. The v0.8.0 release links LEZ v0.4.0-rc6 and **cannot sign for a v0.4.1 chain**
     (v0.4.1 binds signatures to the zone). When #309 is merged and released, use the release.
     ```
     cargo install --locked --git https://github.com/logos-co/spel.git --rev ad0e023ca0bce606e18bf09a62a69f208430ea26 spel --root <dir>
     ```
   - `lezreg` from this branch: `cargo build --release -p lezreg`.
   Put both paths in `[tooling]` (or `SPEL_BIN`, `LEZREG`).
3. **Offline checks:** `deploy/test-dry-run.sh` (with `SPEL_BIN` and `LEZREG` set it also runs the
   dry run offline).

## 2. Accounts and funding

| Account | Made by | Funding | Why |
|---|---|---|---|
| Deploy wallet folder | Jef, new folder, mode 700 | – | holds the payer key and (after step 3) the registry's header/upgrade key |
| Deploy payer (`Public/…`) | Jef: `lezreg wallet account new public` in that folder | **60 M LEZ** (see below) | pays the segment writes, the header, the self-entry; must hold the fee *reserve* while each transaction runs |
| Registry header account R | `spel deploy` (step 3), in the same wallet | none | is the program id; its key is the upgrade key and signs the self-entry |
| Seeding account (optional, section 5) | Jef | ~3 M per entry | re-registers the six apps after the deploy |

Measured in the rehearsal (local v0.4.1 chain, minimum base fees, as the official chain shows
today: the LNS deploy there paid 365,896 for a 44,756-cycle transaction): the deploy + self-entry
took **13,225,936** from the payer (spel deploy 11,731,448 + self-entry 1,494,488; `deploy/rehearsal-results.txt`). 60 M (the rehearsal's funding) covers it with room for a failed `spel deploy` retry and one
in-place upgrade (about 12 M each in the rehearsal). Fund from the
~3 B account with:
```
lezreg --rpc https://testnet.lez.logos.co wallet auth-transfer send --from Public/<funded account> --to-initial-key <payer's initial key> --amount 60000000
```
(run in the wallet that holds the funded account; a never-used account is credited by its
initial key, which `wallet account new public` prints).

Make the wallet and payer in a plain Terminal, not in an agent session (it prints a recovery
phrase; redirect it to a mode-600 file kept with the wallet backup):
```
LEE_WALLET_HOME_DIR=<wallet> lezreg --rpc https://testnet.lez.logos.co wallet account new public
```

## 3. The deploy, in order

1. Copy `deploy/params.toml` next to the wallet; fill `[accounts].payer`, `[self_entry].commit`
   (the pushed pin commit, section 1.1), `[tooling]`; set the five `[confirmed_by_jef]`
   entries to `true`.
2. Check out that commit, clean tree, in the repository the kit runs from.
3. Dry run (reads the chain, checks the gate, prints every command; sends nothing):
   ```
   LEE_WALLET_HOME_DIR=<wallet> deploy/deploy.sh --params <live params>
   ```
4. Deploy:
   ```
   LEE_WALLET_HOME_DIR=<wallet> deploy/deploy.sh --params <live params> --send
   ```
   Steps: gate → `spel deploy BIN --fee-payer PAYER --no-save` (prints R) → `spel program-info R
   --verify BIN --format json` (image, mutable, this wallet holds the key) → `lezreg register
   --program R …` dry run then send (the self-entry at (R, R), signed with R's key) → `lezreg show R
   --json` read back → `deploy/state/deployed-ids.env` and `deploy/state/network.json`. Rerun the
   same command after a stop: done steps are skipped. One exception: `spel deploy` itself is not
   resumable. If it stops part way (after some segments, before it prints R), a rerun starts a new
   address and pays the segments again (about 11.7 M); the half-written segments are lost.
5. **Back up the wallet folder now.**

## 4. After the deploy: where R goes

From `deploy/state/network.json` / `deployed-ids.env`:

| Client | File |
|---|---|
| lezreg + Rust SDK | `sdk/rust/network-lez-testnet.json` `programs.program_registry` (= `network.json`'s); then `lezreg --network testnet` reaches it |
| spel | `spel.toml` `address = "R"` (deploy.sh prints the line; `spel deploy --no-save` leaves the file alone) |
| AGENTS.md / README | "The live registry" table |
| Basecamp module | done in module 0.5.0: it embeds `module/rust-lib/network-lez-testnet.json` (the same file as the SDK's) as its default network, and `KNOWN_REGISTRY_IMAGES` holds the pinned id `b234bacf…850f` (beside the rc3 image) |
| Site `/apps/` | `site/apps/network.js` `REGISTRY` on the site branch `apps-official-testnet` |

## 5. Seeding (optional, after the site switch is decided)

On 2026-12-11 the registry held 27 entries (`lezreg --network testnet list`): the self-entry
(2026-12-02), then 4 more deployer entries and 22 third-party entries registered 2026-12-09. To
add more apps, use `lezreg migrate` / `lezreg add` from the directory account (app-registry plan
v2), each about 1.5–3 M in fees (v0.4.1 figures in `docs/CYCLES.md`), with more held as reserve
while it runs. Their
LNS `app.<module>` records must exist on the official LNS (registry v8 `7UDc3BkL…TB3U`).

## 6. How SPEL v0.8 is used

- **Core crate + markers:** `crates/types` is the program's core crate. `Instruction` (the six
  external messages, Borsh-identical to the dispatcher's, `program/tests/spel_v2_message.rs`),
  the five state records and the event trait carry `spel-attrs` v0.8.0 markers (`#[message]`,
  `#[state]`, `#[event]`, feature `idl`, never built into the guest).
- **`spel.toml`** names the program, its IDL, binary and core crate.
- **IDL v2:** `scripts/idl-v2.sh` runs the released `spel generate-idl` v0.8.0 (pinned by commit);
  CI fails if `idl/lez_program_registry.v2.json` differs. That file is the IDL the self-entry names.
- **Deploy, verify, upgrade:** `spel program-id` (the gate), `spel deploy`, `spel program-info
  --verify`, `spel upgrade` (in-place, testnet), `spel inspect`.
- **What SPEL v0.8 does not provide:** a guest framework. v0.8 retired `#[lez_program]`; a program is
  a plain `lee_core::actor_entrypoint!` actor. The registry's actor dispatcher is still generated
  by the in-repo macro crate `spel04-shim` (from the v0.7 attribute syntax, so the v1 IDL path keeps
  working); the guest it produces is exactly such a plain actor program.
- **Gap:** the v0.8.0 release can't sign for LEZ v0.4.1 (zone-bound signatures); deploy/upgrade use
  PR #309's build until it is released.

## 7. Rehearsal and measured values

`deploy/rehearse.sh --fresh` (env in its header) boots a standalone v0.4.1 sequencer and runs the
whole kit. Results: `deploy/rehearsal-results.txt`.

Candidate image id, NOT canonical: a native (non-Docker) build of commit 34b2b61 on a Linux x86_64 Colab VM with rzup's risc0 Rust 1.97.0 gave `482a3b3b1dfcf3065c9b125eb721d469a14cec81928f0f0661e7e4ed9076bcfb` (bin sha256 `585fcc69…7a91`, 552,196 B). The Docker build may differ; only `repro.yml` + `pin-image.sh` pin the id the gate accepts.

## 8. Upgrade (testnet)

```
LEE_WALLET_HOME_DIR=<wallet> spel --program <R> upgrade <new pinned bin> --fee-payer <payer>
```
then `lezreg update` of the self-entry's `image_id`/`version` (signed with R's key). `spel
program-info <R> --verify <bin>` after. To lock it for good: `spel --program <R> finalize --fee-payer <payer>`.
