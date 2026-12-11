# artifacts/

The canonical registry guest, built reproducibly by `.github/workflows/repro.yml` with
`cargo risczero build` (risc0-build 3.0.7) in `risczero/risc0-guest-builder:r0.1.91.1@sha256:fafb377a…48f0`,
like LEZ's own `artifacts` job.

| File | What |
|---|---|
| `lez_program_registry.bin` | the guest program binary that gets deployed |
| `lez_program_registry.imageid` | its image id (hex of LEZ `Program::id()`, 8 little-endian words) |
| `build.json` | builder image digest, risc0-build, host rzup Rust, manifest, binary, commit, LEZ tag, `Cargo.lock` sha256, the binary's sha256 and its image id |

**Current: LEZ v0.4.1, pinned 2026-12-02.** `deploy/pin-image.sh` took it from `repro.yml` run
46983019681 on commit `d2d3db2` (`build.json`), where two runners built byte-identical binaries:
image id `b234bacfc4b8bd52b83334ab682e50f84d0be20f619e9560ffb19bf44474850f`, binary sha256
`8aaa3fe3…b6b2` (587,032 B). This is the code deployed on Logos's official LEZ testnet as
`6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP`. `deploy/expected-image-ids.txt` holds the same
pin, and `deploy.sh` refuses any other binary. Every later `repro.yml` run diffs its build
against these files. Builds on a developer machine without Docker give a different image id and
are not canonical.

Earlier images, both built with risc0-build 3.0.5, kept for the record:
- LEZ v0.4.0-rc3, 2026-11-13, `repro.yml` run 43436046734 on commit `5c87d70`: image
  `5ffbf8f5a8efa74ab8c1bb02396c9448daf4db2fba3a526150f9da411baf6bdc`.
- LEZ rc1, 2026-11-03, `repro.yml` on commit `1b1def2`: image
  `5f42948ad093b8b0101237c8639a37f90d9d0ddb06dcf029735b91a1b6944b55`.

`build.json`'s `host_risc0_rust` is empty: the workflow's `rzup show` parse needs fixing.
