# Register a project in the LEZ Program Registry: guide for coding agents

You are helping a developer list their LEZ program or Logos Basecamp app in the LEZ Program
Registry, an on-chain registry on Logos's official LEZ testnet. It is a community project, not run
by Logos. Work in the developer's repository, explain each step in plain words, and ask before you
commit anything. Most programs take five commands; the quick path below is all most projects need.

## Rules

- **Never touch keys.** Don't read, print, copy or ask for private keys, seed phrases, wallet
  files or wallet passwords. The developer's wallet signs; you prepare.
- **Never send.** Every command that writes to the chain runs first with `--dry-run`. Show the
  developer the output. Then give them the exact command to run themselves, with `--yes` instead
  of `--dry-run` (for `lezreg add`, also `--plan-sha256 <hash>`: the dry run prints the exact
  flags on its last line). Never add `--yes` yourself.
- **Testnet only:** pass `--network testnet` to every `lezreg` command.
- Change only the repository: `lezreg.toml` (or `lezreg/<name>.toml`), the IDL file it names, and
  (for a claim) `.well-known/lns-claim.txt`. Commit only with the developer's OK. If they want to
  review first, put the change on a branch and open a pull request in their repository.

## Quick path: a program that is already deployed

```sh
# 1. Install (no sudo): lezreg 0.2.3 or newer in ~/.lezreg/bin, plus r0vm (every write needs it)
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/jefdiesel/lez-program-registry/releases/latest/download/install.sh | sh -s -- --with-r0vm
# 2. Is it live, and is it listed already?
lezreg show <PROGRAM_ID> --network testnet
# 3. Write lezreg.toml, naming the entry's author (see step 3 for the flags a repository may need)
lezreg init --detect --network testnet --author Public/<account>
# 4. Dry run, then hand over
lezreg adopt <PROGRAM_ID> --network testnet --dry-run
```

The dry run opens the developer's LEZ wallet on this machine (it must hold the program's header
key) and needs `r0vm`, which the installer fetched; it sends nothing. If it asks for the wallet
password, let the developer run it. They then run step 4 with `--yes` instead of `--dry-run`,
plus `--payer Public/<funded account>` if the signing account holds no LEZ.

**No Storage node needed** (lezreg 0.2.3 and newer). lezreg computes the IDL's Logos Storage
address itself and the entry names the IDL by it. Pinning nodes take the file from the repository
(the IDL that `lezreg.toml` names, at the entry's recorded commit or at `HEAD`, kept only if it
matches the hash on chain) and serve it on Logos Storage at that address; readers can also read it
from the repository directly. So commit `lezreg.toml` and the IDL, and keep that IDL file
unchanged until the next update (step 3.4). An entry made with lezreg 0.2.2 and no node names its
IDL by a bare hash that no node serves: `lezreg update <program> --idl-cid local --idl-file <idl>`
moves it to its Storage address. To also put the IDL on Logos Storage, install with `--with-storage` and run
`lezreg storage up` and the `export LEZREG_STORAGE_API=…` line it prints before sending; if it
stops with `wait for an address: timed out`, start it as `lezreg storage up --nat extip:<public IP>`.

If anything refuses, see "When a command refuses" at the end. Not deployed yet, a Basecamp app,
or a listing to claim: see steps 3 to 5.

## Facts

| | |
|---|---|
| Registry program | `6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP` |
| Sequencer | `https://testnet.lez.logos.co` (built into `lezreg --network testnet`) |
| Browse, and check a repository | https://registry.nameswallet.app/ and https://registry.nameswallet.app/register/?repo=REPO_URL |
| Everything registered, as JSON | https://registry.nameswallet.app/snapshot.json (refreshed every 15 minutes) |
| CLI source and docs | https://github.com/jefdiesel/lez-program-registry |
| Free test LEZ | 10,000,000 from our faucet, once per account (see "Test LEZ" below) |
| Cost | registering a deployed program needs about 2.6M test LEZ on hand; the dry run prints the fee |

## Test LEZ

A new account gets 10,000,000 test LEZ from our faucet with one call. The developer runs
`lezreg wallet account new public` themselves; it prints `Public/<account id>` and the account's
initial key (66 hex digits). Both are public. Then:

```sh
curl -s -m 400 https://lez.nameswallet.app/official -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"bridge_faucet","params":["<initial key>","<account id>","<account id>"]}'
```

Use the account id without `Public/`. The answer can take a few minutes (it waits for the
block): `{"ok": true, ...}`. If the call times out, don't ask again: check the balance first
(`{"jsonrpc":"2.0","id":1,"method":"getAccountBalance","params":["<account id>"]}` to the same
address). Once per account, ever, with a daily limit; "faucet busy" means a grant is being
sent, so wait a minute and check the balance before asking again.

## 1. What is this repository?

- **A program:** it has a RISC Zero guest (a `methods/guest` crate, or `[package.metadata.risc0]`
  in a `Cargo.toml`), for example one built with SPEL. Go to step 3.
- **A Basecamp app:** it has a Basecamp `metadata.json` and no program of its own. Go to step 4.
- **Both:** register the program first (step 3), then the app with `--program <PROGRAM_ID>`.

Find the program id (the account the program was deployed to) in the README or a
`DEPLOYMENTS.md`/`TESTNET.md`-style file, with its image id and the commit it was built from.
Ask the developer if nothing says.

## 2. Is it already listed?

`lezreg show <PROGRAM_ID> --network testnet` reads the chain at once. Or fetch `snapshot.json`
and look for entries whose `source.repo` is this repository, or whose `name` or `program`
matches. Each entry has `address`, `name`, `version`, `author`, `kind` and `tags`.

- **The developer's own entry exists:** to change it, bump `version` in `lezreg.toml`, commit,
  and run `lezreg publish --network testnet --dry-run`.
- **Only a third-party entry exists** (`kind` is `community`): someone else listed it. The
  developer can still add the program's own entry (step 3); clients show it as the deployer's
  and list it first.
- **Listed by the Names Wallet apps directory:** the entry's author is
  `57czQWjjPiHNYmuaxKnL5MmCuFmgdvpMCo2kDEYQBukD` and it has the tag `in-trust`. The developer
  can claim it: go to step 5.

## 3. Register a program

1. **Who signs.** A program's own entry can only be signed by the key of its program account
   (the header key), which sits in the deployer's LEZ wallet (`LEE_WALLET_HOME_DIR`, default
   `~/.lee/wallet`). An immutable program is fine: that fixes its code, not the account's key.
   The fee is paid by the first signer, and header accounts usually hold no LEZ, so the
   developer adds `--payer Public/<a funded account>` (see "Test LEZ").
2. **Where the file goes.** In the folder that builds the guest: the workspace with its
   `Cargo.lock`, and every path the guest's `Cargo.toml` depends on (a `path = "../core"` means
   the folder above). One program there: `lezreg.toml`. Several programs sharing that folder: one
   `lezreg/<name>.toml` each, passed with `--config lezreg/<name>.toml` (paths inside are
   relative to `lezreg/`, so the IDL is `../idl/x.json`). `init` prints this hint when it applies.
3. **Write it:**
   ```sh
   lezreg init --detect --network testnet --author Public/<account>
   ```
   `--author` writes `[deploy] author`, the line that links the repository to the entry ("Repo
   linked"): without it the entry can never show that. Use the developer's usual account (it then
   co-signs, and the entry is listed under an account with a history), or the program's own
   account (`Public/<PROGRAM_ID>`, nothing more to sign). Add flags when the repository needs
   them:
   - `--manifest-path <path to the guest's Cargo.toml>` when there is more than one guest;
   - `--binary <name>` when the guest crate has several `[[bin]]` targets: the one deployed;
   - `--idl <path>` when the IDL isn't the only `*.idl.json` under `idl/`;
   - `--name <name>` (lowercase letters, digits, `.`, `_`, `-`, at most 32 bytes; fixed forever
     once registered), `--description "<text>"` and `--tag <tag>` (up to 8).
   Check that the IDL file exists. A SPEL IDL (v1 or v2) is decoded by clients; any other JSON
   is stored and shown as "format not recognised".
4. **Record the deployed commit.** The entry records the commit you send from, and `lezreg
   verify` rebuilds exactly that. If the program's code has changed since it was deployed, send
   from the deployed commit with the new files copied in and left unstaged (project files never
   count as uncommitted changes; other copied files, such as an IDL, do while staged):
   ```sh
   git checkout <deployed commit>
   git checkout <branch with the files> -- lezreg.toml && git reset -q -- lezreg.toml   # or: lezreg
   ```
   If the IDL in the repository has changed since the deploy, commit the deployed version as a
   copy (for example `lezreg/idl/<name>.json`) and point `idl` at it, so readers falling back to
   the repository find bytes that match the hash on chain.
   `[build]` is filled from the lockfile, with the `risczero/risc0-guest-builder` image that
   matches risc0-build. If the developer built with another container, `verify` may not match:
   say so.
5. **Show the file**, commit it with their OK and push (or open a pull request).
6. **Dry run:**
   ```sh
   lezreg adopt <PROGRAM_ID> --network testnet --dry-run      # a program already deployed
   lezreg publish --network testnet --elf <guest ELF> --dry-run   # deploy and register
   ```
   (`lezreg build` makes the ELF and needs Docker.)
7. **Hand over:** show the dry-run output and give them the same command with `--yes` in place
   of `--dry-run` (plus `--payer` if needed) to run themselves.
8. **Check:** `lezreg show <PROGRAM_ID> --network testnet` reads the entry from the chain at once.
   Within 15 minutes its page on https://registry.nameswallet.app/ shows "Repo linked".

## 4. Register a Basecamp app

1. Ask for their account, the `Public/<id>` their wallet signs with (see "Test LEZ" if none).
2. Preview, from the repository's address. `lezreg add` only previews unless given `--yes`: it
   fills in the details from `metadata.json` and the release files and prints everything that
   would be signed.
   ```sh
   lezreg add https://github.com/<owner>/<repo> --network testnet --publisher Public/<their account>
   ```
   Add `--program <PROGRAM_ID>` if the app calls its own program, and `--name <lns name>` if the
   developer holds an LNS name for it. If it says "could not determine module name", the
   repository has no `metadata.json` at the top: add `--module <the app's module name>`.
3. Hand over: the preview ends with `to send exactly this plan: --yes --plan-sha256 <hash>`. The
   developer runs the same command with those two flags added; a plan read from GitHub is
   refused without the hash. Sending uploads the app's description to a Logos Storage node, which
   apps still need: install with `--with-storage`, then run `lezreg storage up` and the export
   line it prints (and `--nat extip:<public IP>` if it times out). In Basecamp they can instead use the
   Registry app's **+ Add** button and paste the repository address: one approval, nothing to
   install.

## 5. Claim a listing held in trust

1. Ask for their account.
2. Add the file `.well-known/lns-claim.txt` to the listing's repository, on the default branch,
   with one line per app:
   ```
   transfer lns:<name> to <their account>
   ```
   `<name>` is the listing's LNS name (its `lns` field in `snapshot.json`). Commit and push with
   their OK.
3. At the next daily run (09:00 US Eastern), the directory registers `lns:<name>` for one year,
   paid by the directory, and sends it to that account, if nobody holds the name yet.
4. Then register the app from that same account (step 4). Once their own entry exists, the daily
   run retires the directory's listing, so theirs is the one shown.

## 6. Give the project a web page on its LNS name

Every listing that names an LNS name (`lns:<name>`) gets a ready page from the registry: one plain
HTML file with no scripts, made from the entry (title, description, author, source, install link,
program id). Put on the name, it opens in Basecamp at `lns://<name>` and in any web browser at
`https://<name>.lnsweb.online`.

1. Find the entry's address (`lezreg show … --network testnet`, or its page on
   https://registry.nameswallet.app/), then download its page:
   ```
   curl -fsSLo lns-page.html https://registry.nameswallet.app/e/<entry address>/lns-page.html
   ```
   Show the developer the file before going on.
2. If the developer doesn't have the `names` tool, give them the install line:
   ```
   curl -fsSL https://logos-names.wrapit.workers.dev/install.sh | sh
   ```
3. Give them this command to run themselves, from the wallet that holds the name (it signs and
   sends; there is no dry run, so never run it yourself):
   ```
   names set-page <name> lns-page.html
   ```
   Pages are kept on chain: about 380 test LEZ per byte, so about 1.6M for a 4 KB page (the
   faucet covers it). It replaces any page already on the name.
4. Check: `https://<name>.lnsweb.online` shows the page within a few minutes.

When the entry changes, download the page again and rerun step 3. No name yet: register one at
https://nameswallet.app/lns/, then name it as the listing's author (`lns:<name>`).

## When a command refuses

Show the developer the message word for word, then:

| It says | Do |
|---|---|
| `has several bin targets (…): pass --binary` | rerun `init` with `--binary <the deployed one>` |
| `uncommitted changes (…): commit them first` | commit; for files copied onto a deployed commit, `git reset -q -- <those files>` (`lezreg.toml` and `lezreg/*.toml` never count) |
| `no Cargo.lock above …` | commit the workspace's `Cargo.lock`: `verify` can't reproduce without it |
| `nothing is deployed at …` | wrong id, or not deployed yet: use `publish --elf` |
| `not an IDL format lezreg recognises` (a note) | fine to send; clients show "format not recognised" |
| a Storage connection error | `adopt`/`publish`: update lezreg to 0.2.3 or newer (rerun the install line). `add`: install with `--with-storage`, run `lezreg storage up` and its export line |
| `wait for an address: timed out` | restart the node with `--nat extip:<public IP>` (lezreg 0.2.3 `adopt`/`publish` carry on without it) |
| `there is no wallet at …` | the dry run must run where the developer's wallet is; point `LEE_WALLET_HOME_DIR` at it; a new empty wallet (`lezreg wallet account new public`) won't hold the program's key |
| `… is deployed, but this wallet does not hold its header key` | the wallet that deployed the program is elsewhere: run it there, or set `LEE_WALLET_HOME_DIR` to it. Don't take the suggested `--third-party` for the developer's own program: that makes a community entry, not theirs |
| not enough funds (it says how much) | the faucet (see "Test LEZ"), or `--payer` with a funded account |
| `could not determine module name` | `lezreg add … --module <module name>` |

`lezreg doctor --network testnet` checks the sequencer, the Storage node, the wallet and Docker
in one go. Anything else: see the CLI's README.

## Done

Open https://registry.nameswallet.app/register/?repo=REPO_URL: it shows what the entry holds and
whether anything is missing. The site refreshes every 15 minutes; `lezreg show` reads the chain
at once.
