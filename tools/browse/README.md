# Browse site: the registry as plain web pages

`snapshot.mjs` reads every entry of the LEZ Program Registry from a sequencer into one JSON file;
`build.mjs` turns that into a static site: an index with search and filters, one page per entry
(`/e/<entry address>/`) and per name (`/p/<name>/`), and the snapshot itself (`/snapshot.json`).
A copy runs at https://registry.nameswallet.app/, refreshed every 15 minutes when something changed.

The pages are a convenience copy, never an authority: each says when it was copied and how to read
the entry live (`lezreg show`). Nothing here is needed to register, look up or verify an entry.

```sh
node tools/browse/snapshot.mjs --rpc https://testnet.lez.logos.co \
  --registry 6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP \
  --storage http://127.0.0.1:8080/api/storage/v1 --idl-cache idl-cache --out snapshot.json
node tools/browse/build.mjs --in snapshot.json --out site/
node tools/browse/browse.test.mjs      # hostile entries must not reach a page unescaped
```

- IDLs come from the cache, your Logos Storage node, an optional `--idl-mirror`, then the entry's
  own repository; bytes are kept only if they hash to the reference on chain.
- Repository reads (GitHub, GitLab, Codeberg) are third-party: `--no-git` or `LEZREG_NO_GIT=1`
  turns them off (no IDL fallback, no "Repo linked" check).
- The pages have no inline script (CSP `script-src 'self'`). The one script adds search and, on
  held-in-trust apps, the claim check, which reads `.well-known/lns-claim.txt` from GitHub.
- Serve `site/` from any static host. Ours is Cloudflare Workers static assets with no Worker
  script, so a request costs nothing however many there are.
