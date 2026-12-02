#!/usr/bin/env bash
# Regenerates idl/lez_program_registry.v2.json: the registry's IDL v2, written by SPEL v0.8.0's
# `spel generate-idl` from the core crate `crates/types` (spel.toml `[programs.lez_program_registry]`,
# the `#[message]`, `#[state]` and `#[event]` markers). The file is SPEL's output, untouched.
# With --check, fails if the committed file differs from a fresh run.
#
# The generator is SPEL's released v0.8.0 CLI, pinned by commit and built with its own toolchain
# (1.98.1) into _deps/spel08-root (or SPEL_BIN). generate-idl reads source only: it never touches a
# chain, so the v0.8.0 release (which links LEZ v0.4.0-rc6) is the right tool for it even though
# the registry builds against LEZ v0.4.1.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
SPEL=${SPEL_BIN:-$ROOT/_deps/spel08-root/bin/spel}
SPEL_REV=21b8028197cf8e38f404baf74601aa3e967c85ee  # v0.8.0
if [ ! -x "$SPEL" ]; then
  echo "installing spel v0.8.0 ($SPEL_REV) into _deps/spel08-root" >&2
  cargo +1.98.1 install --locked --git https://github.com/logos-co/spel.git --rev "$SPEL_REV" spel --root "$ROOT/_deps/spel08-root"
fi
if [ -z "${SPEL_BIN:-}" ]; then
  grep -q '"spel 0.8.0 (' "$ROOT/_deps/spel08-root/.crates.toml" || { echo "_deps/spel08-root is not spel 0.8.0" >&2; exit 1; }
  grep -q "$SPEL_REV" "$ROOT/_deps/spel08-root/.crates.toml" || { echo "_deps/spel08-root was not installed from commit $SPEL_REV" >&2; exit 1; }
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
"$SPEL" generate-idl --program lez_program_registry > "$TMP/v2.json"
if [ "${1:-}" = "--check" ]; then
  cmp "$TMP/v2.json" idl/lez_program_registry.v2.json
  echo "idl/lez_program_registry.v2.json: up to date (spel v0.8.0)"
else
  cp "$TMP/v2.json" idl/lez_program_registry.v2.json
  sha256sum idl/lez_program_registry.v2.json 2>/dev/null || shasum -a 256 idl/lez_program_registry.v2.json
fi
