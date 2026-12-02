#!/usr/bin/env bash
# The official-testnet deploy, rehearsed end to end on a throwaway local LEZ v0.4.1 chain:
#   boot a standalone sequencer, fund a fresh deploy payer the way Jef will (from another
#   account), deploy.sh --send with the rehearsal's params (spel deploy, spel program-info
#   --verify, lezreg register of the self-entry, read back), a rerun that must skip everything,
#   the image gate refusing a wrong binary, then what users do: register a sample program and a
#   community entry, read them back with lezreg and spel, and upgrade the registry in place with
#   `spel upgrade` to UPGRADE_BIN and back (state kept).
#
#   deploy/rehearse.sh [--fresh]
#
# Env (required): SEQ_BIN (sequencer_service v0.4.1, --features standalone), SEQ_CONFIG (its
#   lez/sequencer/service/networks/local.json), SPEL_BIN (spel from logos-co/spel PR #309),
#   LEZREG (this branch), REG_BIN (the registry guest .bin to deploy), SAMPLE_BIN (any other guest
#   .bin, for the sample program; default: the engine tests' forwarder guest if found).
# Optional: R (rehearsal home, default deploy/rehearsal, gitignored; --fresh wipes it), PORT
#   (default 3950), EXPECTED_IDS (else the rehearsal pins REG_BIN's own ids and says so).
# Sends only to 127.0.0.1. Every key it makes lives under $R and is for this chain only.
set -euo pipefail
umask 077
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
PY=${PYTHON:-python3}
R=${R:-$HERE/rehearsal}
PORT=${PORT:-3950}
RPC=http://127.0.0.1:$PORT
FRESH=0
[ "${1:-}" = --fresh ] && FRESH=1
: "${SEQ_BIN:?}" "${SEQ_CONFIG:?}" "${SPEL_BIN:?}" "${LEZREG:?}" "${REG_BIN:?}"
export SPEL_BIN LEZREG
if [ $FRESH = 1 ]; then
  [ -f "$R/seq.pid" ] && kill "$(cat "$R/seq.pid")" 2>/dev/null || true
  sleep 2; rm -rf "$R"
fi
mkdir -p "$R"; chmod 700 "$R"
T0=$(date +%s)
RESULTS=$R/results.txt; : > "$RESULTS"
el() { local t=$(( $(date +%s) - T0 )); printf '%d:%02d' $((t / 60)) $((t % 60)); }
ok() { echo "PASS [$(el)] $*" | tee -a "$RESULTS"; }
bad() { echo "FAIL [$(el)] $*" | tee -a "$RESULTS"; FAILED=1; }
note() { echo "NOTE [$(el)] $*" | tee -a "$RESULTS"; }
FAILED=0
die() { bad "$*"; exit 1; }
rpc() { curl -sf -m 15 -X POST "$RPC" -H 'Content-Type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$1\",\"params\":${2:-[]}}"; }
jget() { $PY "$HERE/lib.py" json-get "$1"; }
bal() { rpc getAccountBalance "[\"$1\"]" | jget result | tr -d '"'; }

# ---- 0. chain ------------------------------------------------------------------------------
echo "== 0. a standalone LEZ v0.4.1 sequencer on $RPC"
"$SEQ_BIN" setup "$R/seq" --config "$SEQ_CONFIG" --funding-public-key 0101010101010101010101010101010101010101010101010101010101010100 --create-channel > "$R/seq-setup.log" 2>&1 || die "sequencer setup (seq-setup.log)"
RUST_LOG=warn nohup "$SEQ_BIN" start "$R/seq" --rpc-listen-address "127.0.0.1:$PORT" --metrics-listen-address "127.0.0.1:$((PORT + 1))" > "$R/sequencer.log" 2>&1 &
echo $! > "$R/seq.pid"
trap '[ -f "$R/seq.pid" ] && kill "$(cat "$R/seq.pid")" 2>/dev/null || true' EXIT
for _ in $(seq 1 90); do rpc getLastBlockId >/dev/null 2>&1 && break; sleep 2; done
rpc getLastBlockId >/dev/null || die "the sequencer did not answer (sequencer.log)"
CHAN=$(rpc getChannelId | jget result); ZONE=$(rpc getZoneId | jget result)
ok "chain up: channel ${CHAN:0:8}…, zone ${ZONE:0:8}… (getZoneId answers: a v0.4.1 sequencer)"

# ---- 1. wallets: an operator (LEZ's published local-test genesis key) and the deploy wallet -----
OPW=$R/operator; W=$R/deploy-wallet; USERW=$R/user
export LEE_WALLET_PASSWORD=""
lz() { "$LEZREG" --rpc "$RPC" "$@"; }
mkw() { mkdir -p "$1"; chmod 700 "$1"; LEE_WALLET_HOME_DIR=$1 lz wallet account list > /dev/null 2>&1 || true; }
newacct() { # WALLET -> "id initial_key"
  LEE_WALLET_HOME_DIR=$1 lz wallet account new public > "$R/new.txt" 2>&1
  $PY -c 'import re,sys; t=open(sys.argv[1]).read(); print(re.search(r"Public/(\w+)",t).group(1), re.search(r"initial key (\w+)",t).group(1))' "$R/new.txt"
}
for d in "$OPW" "$W" "$USERW"; do mkw "$d"; done
KEY=$("$ROOT/tools/lez-test-key.sh")
LEE_WALLET_HOME_DIR=$OPW lz wallet account import public --secret "$KEY" > "$R/op.txt" 2>&1
unset KEY
OP=$(sed -n 's|.*Public/\([1-9A-HJ-NP-Za-km-z]*\).*|\1|p' "$R/op.txt" | tail -1)
[ -n "$OP" ] || die "import the operator key (op.txt)"
read -r PAYER PAYER_PK < <(newacct "$W")
read -r USER USER_PK < <(newacct "$USERW")
FUND=${FUND:-60000000}
LEE_WALLET_HOME_DIR=$OPW lz wallet auth-transfer send --from "Public/$OP" --to-initial-key "$PAYER_PK" --amount "$FUND" > "$R/fund.txt" 2>&1 || die "fund the payer (fund.txt)"
LEE_WALLET_HOME_DIR=$OPW lz wallet auth-transfer send --from "Public/$OP" --to-initial-key "$USER_PK" --amount 30000000 >> "$R/fund.txt" 2>&1 || die "fund the user"
sleep 6
B0=$(bal "$PAYER")
[ "${B0:-0}" -ge "$FUND" ] && ok "deploy payer $PAYER funded with $B0 (a fresh account, as on the official chain)" || die "payer balance $B0"

# ---- 2. params + gate ----------------------------------------------------------------------
if [ -n "${EXPECTED_IDS:-}" ]; then
  IDS=$EXPECTED_IDS
else
  IDS=$R/expected-image-ids.txt
  printf 'registry_image_id=%s\nregistry_bin_sha256=%s\n' "$("$SPEL_BIN" program-id "$REG_BIN" --format hex | head -1)" \
    "$($PY -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$REG_BIN")" > "$IDS"
  note "no EXPECTED_IDS: the gate checks REG_BIN against its own ids (rehearsal only)"
fi
COMMIT=$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo 0123456789abcdef0123456789abcdef01234567)
P=$R/params.toml
$PY - "$HERE/params.toml" "$P" "$RPC" "${CHAN}" "${ZONE}" "$PAYER" "$REG_BIN" "$COMMIT" <<'EOF'
import re, sys
src, dst, rpc, chan, zone, payer, binp, commit = sys.argv[1:9]
t = open(src).read()
t = t.replace("rehearsal = false", "rehearsal = true", 1)
t = re.sub(r'^rpc_url = .*$', f'rpc_url = "{rpc}"', t, flags=re.M)
t = re.sub(r'^expected_channel_id = .*$', f'expected_channel_id = "{chan}"', t, flags=re.M)
t = re.sub(r'^expected_zone_id = .*$', f'expected_zone_id = "{zone}"', t, flags=re.M)
t = re.sub(r'^payer = .*$', f'payer = "{payer}"', t, flags=re.M)
t = re.sub(r'^registry_bin = .*$', f'registry_bin = "{binp}"', t, flags=re.M)
t = re.sub(r'^commit = .*$', f'commit = "{commit}"', t, flags=re.M)
open(dst, "w").write(t)
EOF
export LEE_WALLET_HOME_DIR=$W EXPECTED_IDS=$IDS STATE_DIR=$R/state

WRONG=$R/wrong.bin; cp "$REG_BIN" "$WRONG"; printf 'x' >> "$WRONG"
sed "s|^registry_bin = .*|registry_bin = \"$WRONG\"|" "$P" > "$R/params-wrong.toml"
if "$HERE/deploy.sh" --params "$R/params-wrong.toml" --send > "$R/gate.txt" 2>&1; then
  bad "the gate let a wrong binary through (gate.txt)"
else
  grep -q "is not the pinned" "$R/gate.txt" && [ ! -s "$R/state/deployed-ids.env" ] && ok "image gate: --send with a binary that is not the pinned one refuses, nothing sent" || bad "gate refusal not as expected (gate.txt)"
fi

# ---- 3. dry run, then the deploy -------------------------------------------------------------
"$HERE/deploy.sh" --params "$P" > "$R/dry-run.txt" 2>&1 && grep -q "nothing was signed or sent" "$R/dry-run.txt" && [ "$(bal "$PAYER")" = "$B0" ] \
  && ok "dry run: every command printed, nothing sent (payer balance unchanged)" || bad "dry run (dry-run.txt)"
if "$HERE/deploy.sh" --params "$P" --send > "$R/deploy.txt" 2>&1; then
  REG=$($PY "$HERE/lib.py" state-get "$R/state/deployed-ids.env" REGISTRY_PROGRAM_ID)
  B1=$(bal "$PAYER")
  ok "deploy.sh --send: registry $REG deployed with spel, verified, self-entry registered and read back"
  note "payer spent $((B0 - B1)) on the deploy + self-entry"
else
  tail -30 "$R/deploy.txt"; die "deploy.sh --send (deploy.txt)"
fi
"$HERE/deploy.sh" --params "$P" --send > "$R/rerun.txt" 2>&1 && grep -q "already deployed" "$R/rerun.txt" && grep -q "already registered" "$R/rerun.txt" && [ "$(bal "$PAYER")" = "$B1" ] \
  && ok "rerun: every step skipped, nothing paid" || bad "rerun (rerun.txt)"
"$SPEL_BIN" program-info "$REG" --format json > "$R/info.json" && [ "$(jget immutable < "$R/info.json")" = false ] && [ "$(jget upgradable_by_this_wallet < "$R/info.json")" = true ] \
  && ok "spel program-info: mutable, this wallet holds the header (upgrade) key" || bad "program-info (info.json)"

# ---- 4. what users do ------------------------------------------------------------------------
export LEZREG_REGISTRY_IMAGE=$($PY "$HERE/lib.py" state-get "$R/state/deployed-ids.env" REGISTRY_IMAGE_ID)
L=(--rpc "$RPC" --registry "$REG")
SAMPLE_BIN=${SAMPLE_BIN:-}
if [ -n "$SAMPLE_BIN" ] && [ -f "$SAMPLE_BIN" ]; then
  # A user deploys their own program with spel (in their own wallet) and registers it.
  SAMPLE=$(LEE_WALLET_HOME_DIR=$USERW "$SPEL_BIN" deploy "$SAMPLE_BIN" --fee-payer "$USER" --no-save 2> "$R/sample-deploy.err" | tail -1 | tr -d '[:space:]')
  SAMPLE=${SAMPLE#Public/}
  [ -n "$SAMPLE" ] && ok "a user deployed a program with spel deploy: $SAMPLE" || bad "spel deploy of the sample (sample-deploy.err)"
  if [ -n "$SAMPLE" ]; then
    LEE_WALLET_HOME_DIR=$USERW "$LEZREG" "${L[@]}" register --program "$SAMPLE" --name rehearsal-sample --version 1.0.0 \
      --idl-cid 0x01551220"$(printf '%064d' 0)" --idl-sha256 "$(printf '%064d' 0)" --idl-size 2 --repo https://example.org/sample --commit "$COMMIT" \
      --payer "$USER" --yes > "$R/sample-register.txt" 2>&1 \
      && [ "$("$LEZREG" "${L[@]}" show "$SAMPLE" --json | jget deployer_entry.name)" = rehearsal-sample ] \
      && ok "the user registered it (deployer entry, signed with the program's header key) and it reads back" || bad "register the sample (sample-register.txt)"
    LEE_WALLET_HOME_DIR=$W "$LEZREG" "${L[@]}" register --third-party --publisher "$PAYER" --program "$SAMPLE" --name rehearsal-sample --version 1.0.0 \
      --idl-cid 0x01551220"$(printf '%064d' 0)" --idl-sha256 "$(printf '%064d' 0)" --idl-size 2 --repo https://example.org/sample --commit "$COMMIT" \
      --payer "$PAYER" --yes > "$R/tp.txt" 2>&1 && ok "a community entry for it from another account" || bad "community entry (tp.txt)"
    "$LEZREG" "${L[@]}" list --json > "$R/list.json" 2>&1 && ok "lezreg list reads the registry ($(grep -o '"name"' "$R/list.json" | wc -l | tr -d ' ') names in the output)" || bad "list (list.json)"
  fi
else
  note "SAMPLE_BIN not set: the user steps were skipped"
fi
# The JS SDK the website copies (sdk/js/lezreg.js), against the v0.4.1 chain: resolve, list.
if command -v node >/dev/null 2>&1; then
  cat > "$R/js.mjs" <<JS
import { Registry } from "$ROOT/sdk/js/lezreg.js";
const reg = new Registry({ rpc: "$RPC", registry: "$REG" });
const self = await reg.resolve("$REG");
const page = await reg.list({ limit: 20 });
const items = page.items ?? page.entries ?? page;
console.log(JSON.stringify({ self: self.deployer?.name, fresh: self.freshness, listed: items.length }));
if (self.deployer?.name !== "lez_program_registry" || !(items.length >= 1)) process.exit(1);
JS
  if [ -n "${SAMPLE:-}" ]; then
    printf 'const s = await reg.resolve("%s"); console.log("sample", s.deployer?.name, s.freshness); if (s.deployer?.name !== "rehearsal-sample") process.exit(1);\n' "$SAMPLE" >> "$R/js.mjs"
  fi
  node "$R/js.mjs" > "$R/js.txt" 2>&1 && ok "JS SDK (sdk/js/lezreg.js) resolves and lists on v0.4.1: $(tr '\n' ' ' < "$R/js.txt")" || bad "JS SDK on v0.4.1 (js.txt)"
else
  note "no node: the JS SDK step was skipped"
fi
"$SPEL_BIN" --idl "$ROOT/idl/lez_program_registry.v2.json" --program "$REG" inspect "$REG" > "$R/inspect.txt" 2>&1 \
  && ok "spel inspect decodes the registry's self-entry through its IDL v2" || note "spel inspect $REG (inspect.txt)"

# ---- 5. in-place upgrade with spel upgrade ---------------------------------------------------
if [ -n "${UPGRADE_BIN:-}" ] && [ -f "$UPGRADE_BIN" ]; then
  "$SPEL_BIN" --program "$REG" upgrade "$UPGRADE_BIN" --fee-payer "$PAYER" > "$R/upgrade.txt" 2>&1 \
    && [ "$("$SPEL_BIN" program-info "$REG" --format json | jget image_id)" = "$("$SPEL_BIN" program-id "$UPGRADE_BIN" --format hex | head -1)" ] \
    && [ "$("$LEZREG" "${L[@]}" show "$REG" --json | jget deployer_entry.name)" = lez_program_registry ] \
    && ok "spel upgrade: same address, new image, the self-entry (state) kept" || bad "upgrade (upgrade.txt)"
  # And back to the deployed build, so the registry runs the pinned code again.
  "$SPEL_BIN" --program "$REG" upgrade "$REG_BIN" --fee-payer "$PAYER" > "$R/upgrade-back.txt" 2>&1 \
    && "$SPEL_BIN" program-info "$REG" --verify "$REG_BIN" --format json | jget verify.matches | grep -qx true \
    && [ "$("$LEZREG" "${L[@]}" show "$REG" --json | jget deployer_entry.name)" = lez_program_registry ] \
    && ok "spel upgrade back to the pinned build: verify matches, entries kept" || bad "upgrade back (upgrade-back.txt)"
else
  note "UPGRADE_BIN not set: the in-place upgrade was skipped"
fi
B2=$(bal "$PAYER"); note "payer spent $((B0 - B2)) in total"
echo "== $( [ $FAILED = 0 ] && echo 'all passed' || echo FAILURES ) ($(el)); results in $RESULTS"
exit $FAILED
