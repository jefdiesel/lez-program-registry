#!/usr/bin/env bash
# Deploys the LEZ Program Registry to the official LEZ testnet with SPEL v0.8 and registers it in
# itself. Without --send it is a dry run: every check that reads (params, tools, chain ids, payer
# balance, image gate), and every command it would run, printed; nothing is signed or sent.
#
#   deploy/deploy.sh --params <params.toml> [--send]
#
# Env: LEE_WALLET_HOME_DIR (the deploy wallet: the payer's key; the header key spel creates goes
# here too), LEE_WALLET_PASSWORD if its storage is encrypted (set by hand, never in a file in git),
# SPEL_BIN / LEZREG (else [tooling]), EXPECTED_IDS (default deploy/expected-image-ids.txt),
# STATE_DIR (default deploy/state), PYTHON (3.11+).
#
# Steps (resumable: each reads the chain or the state file first and skips what is done):
#   0. checks: params, tools, the chain's channel and zone, the checkout is [self_entry].commit
#   1. image gate: the binary's sha256 and `spel program-id` equal deploy/expected-image-ids.txt
#   2. `spel deploy BIN --fee-payer PAYER --no-save`: segments + header; prints R, the registry id
#   3. `spel program-info R --verify BIN --format json`: R runs the pinned image, upgradeable as
#      asked, and this wallet holds R's header (upgrade) key
#   4. `lezreg register --program R` at (R, R), signed with R's header key: dry run, then send
#   5. read back (`lezreg show R --json`), write state/deployed-ids.env and state/network.json
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
PY=${PYTHON:-python3}
LIB="$PY $ROOT/deploy/lib.py"
PARAMS=""
SEND=0
while [ $# -gt 0 ]; do
  case "$1" in
    --params) PARAMS=$2; shift 2 ;;
    --send) SEND=1; shift ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
[ -n "$PARAMS" ] || { echo "usage: deploy/deploy.sh --params <params.toml> [--send]" >&2; exit 2; }
"$PY" -c 'import sys; sys.exit(sys.version_info < (3, 11))' || { echo "need Python 3.11+ (set PYTHON)" >&2; exit 2; }

p() { $LIB get "$PARAMS" "$1"; }
say() { printf '%s\n' "$*"; }
run() { # print a command; run it only with --send
  say "   \$ $(printf '%q ' "$@")"
  if [ "$SEND" = 1 ]; then "$@"; fi
}

say "== 0. checks"
if [ "$SEND" = 1 ]; then $LIB check-params "$PARAMS" --live; else $LIB check-params "$PARAMS"; fi
REHEARSAL=$(p rehearsal)
RPC=$(p network.rpc_url)
PAYER=$(p accounts.payer); PAYER=${PAYER#Public/}
UPGRADEABLE=$(p upgradeable)
BIN=$(p artifacts.registry_bin); case "$BIN" in /*) ;; *) BIN="$ROOT/$BIN" ;; esac
NAME=$(p self_entry.name)
COMMIT=$(p self_entry.commit)
IDL=$(p self_entry.idl); case "$IDL" in /*) ;; *) IDL="$ROOT/$IDL" ;; esac
SPEL=${SPEL_BIN:-$(p tooling.spel)}
LEZREG=${LEZREG:-$(p tooling.lezreg)}
EXPECTED_IDS=${EXPECTED_IDS:-$ROOT/deploy/expected-image-ids.txt}
STATE_DIR=${STATE_DIR:-$ROOT/deploy/state}
STATE=$STATE_DIR/deployed-ids.env
mkdir -p "$STATE_DIR"
# lezreg keeps its own config here, not in the operator's home: nothing outside the kit changes.
export LEZREG_CONFIG_DIR=$STATE_DIR/lezreg-config
: "${LEE_WALLET_HOME_DIR:?set LEE_WALLET_HOME_DIR to the deploy wallet folder}"

for t in "$SPEL" "$LEZREG"; do
  [ -n "$t" ] && [ -x "$t" ] || { echo "missing tool '$t': set SPEL_BIN / LEZREG or [tooling]" >&2; exit 2; }
done
[ -f "$BIN" ] || { echo "no registry binary at $BIN" >&2; exit 2; }
[ -f "$IDL" ] || { echo "no IDL at $IDL" >&2; exit 2; }
say "   spel:   $SPEL ($("$SPEL" --version 2>/dev/null | head -1))"
say "   lezreg: $LEZREG"
say "   wallet: \$LEE_WALLET_HOME_DIR"

if [ "${OFFLINE:-0}" = 1 ] && [ "$SEND" = 0 ]; then
  say "   chain:  OFFLINE=1, not read (dry run only)"
else
CHAN=$($LIB rpc "$RPC" getChannelId | tr -d '"')
ZONE=$($LIB rpc "$RPC" getZoneId | tr -d '"')
[ "$CHAN" = "$(p network.expected_channel_id)" ] || { echo "refused: channel $CHAN is not [network].expected_channel_id" >&2; exit 1; }
[ "$ZONE" = "$(p network.expected_zone_id)" ] || { echo "refused: zone $ZONE is not [network].expected_zone_id" >&2; exit 1; }
say "   chain:  $RPC channel ${CHAN:0:8}… zone ${ZONE:0:8}… (as in params)"
if [ -n "$PAYER" ]; then
  BAL=$($LIB rpc "$RPC" getAccountBalance "[\"$PAYER\"]" | tr -d '"')
  say "   payer:  $PAYER balance $BAL"
fi
fi

if [ -n "$COMMIT" ]; then
  HEAD=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || true)
  if [ "$HEAD" != "$COMMIT" ] || [ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
    msg="the checkout is ${HEAD:-not git} (or has changes), not [self_entry].commit $COMMIT"
    if [ "$SEND" = 1 ] && [ "$REHEARSAL" != true ]; then echo "refused: $msg" >&2; exit 1; fi
    say "   warning: $msg"
  fi
fi

say "== 1. image gate"
if [ "$REHEARSAL" = true ] && [ ! -f "$EXPECTED_IDS" ]; then
  echo "refused: a rehearsal needs EXPECTED_IDS" >&2; exit 1
fi
if IMAGE=$($LIB gate "$BIN" "$EXPECTED_IDS" "$SPEL"); then
  say "   $BIN: image $IMAGE, sha256 as pinned in $EXPECTED_IDS"
elif [ "$SEND" = 1 ]; then
  exit 1
else
  # A dry run goes on, to print the rest; --send stops here.
  IMAGE=$("$SPEL" program-id "$BIN" --format hex | head -1)
  say "   GATE WOULD REFUSE --send (above). Continuing the dry run with this binary's own image $IMAGE"
fi
export LEZREG_REGISTRY_IMAGE=$IMAGE

say "== 2. deploy (spel deploy)"
REG=$($LIB state-get "$STATE" REGISTRY_PROGRAM_ID)
IMM=()
[ "$UPGRADEABLE" = true ] || IMM=(--immutable)
if [ -n "$REG" ]; then
  say "   already deployed at $REG (state file); skipping"
else
  say "   \$ $(printf '%q ' "$SPEL" deploy "$BIN" --fee-payer "$PAYER" --no-save ${IMM[@]+"${IMM[@]}"})"
  if [ "$SEND" = 1 ]; then
    REG=$("$SPEL" deploy "$BIN" --fee-payer "$PAYER" --no-save ${IMM[@]+"${IMM[@]}"})
    REG=$(printf '%s' "$REG" | tail -1 | tr -d '[:space:]'); REG=${REG#Public/}
    [ -n "$REG" ] || { echo "spel deploy printed no address" >&2; exit 1; }
    $LIB state-set "$STATE" REGISTRY_PROGRAM_ID "$REG"
    say "   deployed: $REG"
  else
    REG="<R: the address spel deploy prints>"
  fi
fi

say "== 3. read back the program (spel program-info --verify)"
if [ "$SEND" = 1 ]; then
  INFO=$("$SPEL" program-info "$REG" --verify "$BIN" --format json)
  printf '%s\n' "$INFO" | sed 's/^/   /'
  [ "$(printf '%s' "$INFO" | $LIB json-get image_id)" = "$IMAGE" ] || { echo "refused: $REG does not hold image $IMAGE" >&2; exit 1; }
  [ "$(printf '%s' "$INFO" | $LIB json-get verify.matches)" = true ] || { echo "refused: verify did not match" >&2; exit 1; }
  want_imm=$([ "$UPGRADEABLE" = true ] && echo false || echo true)
  [ "$(printf '%s' "$INFO" | $LIB json-get immutable)" = "$want_imm" ] || { echo "refused: immutable is not $want_imm" >&2; exit 1; }
  if [ "$UPGRADEABLE" = true ]; then
    [ "$(printf '%s' "$INFO" | $LIB json-get upgradable_by_this_wallet)" = true ] || { echo "refused: this wallet does not hold $REG's header key" >&2; exit 1; }
  fi
  $LIB state-set "$STATE" REGISTRY_IMAGE_ID "$IMAGE"
else
  say "   \$ $(printf '%q ' "$SPEL" program-info "$REG" --verify "$BIN" --format json)"
fi

say "== 4. self-entry at (R, R)"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
TAGS=()
while IFS= read -r t; do [ -n "$t" ] && TAGS+=(--tag "$t"); done < <(p self_entry.tags)
LZ=("$LEZREG" --rpc "$RPC" --registry "$REG")
REGISTER=(register --program "$REG" --name "$NAME" --version "$VERSION"
  --label "$(p self_entry.label)" --description "$(p self_entry.description)" ${TAGS[@]+"${TAGS[@]}"}
  --idl-cid "$($LIB raw-cid "$IDL")" --idl-file "$IDL"
  --repo "$(p self_entry.repo)" --commit "${COMMIT:-<commit>}"
  --manifest-path methods/guest/Cargo.toml --binary lez_program_registry --lock-file "$ROOT/Cargo.lock"
  --payer "$PAYER")
if [ "$SEND" = 1 ]; then
  SHOWN=$("${LZ[@]}" show "$REG" --json)
  if [ -n "$(printf '%s' "$SHOWN" | $LIB json-get deployer_entry.name)" ]; then
    say "   already registered; skipping"
  else
    run "${LZ[@]}" "${REGISTER[@]}" --dry-run
    run "${LZ[@]}" "${REGISTER[@]}" --yes
  fi
else
  say "   \$ $(printf '%q ' "${LZ[@]}" "${REGISTER[@]}" --dry-run)"
  say "   \$ $(printf '%q ' "${LZ[@]}" "${REGISTER[@]}" --yes)"
fi

say "== 5. read back the entry, write the network profile"
if [ "$SEND" = 1 ]; then
  SHOWN=$("${LZ[@]}" show "$REG" --json)
  got=$(printf '%s' "$SHOWN" | $LIB json-get deployer_entry.name)
  [ "$got" = "$NAME" ] || { echo "refused: the self-entry reads back as '$got'" >&2; exit 1; }
  say "   (R, R): $NAME"
  $LIB state-set "$STATE" LEZ_RPC_URL "$RPC"
  $LIB state-set "$STATE" DEPLOYED_AT "$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
  $LIB network-json "$PARAMS" "$STATE" "$STATE_DIR/network.json" >/dev/null
  say "   wrote $STATE and $STATE_DIR/network.json (public ids only)"
  say "   spel.toml: address = \"$REG\""
  sed 's/^/   /' "$STATE"
  say "== done (sent)"
else
  say "   \$ $(printf '%q ' "${LZ[@]}" show "$REG" --json)"
  say "== dry run: nothing was signed or sent. Rerun with --send to deploy."
fi
