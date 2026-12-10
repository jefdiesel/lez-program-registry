#!/usr/bin/env python3
"""Builds an answers file for tools/render.py from the REAL registry entries, read with the CLI
(read-only, no account): `lezreg --network testnet list --limit 50 --json > list.json`.

  answers_from_list.py <list.json> <answers.json>

`lezreg list` gives entries in the older `list_entries` shape; this turns them into the
`list_unified` shape program_registry 0.5 answers with (module/rust-lib/src/app_ops.rs,
unified_entry_to_json), page by page (25 a page, keyed by the exact arguments the browser sends,
so paging and the search's read-everything loop are exercised), for every filter.

What the CLI list does not carry is filled in and marked as such (`__about`):
- verdicts: an app with an LNS name gets check 1 "lns_not_registered", as `check_app` answered
  for these entries in the 2026-12-10 first-time-user test round;
- an app is "pure" (no program of its own) when it is tagged `app`, its image id is all zeros
  and nothing is deployed at its id (the module derives it from the module name instead);
- plan_add / check_claim / resolve_program / program_label / get_idl: the shapes the module
  answers, with the values the test round's real plan_add signed (vesting_ui from the vest repo).
"""
import json, sys

src, out = sys.argv[1], sys.argv[2]
listed = json.load(open(src))["items"]
ACCOUNT = "4gqTipjNAXS9yS7HBzAHwDwNYK9zmShAFDnfuvdFxwND"  # the account typed in the test round
ZERO32 = "00" * 32


def unified(i):
    e = i["entry"]
    tags = e.get("tags") or []
    pure = "app" in tags and e.get("image_id") == ZERO32 and (i.get("freshness") or {}).get("status") == "no-program"
    label = e.get("author_label") or ""
    lns = label[4:] if label.startswith("lns:") else None
    verdict = None
    if lns:
        verdict = {"status": "listed", "is_verified": False, "binding": None, "reason": f"lns://{lns} is not registered",
                   "failed_check": "lns_not_registered", "failed_leg": "leg1_lns",
                   "leg1_lns": {"status": "failed", "check": "lns_not_registered", "reason": f"lns://{lns} is not registered"},
                   "leg2_metadata": {"status": "not_checked"}, "leg3_release": {"status": "not_checked"},
                   "publisher": None, "forwarded_from": None, "version": None, "unchecked_siblings": []}
    fresh = (i.get("freshness") or {}).get("status")
    return {
        "address": i["address"], "seq": i["seq"], "kind": i["kind"], "entry": e, "header": None, "freshness": i.get("freshness"),
        "program_status": "pure-app" if pure else fresh, "is_pure_app": pure, "has_program": not pure,
        "title": e["name"], "module": e["name"], "version": e["version"], "lns_name": lns,
        "is_installable": False, "is_in_trust": False, "claims_in_trust": "in-trust" in tags, "is_delisted": "delisted" in tags,
        "is_backed": True, "is_verified": False, "author": e["author"], "registrant": e.get("registrant", e["author"]),
        "same_module_listings": 0, "descriptor_rejected": None, "descriptor": None, "verdict": verdict,
        "alternatives_count": 0, "alternatives": [],
    }


items = [unified(i) for i in listed]
FILTERS = {
    "all": lambda u: True,
    "verified": lambda u: u["is_verified"],
    "has_program": lambda u: u["has_program"],
    "installable": lambda u: u["is_installable"],
    "mine": lambda u: u["author"] == ACCOUNT,
}


def ok(value):
    return json.dumps({"success": True, "value": value})


def key(method, *args):
    return method + " " + json.dumps(list(args), separators=(",", ":"), ensure_ascii=False)


answers = {"__about": __doc__.strip().splitlines()[0] + " Built from " + str(len(items)) + " real testnet entries; see the script for what is filled in.",
           "__account": ACCOUNT}
answers["config_get"] = ok({"sequencer": "https://testnet.lez.logos.co", "registry": "6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP", "storage_api": None})
answers["pending_requests"] = ok([])
for name, keep in FILTERS.items():
    rows = [u for u in items if keep(u)]
    after = ""
    while True:
        # The options exactly as Logic.listOptions builds them (insertion order matters to the key).
        opts = {"filter": name, "limit": 25, "check_lns": True}
        if after:
            opts["after"] = after
        if name == "mine":
            opts["mine_account"] = ACCOUNT
        start = 0 if not after else [u["address"] for u in rows].index(after) + 1
        page = rows[start:start + 25]
        nxt = page[-1]["address"] if start + 25 < len(rows) else None
        answers[key("list_unified", json.dumps(opts, separators=(",", ":")))] = ok({"items": page, "next": nxt, "total": len(rows)})
        if not nxt:
            break
        after = nxt

# The opened entries: an app's live check is the list's verdict; a program's reads.
for u in items:
    if u["verdict"]:
        answers.setdefault("check_app", ok(dict(u["verdict"], fetched={"repo": u["entry"]["source"]["repo"].replace("https://github.com/", ""), "metadata": "not fetched", "release": "not fetched"})))
    if u["has_program"]:
        p = u["entry"]["program"]
        answers[key("resolve_program", p)] = ok({"freshness": u["freshness"], "header": {"immutable": False, "image_id": u["entry"]["image_id"]}})
        answers[key("program_label", p)] = ok({"kind": "deployer" if u["kind"] == "deployer" else "community", "name": u["entry"]["name"], "version": u["entry"]["version"],
                                                "author": u["entry"]["author"], "author_short": u["entry"]["author"][:4] + "…" + u["entry"]["author"][-4:], "verified": False})
        answers[key("third_party_entries", p)] = ok([])
        answers[key("get_idl", p)] = ok({"status": "unavailable: no Logos Storage node answered", "idl": None})

# + Add: the vest repository as vesting_ui, the values the test round's real plan_add signed.
values = {"name": "vesting_ui", "version": "unreleased", "description": "", "tags": ["app", "unreleased"], "author_label": "lns:vesting",
          "program": "BeugTvmQxq3k4LCHm4UhSsXLXabDBp9z6tDyJMNDhmGz", "image_id": ZERO32,
          "idl": {"cid": "zb2rhdywBd9xusi9YfUsGh47pBnpCZA4tZTgBnGjM2aPqoCRM", "sha256": "6d0accd3efd56206910eff96e7e1798f7c171fb71a781b09d79580e3dd56ecc0", "size": 175, "peer_hint": None},
          "source": {"repo": "https://github.com/jefdiesel/vest", "commit": "00" * 20, "docker_root": ".", "archive": None},
          "build": {"binary": "vesting_ui", "manifest_path": "metadata.json", "image_digest": ZERO32, "image_tag": "", "risc0_build": "", "host_risc0_rust": "",
                    "lock_sha256": ZERO32, "features": [], "docker_env": []}}


def plan(label, stub):
    v = dict(values, author_label=label)
    change = {"change_id": "render", "what": "RegisterThirdParty", "entry": "3aNpzDAApJAS7up8c4rCBh1KinnqzpBGu7J3wYYWNLSU", "signers": [ACCOUNT],
              "sequencer": "https://testnet.lez.logos.co",
              "summary": {"what": "RegisterThirdParty", "entry": "3aNpzDAApJAS7up8c4rCBh1KinnqzpBGu7J3wYYWNLSU", "current": None, "values": v, "signers": [ACCOUNT],
                          "payer": None, "registry": "6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP", "sequencer": "https://testnet.lez.logos.co",
                          "spends_real_funds": True, "irreversible": False, "max_gas": 500000, "max_fee": "4521978"}}
    warnings = ['No release yet; entry will be tagged "unreleased"', "No git commit supplied; using 20-byte zero sentinel commit"]
    warnings.insert(0, 'metadata.json does not yet declare "author": "lns:vesting"; entry will appear as Listed until added')
    return {"change": change, "is_pure_app": True, "entry": change["entry"], "program": v["program"],
            "descriptor": {"format": "lezreg-app/1", "module": "vesting_ui", "title": "vesting_ui", "repo": "https://github.com/jefdiesel/vest", "release": None},
            "descriptor_ref": {"cid": v["idl"]["cid"], "sha256": v["idl"]["sha256"], "size": 175, "filename": "vesting_ui.lezreg-app.json"},
            "signed": {"author_label": label}, "suggested_lns_name": "vesting", "metadata_author_snippet": '"author": "lns:vesting"', "trust_record": None,
            "stub_preview": {"lns_name": "vesting", "status": "listed", "bytes": 4630, "sha256": "ab" * 32, "date": "2026-12-10",
                             "html": "<!doctype html>\n<html><head><title>vesting_ui</title></head>\n<body><main><h1>vesting_ui</h1>\n<p>Listed in the LEZ Program Registry.</p></main></body></html>"} if stub else None,
            "uploads": {"descriptor": {"file": "vesting_ui.lezreg-app.json", "bytes": 175}, "stub": {"file": "index.html", "bytes": 4630} if stub else None,
                        "note": "put on Logos Storage through Basecamp's Storage module when the add is confirmed, before anything is signed"},
            "warnings": warnings}


answers["plan_add"] = ok(plan("lns:vesting", True))
answers["__plan_noname"] = ok(plan("", False))
answers["check_claim"] = ok({"leg1_lns": {"status": "failed", "check": "lns_not_published"}, "failed_check": "lns_not_published"})
answers["__search"] = "vest"
json.dump(answers, open(out, "w"), indent=1, ensure_ascii=False)
print(f"{len(items)} entries, {sum(1 for k in answers if k.startswith('list_unified'))} list pages -> {out}")
