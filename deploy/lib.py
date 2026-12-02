#!/usr/bin/env python3
"""Helpers for the LEZ Program Registry deploy kit (deploy/deploy.sh). Python 3.11+, no packages.

Subcommands (each prints one value or a short report; exit 1 = refused):
  check-params PARAMS [--live]       validate the params file; --live also requires every
                                     [confirmed_by_jef] entry and refuses placeholders
  get PARAMS KEY                     one value (dotted key, e.g. network.rpc_url); lists as lines
  rpc URL METHOD [JSON_PARAMS]       one JSON-RPC call, prints `result` as JSON
  gate BIN EXPECTED SPEL             image gate: the binary's sha256 and `spel program-id` must
                                     equal EXPECTED's lines; refuses a PENDING file
  state-get STATE KEY | state-set STATE KEY VALUE
  json-get PATH                      read JSON on stdin, print the value at a dotted path
  raw-cid FILE                       CIDv1 (raw codec, sha2-256) of FILE's bytes, 0x-hex
  network-json PARAMS STATE OUT      write the deployed chain as a names-network/1 profile
  self-test                          offline checks of the helpers above
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import sys
import tomllib
import urllib.request
from pathlib import Path

FORBIDDEN = re.compile(r"(private|secret|mnemonic|phrase|password|passphrase|seed_words|privkey)", re.I)
B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
HEX64 = re.compile(r"^[0-9a-f]{64}$")
HEX40 = re.compile(r"^[0-9a-f]{40}$")
REQUIRED_CONFIRMATIONS = ("rpc_url", "payer", "image_ids", "commit", "upgradeable")


def die(msg: str) -> None:
    print(f"refused: {msg}", file=sys.stderr)
    sys.exit(1)


def load(path: str) -> dict:
    with open(path, "rb") as f:
        return tomllib.load(f)


def walk(d, prefix=""):
    if isinstance(d, dict):
        for k, v in d.items():
            yield from walk(v, f"{prefix}{k}.")
            yield (f"{prefix}{k}", v)
    elif isinstance(d, list):
        for v in d:
            yield from walk(v, prefix)


def is_account(s: str) -> bool:
    s = s.removeprefix("Public/")
    if not 32 <= len(s) <= 44 or any(c not in B58 for c in s):
        return False
    n = 0
    for c in s:
        n = n * 58 + B58.index(c)
    return n.bit_length() <= 256


def check_params(path: str, live: bool) -> None:
    p = load(path)
    for key, value in walk(p):
        leaf = key.rsplit(".", 1)[-1]
        if FORBIDDEN.search(leaf):
            die(f"{path}: field '{key}' looks like a secret; keys and passwords never go in params")
        if isinstance(value, str) and (
            re.fullmatch(r"([a-z]+ ){11,23}[a-z]+", value.strip()) or "BEGIN" in value and "KEY" in value
        ):
            die(f"{path}: '{key}' looks like a recovery phrase or key")
    net = p.get("network", {})
    for k in ("rpc_url", "expected_channel_id", "expected_zone_id"):
        if not net.get(k):
            die(f"[network].{k} is empty")
    for k in ("expected_channel_id", "expected_zone_id"):
        if not HEX64.match(net[k]):
            die(f"[network].{k} is not 64 lowercase hex")
    rehearsal = bool(p.get("rehearsal"))
    url = net["rpc_url"]
    if rehearsal and not re.match(r"^http://(127\.0\.0\.1|localhost)(:\d+)?/?$", url):
        die("a rehearsal params file must point at a loopback RPC")
    if not rehearsal and not url.startswith("https://"):
        die("the live RPC must be https")
    payer = p.get("accounts", {}).get("payer", "")
    if payer and not is_account(payer):
        die(f"[accounts].payer '{payer}' is not an account id")
    se = p.get("self_entry", {})
    if se.get("commit") and not HEX40.match(se["commit"]):
        die("[self_entry].commit must be 40 lowercase hex (a full git commit)")
    if not re.fullmatch(r"[a-z0-9][a-z0-9._-]{0,31}", se.get("name", "")):
        die("[self_entry].name is not a registry name")
    if live:
        if not payer:
            die("[accounts].payer is empty")
        if not se.get("commit"):
            die("[self_entry].commit is empty")
        if not rehearsal:
            conf = p.get("confirmed_by_jef", {})
            missing = [k for k in REQUIRED_CONFIRMATIONS if conf.get(k) is not True]
            if missing:
                die("not confirmed by Jef: " + ", ".join(missing) + " ([confirmed_by_jef])")
    print("params ok" + (" (live)" if live else ""))


def get(path: str, key: str) -> None:
    v = load(path)
    for part in key.split("."):
        v = v.get(part) if isinstance(v, dict) else None
    if v is None:
        return
    if isinstance(v, bool):
        print("true" if v else "false")
    elif isinstance(v, list):
        print("\n".join(str(x) for x in v))
    else:
        print(v)


def rpc(url: str, method: str, params: str | None = None) -> None:
    body = {"jsonrpc": "2.0", "id": 1, "method": method, "params": json.loads(params) if params else []}
    req = urllib.request.Request(url, json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        out = json.load(r)
    if "error" in out:
        die(f"{method}: {out['error']}")
    print(json.dumps(out.get("result")))


def read_expected(path: str) -> dict:
    text = Path(path).read_text()
    if "PENDING" in text:
        die(f"{path} is PENDING: pin the reproducible build first (deploy/pin-image.sh <repro run id>)")
    out = {}
    for line in text.splitlines():
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        k, _, v = line.partition("=")
        out[k.strip()] = v.strip()
    for k in ("registry_image_id", "registry_bin_sha256"):
        if not HEX64.match(out.get(k, "")):
            die(f"{path}: {k} missing or not 64 hex")
    return out


def gate(binary: str, expected: str, spel: str) -> None:
    exp = read_expected(expected)
    data = Path(binary).read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    if sha != exp["registry_bin_sha256"]:
        die(f"{binary}: sha256 {sha} is not the pinned {exp['registry_bin_sha256']}")
    r = subprocess.run([spel, "program-id", binary, "--format", "hex"], capture_output=True, text=True)
    image = r.stdout.strip().splitlines()[0] if r.returncode == 0 and r.stdout.strip() else ""
    if not HEX64.match(image):
        die(f"spel program-id {binary} failed: {r.stderr.strip()}")
    if image != exp["registry_image_id"]:
        die(f"{binary}: image id {image} is not the pinned {exp['registry_image_id']}")
    print(image)


def state_get(path: str, key: str) -> None:
    p = Path(path)
    if not p.exists():
        return
    for line in p.read_text().splitlines():
        k, _, v = line.partition("=")
        if k == key:
            print(v)
            return


def state_set(path: str, key: str, value: str) -> None:
    if not re.fullmatch(r"[A-Z_][A-Z0-9_]*", key) or "\n" in value:
        die("bad state key or value")
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    lines = [l for l in (p.read_text().splitlines() if p.exists() else []) if not l.startswith(key + "=")]
    lines.append(f"{key}={value}")
    p.write_text("\n".join(lines) + "\n")


def json_get(path: str) -> None:
    v = json.load(sys.stdin)
    for part in path.split("."):
        v = v.get(part) if isinstance(v, dict) else None
    if v is None:
        return
    print(json.dumps(v) if isinstance(v, (dict, list)) else ("true" if v is True else "false" if v is False else v))


def raw_cid(path: str) -> None:
    d = hashlib.sha256(Path(path).read_bytes()).digest()
    print("0x" + (bytes([1, 0x55, 0x12, 0x20]) + d).hex())


def network_json(params: str, state: str, out: str) -> None:
    p = load(params)
    st = {}
    for line in Path(state).read_text().splitlines():
        k, _, v = line.partition("=")
        st[k] = v
    net = p["network"]
    template = Path(__file__).resolve().parent.parent / "sdk/rust/network-lez-testnet.json"
    doc = json.loads(template.read_text())
    doc["rpc"] = net["rpc_url"]
    doc["chain_id"] = net["expected_channel_id"]
    doc["zone_id"] = net["expected_zone_id"]
    doc["programs"]["program_registry"] = {
        "id": st["REGISTRY_PROGRAM_ID"],
        "image_id": st["REGISTRY_IMAGE_ID"],
        "label": "LEZ Program Registry",
        "source": f"{p['self_entry']['repo']} {p['self_entry'].get('commit', '')}".strip(),
    }
    doc["updated"] = st.get("DEPLOYED_AT", "")[:10] or doc.get("updated")
    Path(out).write_text(json.dumps(doc, indent=2) + "\n")
    print(out)


def self_test() -> None:
    import tempfile

    assert is_account("7UDc3BkLYFtZnzrztiui4zZidXAcGYg1LVGbk3xqTB3U")
    assert not is_account("not-an-id")
    with tempfile.TemporaryDirectory() as d:
        s = f"{d}/state.env"
        state_set(s, "A", "1")
        state_set(s, "A", "2")
        state_set(s, "B", "x")
        assert Path(s).read_text() == "A=2\nB=x\n"
        bad = f"{d}/bad.toml"
        Path(bad).write_text('[accounts]\nprivate_key = "x"\n')
        r = subprocess.run([sys.executable, __file__, "check-params", bad], capture_output=True, text=True)
        assert r.returncode == 1 and "secret" in r.stderr, r.stderr
        pend = f"{d}/ids.txt"
        Path(pend).write_text("PENDING\n")
        r = subprocess.run([sys.executable, __file__, "gate", __file__, pend, "/bin/false"], capture_output=True, text=True)
        assert r.returncode == 1 and "PENDING" in r.stderr
    print("self-test ok")


def main(argv: list[str]) -> None:
    if not argv:
        print(__doc__)
        sys.exit(2)
    cmd, args = argv[0], argv[1:]
    if cmd == "check-params":
        check_params(args[0], "--live" in args[1:])
    elif cmd == "get":
        get(args[0], args[1])
    elif cmd == "rpc":
        rpc(args[0], args[1], args[2] if len(args) > 2 else None)
    elif cmd == "gate":
        gate(*args[:3])
    elif cmd == "state-get":
        state_get(args[0], args[1])
    elif cmd == "state-set":
        state_set(args[0], args[1], args[2])
    elif cmd == "json-get":
        json_get(args[0])
    elif cmd == "raw-cid":
        raw_cid(args[0])
    elif cmd == "network-json":
        network_json(*args[:3])
    elif cmd == "self-test":
        self_test()
    else:
        die(f"unknown subcommand {cmd}")


if __name__ == "__main__":
    main(sys.argv[1:])
