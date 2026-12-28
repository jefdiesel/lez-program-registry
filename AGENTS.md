# AGENTS.md: LEZ Program Registry

For coding agents (and people in a hurry). Last checked: 2026-11-27.

The registry turns a LEZ program id into a name, version, author, interface file (IDL) and a
source pointer anyone can rebuild and compare. `lezreg` is its command line. Full docs:
`README.md`, `docs/sdk.md` (resolve an id from Rust, JavaScript or a Basecamp module),
`docs/APPS.md` (apps checked by LNS name), `docs/CYCLES.md` (what each operation costs).
Every `lezreg` command, in one table: README §"All commands".

## The live registry

**Logos's official LEZ testnet (LEZ v0.4.1)**: deployed 2026-12-02 with SPEL v0.8 (`spel deploy`
from logos-co/spel PR #309, since released as SPEL v0.8.1; `deploy/RUNBOOK.md`), registered in itself. `--network testnet`
reaches it. The older registry on this project's rc3 test network is still up, read-only for a
v0.4.1 build of lezreg (v0.4.1 binds signatures to a zone).

| | Official LEZ testnet (live) | Our rc3 test network (older) |
|---|---|---|
| LEZ | v0.4.1, channel `0404…04`, zone `52a0e231…1bcb` | v0.4.0-rc3 |
| Sequencer | `https://testnet.lez.logos.co` (no browser CORS) | `https://lez.nameswallet.app/` |
| Registry id | `6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP` (image `b234bacf…850f`) | `7sGWX1JTYoD2GFs69sWdX9PqJzhpcdk8ouZBu3BYeY82` |
| Network file | `sdk/rust/network-lez-testnet.json` (`--network testnet`) | `sdk/rust/network-rc3.json` (`LEZREG_NETWORK_FILE=`) |

## Rules for agents

- **Never put a private key, seed phrase or wallet file in a prompt, a log, a commit or an issue.**
  Don't read `~/.lee/wallet` or any `storage.json` into your context.
- **Never send a transaction without `--dry-run` first**, and show the dry run's output to the
  person before sending. A failed transaction still pays its fee.
- **Never pass `--yes` on your own.** It allows writing through a remote sequencer; the person
  must decide that.
- Keys and coins need a human: you cannot create a funded account. Test LEZ for a new account:
  the faucet in https://registry.nameswallet.app/agents.md ("Test LEZ"), once per account.
- Reads (`show`, `list`, `search`, `doctor`) are safe: no account, no coins, nothing is signed.

## Read the live registry (no account needed)

```sh
# install lezreg (Linux x86_64/aarch64 with glibc 2.34+, macOS on Apple silicon; checks SHA-256; edits no shell files)
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/jefdiesel/lez-program-registry/releases/latest/download/install.sh | sh
export PATH="$HOME/.lezreg/bin:$PATH"
lz() { lezreg --network testnet "$@"; }   # Logos's official LEZ v0.4.1 testnet
lz doctor                                 # sequencer, clock and registry should say ok
lz list                                   # every entry, newest first
lz show 6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP    # the registry's own entry
lz show H4BEP7pMFjS2tiZmPfRgjfYUeMkC8A3U5VmFRs8UeDN    # a registered program (Vest)
lz show <PROGRAM_ID> --json               # any program: entry, status, IDL pointer, source
```

The installer fetches the latest release. 0.2.0 is the first built for LEZ v0.4.1 (it signs for
the official testnet's zone); 0.1.0 was for this project's older rc3 network and can't write to
v0.4.1.

No prebuilt build for your machine (Intel Mac, musl)? Build it: `git clone` this repository,
`cargo build --release -p lezreg` (Linux also needs libpcsclite-dev and pkg-config), and use
`target/release/lezreg`.

`show` prints the deployer entry (written with the program's own key), whether the program
still runs the code the entry describes (`FRESH` or `STALE`), the repository link (`repository`:
whether the repository's `lezreg.toml` names this author under `[deploy] author`; `verify` prints
the same line, and `--no-git` / `LEZREG_NO_GIT=1` turns forge reads off for both the IDL fallback
and the repository link check), and any community entries.
This address refuses grouped requests, so `list` and `search` read one call at a time there:
correct, just slower.

## Register a program (needs a person)

What the person must have: the program deployed on this network, the program's header key in
their LEZ wallet (`~/.lee/wallet`; rc3 wallets do not load on v0.4.x), a funded account, an IDL file, and a public git repository
at the deployed commit. Writes also need `r0vm` 3.1.0 for the local simulation and a Logos
Storage node for the IDL upload: add `-s -- --with-r0vm --with-storage` to the install line
(`... | sh -s -- --with-r0vm --with-storage`), then `lezreg storage up` starts the node (API on
port 8090: run the `export LEZREG_STORAGE_API=…` line it prints; if it times out waiting for an
address, restart it with `--nat extip:<public IP>`). Only `lezreg module send` needs the network
saved first (`lezreg network set <name> --rpc <url> --registry <id>`). The step-by-step guide for
agents is https://registry.nameswallet.app/agents.md.

```sh
cd <the program's repository>
lz init --detect                          # writes lezreg.toml from Cargo.toml, Cargo.lock and git; refuses a dirty tree
lz adopt <PROGRAM_ID> --dry-run           # simulate: what would be written, the gas and the fee; sends nothing
# show that output to the person; only if they agree, and they add the flags themselves:
#   lz adopt <PROGRAM_ID> --payer <funded account> --yes
```

Have the person commit `lezreg.toml` and the IDL file it names (`[program] idl`, relative to
`lezreg.toml`) and push them: when Storage cannot serve the IDL, readers fetch both from the
entry's repository (recorded commit, then `HEAD`) and keep the IDL only if it hashes to the
on-chain reference. Several programs registered from one directory: one file each at
`lezreg/<name>.toml` (`idl = "../idl/..."`), with `--config lezreg/<name>.toml` on `publish`
and `adopt`. `--no-git` / `LEZREG_NO_GIT=1` turns the git fallback off.

`publish` does the same for a program that is not deployed yet (`--elf <program.bin>`), and
updates an entry that is already registered. Costs: registering Vest (a deployed program, IDL
of 8 KB) on the official v0.4.1 testnet on 2026-12-09 simulated 194,835 cycles and needed about
2.6M held for the fee reserve (rc3 figure: about 1.5M spent); deploying and registering costs about 24 per byte
of program (`docs/CYCLES.md`).

## Work on this repository

- Tests: `cargo test --release -p lezreg-sdk -p lezreg`, `cargo test --release -p lezreg-engine-test`
  (needs the risc0 guest toolchain; `cycles_match_docs_cycles_md` checks `docs/CYCLES.md`), and
  `node --test` (JS SDK and the browser's logic). The module's tests run in `module.yml`. The full
  list is README §Tests.
- The Basecamp module (`module/`, `program_registry` 0.5.0) and its app (`registry_browser`
  0.3.1, needs module >= 0.5.0; one column with Back below about 760 px of content; render it
  with `registry_browser/tools/render.py`, which also probes every item for running past the
  window's right edge, from answers built by `tools/answers_from_list.py` out of a read-only
  `lezreg --network testnet list --json`): `check_app` fetches an app's `metadata.json` and release
  digests from GitHub (only `raw.githubusercontent.com` and `api.github.com`, no redirects, no
  proxy; the reader is `lezreg_sdk::github`, shared with `lezreg`) for the three checks;
  `confirm_add` uploads the descriptor and stub through Basecamp's `storage_module` before
  signing. Give `check_app` the `entry` address: its verdict is bound to that entry, module and
  descriptor hash, and a verdict never shows on another entry. With `entry`, the module, name,
  repository, release query and root `metadata.json` come from the chain and the entry's own
  descriptor (a caller's are ignored); an unreadable, invalid or other-module descriptor is never
  verified, and the entry's author must hold the LNS name it claims (owner tag, as the site
  checks). A "verified" stub needs this caller's passing check of the entry as it is now, with
  that descriptor and name (`lezreg_sdk::verified_stub_allowed`, shared with `lezreg stub`).
  Entry details and `list_unified` include `repo_link: {status, repo, ref, path, named, reason}`,
  `inspect_repo` reads `metadata.json` and `lezreg.toml` at `HEAD` for the + Add form, and
  `check_claim_file(entry)` reads a held-in-trust entry's `trust.claim_repo` for
  `.well-known/lns-claim.txt` at `HEAD` via `github.rs`, parses it with `parse_claim_proof`, and
  returns `{status: found|missing|invalid|off|not_in_trust, name, account, reason}`.
  Module setting `git` (bool, default `true`, UI-settable via `config_set {"git": …}` or the
  Settings checkbox in `registry_browser`, and also disabled by `LEZREG_NO_GIT=1`): when `false`,
  no forge is contacted and the IDL git fallback, app repo/release checks, `repo_link`,
  `inspect_repo`, and `check_claim_file` all report `"off"`.
- App listing rules (SDK `unified.rs` / `app_registry.js`): no entry hides or replaces another;
  the only merge is a program's Deployer entry carrying the third-party entries for that same
  program. A forwarded LNS name is never verified. Held-in-trust listings follow the three-step
  claim flow (`docs/APPS.md`): the developer commits `.well-known/lns-claim.txt`
  (`transfer lns:<name> to <account>`) on the claim repository's default branch; at the next
  daily run (09:00 US Eastern) the directory account sends `lns:<name>` to that account (if nobody
  holds it yet, it first registers it for one year, at its own cost); once the developer registers their own entry from that
  account, the daily run retires the directory's listing (`delisted`).
- Static browse site (`tools/browse/`): `snapshot.mjs` + `build.mjs` generate the index, entry
  pages (`/e/<addr>/`, `/p/<name>/`), `/register/` (checks `lezreg.toml`, IDL, `metadata.json`,
  and `snapshot.json` straight from the forge with copied `sdk/js/{lezreg,app_registry}.js`),
  and `/about/`. Zero inline scripts (`script-src 'self'`); CSP `connect-src` allows `'self'`,
  `https://raw.githubusercontent.com`, `https://gitlab.com`, and `https://codeberg.org`. Tests:
  `node --test 'tools/browse/*.test.mjs'` (Node 24 refuses a bare directory argument).
- Per-entry LNS pages (`tools/browse/page.mjs`, not published yet): `node tools/browse/page.mjs
  <snapshot.json> <outdir>` writes `<label>/index.html` per entry plus a sorted `manifest.json`
  (label, address, sha256, bytes). Pages must stay deterministic (no build time), script-free,
  under 10 KB, and pass the LNS gateway's a11y check. Labels (`pageLabels`): own LNS name if no
  other live entry uses it, else a slug of the title/name, `-<first 4 of address>` on a clash;
  at most 32 characters (LNS's name limit). Tests run on `tools/browse/testdata/snapshot-2026-12-28.json`.
- `lezreg add` from a GitHub URL: the dry run prints `plan sha256`; sending needs
  `--yes --plan-sha256 <hash>` (the person passes it, never an agent on its own). Module tests: `cd module/rust-lib && cargo test` (needs
  `module/logos-rust-sdk-src`, see `module.yml`); no test touches the network.
- SPEL v0.8: `scripts/idl-v2.sh [--check]` regenerates `idl/lez_program_registry.v2.json` with the
  released `spel generate-idl` v0.8.0 from `crates/types` (`spel.toml`); `cargo check -p
  lezreg-types --features idl` compiles the markers. Deploy kit: `deploy/RUNBOOK.md`,
  `deploy/test-dry-run.sh`.
- Offline IDL tools, no chain needed: `lezreg idl encode|decode --idl F`, `lezreg call --idl F
  --message M --args JSON --plan` (sends nothing), `lezreg image-id <elf|bin> --compare <hex>`.
- The whole walk an evaluator runs: `scripts/demo.sh` (starts its own sequencer and Storage
  nodes; `--verify` needs Docker). CI runs it in `.github/workflows/demo.yml`.
- The on-chain program is `program/`; its reproducible build is `artifacts/` (built in CI by
  `repro.yml`, never by hand). Don't change `program/` or `artifacts/` without saying so: the
  image id is the registry's identity.
- Keep this file current: when a command, the network or the registry id changes, change it here
  in the same commit.

## What was checked, and how

- The install line, then `list`, `doctor` and `show` against the live address: run 2026-11-13
  on macOS arm64 with the published lezreg 0.1.0; the installer also runs in CI on Debian,
  Ubuntu and Fedora.
- `init --detect`, `publish` and `adopt`: run on every push by `.github/workflows/e2e.yml`
  against a local sequencer. `--dry-run` is exercised by `scripts/demo.sh` (also in CI), for a deploy.
  `adopt --dry-run` against the live address with an outside account has not been run by the
  authors.
- `--network testnet network show --check-chain` and `show` with its IDL status line: run
  2026-11-20 against the live address from a source build (chain check ok; IDL status
  "unavailable" without a local Storage node, entry still shown).
- Building `lezreg` from a clean clone: CI (`ci.yml`, `demo.yml`) on Linux; macOS arm64 by hand.
