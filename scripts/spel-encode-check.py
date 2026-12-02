"""Encodes every registry message with `spel encode` (SPEL v0.8) through the registry's IDL v2 and
compares with the dispatcher's Borsh bytes (printed by `cargo test -p lezreg-program --test
spel_v2_message print_sample_hex -- --nocapture`). `--` after `encode` is needed: the message
field `idl` would otherwise be read as spel's global `--idl`.
Usage: python3 -I scripts/spel-encode-check.py <spel-bin> <idl-v2.json> <samples.txt>"""
import json, subprocess, sys

spel, idl, samples_path = sys.argv[1:4]
want = {}
for line in open(samples_path):
    if line.startswith("SAMPLE "):
        _, name, hx = line.split()
        want[name] = hx

def h(b): return format(b, "02x") * 32
# A Vec<u8> inside a JSON struct value must be a comma string for spel v0.8.0 (a JSON array is refused).
def u8s(v): return ",".join(str(x) for x in v)
def content(n): return {"cid": u8s([1, 0x55, n]), "sha256": h(n), "size": 77 + n, "peer_hint": u8s([9, n])}
def source(): return {"repo": "https://x.example/r", "commit": u8s([0xC0] * 20), "docker_root": "sub", "archive": content(4)}
def build(): return {"schema": 1, "builder": 1, "image_digest": h(0xD1), "image_tag": "r0.1.91.1", "risc0_build": "3.0.5",
                     "host_risc0_rust": "1.91.1", "manifest_path": "m/Cargo.toml", "binary": "g", "features": ["f1"],
                     "lock_sha256": h(0x10), "docker_env": [{"key": "K", "value": "v"}]}
def rs(n): return format(n, "02x") + "00" * 31
J = json.dumps

cases = {
    "register_deployer": ["register-deployer", "--name", "token", "--version", "1.0.0", "--author-label", "Acme", "--description", "d",
        "--tags", "t1", "--tags", "t2", "--idl", J(content(1)), "--source", J(source()), "--build", J(build()), "--image-id", h(0x33),
        "--author-id", h(0x22), "--revision", "1", "--revision-seed", rs(1), "--now", "1800000000000", "--via-pda-seed", h(0x44)],
    "register_third_party": ["register-third-party", "--program", h(0x11), "--name", "tp", "--version", "0.1", "--author-label", "",
        "--description", "", "--idl", J(content(2)), "--source", J(source()), "--build", J(build()), "--image-id", h(0x55),
        "--revision", "1", "--revision-seed", rs(1), "--now", "5"],
    "update": ["update", "--entry-id", h(0x11), "--revision", "3", "--revision-seed", rs(3), "--version", "3", "--description", "none",
        "--tags", "z", "--author-label", "none", "--idl", J(content(3)), "--source", "none", "--build", J(build()),
        "--image-id", h(0x66), "--now", "6", "--via-pda-seed", "none"],
    "transfer_author": ["transfer-author", "--entry-id", h(0x11), "--new-author-id", h(0x77), "--now", "7", "--via-pda-seed", "none"],
    "freeze": ["freeze", "--entry-id", h(0x11), "--now", "8", "--via-pda-seed", h(0x88)],
    "deploy_and_register": ["deploy-and-register", "--first-segment", h(0x99), "--immutable", "true", "--name", "dar", "--version", "1",
        "--author-label", "L", "--description", "", "--idl", J(content(5)), "--source", J(source()), "--build", J(build()),
        "--image-id", h(0xAA), "--author-id", h(0x11), "--revision", "1", "--revision-seed", rs(1), "--now", "9"],
}
# Messages spel v0.8.0 cannot encode (issue text: docs/SPEL-0.8-NOTES.md): an empty Vec<string>
# field can't be given, and a Vec<string> inside a struct (BuildConfig.features) or an
# Option<Vec<string>> value is a "type mismatch". They must still fail; when spel fixes them this
# script says so and the set shrinks.
KNOWN = {"register_deployer", "register_third_party", "update", "deploy_and_register"}
ok = True
for name, args in cases.items():
    r = subprocess.run([spel, "--idl", idl, "encode", "--", *args], capture_output=True, text=True)
    got = r.stdout.strip()
    same = got == want[name]
    if name in KNOWN:
        if same:
            print(f"{name:22} MATCH (was a known spel v0.8.0 limit: drop it from KNOWN)")
            ok = False
        else:
            print(f"{name:22} known spel v0.8.0 limit: {r.stderr.strip()[:200]}")
        continue
    ok &= same
    print(f"{name:22} {'MATCH' if same else 'DIFF'}" + ("" if same else f"\n  exit={r.returncode} stderr={r.stderr.strip()[:400]}\n  got ={got[:160]}\n  want={want[name][:160]}"))
sys.exit(0 if ok else 1)
