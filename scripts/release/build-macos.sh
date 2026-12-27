#!/usr/bin/env bash
# Build the macOS arm64 release tarball of `lezreg` on a Mac, with the steps the release
# workflow (.github/workflows/release.yml, job "build") used for its macOS runner: a clean
# checkout of the tag, logos-blockchain-circuits v0.5.7 pinned by SHA-256, the toolchain from
# rust-toolchain.toml, `cargo build --release --frozen -p lezreg`, the same binary checks, and
# the same tarball layout.
#
#   scripts/release/build-macos.sh vX.Y.Z [work dir]
#
# It writes <work dir>/dist/lezreg-X.Y.Z-macos-arm64.tar.gz and prints its SHA-256. Attach it to
# the draft release, then write SHA256SUMS again over every tarball and install.sh.
set -euo pipefail

tag=${1:?usage: build-macos.sh vX.Y.Z [work dir]}
version=${tag#v}
work=${2:-$PWD/lezreg-macos-$version}
[ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || { echo "run this on an Apple silicon Mac" >&2; exit 1; }
[ ! -e "$work" ] || { echo "$work exists: give a new work dir" >&2; exit 1; }
mkdir -p "$work"
cd "$work"

git clone -q --depth 1 --branch "$tag" https://github.com/jefdiesel/lez-program-registry src
cd src
grep -q "^version = \"$version\"" Cargo.toml || { echo "Cargo.toml is not version $version" >&2; exit 1; }

grep -q 'logos-blockchain-circuits.git?tag=v0.5.7#' Cargo.lock ||
  { echo "Cargo.lock no longer pins logos-blockchain-circuits v0.5.7: update the hash here" >&2; exit 1; }
n=logos-blockchain-circuits-v0.5.7-macos-aarch64
curl -fsSL -o "$work/$n.tar.gz" "https://github.com/logos-blockchain/logos-blockchain-circuits/releases/download/v0.5.7/$n.tar.gz"
echo "75a52885bf3b3aad513457f929fe4842cd51b3c46226e145f21a0858bb8b4b25  $work/$n.tar.gz" | shasum -a 256 -c -
tar -xzf "$work/$n.tar.gz" -C "$work"
test -d "$work/$n/lib"
export LBC_ROOT_DIR="$work/$n"
export MACOSX_DEPLOYMENT_TARGET=12.0
export CARGO_TARGET_DIR="$work/target"

rustup toolchain install 2>/dev/null || rustup show
rustc --version && cargo --version
cargo fetch --locked
cargo build --release --frozen -p lezreg

B="$CARGO_TARGET_DIR/release/lezreg"
ls -l "$B"
file "$B"
test "$("$B" --version)" = "lezreg $version"
otool -L "$B"
otool -l "$B" | grep -A4 -E 'LC_BUILD_VERSION|LC_VERSION_MIN' | grep -E 'minos|version' | head -2
codesign -v --verbose=2 "$B"

name="lezreg-$version-macos-arm64"
mkdir -p "$work/dist/$name"
cp "$B" LICENSE-MIT LICENSE-APACHE "$work/dist/$name/"
tar -C "$work/dist" -czf "$work/dist/$name.tar.gz" "$name"
rm -rf "${work:?}/dist/$name"
(cd "$work/dist" && shasum -a 256 "$name.tar.gz")
