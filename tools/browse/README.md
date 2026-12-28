# Browse site: the registry as plain web pages

`snapshot.mjs` reads every entry of the LEZ Program Registry from a sequencer into one JSON file;
`build.mjs` turns that into a static site: an index with search and filters, one page per entry
(`/e/<entry address>/`) and per name (`/p/<name>/`), a `/register/` page to check a repository
before registering it, `/about/`, and the snapshot itself (`/snapshot.json`).
A copy runs at https://registry.nameswallet.app/, refreshed every 15 minutes when something changed.

The pages are a convenience copy, never an authority: each says when it was copied and how to read
the entry live (`lezreg show`). Nothing here is needed to register, look up or verify an entry.

```sh
node tools/browse/snapshot.mjs --rpc https://testnet.lez.logos.co \
  --registry 6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP \
  --storage http://127.0.0.1:8080/api/storage/v1 --idl-cache idl-cache \
  --activity-cache activity.json --out snapshot.json
node tools/browse/build.mjs --in snapshot.json --out site/
node tools/browse/browse.test.mjs      # hostile entries must not reach a page unescaped
node tools/browse/register.test.mjs    # register page checks against mocked forge answers
node tools/browse/page.mjs snapshot.json pages/   # one LNS page per entry (not published yet)
node --test 'tools/browse/*.test.mjs'  # all of the above tests at once
```

`page.mjs` makes one small page per entry, meant to be published as an LNS site and served by the
LNS gateway at `https://<label>.lnsweb.online`: title, version, kind, description, author, links (the
entry here, its repository, Basecamp install, `lns://<name>`), program id, entry address and IDL hash.
The gateway's CSP allows no script, external file or image, so each page is one HTML file with an
inline `<style>` and the entry's fingerprint as inline SVG. Pages are deterministic (the same entry
gives the same bytes, so a page only needs a new write when its entry changes), use only snapshot
text (never a README), and stay under 10 KB. `manifest.json` lists label, entry address, sha256 and
size per page, sorted by label. Labels: the entry's own LNS name when no other live entry uses it,
else a slug of the app title or name, with `-<first 4 characters of the address>` added on a clash.

`--activity-cache` reads, at most once a day per repository, when each entry's GitHub repository last
changed. An entry whose repository hasn't changed in 90 days, or is archived or gone, is labelled ("Not
updated since Jan 2026") and left out of the default lists; it still shows under the "Not updated
recently" filter, in search results and at its own page, and returns once its repository changes.

- **Register page (`/register/`):** paste a GitHub, GitLab or Codeberg repository URL (and an
  optional program name for `lezreg/<name>.toml`). `assets/register.js` imports the copied
  `sdk/js/lezreg.js` and `sdk/js/app_registry.js` to read `lezreg.toml`, its IDL file, and
  `metadata.json` at `HEAD`, checks `[deploy] author` and the site's own `snapshot.json`, and
  prints the Basecamp (+ Add) and `lezreg --dry-run` steps. Supports `?repo=<url>` pre-fill.
  Nothing is sent anywhere except the forge and the site's own snapshot — no account, no login,
  no server.
- **Claiming held-in-trust apps:** held-in-trust entry pages show the three-step claim flow:
  1. Enter your account.
  2. Commit `.well-known/lns-claim.txt` (`transfer lns:<name> to <account>`) to the claim
     repository's default branch, then press **Check my repository** (reads from
     `raw.githubusercontent.com`).
  3. At the next daily run (09:00 US Eastern), the directory sends `lns:<name>` to that account
     (if nobody holds it yet, it first registers it for one year, at its own cost); then register your own entry
     (via Basecamp or the linked `/register/?repo=<repo>` page) so the daily run retires the
     directory's listing.
- IDLs come from the cache, your Logos Storage node, an optional `--idl-mirror`, then the entry's
  own repository; bytes are kept only if they hash to the reference on chain.
- Repository reads (GitHub, GitLab, Codeberg) are third-party: `--no-git` or `LEZREG_NO_GIT=1`
  turns them off (no IDL fallback, no "Repo linked" check).
- The pages have no inline script (CSP `script-src 'self'`). `_headers` restricts `connect-src`
  to `'self'`, `https://raw.githubusercontent.com`, `https://gitlab.com`, and
  `https://codeberg.org`.
- Serve `site/` from any static host. Ours is Cloudflare Workers static assets with no Worker
  script, so a request costs nothing however many there are.
