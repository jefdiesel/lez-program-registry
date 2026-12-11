# Register a project in the LEZ Program Registry: guide for coding agents

You are helping a developer list their LEZ program or Logos Basecamp app in the LEZ Program
Registry, an on-chain registry on Logos's official LEZ testnet. Work through the steps below in
the developer's repository. Explain each step in plain words, and ask before you commit anything.

## Rules

- **Never touch keys.** Don't read, print, copy or ask for private keys, seed phrases, wallet
  files or wallet passwords. The developer's wallet signs; you prepare.
- **Never send.** Every command that writes to the chain runs first with `--dry-run`. Show the
  developer the output. Then give them the exact command to run themselves, with `--yes` instead
  of `--dry-run` (for `lezreg add`, also `--plan-sha256 <hash>`: the dry run prints the exact
  flags on its last line). Never add `--yes` yourself.
- **Testnet only:** pass `--network testnet` to every `lezreg` command.
- Change only the repository: `lezreg.toml`, the IDL file it names, and (for a claim)
  `.well-known/lns-claim.txt`. Commit only with the developer's OK.

## Facts

| | |
|---|---|
| Registry program | `6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP` |
| Sequencer | `https://testnet.lez.logos.co` (built into `lezreg --network testnet`) |
| Browse, and check a repository | https://registry.nameswallet.app/ and https://registry.nameswallet.app/register/?repo=REPO_URL |
| Everything registered, as JSON | https://registry.nameswallet.app/snapshot.json (refreshed every 15 minutes) |
| CLI source and docs | https://github.com/jefdiesel/lez-program-registry |
| Free test LEZ | 10,000,000 from our faucet, once per account (see "Test LEZ" below) |

Install the CLI (no sudo; it puts `lezreg` in `~/.lezreg/bin` and prints the `PATH` line):

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/jefdiesel/lez-program-registry/releases/latest/download/install.sh | sh -s -- --with-r0vm --with-storage
```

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

## 2. Is it already listed?

Fetch `snapshot.json` and look for entries whose `source.repo` is this repository, or whose
`name` or `program` matches. Each entry has `address`, `name`, `version`, `author`, `kind` and
`tags`.

- **Listed by the developer already:** to change it, bump `version` in `lezreg.toml`, commit,
  and run `lezreg publish --network testnet --dry-run`.
- **Listed by the Names Wallet apps directory:** the entry's author is
  `57czQWjjPiHNYmuaxKnL5MmCuFmgdvpMCo2kDEYQBukD` and it has the tag `in-trust`. The developer
  can claim it: go to step 5.

## 3. Register a program

1. Ask the developer for their account, the `Public/<id>` their wallet signs with. If they have
   none, they run `lezreg wallet account new public` themselves and get test LEZ (see "Test
   LEZ"). Registering a deployed program needs about 2.6M on hand; deploying needs more (the
   dry run says how much).
2. Write the project file:
   ```sh
   lezreg init --detect --author Public/<their account>
   ```
   It writes `lezreg.toml`. Check that `[program]` has the right `name`, `version`, `description`
   and `idl`, that the IDL file exists at that path, and that `[deploy] author` is their account.
   The author line links the repository to the entry: only someone who can push to the
   repository can write it, and only that account can sign the entry. Several programs in one
   repository each get a `lezreg/<name>.toml`, passed with `--config lezreg/<name>.toml`.
3. Show the developer the file, then commit `lezreg.toml` and the IDL with their OK, and push.
4. Dry run:
   ```sh
   lezreg adopt <PROGRAM_ID> --network testnet --dry-run      # a program already deployed
   lezreg publish --network testnet --elf <guest ELF> --dry-run   # deploy and register
   ```
5. Hand over: show the dry-run output and give them the same command with `--yes` in place of
   `--dry-run` to run themselves.
6. Check: `lezreg show <PROGRAM_ID> --network testnet` reads the entry from the chain at once.
   Within 15 minutes its page on https://registry.nameswallet.app/ shows "Repo linked".

## 4. Register a Basecamp app

1. Ask for their account, as in step 3.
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
   refused without the hash. Sending uploads the app's
   description to a Logos Storage node (`--storage-api`, default `http://127.0.0.1:8080`; the
   installer's `--with-storage` sets one up). In Basecamp they can instead use the Registry app's
   **+ Add** button.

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

## Done

Open https://registry.nameswallet.app/register/?repo=REPO_URL: it shows what the entry holds and
whether anything is missing. The site refreshes every 15 minutes; `lezreg show` reads the chain
at once.

If a command refuses for funds, it says how much more the account needs: the faucet covers a few
entries. Any other refusal: show it to the developer word for word, and see the CLI's README.
