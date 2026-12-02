#!/usr/bin/env bash
# Pins the reproducible registry guest from a `repro.yml` run: both runners' binaries must be
# byte-identical, then this writes
#   artifacts/lez_program_registry.{bin,imageid}, artifacts/build.json  (the run's files)
#   sdk/rust/src/lib.rs REGISTRY_IMAGE_HEX                              (the id writers trust)
#   module/rust-lib/src/lib.rs KNOWN_REGISTRY_IMAGES                    (appended)
#   deploy/expected-image-ids.txt                                       (the deploy gate)
# and prints what to commit. Needs `gh` signed in (read access to the repository's Actions).
#
#   deploy/pin-image.sh <repro run id>            # e.g. from `gh run list -w repro -b <branch>`
#   deploy/pin-image.sh --dir <folder with guest-a/ and guest-b/>   # already downloaded
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
REPO=${REPO:-jefdiesel/lez-program-registry}
BIN=lez_program_registry
if [ "${1:-}" = "--dir" ]; then
  D=$2; RUN="(local folder $2)"
else
  RUN=${1:?usage: deploy/pin-image.sh <repro run id> | --dir <folder>}
  D=$(mktemp -d)
  gh run download "$RUN" -R "$REPO" -n guest-a -D "$D/guest-a"
  gh run download "$RUN" -R "$REPO" -n guest-b -D "$D/guest-b"
fi
cmp "$D/guest-a/$BIN.bin" "$D/guest-b/$BIN.bin"
diff "$D/guest-a/$BIN.imageid" "$D/guest-b/$BIN.imageid"
ID=$(tr -d '[:space:]' < "$D/guest-a/$BIN.imageid")
[[ "$ID" =~ ^[0-9a-f]{64}$ ]] || { echo "bad image id '$ID'" >&2; exit 1; }
SHA=$( (sha256sum "$D/guest-a/$BIN.bin" 2>/dev/null || shasum -a 256 "$D/guest-a/$BIN.bin") | cut -d' ' -f1)
LEZ_TAG=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("lez_tag",""))' "$D/guest-a/build.json")
WANT_TAG=$(sed -n 's/^lee_core = .*tag = "\(v[^"]*\)".*/\1/p' "$ROOT/Cargo.toml")
[ "$LEZ_TAG" = "$WANT_TAG" ] || { echo "the run built for LEZ '$LEZ_TAG', Cargo.toml names $WANT_TAG" >&2; exit 1; }

cp "$D/guest-a/$BIN.bin" "$ROOT/artifacts/$BIN.bin"
printf '%s\n' "$ID" > "$ROOT/artifacts/$BIN.imageid"
cp "$D/guest-a/build.json" "$ROOT/artifacts/build.json"
python3 - "$ROOT" "$ID" <<'EOF'
import re, sys
root, new = sys.argv[1], sys.argv[2]
p = f"{root}/sdk/rust/src/lib.rs"; s = open(p).read()
s2 = re.sub(r'(pub const REGISTRY_IMAGE_HEX: &str =\n    ")[0-9a-f]{64}(";)', rf'\g<1>{new}\g<2>', s)
assert s2 != s or new in s, "REGISTRY_IMAGE_HEX not found"
open(p, "w").write(s2)
p = f"{root}/module/rust-lib/src/lib.rs"; s = open(p).read()
m = re.search(r'pub const KNOWN_REGISTRY_IMAGES: &\[&str\] = &\[(.*?)\];', s)
assert m, "KNOWN_REGISTRY_IMAGES not found"
if new not in m.group(1):
    s = s[:m.end(1)] + f', "{new}"' + s[m.end(1):]
open(p, "w").write(s)
EOF
cat > "$ROOT/deploy/expected-image-ids.txt" <<EOF
# The reproducible LEZ Program Registry guest for LEZ $LEZ_TAG, pinned by deploy/pin-image.sh from
# repro.yml run $RUN (two runners, byte-identical). deploy.sh refuses any other binary.
registry_image_id=$ID
registry_bin_sha256=$SHA
EOF
echo "pinned $ID (sha256 $SHA, LEZ $LEZ_TAG)"
echo "now: docs/CYCLES.md and the engine tests' cycle numbers follow the new binary (cargo test --release -p lezreg-engine-test), then commit:"
echo "  git add artifacts/ sdk/rust/src/lib.rs module/rust-lib/src/lib.rs deploy/expected-image-ids.txt"
