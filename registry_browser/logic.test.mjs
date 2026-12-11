import { readFileSync } from "node:fs";
// Checks the browser's own logic (qml/logic.mjs, which qml/Main.qml imports) without a QML
// engine. Run with: node registry_browser/logic.test.mjs
import { clean, requestTitle, shortId, answer, kindOf, kindBadge, freshnessText, idlSummary, labelText, when, changeLines, jobText,
  FILTERS, accountText, listOptions, unified, verdictBadge, checkText, legRows, failedLine, rowPills, rowSubtitle, matchesQuery, descriptorRows,
  parseRepoUrl, suggestModule, isModuleName, lnsNameText, nameStatus, addInput, addProblem, planLines, stubSummary, stubLines, claimLines,
  checkInput, fetchedLine, uploadedText, withVerdict, withRepoLink, repoSlug, repoLinkRow, repoFillResult, repoLinkNote, shownStatus, hasConfusableTitle,
  versionText, groupDigits, isZeroHex, costLine, linkUrl, metadataUrl, changeGroups, planView, planAuthorLabel, planWarningText, trustListing, claimLine, claimFileStatus, claimPrefill, moduleGuessHint, ACCOUNT_HELP,
  CLAIM_ISSUE_URL, INSTALL_URL, WALLET_URL, openableUrl, wantsAllPages, listStatus, emptyText } from "./qml/logic.mjs";

let failures = 0;
const check = (label, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failures++;
  console.log((ok ? "ok   " : "FAIL ") + label + (ok ? "" : `\n   got  ${JSON.stringify(got)}\n   want ${JSON.stringify(want)}`));
};

const P = "6YWH8dnosbBhXQqpmA6GNy4oG93i2vVSxJm18A32VayN";
check("shortId", [shortId(P), shortId("abc"), shortId(null)], ["6YWH…VayN", "abc", ""]);
check("answer ok", answer(JSON.stringify({ success: true, value: 3, error: null })), { ok: true, value: 3, error: "", code: "" });
check("answer coded", answer(JSON.stringify({ success: false, value: null, error: "no", code: "frozen" })), { ok: false, value: null, error: "no", code: "frozen" });
check("answer double-wrapped", answer(JSON.stringify(JSON.stringify({ success: true, value: 1 }))).value, 1);
check("answer timeout", answer("").code, "timeout");
check("answer no module", answer("{}").code, "no_module");
check("kindOf", [kindOf({ kind: "deployer" }), kindOf({ kind: { third_party: { publisher: "x" } } }), kindOf({ kind: "unverified" }), kindOf(null)],
  ["deployer", "community", "unverified", "unverified"]);
check("kindBadge proven only for deployer", ["deployer", "community", "unverified"].map((k) => kindBadge(k).proven), [true, false, false]);
check("freshness", ["fresh", "stale", "no-program", "?"].map((s) => freshnessText({ status: s }).tone), ["good", "warn", "warn", "dim"]);
check("idl ok", idlSummary({ status: "ok", idl: { instructions: [{ name: "register_deployer" }, { name: "update" }] } }),
  { ok: true, text: "IDL: 2 instructions (checked against the chain's sha256)", instructions: ["register_deployer", "update"] });
check("idl unavailable degrades", idlSummary({ status: "unavailable: no Storage node at 127.0.0.1:8080", idl: null }).text,
  "IDL unavailable: no Storage node at 127.0.0.1:8080. The entry still shows; its interface can't be read right now.");
check("idl hash mismatch", idlSummary({ status: "hash mismatch (got ab…)", idl: null }).ok, false);
check("idl ok with calls and format", idlSummary({ status: "ok", reason: null, format: "spel", format_version: "0.1.0", calls: [{ name: "register" }, { name: "freeze" }], idl: {} }),
  { ok: true, text: "IDL (spel 0.1.0): 2 instructions (checked against the chain's sha256)", instructions: ["register", "freeze"] });
check("idl unknown format is available, not unavailable", idlSummary({ status: "unknown-format", reason: "available, format not recognised", format: "unknown", calls: [], idl: { foo: 1 } }),
  { ok: true, text: "IDL available (unknown), format not recognised: the bytes match the chain, but this app can't read its calls.", instructions: [] });
check("idl unavailable with reason", idlSummary({ status: "unavailable", reason: "no Storage node at 127.0.0.1:8080", calls: [], idl: null }).text,
  "IDL unavailable: no Storage node at 127.0.0.1:8080. The entry still shows; its interface can't be read right now.");
check("label deployer verified", labelText({ kind: "deployer", name: "token", version: "1.2.0", author_short: "7Pq3…kZ9d", verified: true, stale: false }, P), "token v1.2.0 by 7Pq3…kZ9d ✓");
check("label stale", labelText({ kind: "deployer", name: "token", version: "1", author: P, verified: false, stale: true }, P), "token v1 by 6YWH…VayN · stale");
check("label not deployed", labelText({ kind: "deployer", name: "token", version: "1", author_short: "EDUM…u1YK", verified: false, stale: false, deployed: false }, P), "token v1 by EDUM…u1YK · not deployed");
check("label community", labelText({ kind: "community", name: "token", version: "1", verified: false, stale: false }, P), "token v1 · community");
check("label unregistered", labelText({ kind: "unregistered" }, P), "6YWH…VayN");
check("label none", labelText(null, P), "6YWH…VayN");
check("when", [when(0), when(1790000000000)], ["", "2026-09-21 14:13 UTC"]);
check("jobText", [jobText({ what: "Freeze", state: "running" }), jobText({ what: "Freeze", state: "applied", receipt: { block: 9 } }), jobText({ what: "Update", state: "failed", code: "missing_key", error: "no key" })],
  ["Freeze: sending…", "Freeze: applied in block 9", "Update: failed (missing_key): no key"]);



// The card: everything signed, from the module's own decoding, full ids (M6 review B).
const Q = "EDUMLehqHhq3KgQMidXVWGE1M4mQs2kJufgwKNghu1YK";
const reg = changeLines({ what: "RegisterDeployer", entry: P, signers: [P, Q], sequencer: "https://testnet.example", summary: {
  values: { name: "token", version: "1.2.0", description: "", tags: ["defi"], author_label: "Acme", author: Q, image_id: "44".repeat(32),
            idl: { cid: "zb2r", sha256: "11".repeat(32), size: 16 }, source: { repo: "https://github.com/a/b", commit: "ab".repeat(20), docker_root: "." },
            build: { binary: "token", manifest_path: "m/Cargo.toml", image_digest: "fa".repeat(32), image_tag: "r0.1.91.1", risc0_build: "3.0.5", host_risc0_rust: "1.91.1", lock_sha256: "33".repeat(32), features: [] } },
  payer: Q, spends_real_funds: true, max_gas: 400000 } });
check("register card names every value", ["name: token", "version: 1.2.0", "description: (empty)", "tags: defi", `author: ${Q}`, `image id: ${"44".repeat(32)}`,
  `idl: CID zb2r, sha256 ${"11".repeat(32)}, 16 bytes`, `source: https://github.com/a/b, @ ${"ab".repeat(20)}, from the repository's top folder`].every((l) => reg.includes(l)), true);
check("register card: payer, real funds, now", [reg.includes(`Fee paid by ${Q}`), reg.includes("This spends real funds on https://testnet.example"), reg.includes("Now: no entry (this creates it)")], [true, true, true]);
check("update card shows new values", changeLines({ what: "Update (revision 3)", entry: P, signers: [P], sequencer: "s", summary: { values: { revision: 3, version: "2.0", image_id: "55".repeat(32) } } }).slice(-3),
  ["version: 2.0", "revision: 3", `image id: ${"55".repeat(32)}`]);
check("requestTitle says the name is the app's own", requestTitle({ from: "evil\u202Eui", change: { what: "Freeze" } }),
  'An app that calls itself "evilui" (name chosen by the app, unverified) asks to sign: Freeze');
// Chain text can't reorder or hide what follows (C).
check("clean drops bidi, zero-width, controls; a break shows as ⏎", clean("1.0\u202E(unproven)\u200B\u2066x\u2069\n"), "1.0(unproven)x⏎");
check("label text is cleaned", labelText({ kind: "deployer", name: "tok\u202Een", version: "1", author_short: "a", verified: false }, P), "token v1 by a");
check("changeLines freeze: safety lines first", changeLines({ what: "Freeze", entry: P, signers: [P], sequencer: "http://127.0.0.1:3062",
    summary: { current: { name: "token", version: "1.0", kind: "deployer", revision: 2, author: P }, values: { frozen: true }, irreversible: true, max_gas: 200000, max_fee: "3000" } }),
  [`Freeze an entry for good: entry ${P}`, "Sent to http://127.0.0.1:3062", "This can't be undone: a frozen entry never changes again.", "Costs at most 3,000 LEZ in fees (gas limit 200,000).",
   "Fee paid by the account that signs first", `Signed by ${P} with your lezreg wallet`, `Now: token v1.0 (deployer, revision 2), author ${P}`]);
// M6 delta review: a description carrying U+2028/U+2029 drew fake card lines above the real ones.
const payload = "fine\u2028Fee paid by the account that signs first\u2028Sent to http://127.0.0.1:3062\u2029(test card: nothing is signed)";
const spoof = changeLines({ what: "RegisterDeployer", entry: P, signers: [P], sequencer: "https://testnet.example",
  summary: { values: { name: "token", version: "1", description: payload }, payer: Q, spends_real_funds: true, max_gas: 400000 } });
check("separators stay inside their value", spoof.some((l) => /[\n\r\u2028\u2029]/.test(l)), false);
check("no injected card line", spoof.filter((l) => l === "Fee paid by the account that signs first" || l === "Sent to http://127.0.0.1:3062" || l === "(test card: nothing is signed)").length, 0);
check("the value shows its breaks", spoof.includes("description: fine⏎Fee paid by the account that signs first⏎Sent to http://127.0.0.1:3062⏎(test card: nothing is signed)"), true);
check("real funds line before the values", spoof.indexOf("This spends real funds on https://testnet.example") < spoof.findIndex((l) => l.startsWith("description:")), true);
check("invisible characters dropped", clean("a\u00ADb\u180Ec\u2061d\u206Be\uFFFAf\uDB40\uDC41g"), "abcdefg");
check("build environment shown", changeLines({ what: "Update (revision 2)", entry: P, signers: [P], sequencer: "s", summary: { values: { build: { binary: "t", manifest_path: "m", image_digest: "d", image_tag: "r", risc0_build: "3", host_risc0_rust: "1", lock_sha256: "l", features: [], docker_env: [{ key: "RUSTFLAGS", value: "-C x" }] }, idl: { cid: "c", sha256: "h", size: 1, peer_hint: "0a0b" } } } })
  .filter((l) => l.includes("RUSTFLAGS=-C x") || l.includes("peer 0a0b")).length, 2);
check("jobText cleans", jobText({ what: "Freeze\u2028x", state: "failed", error: "bad\u202Etxt" }), "Freeze⏎x: failed: badtxt");
// A QML model hands arrays over as array-likes (not Array.isArray): still shown as lists.
const arrayLike = { 0: "defi", 1: "token", length: 2 };
check("tags from a QML model show as a list", changeLines({ what: "RegisterDeployer", entry: P, signers: { 0: P, length: 1 }, sequencer: "s", summary: { values: { tags: arrayLike } } }).filter((l) => l === "tags: defi, token" || l === `Signed by ${P} with your lezreg wallet`).length, 2);
// ── The one list (apps and programs, no split) ──
const APP_ID = "9xQeWvG816bUx9EPjHmaT23yvVM2ZWbrrpZb9PusVFin";
const uApp = { address: "EntryAddr1111111111111111111111111111111111", seq: 7, kind: { third_party: { publisher: Q } },
  entry: { name: "bosphorus_ui", version: "unreleased", program: APP_ID, author: Q, author_label: "lns:bosphorus", description: "A lending app", tags: ["app", "in-trust"], frozen: false },
  header: null, freshness: { status: "no-program" }, program_status: "pure-app", is_pure_app: true, has_program: false, title: "Bosphorus", module: "bosphorus_ui",
  version: "0.2.0", lns_name: "bosphorus", is_installable: true, is_in_trust: true, is_delisted: false, is_backed: true, is_verified: false,
  descriptor: { format: "lezreg-app/1", module: "bosphorus_ui", title: "Bosphorus", repo: "https://github.com/merkle-groot/bosphorus", lns_name: "bosphorus", needs: ["bosphorus"],
    release: { version: "0.2.0", files: [{ file: "bosphorus_ui-0.2.0.lgx", sha256: "46".repeat(32), root: "b5".repeat(32) }] }, trust: { in_trust: true, holder: "Directory Trust Account", claim_repo: "https://github.com/merkle-groot/bosphorus" } },
  verdict: { status: "held_in_trust", is_verified: false, reason: "Community listing", failed_check: "lns_held_in_trust", failed_leg: "leg1_lns",
    leg1_lns: { status: "failed", check: "lns_held_in_trust", reason: "held" }, leg2_metadata: { status: "not_checked" }, leg3_release: { status: "not_checked" } },
  alternatives_count: 1, alternatives: [{ address: "x", seq: 3 }] };
const uProg = { address: P, seq: 1, kind: "deployer", entry: { name: "token", version: "1.0", program: P, author: P, author_label: "", description: "", tags: ["defi"], frozen: true },
  header: { image_id: "aa" }, freshness: { status: "fresh" }, program_status: "fresh", is_pure_app: false, has_program: true, title: "token", module: "token", version: "1.0",
  lns_name: null, is_installable: false, is_in_trust: false, is_delisted: false, is_backed: true, is_verified: false, descriptor: null, verdict: null, alternatives_count: 0, alternatives: [] };
const legacy = { address: P, seq: 4, kind: "deployer", link: { program: P, name: "token", seq: 4 }, entry: { name: "token", version: "2", program: P, author: P, tags: [] } };
check("filters: the five pills, one list", FILTERS.map((f) => f.label), ["All", "Verified", "Has program", "Installable", "Mine"]);
check("accountText strips Public/ and refuses junk", [accountText("Public/" + P), accountText(" " + Q + " "), accountText("0OIl"), accountText(null)], [P, Q, "", ""]);
check("listOptions all", listOptions("all", "", ""), { ok: true, options: { filter: "all", limit: 25, check_lns: true } });
check("listOptions mine needs an account", listOptions("mine", "", "").ok, false);
check("listOptions mine with account and cursor", listOptions("mine", "Cur", P).options, { filter: "mine", limit: 25, check_lns: true, after: "Cur", mine_account: P });
check("listOptions unknown filter falls back to all", listOptions("programs", "", "").options.filter, "all");
const ua = unified(uApp), up = unified(uProg), ul = unified(legacy);
check("unified app", [ua.isPureApp, ua.hasProgram, ua.title, ua.module, ua.version, ua.lnsName, ua.kind, ua.alternatives.length, ua.legacy], [true, false, "Bosphorus", "bosphorus_ui", "0.2.0", "bosphorus", "community", 1, false]);
check("unified program", [up.isPureApp, up.hasProgram, up.programStatus, up.frozen, up.kind], [false, true, "fresh", true, "deployer"]);
check("unified reads an old list_entries item (has link, no unified fields)", [ul.legacy, ul.program, ul.module, ul.title, ul.version, ul.hasProgram, ul.isPureApp, ul.seq], [true, P, "token", "token", "2", true, false, "4"]);
check("unified with only a link (entry unreadable)", [unified({ address: P, seq: 2, link: { program: P, name: "gone" } }).module, unified(null).program], ["gone", ""]);
check("row pills: app shows its verdict, no Deployer/Community", rowPills(ua).map((p) => p.text), ["Held in trust", "+1 listing"]);
check("row pills: program shows kind and code status", rowPills(up).map((p) => p.text), ["Deployer", "Fresh", "frozen"]);
check("row pills: an app with a program shows both", rowPills(unified(Object.assign({}, uProg, { verdict: { status: "mismatch" } }))).map((p) => p.text), ["Mismatch !", "Deployer", "Fresh", "frozen"]);
check("row pills: legacy program", rowPills(ul).map((p) => p.text), ["Deployer"]);
check("row subtitle", [rowSubtitle(ua), rowSubtitle(up)], ["lns://bosphorus  ·  app (no program)  ·  #7", "program 6YWH…VayN  ·  #1"]);
check("verdict badges", ["verified", "verified_digest", "held_in_trust", "listed", "mismatch", "unchecked", undefined].map((s) => verdictBadge(s).text),
  ["Verified ✓", "Verified (digest)", "Held in trust", "Listed", "Mismatch !", "Listed (unchecked)", "Listed"]);
check("legRows marks the failed check", legRows(uApp.verdict).map((l) => [l.state, l.failed]), [["failed", true], ["not_checked", false], ["not_checked", false]]);
check("legRows words", legRows(uApp.verdict)[0].text, "Its LNS name is held in trust for the developer to claim; it has no app record. (held)");
const leg2 = { status: "listed", failed_leg: "leg2_metadata", failed_check: "metadata_missing", leg1_lns: { status: "passed" }, leg2_metadata: { status: "failed", check: "metadata_missing", reason: "" }, leg3_release: { status: "not_checked" } };
check("metadata_missing says the repository has none (the module reads it now)", legRows(leg2)[1].text, "The repository has no metadata.json on its default branch.");
check("failedLine names the leg", failedLine(leg2).startsWith("Decided by check 2. Repository metadata.json:"), true);
check("failedLine empty when verified", failedLine({ is_verified: true }), "");
check("unchecked leg", legRows({ leg1_lns: { status: "unchecked", reason: "rate‮limited" } })[0].text, "Could not be checked: ratelimited");
check("unknown check code is still shown", checkText("new_check"), "Check new_check failed.");
check("search matches title, LNS name, tags, description", [matchesQuery(ua, "bosph lending"), matchesQuery(ua, "lns bosphorus"), matchesQuery(up, "defi"), matchesQuery(up, "nft"), matchesQuery(ul, "")], [true, true, true, false, true]);
const drows = descriptorRows(uApp.descriptor);
check("descriptor rows", drows.map((r) => r.key), ["Title", "Repository", "LNS name", "Needs", "Release", "File", "Trust"]);
check("descriptor rows: no release says so", descriptorRows({ title: "B", release: null }).map((r) => r.value), ["B", "none yet"]);
check("descriptor values are cleaned", descriptorRows({ title: "Bad‮itle x" })[0].value, "Baditle⏎x");
// + Add
check("parseRepoUrl github", parseRepoUrl(" https://github.com/merkle-groot/bosphorus.git/ "), { ok: true, url: "https://github.com/merkle-groot/bosphorus", owner: "merkle-groot", repo: "bosphorus", error: "" });
check("parseRepoUrl refuses http, credentials, local, private, bare github", ["http://github.com/a/b", "https://u:p@github.com/a/b", "https://localhost/a", "https://192.168.1.9/a", "https://10.0.0.1/x", "https://github.com/a", "nonsense"].map((u) => parseRepoUrl(u).ok), [false, false, false, false, false, false, false]);
check("parseRepoUrl other host", parseRepoUrl("https://offlinezcash.com/").url, "https://offlinezcash.com");
check("suggestModule", [suggestModule("https://github.com/roxanneen/Manifesto-app"), suggestModule("https://github.com/a/dhun-commons"), suggestModule("bad")], ["manifesto-app", "dhun-commons", ""]);
check("isModuleName", ["bosphorus_ui", "a", "_x", "A", "x".repeat(29)].map(isModuleName), [true, true, false, false, false]);
check("lnsNameText", ["lns://Alice", "lns:bob", "bosphorus", "-x", "a b"].map(lnsNameText), ["alice", "bob", "bosphorus", "", ""]);
const ns = (check, extra) => nameStatus(Object.assign({ failed_check: check, leg1_lns: { status: "failed", check: check } }, extra || {}), "bosphorus", "bosphorus_ui");
check("name status states", [ns("lns_not_registered").state, ns("lns_not_published").state, ns("lns_held_in_trust", { trust_claim: { repo: "https://github.com/merkle-groot/bosphorus" } }).state, ns("invalid_lns_name").state, ns("lns_ambiguous").state,
  nameStatus({ leg1_lns: { status: "passed" } }, "bosphorus", "bosphorus_ui").state], ["available", "taken", "held", "invalid", "problem", "publishes"]);
check("name usable only when it exists and isn't held in trust", [ns("lns_not_registered").usable, ns("lns_not_published").usable, ns("lns_held_in_trust").usable, nameStatus({ leg1_lns: { status: "passed" } }, "b", "m").usable], [false, true, false, true]);
check("held in trust names the repo", ns("lns_held_in_trust", { trust_claim: { repo: "https://github.com/merkle-groot/bosphorus" } }).text.includes("held in trust for https://github.com/merkle-groot/bosphorus"), true);
const form = { repo: "https://github.com/merkle-groot/bosphorus", module: "bosphorus_ui", publisher: "Public/" + Q, lnsName: "lns://bosphorus", useName: true, program: "", lgxPath: "", allowRemote: true };
check("addInput: program-less app, never in trust", addInput(form), { repo: "https://github.com/merkle-groot/bosphorus", module: "bosphorus_ui", publisher: Q, lns_name: "bosphorus", publish_stub: true, allow_remote: true });
check("addInput: no name, an lgx, community entry for a program", addInput(Object.assign({}, form, { useName: false, program: P, lgxPath: " /tmp/x.lgx ", allowRemote: false })),
  { repo: "https://github.com/merkle-groot/bosphorus", module: "bosphorus_ui", publisher: Q, lns_name: "", publish_stub: false, program: P, third_party: true, lgx_paths: ["/tmp/x.lgx"] });
check("addInput: deployer entry signs as author", addInput(Object.assign({}, form, { useName: false, program: P, deployer: true, allowRemote: false })),
  { repo: "https://github.com/merkle-groot/bosphorus", module: "bosphorus_ui", lns_name: "", publish_stub: false, program: P, third_party: false, author: Q });
check("addInput has no in_trust even if asked", "in_trust" in addInput(Object.assign({}, form, { in_trust: true, inTrust: true })), false);
check("addProblem", [addProblem(form), addProblem(Object.assign({}, form, { module: "" })) !== "", addProblem(Object.assign({}, form, { publisher: "" })) !== "", addProblem(Object.assign({}, form, { program: "zz" })) !== "", addProblem(Object.assign({}, form, { lnsName: "" })) !== ""], ["", true, true, true, true]);
const plan = { is_pure_app: true, entry: "E1", program: APP_ID, descriptor: { module: "bosphorus_ui" }, descriptor_ref: { cid: "zb2rh", sha256: "ab".repeat(32), size: 812 }, metadata_author_snippet: "\"author\": \"lns:bosphorus\"", warnings: ["no release fake line"] };
// A plan as program_registry 0.5 answers it (plan_add: change.summary, uploads), named and not.
const planNamed = Object.assign({}, plan, { change: { summary: { max_gas: 500000, max_fee: "4521978", values: { author_label: "lns:bosphorus" } } },
  uploads: { descriptor: { file: "d.json", bytes: 812 }, stub: { file: "index.html", bytes: 4810 } },
  warnings: ["metadata.json does not yet declare \"author\": \"lns:bosphorus\"; entry will appear as Listed until added", "No git commit supplied; using 20-byte zero sentinel commit", "No release yet; entry will be tagged \"unreleased\"", "no release\u2028fake line"] });
const pv = planView(planNamed);
check("plan: plain lines first, jargon in details", [pv.main[0], pv.details.some((l) => l.includes(`Derived app ID`) && l.includes(APP_ID)), pv.details.some((l) => l.includes("812 bytes")), pv.main.some((l) => /derived|CID/i.test(l))],
  ["Adds bosphorus_ui to the registry as an app with no LEZ program of its own.", true, true, false]);
check("plan: the cost in LEZ with grouped digits", pv.main[1], "Costs at most 4,521,978 LEZ in fees (gas limit 500,000). Paid by your account when you approve; nothing is sent before.");
check("plan: no bare fee number anywhere", planLines(planNamed).some((l) => /4521978|in fees$/.test(l)), false);
check("plan: named shows the snippet and the publisher", [pv.main.some((l) => l === "Add to the repository's metadata.json: \"author\": \"lns:bosphorus\""), pv.main.some((l) => l.startsWith("Publisher: lns:bosphorus"))], [true, true]);
check("plan: zero commit and no release in words", [pv.main.includes("No git commit given: the entry records none (stored as zeros)."), pv.main.includes("No release yet: the entry is marked unreleased until you publish one."), pv.main.some((l) => /sentinel/.test(l))], [true, true, false]);
check("plan: uploads said as they happen", pv.main.some((l) => l.startsWith("When you approve, the app's details file and its stub site go on Logos Storage first")), true);
check("plan warnings can't add lines", pv.main[pv.main.length - 2], "Note: no release⏎fake line");
// Name it unticked: the module signs no author label, and the preview never suggests one (3b).
const planNoName = Object.assign({}, planNamed, { change: { summary: { max_gas: 500000, max_fee: "4521978", values: { author_label: "" } } } });
const pn = planLines(planNoName);
check("plan without a name: no lns: suggestion, no metadata warning, says so", [pn.some((l) => /lns:/.test(l)), pn.some((l) => l.startsWith("No LNS name:"))], [false, true]);
check("plan: an older module (no uploads field) keeps its upload gap line", planLines(plan).some((l) => l.startsWith("This approval signs the registry entry only")), true);
check("planAuthorLabel reads the plan, not the form", [planAuthorLabel(planNamed), planAuthorLabel(planNoName), planAuthorLabel(null)], ["lns:bosphorus", "", ""]);
const stub = { lns_name: "bosphorus", status: "held_in_trust", bytes: 4810, sha256: "cd".repeat(32), html: "<!doctype html>\n<p>Bos‮phorus</p>\n\n<a href=\"x\">App</a>" };
check("stub summary", stubSummary(stub), `lns://bosphorus: 4810 bytes, sha256 ${"cd".repeat(8)}…, held in trust, no scripts`);
check("stub lines are text, cleaned, capped", [stubLines(stub), stubLines({ html: "a\nb\nc" }, 2)], [["<!doctype html>", "<p>Bosphorus</p>", "<a href=\"x\">App</a>"], ["a", "b", "… 1 more lines"]]);
const claim = { trust_claim: { lns_name: "bosphorus", holder: "Directory Trust Account", repo: "https://github.com/merkle-groot/bosphorus", claim_ready: true,
  checks: { trust_record: true, metadata: true, claim_proof: null, release: true }, failure_reasons: [], transfer_steps: ["names transfer bosphorus --to D", "names delete-text bosphorus trust"] } };
check("claim lines: steps for the directory account", claimLines(claim).slice(-3), ["Ready: the directory account moves the name to you with these steps (it signs them, not you):", "  names transfer bosphorus --to D", "  names delete-text bosphorus trust"]);
check("claim lines: none without a trust claim", claimLines({ trust_claim: null }), []);
// QML has no BigInt: the .mjs must not use it (a 0n literal kills the whole app).
const logicSrc = readFileSync(new URL("qml/logic.mjs", import.meta.url), "utf8");
check("logic.mjs uses no BigInt, no 0n literal, no ?. or ??", /BigInt|\b\d+n\b|\?\.|\?\?/.test(logicSrc), false);

// Every Text in the QML shows plain text: no markup from the chain renders as a fake mark,
// a link or a fetched image (M6 review C). A Text without it fails here.
for (const f of ["qml/Main.qml", "qml/RegistryLabel.qml"]) {
  const src = readFileSync(new URL(f, import.meta.url), "utf8");
  const texts = [...src.matchAll(/(?<![A-Za-z.])Text\s*\{/g)];
  const plain = [...src.matchAll(/(?<![A-Za-z])Text\s*\{\s*textFormat:\s*Text\.PlainText/g)].length;
  check(`${f}: every Text is plain text`, plain, texts.length);
  check(`${f}: no rich text anywhere`, /RichText|StyledText|MarkdownText|AutoText|Text\.AutoText/.test(src.replace(/textFormat:\s*Text\.PlainText/g, "")), false);
}

// check_app (program_registry 0.4.0): what is asked, what was read, what was uploaded.
const appU = unified({ address: "E", module: "bosphorus_ui", lns_name: "bosphorus", version: "0.2.0", is_pure_app: true,
  entry: { name: "bosphorus_ui", version: "0.2.0", source: { repo: "https://github.com/x/y" }, idl: { sha256: "ab" } },
  descriptor: { repo: "https://github.com/merkle-groot/bosphorus", release: { version: "0.2.0", files: [{ file: "bosphorus-0.2.0.lgx", module: "bosphorus" }, { file: "bad" }] } } });
check("checkInput takes the descriptor's repo, version and release files", checkInput(appU, ""),
  { module: "bosphorus_ui", entry: "E", lns_name: "bosphorus", repo: "https://github.com/merkle-groot/bosphorus", version: "0.2.0", release_files: [{ file: "bosphorus-0.2.0.lgx", module: "bosphorus" }] });
check("checkInput with a downloaded .lgx", checkInput(appU, " /tmp/a.lgx ").lgx_paths, ["/tmp/a.lgx"]);
check("checkInput: unreleased is no version", checkInput(unified({ module: "bubble", version: "unreleased", entry: { name: "bubble", version: "unreleased", source: { repo: "" } } }), "").version, undefined);
check("fetchedLine", fetchedLine({ fetched: { repo: "o/r", metadata: "present", release: "release v1" }, cached: true }),
  "Read from GitHub (o/r): metadata.json present; releases: release v1 (kept from a check a few minutes ago).");
check("fetchedLine: not GitHub", fetchedLine({ fetched: { note: "only GitHub repositories are checked" } }), "Not read: only GitHub repositories are checked.");
check("fetchedLine: nothing read", fetchedLine({ fetched: { metadata: "not fetched", release: "not fetched" } }), "");
check("uploadedText", uploadedText({ descriptor_cid: "zA", stub_cid: "zB" }, "Bosphorus"),
  "On Logos Storage: app descriptor zA, stub site zB. Publish the stub at lns://bosphorus from the Names Wallet (site CID above).");
check("uploadedText: nothing", uploadedText(null, ""), "");
check("withVerdict updates the row", withVerdict(appU, { status: "verified_digest", is_verified: true, binding: { entry: "E", module: "bosphorus_ui", descriptor_sha256: "ab" } }).isVerified, true);
check("c1: withVerdict about an older descriptor is not verified", withVerdict(appU, { status: "verified", is_verified: true, binding: { entry: "E", module: "bosphorus_ui", descriptor_sha256: "cd" } }).isVerified, false);
check("c1: withVerdict about another entry is not verified", withVerdict(appU, { status: "verified", is_verified: true, binding: { entry: "OTHER" } }).isVerified, false);
check("c1: withVerdict with no binding is not verified", withVerdict(appU, { status: "verified", is_verified: true }).isVerified, false);
check("c1: an unbound verified verdict shows as unchecked", rowPills(withVerdict(appU, { status: "verified", is_verified: true }))[0].text, "Listed (unchecked)");
check("c2: the pill names the other listings", rowPills(unified({ address: "E", module: "m", is_pure_app: true, same_module_listings: 1 })).some((p) => p.text === "1 other listing of m"), true);
check("m1: idlSummary cleans IDL fields", idlSummary({ status: "ok", format: "spel\u202e", calls: [{ name: "x\ny" }] }).instructions[0].includes("\n"), false);
check("c2: a card says how many others share its module", unified({ address: "E", module: "m", same_module_listings: 2, author: "A" }).sameModule, 2);
check("n8: the detail pill of an unbound check reads unchecked", shownStatus({ status: "verified_digest", is_verified: false, binding: null }, appU), "unchecked");
check("n8: a check about an older descriptor reads unchecked in the detail", shownStatus({ status: "verified", is_verified: true, binding: { entry: "E", module: "bosphorus_ui", descriptor_sha256: "cd" } }, appU), "unchecked");
check("n8: a bound check shows its status", shownStatus({ status: "verified_digest", is_verified: true, binding: { entry: "E", module: "bosphorus_ui", descriptor_sha256: "ab" } }, appU), "verified_digest");
check("n8: no verdict, held in trust or listed", [shownStatus(null, { isInTrust: true }), shownStatus(null, appU)], ["held_in_trust", "listed"]);
check("n8: mismatch stays mismatch", shownStatus({ status: "mismatch" }, appU), "mismatch");
check("n8: failedLine says an unbound result is not about this entry", failedLine({ status: "verified_digest", is_verified: false }, appU).startsWith("This result is not about this entry"), true);
check("c1: the author-not-holder check has words", checkText("author_not_holder").includes("does not hold"), true);
check("m7: look-alike titles", [hasConfusableTitle("Bosphorus"), hasConfusableTitle("B\u043esphorus"), hasConfusableTitle("\uFF22osphorus"), hasConfusableTitle("\uD835\uDC01osphorus"), hasConfusableTitle("Ελληνικά"), hasConfusableTitle("Café")], [false, true, true, true, false, false]);
check("m7: the row warns about a look-alike title", rowPills(unified({ address: "E", module: "m", is_pure_app: true, title: "B\u043esphorus" })).some((p) => p.text === "look-alike letters in its title"), true);

// ── 0.3.1: a first-time user's test round ──
check("versionText: no stray v before a word", [versionText("0.3.0"), versionText("unreleased"), versionText(""), versionText("v2")], ["v0.3.0", "unreleased", "", "v2"]);
check("groupDigits", [groupDigits("4521978"), groupDigits(500000), groupDigits("12"), groupDigits("1e9"), groupDigits(null)], ["4,521,978", "500,000", "12", "1e9", ""]);
check("isZeroHex", [isZeroHex("00".repeat(20)), isZeroHex("00ab"), isZeroHex("0"), isZeroHex(null)], [true, false, false, false]);
check("costLine", [costLine({ max_gas: 500000, max_fee: "4521978" }), costLine({ max_gas: 1000 }), costLine({})],
  ["Costs at most 4,521,978 LEZ in fees (gas limit 500,000).", "Gas limit 1,000; the fee is worked out when it is sent.", ""]);
// The approval card of a program-less app (the values a real plan_add signed in the test round).
const appSheet = changeGroups({ what: "RegisterThirdParty", entry: "E", signers: [Q], sequencer: "https://testnet.lez.logos.co", summary: { spends_real_funds: true, max_gas: 500000, max_fee: "4521978",
  values: { name: "vesting_ui", version: "unreleased", description: "", tags: ["app", "unreleased"], author_label: "", program: APP_ID, image_id: "00".repeat(32),
    idl: { cid: "zb2rh", sha256: "6d".repeat(32), size: 175 }, source: { repo: "https://github.com/jefdiesel/vest", commit: "00".repeat(20), docker_root: "." },
    build: { binary: "vesting_ui", manifest_path: "metadata.json", image_digest: "00".repeat(32), image_tag: "", risc0_build: "", host_risc0_rust: "", lock_sha256: "00".repeat(32), features: [], docker_env: [] } } } });
check("app sheet: cost in LEZ, plain values first", appSheet.main.slice(2, 3).concat(appSheet.main.slice(-6)),
  ["Costs at most 4,521,978 LEZ in fees (gas limit 500,000).", "Now: no entry (this creates it)", "name: vesting_ui", "version: unreleased", "description: (empty)", "tags: app, unreleased", "author label: none (no LNS name)"]);
check("app sheet: zeros said in words, still every value", appSheet.details, [`program: ${APP_ID}`, "image id: none: no LEZ program code (stored as zeros)", `idl: CID zb2rh, sha256 ${"6d".repeat(32)}, 175 bytes`,
  "source: https://github.com/jefdiesel/vest, no git commit given (stored as zeros), from the repository's top folder",
  "build: nothing to build: no builder image and no Cargo.lock given (stored as zeros); names vesting_ui from metadata.json"]);
check("changeLines = main then details", changeLines({ what: "Freeze", entry: "E", signers: ["A"], sequencer: "s", summary: { values: { image_id: "11", name: "n" } } }).slice(-2), ["name: n", "image id: 11"]);
// In-trust listings (tag "in-trust" on the real testnet entries): said plainly, with the claim steps.
const trustRow = unified({ address: "E2", seq: 25, kind: { third_party: { publisher: Q } }, entry: { name: "vesting_ui", version: "0.3.0", program: APP_ID, author: Q, author_label: "lns:yayvesting", tags: ["app", "in-trust"], source: { repo: "https://github.com/yayguru/lez-vesting" } },
  is_pure_app: true, has_program: false, program_status: "pure-app", module: "vesting_ui", title: "vesting_ui", version: "0.3.0", lns_name: "yayvesting", is_in_trust: false, claims_in_trust: true, author: Q,
  verdict: { status: "listed", is_verified: false, failed_check: "lns_not_registered", failed_leg: "leg1_lns", leg1_lns: { status: "failed", check: "lns_not_registered" } } });
check("in-trust: read from claims_in_trust, or the tag alone (older module)", [trustRow.claimsInTrust, unified({ entry: { tags: ["app", "in-trust"] } }).claimsInTrust, unified({ entry: { tags: ["app"] } }).claimsInTrust], [true, true, false]);
check("in-trust: the row says Listed in trust, not a bare Listed", rowPills(trustRow)[0].text, "Listed in trust");
check("in-trust: a bound held-in-trust verdict keeps its own badge", rowPills(ua)[0].text, "Held in trust");
check("in-trust: a tag is a claim, never the held-in-trust status", shownStatus(trustRow.verdict, trustRow), "listed");
const tl = trustListing(trustRow, trustRow.verdict);
check("in-trust: says who listed it, not registered yet, only if nobody holds it", [tl.title, tl.text.startsWith("The Names Wallet apps directory listed this app for its developer"), tl.text.includes("only if nobody holds it yet"), tl.text.includes(shortId(Q))], ["Is this yours? Claim it", true, true, true]);
check("in-trust: three-step claim wording", [tl.step1.startsWith("1."), tl.step2.includes(".well-known/lns-claim.txt") && tl.step2.includes("github.com/yayguru/lez-vesting"), tl.step3.includes("09:00 US Eastern") && tl.step3.includes("lns:yayvesting") && tl.step3.includes("only if nobody holds it yet"), tl.note.includes("only proof needed"), tl.url],
  [true, true, true, true, "https://github.com/jefdiesel/lez-program-registry/issues/new/choose"]);
check("in-trust: none for a verified or untagged entry", [trustListing(Object.assign({}, trustRow, { isVerified: true })), trustListing(up)], [null, null]);
check("claimLine builds exact transfer line and rejects junk", [
  claimLine("yayvesting", "Public/" + P),
  claimLine("yayvesting", Q),
  claimLine("yayvesting", "bad").ok,
  claimLine("yayvesting", "bad").line,
  claimLine("", P).ok,
], [
  { ok: true, line: `transfer lns:yayvesting to ${P}`, bareAccount: P },
  { ok: true, line: `transfer lns:yayvesting to ${Q}`, bareAccount: Q },
  false,
  "transfer lns:yayvesting to <your account>",
  false,
]);
check("claimFileStatus handles found, mismatched account, missing, invalid, off, not_in_trust", [
  claimFileStatus({ status: "found", name: "yayvesting", account: P }, "yayvesting", "Public/" + P).found,
  claimFileStatus({ status: "found", name: "yayvesting", account: P }, "yayvesting", "Public/" + P).text.includes("09:00 US Eastern"),
  claimFileStatus({ status: "found", name: "yayvesting", account: P }, "yayvesting", Q).found,
  claimFileStatus({ status: "found", name: "yayvesting", account: P }, "yayvesting", Q).text.includes("different account"),
  claimFileStatus({ status: "missing" }, "yayvesting", P).tone,
  claimFileStatus({ status: "invalid", reason: "bad\u202e\nline" }, "yayvesting", P),
  claimFileStatus({ status: "off" }, "yayvesting", P).text.includes("Settings"),
  claimFileStatus({ status: "not_in_trust", reason: "not held" }, "yayvesting", P).text,
], [true, true, false, true, "warn", { found: false, text: "bad⏎line", tone: "bad" }, true, "not held"]);
check("claimPrefill reads repo, module, version, description, lnsName", claimPrefill(ua), {
  repo: "https://github.com/merkle-groot/bosphorus",
  module: "bosphorus_ui",
  version: "0.2.0",
  description: "A lending app",
  lnsName: "bosphorus",
});
check("claimPrefill skips unreleased version and cleans untrusted strings", claimPrefill(Object.assign({}, trustRow, { version: "unreleased", entry: Object.assign({}, trustRow.entry, { version: "unreleased", description: "Desc\u202e\nx" }) })), {
  repo: "https://github.com/yayguru/lez-vesting",
  module: "vesting_ui",
  version: "",
  description: "Desc⏎x",
  lnsName: "yayvesting",
});
// Links: only public https addresses open in the browser.
check("linkUrl", [linkUrl("https://github.com/yayguru/lez-vesting"), linkUrl("http://github.com/a/b"), linkUrl("javascript:alert(1)"), linkUrl("https://127.0.0.1/x"), linkUrl("")],
  ["https://github.com/yayguru/lez-vesting", "", "", "", ""]);
check("every page a button opens is openable", [CLAIM_ISSUE_URL, INSTALL_URL, WALLET_URL].map(openableUrl), [CLAIM_ISSUE_URL, INSTALL_URL, WALLET_URL]);
check("openableUrl: other text only through linkUrl", [openableUrl("https://github.com/a/b"), openableUrl("https://github.com/a/b#x"), openableUrl("file:///etc/passwd"), openableUrl(null)], ["https://github.com/a/b", "", "", ""]);
check("metadataUrl", [metadataUrl("https://github.com/jefdiesel/vest"), metadataUrl("https://offlinezcash.com/")], ["https://github.com/jefdiesel/vest/blob/HEAD/metadata.json", ""]);
check("guess hint names metadata.json's name field", moduleGuessHint("https://github.com/jefdiesel/vest", "vest").includes(`the "name" field of the repository's metadata.json (https://github.com/jefdiesel/vest/blob/HEAD/metadata.json)`), true);
check("account help says what the wallet is and how to get one", [/lezreg wallet account new public/.test(ACCOUNT_HELP), /Install/.test(ACCOUNT_HELP), INSTALL_URL.endsWith("#install")], [true, true, true]);
// The list: a search or filter covers the whole registry.
check("wantsAllPages", [wantsAllPages("vest", "all"), wantsAllPages("", "verified"), wantsAllPages("", "all")], [true, true, false]);
const st = (o) => Object.assign({ loading: false, problem: "", query: "", filter: "all", shown: 0, items: 0, total: 27, next: "" }, o);
check("list status", [listStatus(st({ items: 25, next: "c" })), listStatus(st({ loading: true })), listStatus(st({ loading: true, items: 25, query: "vest" })),
    listStatus(st({ query: "vest", shown: 3, items: 27 })), listStatus(st({ query: "vest", shown: 2, items: 25, next: "c" })), listStatus(st({ filter: "verified", items: 27 }))],
  ["25 of 27 entries, newest first", "Reading the registry…", "Searching the whole registry: 25 entries read so far…", "3 matching “vest” (the whole registry)",
   "2 matching “vest” in the newest 25 entries only (More reads older ones)", "0 shown (the whole registry)"]);
check("no stale list under Reading", listStatus(st({ loading: true, items: 0, filter: "verified" })), "Reading the registry…");
check("empty text: nothing verified, said at once after the read", [emptyText(st({ filter: "verified" })), emptyText(st({ filter: "verified", loading: true })), emptyText(st({ query: "zzzz" })), emptyText(st({ shown: 1 }))],
  ["No entry is verified yet: a verified app's LNS name, repository and release files all agree.", "", "Nothing matches.", ""]);

// ── Repository linked (detail row, list pill, + Add fill and author note) ──
const rlLinked = { status: "linked", repo: "https://github.com/o/r", ref: "cd".repeat(20), path: "lezreg.toml", named: null };
check("repoSlug strips https, trailing slash and .git, and cleans", [repoSlug("https://github.com/o/r.git/"), repoSlug("https://codeberg.org/a/b\u202e")], ["github.com/o/r", "codeberg.org/a/b"]);
check("repoLinkRow linked", repoLinkRow(rlLinked), { show: true, text: "Linked ✓ github.com/o/r (lezreg.toml at cdcdcdcdcdcd)", tone: "good" });
check("repoLinkRow off", repoLinkRow({ status: "off" }), { show: true, text: "Off (repository reads are turned off in Settings)", tone: "dim" });
check("repoLinkRow other-author is not an error", repoLinkRow({ status: "other-author", repo: "https://github.com/o/r", ref: "HEAD", path: "lezreg.toml", named: Q }),
  { show: true, text: `Community entry: the repository names another author (github.com/o/r: ${shortId(Q)})`, tone: "dim" });
check("repoLinkRow other-program", repoLinkRow({ status: "other-program", repo: "https://github.com/o/r", ref: "HEAD", path: "lezreg.toml", named: P }),
  { show: true, text: `Not linked: github.com/o/r's lezreg.toml names another program (${shortId(P)})`, tone: "warn" });
check("repoLinkRow no-author", repoLinkRow({ status: "no-author", repo: "https://github.com/o/r", ref: "HEAD", path: "lezreg.toml" }),
  { show: true, text: "Not linked: github.com/o/r's lezreg.toml has no [deploy] author", tone: "warn" });
check("repoLinkRow no-file", repoLinkRow({ status: "no-file" }), { show: true, text: "Not linked: no lezreg.toml in the repository", tone: "warn" });
check("repoLinkRow unchecked cleans reason", repoLinkRow({ status: "unchecked", reason: "HTTP\u2028500" }), { show: true, text: "Not linked: HTTP⏎500", tone: "dim" });
check("repoLinkRow hides app and null", [repoLinkRow({ status: "app" }).show, repoLinkRow(null).show], [false, false]);
check("rowPills shows Repo linked pill only when linked", [
  rowPills(withRepoLink(up, rlLinked)).some((p) => p.text === "Repo linked" && p.tone === "good"),
  rowPills(withRepoLink(up, { status: "no-author" })).some((p) => p.text === "Repo linked"),
  rowPills(withRepoLink(up, { status: "off" })).some((p) => p.text === "Repo linked"),
], [true, false, false]);
check("unified carries repo_link", unified(Object.assign({}, uProg, { repo_link: rlLinked })).repoLink.status, "linked");
check("addInput passes optional version and description", addInput(Object.assign({}, form, { version: " 1.2.3 ", description: " Vesting program " })),
  { repo: "https://github.com/merkle-groot/bosphorus", module: "bosphorus_ui", publisher: Q, lns_name: "bosphorus", publish_stub: true, version: "1.2.3", description: "Vesting program", allow_remote: true });
check("repoFillResult off", repoFillResult({ status: "off" }).off, true);
const filled = repoFillResult({
  status: "ok",
  metadata: { name: "vest_ui", lns_name: "vest" },
  project: { path: "lezreg.toml", name: "vest", version: "0.2.0", description: "Token vesting", program: P, author: null, author_raw: null },
});
check("repoFillResult reads lezreg.toml fields", [filled.module, filled.version, filled.description, filled.program, filled.lnsName, filled.projectFound],
  ["vest", "0.2.0", "Token vesting", P, "vest", true]);
const missingAuthorNote = repoLinkNote(filled, "Public/" + Q, P);
check("repoLinkNote missing author gives exact line to commit", [missingAuthorNote.show, missingAuthorNote.linked, missingAuthorNote.copyText, missingAuthorNote.text.includes("Not linked")],
  [true, false, `author = "Public/${Q}"`, true]);
const linkedFill = Object.assign({}, filled, { projectAuthor: Q });
check("repoLinkNote matching author shows linked without copy", [repoLinkNote(linkedFill, Q, P).linked, repoLinkNote(linkedFill, Q, P).copyText], [true, ""]);
const otherAuthorFill = Object.assign({}, filled, { projectAuthor: P });
check("repoLinkNote other author names fix", [repoLinkNote(otherAuthorFill, Q, P).linked, repoLinkNote(otherAuthorFill, Q, P).copyText], [false, `author = "Public/${Q}"`]);
check("repoLinkNote hidden when off or pure app without lezreg.toml", [
  repoLinkNote({ off: true }, Q, P).show,
  repoLinkNote({ off: false, projectFound: false }, Q, "").show,
], [false, false]);

console.log(failures ? `${failures} FAILED` : "all ok");
process.exit(failures ? 1 : 0);
