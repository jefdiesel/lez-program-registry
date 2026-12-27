# AGENTS.md: LEZ Program Registry

For coding agents (and people in a hurry). Last checked: 2026-12-11 (the live network, entry
count and released versions; see "What was checked").

The registry turns a LEZ program id into a name, version, author, interface file (IDL) and a
source pointer anyone can rebuild and compare. `lezreg` is its command line. Full docs:
`README.md`, `docs/sdk.md` (resolve an id from Rust, JavaScript or a Basecamp module),
`docs/APPS.md` (apps checked by LNS name), `docs/CYCLES.md` (what each operation costs).
Every `lezreg` command, in one table: README §"All commands".

## The live registry

**Logos's official LEZ testnet (LEZ v0.4.1)**: deployed 2026-12-02 with SPEL v0.8 (`spel deploy`
from logos-co/spel PR #309, since released as SPEL v0.8.1; `deploy/RUNBOOK.md`), registered in itself. `--network testnet`
reaches it; on 2026-12-11 it held 27 entries. The older registry on this project's rc3 test
network is still up, read-only for a v0.4.1 build of lezreg (v0.4.1 binds signatures to a zone).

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
still runs the code the entry describes (`FRESH` or `STALE`), and any community entries.
`list` and `search` read in JSON-RPC batches of 100, and fall back to one call at a time if an
endpoint refuses batches. This address accepted a 100-call batch on 2026-12-11.

## Register a program (needs a person)

What the person must have: the program deployed on this network, the program's header key in
their LEZ wallet (`~/.lee/wallet`; rc3 wallets do not load on v0.4.x), a funded account, an IDL file, and a public git repository
at the deployed commit. Writes also need `r0vm` 3.1.0 for the local simulation: add
`-s -- --with-r0vm` to the install line (`... | sh -s -- --with-r0vm`). A Logos Storage node is
optional: without one, `publish`/`adopt` (0.2.3) name the IDL by its Logos Storage address, which
lezreg computes itself, and pinning nodes serve the file from the repository at that address
(commit the IDL). To upload too, install with `--with-storage`, run `lezreg storage up` (API
on port 8090: run the `export LEZREG_STORAGE_API=…` line it prints; if it times out waiting for
an address, restart it with `--nat extip:<public IP>`). Only `lezreg module send` needs the network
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
- The Basecamp module (`module/`, `program_registry` 0.5.5) and its app (`registry_browser`
  0.4.3, needs module >= 0.5.5; both pinned to `logos-module-builder` `c1572d8` for Basecamp
  0.4.2; one column with a pinned Back button outside the Flickable below about 760 px of content; render it
  with `registry_browser/tools/render.py`, which also probes every item for running past the
  window's right edge, from answers built by `tools/answers_from_list.py` out of a read-only
  `lezreg --network testnet list --json`): `program_registry` 0.5.5 reports `"platform"` and
  `"blob_mirrors"` in `config_get` (`blob_mirrors`: list of up to 4 `https://` base URLs ending in
  `/`, validated like `storage_api`, default `["https://registry.nameswallet.app/blob/"]`, editable
  via `config_set` by trusted callers and passed into every `FetchConfig` in `get_idl`,
  `list_unified`, and `check_app`; `sdk/rust/src/idl.rs` serves verified sha256-addressed blobs
  from the on-disk cache via `fetch_cached_idl` with zero network I/O and drops corrupt cache
  files, tries `FetchConfig.mirrors` after cache, own directories, and the Storage node with 2 s
  connect / 5 s total timeouts, `MAX_IDL` limit, sha256 + size check, cache on hit,
  `IdlSource::Mirror`, skips Storage backoff when the node is unreachable, and skips the extra
  `node.info()` probe on single-attempt fetches), persists entry-bound `app_checks` verdicts on
  disk (keyed and bound identically to memory, expiring after 5 minutes of real time, dropping any
  corrupt/mismatched entry), checks the verified disk cache before `IDL_MISSES` (and lets explicit
  `refresh: true` bypass `IDL_MISSES`), skips `git_fallback` for pure apps in `list_unified`,
  exposes `inspect_repo` (reads a GitHub repo's root `metadata.json` for `+ Add` Guess), trusts
  both `registry_browser` and `registry_browser_backend` in `TRUSTED_APPS`, uses hash-checked git
  fallback (`idl::fetch_entry_idl`) in `list_unified`, `check_app`, and `get_idl` when no local
  Storage HTTP node runs, keeps community app listings (tagged `"app"`, or carrying a descriptor
  with `catalog`/release `files`) as their own unified cards in `list_unified` (rather than hiding
  them inside a Deployer program's `alternatives`), and returns the bound hash-checked descriptor
  from `check_app`. `sdk/rust/src/app_verify.rs` formats unavailable descriptor errors in plain
  words (no Rust Debug output) and allows multi-app repositories to declare `"modules": [...]`
  (up to 16 validated module names under the same `author`) in root `metadata.json` while keeping
  N6's root-only `metadata.json` protection. `registry_browser` 0.4.3 loads the initial list pages
  with `check_lns: false, fetch_descriptors: false` so chain rows plus disk-cached descriptors and
  fresh verdicts appear immediately without waiting for background checks (keeping scroll position
  when appending page 2+), then runs background descriptor+LNS batches (`check_lns: true,
  fetch_descriptors: true`, 8-entry cursor batches, merging by address while keeping selection,
  scroll, and full `check_app` verdicts, pausing for any user action, showing `"Checking names: N
  of M…"` while running, and retrying a detail call once if it timed out behind an in-flight list
  call), then runs background `check_app` one at a time (at most 6 per list load, paused while
  `userBusy`, showing `"Checking apps: N of M…"`) for entries whose LNS name has an `app.<module>`
  record (status `unchecked`) so the Verified filter populates on launch; shows a fourth `"4. Entry
  descriptor"` check row whenever a verdict is unbound or unreadable, labels differing community
  listing vs deployer freshness side by side (`Listing: Fresh` + `Deployer: Stale`), places the
  Install card before the trust box and Three checks, uses `"Install Local Package"` and friendly
  platform labels, counts only repository-backed apps in the `Installable` pill, hides author
  Update…/Freeze… controls unless the user is the entry's author, resets unfocused `Field` cursor
  to 0 so long descriptions aren't clipped at the start, keeps `Clear` fixed beside `Search`,
  scrolls `+ Add` Preview errors into view, reads GitHub `metadata.json` for Guess (falling back
  to URL), always shows `.well-known/lns-claim.txt` in held-in-trust claim steps, and filters as
  you type (250 ms debounce; Enter and Search still work) using `rankQuery(u, query)` (strips
  leading `lns://` or `lns:`, splits punctuation and camelCase/joined names, matches multi-word
  space-removed queries, weights title/module > LNS > program id (4+ prefix, `hasProgram` only) >
  developer > tags (20) > description/note/repo (10) excluding `app`, `in-trust`, trust holder
  text, and catalog URL, ordered by score, apps before bare programs, then newest); it
  ships a C++ backend (`registry_browser_backend`,
  `"backend": "module"`) that carries every `program_registry` call from the screen over
  `logos::LpClient("program_registry", moduleName())` (`callRegistry` / `registryReplied` with an
  allowlist of the 20 methods `Main.qml` uses; never QML `logos.callModuleAsync`) and forwards
  click-triggered `apps.install`, `basecamp.repositories.manage`, `basecamp.packages.open`, and
  `basecamp.apps.launch` through `intents_module` (`logos.bind_intents("intents_module")`, never
  through `program_registry` or QML `logos.request`), returning `{ok, data, error}` to QML; app
  listings show an Install in Basecamp card (one-click `Install in App Manager` only when a
  validated `https://` `catalog` URL is present and not `mismatch`, paired with a "What should
  open" comparison block `registry.installExpect` naming the app/version, cleaned repository URL
  with Copy, and shortened app-file root with full Copy — shown above the button and kept under
  `registry.installResult` after App Manager opens; `installTarget` also carries `version` and
  `rootHash` while `requestInstall` sends `{name, repositoryUrl}` only for App Manager 1.0.0 —
  no-catalog targets are refused in both QML and the backend and show manual platform-filtered
  `.lgx` + `sha256` steps or a plain no-repository note with a release-page link; Deployer
  program detail also links to its community app listings). `check_app` fetches
  an app's `metadata.json` and release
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
- App listing rules (SDK `unified.rs` / `app_registry.js`): no entry hides or replaces another;
  the only merge is a program's Deployer entry carrying the third-party entries for that same
  program. A forwarded LNS name is never verified. A held-in-trust name goes only to the account
  in the repository's own `.well-known/lns-claim.txt`, read by the tool (`check_trust_claim`).
- `lezreg add` from a GitHub URL, and `lezreg publish --from-release <URL>` (0.2.1): the dry run
  prints every field it will write and `plan sha256`; sending needs `--yes --plan-sha256 <hash>`
  (the person passes it, never an agent on its own). `add`'s hash covers every source and build
  field.
- Writes in 0.2.1: `update|transfer|freeze <name>` print the entry they target before signing,
  and a name whose only entry is a third-party entry targets that entry. `--dry-run` uploads
  nothing (`--idl-cid push` included). `update --repo/--commit/--docker-root` drops the stale
  source archive. Deploy checks the loader's limits (8 PT_LOAD segments, 4 MiB) first.
- The JS SDK's `buildChange` writes `lezreg-change/1` (the format `lezreg module send` and the
  module read; `sdk/js/fixtures/change-register.json` is parsed by a Rust test) and takes
  `sequencer`. Module tests: `cd module/rust-lib && cargo test` (needs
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

- With the released lezreg 0.2.0 on macOS arm64, 2026-12-11, against the official testnet and
  an empty config dir (so the embedded network file was used): `network show --check-chain`
  (chain check ok, registry `6yM4pB…iCP`), `list` (27 entries), `show 6yM4pB…` (FRESH, image
  `b234bacf…850f`), `search name vest`, `search author`. A batch of 100 `getLastBlockId` calls to the
  sequencer returned 100 results.
- The install line, then `list`, `doctor` and `show`: run 2026-11-13 on macOS arm64 with lezreg
  0.1.0 against the older rc3 network (then the live one), not rerun since; the installer also
  runs in CI on Debian, Ubuntu and Fedora.
- `init --detect`, `publish` and `adopt`: run on every push by `.github/workflows/e2e.yml`
  against a local sequencer. `--dry-run` is exercised by `scripts/demo.sh` (also in CI), for a deploy.
  `adopt --dry-run` against the official testnet with an outside account has not been run by the
  authors.
- `--network testnet network show --check-chain` and `show` with its IDL status line: run
  2026-11-20 against the rc3 network (then the default) from a source build (chain check ok; IDL
  status "unavailable" without a local Storage node, entry still shown). On 2026-12-11 with 0.2.0
  against the official testnet, `show 6yM4pB…` also gave IDL status "unavailable" on this machine,
  with the entry still shown.
- Building `lezreg` from a clean clone: CI (`ci.yml`, `demo.yml`) on Linux; macOS arm64 by hand.
