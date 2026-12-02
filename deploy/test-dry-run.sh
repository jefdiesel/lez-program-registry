#!/usr/bin/env bash
# Offline checks of the deploy kit (no chain, nothing signed). Needs Python 3.11+; with SPEL_BIN
# and LEZREG set it also runs deploy.sh's dry run offline (OFFLINE=1) and checks what it prints.
#   deploy/test-dry-run.sh
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
PY=${PYTHON:-python3}
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
n=0; failed=0
check() { n=$((n + 1)); if "$@" >"$T/out" 2>&1; then echo "ok   $n $DESC"; else echo "FAIL $n $DESC"; sed 's/^/     /' "$T/out"; failed=1; fi; }
refuses() { ! "$@"; }

DESC="lib.py self-test"; check "$PY" "$HERE/lib.py" self-test
DESC="the template params parse (dry run)"; check "$PY" "$HERE/lib.py" check-params "$HERE/params.toml"
DESC="the template is refused for --send (no payer, commit, confirmations)"; check refuses "$PY" "$HERE/lib.py" check-params "$HERE/params.toml" --live
sed 's/^payer = ""/payer = "7UDc3BkLYFtZnzrztiui4zZidXAcGYg1LVGbk3xqTB3U"/; s/^commit = ""/commit = "0123456789abcdef0123456789abcdef01234567"/' "$HERE/params.toml" > "$T/filled.toml"
DESC="filled but unconfirmed params are refused for --send"; check refuses "$PY" "$HERE/lib.py" check-params "$T/filled.toml" --live
sed 's/= false$/= true/' "$T/filled.toml" | sed 's/^rehearsal = true/rehearsal = false/' > "$T/confirmed.toml"
DESC="filled and confirmed params pass for --send"; check "$PY" "$HERE/lib.py" check-params "$T/confirmed.toml" --live
printf '%s\n[keys]\nwallet_password = "x"\n' "$(cat "$T/filled.toml")" > "$T/secret.toml"
DESC="a params file with a password field is refused"; check refuses "$PY" "$HERE/lib.py" check-params "$T/secret.toml"
sed 's|^rpc_url = .*|rpc_url = "http://example.org/"|' "$HERE/params.toml" > "$T/http.toml"
DESC="a live params file with a plain-http RPC is refused"; check refuses "$PY" "$HERE/lib.py" check-params "$T/http.toml"
sed 's/^rehearsal = false/rehearsal = true/' "$HERE/params.toml" > "$T/reh.toml"
DESC="a rehearsal params file must point at loopback"; check refuses "$PY" "$HERE/lib.py" check-params "$T/reh.toml"
DESC="the committed gate file is PENDING or a full pin"; check "$PY" - "$HERE/expected-image-ids.txt" <<'EOF'
import re, sys
t = open(sys.argv[1]).read()
ok = "PENDING" in t or (re.search(r"^registry_image_id=[0-9a-f]{64}$", t, re.M) and re.search(r"^registry_bin_sha256=[0-9a-f]{64}$", t, re.M))
sys.exit(0 if ok else 1)
EOF
printf 'registry_image_id=%064d\nregistry_bin_sha256=%064d\n' 0 0 > "$T/ids.txt"
DESC="the gate refuses a binary whose sha256 is not the pinned one"; check refuses "$PY" "$HERE/lib.py" gate "$ROOT/artifacts/lez_program_registry.bin" "$T/ids.txt" /bin/false
DESC="network-json writes the deployed chain as a profile"; check "$PY" - "$HERE/lib.py" "$HERE/params.toml" "$T" <<'EOF'
import json, subprocess, sys
lib, params, d = sys.argv[1:4]
open(f"{d}/state.env", "w").write("REGISTRY_PROGRAM_ID=7UDc3BkLYFtZnzrztiui4zZidXAcGYg1LVGbk3xqTB3U\nREGISTRY_IMAGE_ID=" + "ab" * 32 + "\nDEPLOYED_AT=2026-12-02T00:00:00Z\n")
subprocess.run([sys.executable, lib, "network-json", params, f"{d}/state.env", f"{d}/net.json"], check=True)
n = json.load(open(f"{d}/net.json"))
assert n["programs"]["program_registry"]["id"] == "7UDc3BkLYFtZnzrztiui4zZidXAcGYg1LVGbk3xqTB3U"
assert n["chain_id"] == "04" * 32 and n["rpc"].startswith("https://")
EOF
if [ -n "${SPEL_BIN:-}" ] && [ -n "${LEZREG:-}" ]; then
  DESC="deploy.sh dry run (offline) prints every command and sends nothing"
  check sh -c 'OFFLINE=1 LEE_WALLET_HOME_DIR="$1/w" STATE_DIR="$1/st" "$2/deploy.sh" --params "$1/filled.toml" > "$1/dry.txt" 2>&1 &&
    grep -q "spel deploy" "$1/dry.txt" && grep -q "program-info" "$1/dry.txt" && grep -q " register " "$1/dry.txt" &&
    grep -q "dry run: nothing was signed or sent" "$1/dry.txt" && [ ! -s "$1/st/deployed-ids.env" ]' _ "$T" "$HERE"
  DESC="deploy.sh --send refuses unconfirmed params before reading anything"
  check refuses sh -c 'LEE_WALLET_HOME_DIR="$1/w" STATE_DIR="$1/st2" "$2/deploy.sh" --params "$1/filled.toml" --send' _ "$T" "$HERE"
else
  echo "skip deploy.sh dry run (set SPEL_BIN and LEZREG)"
fi
echo "$n checks, $([ $failed = 0 ] && echo all passed || echo FAILURES)"
exit $failed
