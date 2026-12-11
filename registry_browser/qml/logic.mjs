// The registry browser's own logic, kept out of Main.qml so `node registry_browser/logic.test.mjs`
// can check it (a QML engine is not needed). Inputs are the program_registry module's answers.

/** Text from the chain or from an app, safe to show as ONE line: every line or paragraph break
 * (\n, \r, U+2028, U+2029, …) becomes a visible "⏎", so a value can't add lines of its own to a
 * card; controls, bidirectional overrides and isolates, zero-width and other invisible
 * characters (soft hyphen, U+180E, U+2060–2064, U+206A–206F, U+FFF9–FFFB, tags) are dropped.
 * Every Text in this app is also plain text (no markup). */
export function clean(s) {
  return String(s === undefined || s === null ? "" : s).replace(/\r\n|[\n\r\u000B\u000C\u0085\u2028\u2029]/g, "\u23CE").replace(/[\u0000-\u001F\u007F-\u009F\u00AD\u061C\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u206F\uFEFF\uFFF9-\uFFFB]|\uDB40[\uDC00-\uDC7F]/g, "");
}

/** "6YWH…VayN": an account id short enough for one line. */
export function shortId(id) {
  const s = String(id || "");
  return s.length <= 12 ? s : s.slice(0, 4) + "…" + s.slice(-4);
}

/** A module reply parsed as far as it goes: modules answer with JSON text, sometimes wrapped twice. */
export function parsed(reply) {
  for (let depth = 0; depth < 2 && typeof reply === "string"; depth++) {
    try { reply = JSON.parse(reply); } catch (e) { break; }
  }
  return reply;
}

/** `{ok, value, error, code}` from a module reply, whatever shape it came in. */
export function answer(reply) {
  const r = parsed(reply);
  if (r === undefined || r === null || r === "")
    return { ok: false, value: null, error: "The program_registry module didn't answer in time.", code: "timeout" };
  if (typeof r !== "object" || r.success === undefined)
    return { ok: false, value: null, error: "The program_registry module is missing or out of date: install it from the catalog.", code: "no_module" };
  return { ok: !!r.success, value: r.value, error: r.error || "", code: r.code || "" };
}

/** Which kind of entry a listed item is: "deployer", "community" or "unverified". */
export function kindOf(item) {
  const k = item && item.kind;
  if (k === "deployer") return "deployer";
  if (k && typeof k === "object" && k.third_party) return "community";
  return "unverified";
}

/** The badge for a kind: its words and whether it is proven by the chain. */
export function kindBadge(kind) {
  if (kind === "deployer") return { text: "Deployer", proven: true, note: "Written by the program's own header key: only who can deploy or upgrade the program could write it." };
  if (kind === "community") return { text: "Community", proven: false, note: "Written by someone else about this program. The chain proves who wrote it, not that it is right." };
  return { text: "Unverified", proven: false, note: "This record is not where the registry would put it." };
}

/** Freshness words for a `resolve_program` answer's `freshness`. */
export function freshnessText(f) {
  const s = f && f.status;
  if (s === "fresh") return { text: "Runs the registered code", tone: "good" };
  if (s === "stale") return { text: "Stale: the program now runs other code than registered", tone: "warn" };
  if (s === "no-program") return { text: "No program is deployed at this id", tone: "warn" };
  return { text: "", tone: "dim" };
}

/** One line about a `get_idl` answer: its calls when the format is known, "available, format not
 * recognised" when it is not, or why it is unavailable. Also reads the older `{status: "ok" |
 * "unavailable: …", idl}` answers of program_registry before 0.3. */
export function idlSummary(v) {
  if (!v) return { ok: false, text: "IDL not loaded", instructions: [] };
  // Every field came from Storage or the chain: one inert line each (M1).
  const fmt = v.format ? ` (${clean(v.format)}${v.format_version ? " " + clean(v.format_version) : ""})` : "";
  if (v.status === "ok") {
    const calls = Array.isArray(v.calls) && v.calls.length ? v.calls.map((c) => c && c.name)
      : v.idl && Array.isArray(v.idl.instructions) ? v.idl.instructions.map((i) => i && i.name) : [];
    const ins = calls.filter(Boolean).map((n) => clean(n));
    return { ok: true, text: `IDL${fmt}: ${ins.length} instruction${ins.length === 1 ? "" : "s"} (checked against the chain's sha256)`, instructions: ins };
  }
  if (v.status === "unknown-format")
    return { ok: true, text: `IDL available${fmt}, format not recognised: the bytes match the chain, but this app can't read its calls.`, instructions: [] };
  const why = v.reason || String(v.status || "unknown").replace(/^unavailable:\s*/, "");
  return { ok: false, text: `IDL unavailable: ${clean(String(why).replace(/^unavailable:\s*/, ""))}. The entry still shows; its interface can't be read right now.`, instructions: [] };
}

/** A `program_label` answer as the words a RegistryLabel shows. */
export function labelText(v, programId) {
  if (!v) return shortId(programId);
  if (v.kind === "deployer" || v.kind === "community") {
    let t = `${clean(v.name)} v${clean(v.version)}`;
    t += v.kind === "deployer" ? ` by ${v.author_short || shortId(v.author)}` : " · community";
    if (v.verified) t += " ✓";
    if (v.stale) t += " · stale";
    if (v.deployed === false) t += " · not deployed";
    return t;
  }
  return shortId(programId);
}

/** A version for display: "v1.2.0", but a word such as "unreleased" stays a word (never "vunreleased"). */
export function versionText(v) {
  const s = clean(v);
  if (!s) return "";
  return /^[0-9]/.test(s) ? "v" + s : s;
}

/** "4521978" as "4,521,978" (plain digits only; anything else is returned cleaned, as is). */
export function groupDigits(n) {
  const s = clean(n === undefined || n === null ? "" : String(n));
  return /^[0-9]+$/.test(s) ? s.replace(/\B(?=([0-9]{3})+(?![0-9]))/g, ",") : s;
}

/** Whether a hex value is all zeros: the registry's "none given" (no commit, no image, no build). */
export function isZeroHex(s) {
  return typeof s === "string" && s.length >= 8 && /^0+$/.test(s);
}

/** The cost of a change in words, from its summary (`max_fee`, `max_gas`), or "". Fees are in LEZ. */
export function costLine(s) {
  if (!s || (!s.max_fee && !s.max_gas)) return "";
  if (s.max_fee) return `Costs at most ${groupDigits(s.max_fee)} LEZ in fees${s.max_gas ? ` (gas limit ${groupDigits(s.max_gas)})` : ""}.`;
  return `Gas limit ${groupDigits(s.max_gas)}; the fee is worked out when it is sent.`;
}

/** Where a developer claims a listing (the issue forms of this repository). */
export const CLAIM_ISSUE_URL = "https://github.com/jefdiesel/lez-program-registry/issues/new/choose";
/** How to install lezreg, and how to make its wallet account (README). */
export const INSTALL_URL = "https://github.com/jefdiesel/lez-program-registry#install";
export const WALLET_URL = "https://github.com/jefdiesel/lez-program-registry#wallet";

/** A public https address that may be opened in the browser, or "" (only what parseRepoUrl accepts). */
export function linkUrl(text) {
  const r = parseRepoUrl(text);
  return r.ok ? r.url : "";
}

/** What a button may open in the browser: this app's own pages (fixed here) as they are, and any
 *  other address only when linkUrl accepts it (chain text is never opened otherwise). */
export function openableUrl(text) {
  const t = String(text || "");
  if (t === CLAIM_ISSUE_URL || t === INSTALL_URL || t === WALLET_URL) return t;
  return linkUrl(t);
}

/** The repository's metadata.json on GitHub (where the module name is its "name"), or "". */
export function metadataUrl(repo) {
  const r = parseRepoUrl(repo);
  return r.ok && /^https:\/\/github\.com\//.test(r.url) ? `https://github.com/${r.owner}/${r.repo}/blob/HEAD/metadata.json` : "";
}

/** A date for a millisecond timestamp, or "" for none. */
export function when(ms) {
  if (!ms) return "";
  const d = new Date(Number(ms));
  return isNaN(d.getTime()) ? "" : d.toISOString().slice(0, 16).replace("T", " ") + " UTC";
}

/** An array, or an array-like a QML model hands over (it fails Array.isArray), as an array. */
function list(x) {
  return Array.isArray(x) ? x : x && typeof x === "object" && typeof x.length === "number" ? Array.prototype.slice.call(x) : [];
}

/** A value a change writes, as one line of text. An all-zero hash is the registry's "none given"
 * and says so in words, with the zeros still named (they are what is signed). */
function valueText(key, v) {
  if (v === null || v === undefined) return "";
  if (key === "idl" || key === "archive") return `CID ${clean(v.cid)}, sha256 ${clean(v.sha256)}, ${v.size} bytes${v.peer_hint ? `, peer ${clean(v.peer_hint)}` : ""}`;
  if (key === "source") {
    const commit = isZeroHex(v.commit) ? "no git commit given (stored as zeros)" : `@ ${clean(v.commit)}`;
    const root = clean(v.docker_root);
    return `${clean(v.repo) || "(no repo)"}, ${commit}, ${root === "." || root === "" ? "from the repository's top folder" : "in " + root}${v.archive ? `; archive ${valueText("archive", v.archive)}` : ""}`;
  }
  if (key === "build") {
    if (isZeroHex(v.image_digest) && isZeroHex(v.lock_sha256))
      return `nothing to build: no builder image and no Cargo.lock given (stored as zeros); names ${clean(v.binary)} from ${clean(v.manifest_path)}`;
    return `binary ${clean(v.binary)} from ${clean(v.manifest_path)}; builder image ${clean(v.image_digest)} (${clean(v.image_tag)}), risc0-build ${clean(v.risc0_build)}, rust ${clean(v.host_risc0_rust)}, Cargo.lock ${clean(v.lock_sha256)}${list(v.features).length ? `, features ${list(v.features).map(clean).join(" ")}` : ""}${list(v.docker_env).length ? `, build environment ${list(v.docker_env).map((e) => `${clean(e.key)}=${clean(e.value)}`).join(" ")}` : ", no build environment"}`;
  }
  if (key === "image_id" && isZeroHex(v)) return "none: no LEZ program code (stored as zeros)";
  if (Array.isArray(v) || (typeof v === "object" && typeof v.length === "number")) return list(v).map(clean).join(", ") || "(none)";
  if (typeof v === "object") return clean(JSON.stringify(v));
  return clean(v) === "" ? "(empty)" : clean(v);
}

const VALUE_ORDER = ["name", "version", "description", "tags", "author_label", "author", "new_author", "revision", "program", "image_id", "idl", "source", "build"];
/** Values a first-time reader needs; the rest (ids, hashes, build) are shown after them as details. */
const PLAIN_VALUES = ["name", "version", "description", "tags", "author_label", "author", "new_author", "revision"];

/** The confirm sheet of a prepared change in two parts: `main` (what it does, its cost, who pays
 * and signs, the plain values) and `details` (ids, hashes and build values). Both are signed and
 * both are shown, from the module's own decoding of it (summary.values), with full ids. */
/** What a change does, in words, for the approval card's first line (the module's names stay
 * under it in the signed details). */
const WHAT_PLAIN = {
  RegisterThirdParty: "Add an entry to the registry",
  RegisterDeployer: "Add your program to the registry, as its deployer",
  Update: "Change an entry",
  Freeze: "Freeze an entry for good",
  TransferAuthor: "Hand an entry to another author",
};

export function changeGroups(change) {
  if (!change) return { main: [], details: [] };
  const s = change.summary || {};
  // What matters most comes first, before any long value: where it spends, whether it can be
  // undone, what it can cost, who pays and signs.
  const main = [`${WHAT_PLAIN[change.what] || clean(change.what)}: entry ${clean(change.entry)}`];
  main.push(s.spends_real_funds ? `This spends real funds on ${clean(change.sequencer)}` : `Sent to ${clean(change.sequencer)}`);
  if (s.irreversible) main.push("This can't be undone: a frozen entry never changes again.");
  const cost = costLine(s);
  if (cost) main.push(cost);
  main.push(s.payer ? `Fee paid by ${clean(s.payer)}` : "Fee paid by the account that signs first");
  main.push(`Signed by ${list(change.signers).map(clean).join(" and ")} with your lezreg wallet`);
  if (s.current) main.push(`Now: ${clean(s.current.name)} ${versionText(s.current.version)} (${clean(s.current.kind)}, revision ${s.current.revision}), author ${clean(s.current.author)}`);
  else if (/^Register/.test(change.what || "")) main.push("Now: no entry (this creates it)");
  const values = s.values || {};
  const details = [];
  for (const k of VALUE_ORDER.concat(Object.keys(values).filter((k) => !VALUE_ORDER.includes(k)))) {
    if (!(k in values) || k === "frozen") continue;
    let text = valueText(k, values[k]);
    if (k === "author_label" && text === "(empty)") text = "none (no LNS name)";
    (PLAIN_VALUES.includes(k) ? main : details).push(`${k.replace(/_/g, " ")}: ${text}`);
  }
  return { main: main, details: details };
}

/** Every line of the confirm sheet, plain ones first. */
export function changeLines(change) {
  const g = changeGroups(change);
  return g.main.concat(g.details);
}

/** A submitted change's state in words. */
export function jobText(job) {
  if (!job) return "";
  if (job.state === "running") return `${clean(job.what)}: sending…`;
  if (job.state === "applied") return `${clean(job.what)}: applied${job.receipt && job.receipt.block ? " in block " + job.receipt.block : ""}`;
  if (job.state === "awaiting_approval" || job.state === "denied" || job.state === "expired") return `request ${clean(job.state)}`;
  return `${clean(job.what)}: failed${job.code ? " (" + clean(job.code) + ")" : ""}: ${clean(job.error) || "no reason given"}`;
}

/** The heading of another app's waiting request. */
export function requestTitle(q) {
  if (!q || !q.change) return "";
  return `An app that calls itself "${clean(q.from) || "?"}" (name chosen by the app, unverified) asks to sign: ${clean(q.change.what)}`;
}

// ── One list of apps and programs (PLAN-APP-REGISTRY-v2 §5.1) ─────────────────────────────
// The registry IS the app listing: an entry is an app, a program, or both. No split anywhere.
// Inputs are `list_unified` items, or (with an older program_registry) `list_entries` /
// `search_name` items, which have `link` and no unified fields: unified() reads both.
// No big-integer literals or optional chaining here: QML's engine has neither.

/** The filter pills, in order. `key` is what `list_unified` takes. */
export const FILTERS = [
  { key: "all", label: "All" },
  { key: "verified", label: "Verified" },
  { key: "has_program", label: "Has program" },
  { key: "installable", label: "Installable" },
  { key: "mine", label: "Mine" },
];

/** "Public/6YWH…" or "6YWH…" as a bare base58 account id, or "" when it isn't one. */
export function accountText(s) {
  const t = String(s === undefined || s === null ? "" : s).trim().replace(/^Public\//, "");
  return /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(t) ? t : "";
}

/** The options for `list_unified`: `{ok, options}` or `{ok: false, error}`. */
export function listOptions(filter, after, account) {
  const key = FILTERS.some((f) => f.key === filter) ? filter : "all";
  const options = { filter: key, limit: 25, check_lns: true };
  if (after) options.after = String(after);
  if (key === "mine") {
    const a = accountText(account);
    if (!a) return { ok: false, error: "Mine needs your account: type the account your lezreg wallet signs with." };
    options.mine_account = a;
  }
  return { ok: true, options: options };
}

/** A listed item in one shape, whichever call it came from. */
export function unified(item) {
  const it = item || {};
  const e = it.entry || null;
  const link = it.link || null;
  const legacy = it.program_status === undefined && it.is_pure_app === undefined;
  const program = e ? e.program : link ? link.program : "";
  const name = e ? e.name : link ? link.name : "";
  const desc = it.descriptor || null;
  const kind = kindOf(it);
  return {
    address: String(it.address || ""),
    seq: it.seq === undefined || it.seq === null ? "" : String(it.seq),
    kind: kind,
    entry: e,
    program: String(program || ""),
    module: String(it.module || name || ""),
    title: String(it.title || (desc && desc.title) || name || ""),
    version: String(it.version || (e ? e.version : "")),
    lnsName: it.lns_name ? String(it.lns_name) : "",
    // An older module can't tell: an entry is then shown as what the chain says it is.
    isPureApp: !!it.is_pure_app,
    hasProgram: legacy ? true : !!it.has_program,
    programStatus: String(it.program_status || (it.freshness && it.freshness.status) || ""),
    isInstallable: !!it.is_installable,
    isInTrust: !!it.is_in_trust,
    // The entry says of itself that the apps directory listed it in trust for its developer (its
    // "in-trust" tag or descriptor): a claim the entry makes, never the Held-in-trust badge.
    claimsInTrust: !!it.claims_in_trust || list(e && e.tags).indexOf("in-trust") >= 0 || !!(desc && desc.trust && desc.trust.in_trust),
    repo: String((desc && desc.repo) || (e && e.source && e.source.repo) || ""),
    isVerified: !!it.is_verified,
    isDelisted: !!it.is_delisted,
    frozen: !!(e && e.frozen),
    descriptor: desc,
    verdict: it.verdict || null,
    repoLink: it.repo_link || (e && e.repo_link) || null,
    alternatives: list(it.alternatives),
    // Who wrote this entry, and how many other cards use the same module name: a look-alike
    // or copy is its own card, never folded into another (a program_registry newer than 0.4.0).
    author: String(it.author || (e && e.author) || ""),
    sameModule: Number(it.same_module_listings || 0),
    legacy: legacy,
  };
}

/** The badge for a three-check verdict status. */
export function verdictBadge(status) {
  if (status === "verified") return { text: "Verified ✓", tone: "good", note: "Its LNS name, its repository's metadata.json and its release files agree." };
  if (status === "verified_digest") return { text: "Verified (digest)", tone: "good", note: "LNS name, repository and the release's SHA-256 agree; the full package is checked when installed." };
  if (status === "held_in_trust") return { text: "Held in trust", tone: "warn", note: "Listed for its developer: the LNS name is held in trust for them to claim, and vouches for no files." };
  if (status === "mismatch") return { text: "Mismatch !", tone: "bad", note: "The name, the repository or the release files disagree: don't install it." };
  if (status === "unchecked") return { text: "Listed (unchecked)", tone: "dim", note: "A check could not be run right now; it never counts as verified." };
  return { text: "Listed", tone: "dim", note: "Listed in the registry; not verified by its developer's LNS name yet." };
}

/** Words for each check that can fail (lezreg-sdk `FailedCheck::code`). */
const CHECK_WORDS = {
  no_lns_name: "The entry names no LNS name (an author label lns:<name>).",
  invalid_lns_name: "The LNS name it claims is not a valid name.",
  lns_not_registered: "Its LNS name is not registered.",
  lns_ambiguous: "Its LNS name sets this app's record (or forward) more than once, so it vouches for nothing.",
  lns_held_in_trust: "Its LNS name is held in trust for the developer to claim; it has no app record.",
  lns_not_published: "Its LNS name has no app record for this module.",
  lns_record_malformed: "Its LNS name's app record can't be read.",
  metadata_unavailable: "The repository's metadata.json could not be read.",
  metadata_missing: "The repository has no metadata.json on its default branch.",
  metadata_malformed: "The repository's metadata.json is not valid.",
  metadata_module_mismatch: "metadata.json names another module.",
  metadata_author_missing: "metadata.json doesn't say \"author\": \"lns:<name>\".",
  metadata_author_mismatch: "metadata.json names another LNS name as its author.",
  no_release: "The repository has no release with a .lgx package yet (or give a downloaded .lgx below to check it).",
  release_unavailable: "The release files could not be read.",
  release_missing_target_file: "The release has no package for this module.",
  release_origin_mismatch: "A release file comes from another repository than the entry's.",
  root_mismatch: "A package's files don't hash to its own root.",
  manifest_module_mismatch: "A package's manifest names another module.",
  manifest_author_mismatch: "A package's manifest names another author.",
  release_root_mismatch: "A package's root differs from the one the LNS record names.",
  release_missing_sha256: "The LNS record names no file SHA-256.",
  file_hash_mismatch: "A file's SHA-256 differs from the one the LNS record names.",
  manifest_hash_mismatch: "A package's manifest.json SHA-256 differs from the LNS record's.",
  version_mismatch: "The release version differs from the LNS record's.",
  sibling_mismatch: "Another module the same name publishes disagrees with its own record.",
  sibling_unvouched: "The release also ships a module the LNS name has no record for.",
  lns_forwarded: "Its LNS name forwards to another name; a forward is not followed for verification.",
  descriptor_mismatch: "The entry's descriptor (files, catalog, programs, repository or page) disagrees with what the LNS name vouches for.",
  author_not_holder: "The account that wrote this entry does not hold the LNS name it claims (anyone can write lns:<name> in a label).",
};

/** One check's failure in words, or "" for none. */
export function checkText(code) {
  return code ? (CHECK_WORDS[code] || `Check ${clean(code)} failed.`) : "";
}

const LEGS = [
  { key: "leg1_lns", label: "1. LNS name record" },
  { key: "leg2_metadata", label: "2. Repository metadata.json" },
  { key: "leg3_release", label: "3. Release files" },
];

/** The three checks of a verdict, each `{label, state, text, failed}`; `failed` marks the one that decided. */
export function legRows(v) {
  if (!v) return [];
  return LEGS.map((leg) => {
    const o = v[leg.key] || {};
    const state = o.status === "passed" || o.status === "failed" || o.status === "unchecked" ? o.status : "not_checked";
    let text = state === "passed" ? "Passed" : state === "not_checked" ? "Not reached (an earlier check decided)" : "";
    if (state === "failed") text = checkText(o.check) + (o.reason ? ` (${clean(o.reason)})` : "");
    if (state === "unchecked") text = `Could not be checked: ${clean(o.reason) || "no reason given"}`;
    return { label: leg.label, state: state, text: text, failed: v.failed_leg === leg.key };
  });
}

/** One line on which check decided the verdict, or "" when all passed. */
export function failedLine(v, u) {
  if (u && v && (v.status === "verified" || v.status === "verified_digest") && !verdictBoundTo(v, u)) {
    return v.descriptor_note ? `Not bound to this entry: ${clean(v.descriptor_note)}` : "This result is not about this entry as it is now: check it again.";
  }
  if (!v || v.is_verified) return "";
  const leg = LEGS.filter((l) => l.key === v.failed_leg)[0];
  return leg ? `Decided by check ${leg.label}: ${checkText(v.failed_check)}` : clean(v.reason);
}

/** Whether a title mixes Latin, Cyrillic and Greek letters or uses full-width or mathematical
 *  letters: a look-alike of another app's name (M7). Plain ranges, no Unicode property escapes
 *  (Qt's JavaScript engine). */
export function hasConfusableTitle(title) {
  const s = String(title == null ? "" : title);
  if (/[\uFF21-\uFF3A\uFF41-\uFF5A]|\uD835[\uDC00-\uDFFF]/.test(s)) return true;
  const scripts = [/[A-Za-z\u00C0-\u024F]/.test(s), /[\u0400-\u04FF]/.test(s), /[\u0370-\u03FF]/.test(s)].filter(Boolean).length;
  return scripts > 1;
}

/** Whether verdict `v` is verified and bound to exactly the card `u` (entry, module, descriptor hash). */
export function verdictBoundTo(v, u) {
  if (!v || !v.is_verified || !u) return false;
  const b = v.binding;
  const e = u.entry || {};
  return !!(b && u.address && b.entry === u.address && b.module === (e.name || u.module) && e.idl && b.descriptor_sha256 === e.idl.sha256);
}

/** The status the detail view shows for verdict `v` on card `u`: a verified status not bound to
 *  that card (no binding, another entry, an updated descriptor) reads "unchecked" (N8). */
export function shownStatus(v, u) {
  if (!v) return u && u.isInTrust ? "held_in_trust" : "listed";
  const s = v.status;
  if ((s === "verified" || s === "verified_digest") && !verdictBoundTo(v, u)) return "unchecked";
  return s;
}

/** The pills a row shows: the verdict for an app, Deployer/Community and code status for a program. */
export function rowPills(u) {
  const out = [];
  const isApp = u.isPureApp || !!u.verdict;
  if (isApp) {
    let status = u.verdict ? u.verdict.status : u.isInTrust ? "held_in_trust" : "listed";
    // A verified verdict that is not bound to this entry never shows as verified here.
    if ((status === "verified" || status === "verified_digest") && !u.isVerified) status = "unchecked";
    const b = verdictBadge(status);
    // Listed by the apps directory for its developer: say so, not a bare "Listed".
    if (u.claimsInTrust && (status === "listed" || status === "unchecked")) out.push({ text: "Listed in trust", tone: "warn" });
    else out.push({ text: b.text, tone: b.tone });
  }
  if (u.hasProgram) {
    const k = kindBadge(u.kind);
    out.push({ text: k.text, tone: k.proven ? "good" : "warn" });
    if (u.programStatus === "fresh") out.push({ text: "Fresh", tone: "good" });
    else if (u.programStatus === "stale") out.push({ text: "Stale", tone: "warn" });
    else if (u.programStatus === "no-program") out.push({ text: "No program", tone: "warn" });
  }
  if (u.repoLink && u.repoLink.status === "linked") out.push({ text: "Repo linked", tone: "good" });
  if (u.frozen) out.push({ text: "frozen", tone: "dim" });
  if (u.alternatives.length) out.push({ text: `+${u.alternatives.length} listing${u.alternatives.length === 1 ? "" : "s"}`, tone: "dim" });
  if (u.sameModule > 0) out.push({ text: `${u.sameModule} other listing${u.sameModule === 1 ? "" : "s"} of ${clean(u.module)}`, tone: "warn" });
  if (hasConfusableTitle(u.title)) out.push({ text: "look-alike letters in its title", tone: "warn" });
  return out;
}

/** The one-line claim file content for a held-in-trust LNS name and account. */
export function claimLine(lnsName, account) {
  const n = lnsNameText(lnsName);
  if (!n) return { ok: false, line: "", bareAccount: "" };
  const a = accountText(account);
  if (!a) return { ok: false, line: `transfer lns:${n} to <your account>`, bareAccount: "" };
  return { ok: true, line: `transfer lns:${n} to ${a}`, bareAccount: a };
}

/** Turns a `check_claim_file` module reply into `{found, text, tone}` for the detail pane. */
export function claimFileStatus(resp, expectedName, typedAccount) {
  if (!resp || !resp.status) return { found: false, text: "", tone: "dim" };
  const s = String(resp.status);
  if (s === "off") return { found: false, text: "Off: repository reads are turned off in Settings.", tone: "dim" };
  if (s === "not_in_trust") return { found: false, text: resp.reason ? clean(resp.reason) : "This entry is not held in trust.", tone: "dim" };
  if (s === "missing") return { found: false, text: "Not there yet: the repository has no .well-known/lns-claim.txt on its default branch. GitHub can take a minute to show a new commit.", tone: "warn" };
  if (s === "invalid") return { found: false, text: resp.reason ? clean(resp.reason) : "The claim file is not valid.", tone: "bad" };
  if (s === "found") {
    const gotName = clean(resp.name || expectedName || "");
    const gotAcct = accountText(resp.account);
    const wantAcct = accountText(typedAccount);
    if (wantAcct && gotAcct && gotAcct !== wantAcct) {
      return {
        found: false,
        text: `The file names a different account (${shortId(gotAcct)}) than the one typed above. The name goes to the account in the file.`,
        tone: "warn",
      };
    }
    const who = gotAcct ? shortId(gotAcct) : clean(resp.account);
    return {
      found: true,
      text: `Found ✓ Your repository names ${who} for lns:${gotName}. At the next daily run (09:00 US Eastern), the directory registers lns:${gotName} (only if nobody holds it yet) and transfers it to that account for free.`,
      tone: "good",
    };
  }
  return { found: false, text: resp.reason ? clean(resp.reason) : "", tone: "dim" };
}

/** Fields from a held-in-trust listing used to pre-fill the + Add form. */
export function claimPrefill(u) {
  const d = (u && u.descriptor) || null;
  const e = (u && u.entry) || null;
  const rawRepo = (d && d.trust && d.trust.claim_repo) || (d && d.repo) || (e && e.source && e.source.repo) || (u && u.repo) || "";
  const rawVer = (u && u.version && u.version !== "unreleased") ? u.version : (e && e.version && e.version !== "unreleased") ? e.version : "";
  const rawDesc = (d && d.description) || (e && e.description) || "";
  return {
    repo: clean(rawRepo),
    module: clean((u && u.module) || (e && e.name) || ""),
    version: clean(rawVer),
    description: clean(rawDesc),
    lnsName: clean((u && u.lnsName) || (d && d.lns_name) || ""),
  };
}

/** For a listing the apps directory made in trust for its developer (and not verified): what it
 *  is, in plain words, and the three-step claim flow. Returns null for any other entry. */
export function trustListing(u, verdict) {
  if (!u || !u.claimsInTrust || u.isVerified) return null;
  const name = u.lnsName ? clean(u.lnsName) : "";
  const d = u.descriptor || null;
  const e = u.entry || null;
  const claimRepo = clean((d && d.trust && d.trust.claim_repo) || (d && d.repo) || (e && e.source && e.source.repo) || u.repo || "");
  const slug = claimRepo ? repoSlug(claimRepo) : "your repository";
  let text = "The Names Wallet apps directory listed this app for its developer, in trust. "
    + "It is not the developer's own entry and vouches for no files: check the repository before installing. "
    + "Take it over for free in three steps.";
  if (name) text += ` lns:${name} is not registered yet; it is registered and sent to you only if nobody holds it yet.`;
  if (u.author) text += ` (Listed by account ${shortId(u.author)}.)`;
  const nameRef = name ? `lns:${name}` : "your LNS name";
  return {
    title: "Is this yours? Claim it",
    text: text,
    lnsName: name,
    claimRepo: claimRepo,
    claimRepoSlug: slug,
    step1: "1. Your account (the one your wallet signs with):",
    step2: `2. Commit .well-known/lns-claim.txt to ${slug} on its default branch containing this one line, then press Check my repository:`,
    step3: `3. At the next daily run (09:00 US Eastern), the directory account registers ${nameRef} (only if nobody holds it yet) and transfers it to that account, for free. Then register your app from that same account below; once your entry exists, the daily run retires this directory listing so yours is the one shown.`,
    note: "The repository file is the only proof needed: only someone who can push there can write it.",
    url: CLAIM_ISSUE_URL,
  };
}

/** The row's second line: lns://name · program id (or "app") · #seq. */
export function rowSubtitle(u) {
  const parts = [];
  if (u.lnsName) parts.push(`lns://${clean(u.lnsName)}`);
  parts.push(u.isPureApp ? "app (no program)" : `program ${shortId(u.program)}`);
  if (u.seq !== "") parts.push(`#${clean(u.seq)}`);
  return parts.join("  ·  ");
}

/** Whether the list should read every page by itself: a search or a filter covers the whole
 *  registry, not just the pages loaded so far. */
export function wantsAllPages(query, filter) {
  return String(query || "") !== "" || (filter || "all") !== "all";
}

/** The line above the list. `st`: {loading, problem, query, filter, shown, items, total, next, all}
 *  (counts are numbers; `all` = the list reads every page while searching or filtering). */
export function listStatus(st) {
  if (st.problem) return clean(st.problem);
  const narrowing = wantsAllPages(st.query, st.filter);
  if (st.loading && !st.items) return "Reading the registry…";
  if (st.loading) return narrowing ? `Searching the whole registry: ${st.items} entries read so far…` : `Reading more: ${st.items} of ${st.total} entries…`;
  const scope = !narrowing ? "" : st.next ? ` in the newest ${st.items} entries only (More reads older ones)` : st.all === false ? "" : " (the whole registry)";
  if (st.query) return `${st.shown} matching “${clean(st.query)}”${scope}`;
  if (narrowing) return `${st.shown} shown${scope}`;
  return `${st.items} of ${st.total} entries, newest first`;
}

/** The line in an empty list, or "". */
export function emptyText(st) {
  if (st.loading || st.problem || st.shown > 0) return "";
  if (st.next) return "Nothing here in the entries read so far: More reads older entries.";
  if (st.filter === "verified" && !st.query) return "No entry is verified yet: a verified app's LNS name, repository and release files all agree.";
  if (st.filter === "mine" && !st.query) return "None of the entries is written by this account.";
  return "Nothing matches.";
}

/** Whether a row matches the search box: every word in its name, title, description, LNS name, tags or author. */
export function matchesQuery(u, query) {
  const words = String(query || "").toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const e = u.entry || {};
  const d = u.descriptor || {};
  const hay = [u.module, u.title, u.lnsName, u.program, e.description, e.author, e.author_label, d.description, d.developer, d.repo]
    .concat(list(e.tags)).map((x) => String(x === undefined || x === null ? "" : x)).join(" ").toLowerCase();
  return words.every((w) => hay.indexOf(w) >= 0);
}

/** Detail rows from an app's lezreg-app/1 descriptor: `[{key, value}]`. */
export function descriptorRows(d) {
  if (!d) return [];
  const rows = [];
  const add = (key, value) => { if (value !== undefined && value !== null && String(value) !== "") rows.push({ key: key, value: clean(value) }); };
  add("Title", d.title);
  add("Developer", d.developer);
  add("Repository", d.repo);
  add("LNS name", d.lns_name ? `lns://${d.lns_name}` : "");
  add("Catalog", d.catalog);
  add("Runs on", d.platforms);
  if (list(d.needs).length) add("Needs", list(d.needs).map(clean).join(", "));
  if (list(d.programs).length) add("Programs it calls", list(d.programs).map(clean).join(", "));
  if (d.release) {
    add("Release", d.release.version + (d.release.page ? `  ${d.release.page}` : ""));
    for (const f of list(d.release.files)) add("File", `${clean(f.file)}: sha256 ${clean(f.sha256)}, root ${clean(f.root)}${f.cid ? `, CID ${clean(f.cid)}` : ""}`);
  } else add("Release", "none yet");
  if (d.trust && d.trust.in_trust) add("Trust", `listed and held in trust by ${clean(d.trust.holder) || "the directory account"} for ${clean(d.trust.claim_repo) || "its developer"}`);
  add("Note", d.note);
  return rows;
}

// ── The + Add form ────────────────────────────────────────────────────────────────────────

/** A repository URL the person typed: `{ok, url, owner, repo, error}`. https only, no
 * credentials, no local or private host. */
export function parseRepoUrl(text) {
  const t = String(text || "").trim().replace(/\/+$/, "").replace(/\.git$/, "");
  const m = /^https:\/\/([^/?#\s]+)(\/[^?#\s]*)?$/.exec(t);
  if (!m) return { ok: false, error: "Paste the repository's https:// address, like https://github.com/owner/repo." };
  const host = m[1].toLowerCase();
  if (host.indexOf("@") >= 0) return { ok: false, error: "The address has a user name or password in it: leave those out." };
  if (/^(localhost|.*\.local|127\.|10\.|192\.168\.|169\.254\.|172\.(1[6-9]|2\d|3[01])\.|\[|0\.)/.test(host) || /^\d+\.\d+\.\d+\.\d+(:\d+)?$/.test(host))
    return { ok: false, error: "That address is on this machine or a private network: use the public repository." };
  const segs = (m[2] || "").split("/").filter(Boolean);
  if (host === "github.com" && segs.length < 2) return { ok: false, error: "A GitHub address needs the owner and the repository: https://github.com/owner/repo." };
  return { ok: true, url: `https://${host}${segs.length ? "/" + segs.join("/") : ""}`, owner: segs[0] || "", repo: segs[1] || segs[0] || "", error: "" };
}

/** A module name to start from (editable): the repository's name in the registry's alphabet. */
export function suggestModule(repoUrl) {
  const r = parseRepoUrl(repoUrl);
  if (!r.ok) return "";
  let s = String(r.repo).toLowerCase().replace(/[^a-z0-9._-]+/g, "_").replace(/^[^a-z0-9]+/, "");
  if (s.length > 28) s = s.slice(0, 28);
  return s;
}

/** The hint under the module name after "Guess from repository": the guess is only the
 *  repository's name, so say where the real one is. */
export function moduleGuessHint(repoUrl, guess) {
  if (!guess) return "Paste the repository's https:// address first.";
  const where = metadataUrl(repoUrl);
  return `“${clean(guess)}” is only a guess from the repository's name and may be wrong. The module name is the "name" field of the repository's metadata.json${where ? " (" + where + ")" : ""}: copy it from there.`;
}

/** What "Your account" is, for someone who has never used lezreg. */
export const ACCOUNT_HELP = "Your lezreg wallet is the LEZ wallet built into lezreg, the registry's command line: this app asks it to sign. "
  + "No wallet yet? Install lezreg (README, Install), run lezreg wallet account new public and paste the id it prints (Public/<id>) here. "
  + "The account pays the fee, so it needs LEZ on this network.";

/** Whether a module name fits an entry: 1–28 of [a-z0-9._-], starting with a letter or digit. */
export function isModuleName(s) {
  return /^[a-z0-9][a-z0-9._-]{0,27}$/.test(String(s || ""));
}

/** An LNS name as typed ("lns://alice", "lns:alice", "Alice") in its plain form, or "". */
export function lnsNameText(s) {
  const t = String(s || "").trim().toLowerCase().replace(/^lns:(\/\/)?/, "");
  return /^[a-z0-9]([a-z0-9-]{0,30}[a-z0-9])?$/.test(t) ? t : "";
}

/** What `check_claim` says about the name a project would use, for the form:
 * `{state, text, usable}`. `usable` means the plan may name it as the author. */
export function nameStatus(v, name, module) {
  const n = clean(name);
  if (!v) return { state: "unknown", text: "", usable: false };
  const leg = v.leg1_lns || {};
  if (leg.status === "passed") return { state: "publishes", text: `lns://${n} already publishes ${clean(module)} (its app record) ✓`, usable: true };
  const code = leg.check || v.failed_check || "";
  if (code === "lns_not_registered") return { state: "available", text: `lns://${n} is not registered yet. Register it in the Names Wallet, then check again here.`, usable: false };
  if (code === "lns_not_published") return { state: "taken", text: `lns://${n} is registered. Use it only if your wallet holds it: after registering the entry, add its app record (lezreg app record). If someone else holds it, pick another name.`, usable: true };
  if (code === "lns_held_in_trust") {
    const repo = v.trust_claim && v.trust_claim.repo ? clean(v.trust_claim.repo) : "its developer";
    return { state: "held", text: `lns://${n} is held in trust for ${repo}. If that is your repository, the lines below say what the claim still needs; the name is moved to you once the checks pass.`, usable: false };
  }
  if (code === "invalid_lns_name") return { state: "invalid", text: `“${n}” is not a valid LNS name.`, usable: false };
  return { state: "problem", text: checkText(code) || clean(v.reason), usable: false };
}

/** The input for `plan_add` from the form. Never `in_trust`: only the directory account holds
 * names in trust. `lgxPath` is a local .lgx (or unpacked package folder) to read the release from. */
export function addInput(f) {
  const input = { repo: parseRepoUrl(f.repo).url, module: String(f.module || "").trim(), publisher: accountText(f.publisher) };
  const name = lnsNameText(f.lnsName);
  if (f.useName && name) { input.lns_name = name; input.publish_stub = true; }
  // No name: say so. Left out, the module would guess one from the module name and sign it as
  // the author label (app_autofill: an empty lns_name is "none").
  else { input.lns_name = ""; input.publish_stub = false; }
  const program = accountText(f.program);
  if (program) { input.program = program; input.third_party = !f.deployer; if (f.deployer) { delete input.publisher; input.author = accountText(f.publisher); } }
  if (String(f.version || "").trim()) input.version = String(f.version).trim();
  if (String(f.description || "").trim()) input.description = String(f.description).trim();
  if (String(f.lgxPath || "").trim()) input.lgx_paths = [String(f.lgxPath).trim()];
  if (f.allowRemote) input.allow_remote = true;
  return input;
}

/** What is missing before the form can ask for a plan, or "" when it can. */
export function addProblem(f) {
  const r = parseRepoUrl(f.repo);
  if (!r.ok) return r.error;
  if (!isModuleName(String(f.module || "").trim())) return "Type the module name (the `name` in its metadata.json): 1–28 of a–z, 0–9, . _ -";
  if (!accountText(f.publisher)) return "Type your account: the one your lezreg wallet signs with.";
  if (String(f.program || "").trim() && !accountText(f.program)) return "The program id is not an account id.";
  if (f.useName && !lnsNameText(f.lnsName)) return "Type the project's LNS name, or untick “Name it”.";
  return "";
}

/** A plan_add warning in plain words, or "" to leave it out (`named`: the entry carries an LNS name). */
export function planWarningText(w, named) {
  const t = clean(w);
  if (/^metadata\.json does not yet declare/.test(t)) return named ? `Until metadata.json says ${t.replace(/^metadata\.json does not yet declare /, "").replace(/;.*$/, "")}, the entry shows as Listed, not Verified.` : "";
  if (/^No git commit supplied/i.test(t)) return "No git commit given: the entry records none (stored as zeros).";
  if (/^No release yet/i.test(t)) return "No release yet: the entry is marked unreleased until you publish one.";
  return `Note: ${t}`;
}

/** The author label the plan signs ("" for none): read from the plan itself, never from the form. */
export function planAuthorLabel(plan) {
  const v = plan && plan.change && plan.change.summary && plan.change.summary.values;
  if (v && v.author_label !== undefined && v.author_label !== null) return clean(v.author_label);
  if (plan && plan.signed && plan.signed.author_label !== undefined) return clean(plan.signed.author_label);
  return "";
}

/** A plan_add answer for the preview: `main` in plain words (what is added, its cost, its name),
 *  `details` (entry address, derived app ID, descriptor reference) for whoever wants them. */
export function planView(plan) {
  if (!plan) return { main: [], details: [] };
  const main = [];
  const details = [];
  const d = plan.descriptor || {};
  const s = (plan.change && plan.change.summary) || {};
  main.push(plan.is_pure_app
    ? `Adds ${clean(d.module) || "the app"} to the registry as an app with no LEZ program of its own.`
    : `Adds an entry for LEZ program ${clean(plan.program)}.`);
  const cost = costLine(s);
  main.push(cost ? `${cost} Paid by ${s.payer ? clean(s.payer) : "your account"} when you approve; nothing is sent before.` : "The fee is shown on the approval card; nothing is sent before you approve.");
  const label = planAuthorLabel(plan);
  const named = /^lns:/.test(label);
  if (named) {
    main.push(`Publisher: ${label} (the checks prove it once the name vouches for the release).`);
    if (plan.metadata_author_snippet) main.push(`Add to the repository's metadata.json: ${clean(plan.metadata_author_snippet)}`);
  } else {
    main.push("No LNS name: the entry names no publisher and shows as Listed (it can't be verified without one).");
  }
  for (const w of list(plan.warnings)) {
    const t = planWarningText(w, named);
    if (t) main.push(t);
  }
  const up = plan.uploads;
  if (up && (up.descriptor || up.stub)) main.push(`When you approve, the app's details file${up.stub ? " and its stub site go" : " goes"} on Logos Storage first (Basecamp's Storage module), then the entry is signed.`);
  else if (!up) main.push("This approval signs the registry entry only. Basecamp does not upload the descriptor or the stub site to Logos Storage yet: until they are there, apps show the entry's own fields.");
  details.push(`Entry address: ${clean(plan.entry)}`);
  if (plan.is_pure_app) details.push(`Derived app ID (where the registry files an app with no program, from its module name): ${clean(plan.program)}`);
  if (plan.descriptor_ref) details.push(`Descriptor (lezreg-app/1, the app's details file): CID ${clean(plan.descriptor_ref.cid)}, sha256 ${clean(plan.descriptor_ref.sha256)}, ${plan.descriptor_ref.size} bytes`);
  return { main: main, details: details };
}

/** Every line of a plan, plain ones first. */
export function planLines(plan) {
  const v = planView(plan);
  return v.main.concat(v.details);
}

/** A stub preview's one-line summary and its text lines (shown as text, never rendered). */
export function stubSummary(stub) {
  if (!stub) return "";
  const status = stub.status === "held_in_trust" ? "held in trust" : clean(stub.status);
  return `lns://${clean(stub.lns_name)}: ${stub.bytes} bytes, sha256 ${clean(String(stub.sha256 || "").slice(0, 16))}…, ${status}, no scripts`;
}
export function stubLines(stub, max) {
  if (!stub || !stub.html) return [];
  const all = String(stub.html).split("\n").map((l) => clean(l)).filter((l) => l.trim() !== "");
  const n = max || 40;
  return all.length > n ? all.slice(0, n).concat([`… ${all.length - n} more lines`]) : all;
}

/** Lines for a check_claim answer's held-in-trust part. */
export function claimLines(v) {
  const t = v && v.trust_claim;
  if (!t) return [];
  const lines = [`lns://${clean(t.lns_name)} is held in trust by ${clean(t.holder)} for ${clean(t.repo)}.`];
  const c = t.checks || {};
  lines.push(`Trust record ${c.trust_record ? "matches" : "does not match"}; metadata.json ${c.metadata ? "names it" : "does not name it yet"}; release ${c.release ? "ok" : "not ok"}${c.claim_proof === null || c.claim_proof === undefined ? "" : c.claim_proof ? "; claim file ok" : "; claim file not ok"}.`);
  for (const r of list(t.failure_reasons)) lines.push(`Still needed: ${clean(r)}`);
  if (t.claim_ready) {
    lines.push("Ready: the directory account moves the name to you with these steps (it signs them, not you):");
    for (const s of list(t.transfer_steps)) lines.push(`  ${clean(s)}`);
  }
  return lines;
}

/** `check_app`'s input for an entry: its module, LNS name, repository, listed version and the
 *  release files its descriptor names; a downloaded .lgx path checks that file instead. */
export function checkInput(u, lgxPath) {
  if (!u) return null;
  const input = { module: String(u.module || "") };
  // The check is about this entry: the module reads its name, repository and descriptor from
  // the chain and binds the verdict to it.
  if (u.address) input.entry = String(u.address);
  if (u.lnsName) input.lns_name = String(u.lnsName);
  const d = u.descriptor || null;
  const repo = d && d.repo ? d.repo : u.entry && u.entry.source ? u.entry.source.repo : "";
  if (repo) input.repo = String(repo);
  const rel = d && d.release ? d.release : null;
  const version = rel && rel.version ? rel.version : u.version;
  if (version && version !== "unreleased") input.version = String(version);
  const files = list(rel && rel.files).filter((f) => f && f.file && f.module).map((f) => ({ file: String(f.file), module: String(f.module) }));
  if (files.length) input.release_files = files;
  const p = String(lgxPath || "").trim();
  if (p) input.lgx_paths = [p];
  return input;
}

/** What `check_app` read, in one line ("" when it read nothing). */
export function fetchedLine(v) {
  const f = v && v.fetched;
  if (!f) return "";
  if (f.note) return `Not read: ${clean(f.note)}.`;
  const parts = [];
  if (f.metadata && f.metadata !== "not fetched") parts.push(`metadata.json ${clean(f.metadata)}`);
  if (f.release && f.release !== "not fetched") parts.push(`releases: ${clean(f.release)}`);
  if (!parts.length) return "";
  return `Read from GitHub${f.repo ? " (" + clean(f.repo) + ")" : ""}: ${parts.join("; ")}${v.cached ? " (kept from a check a few minutes ago)" : ""}.`;
}

/** What an add put on Logos Storage before it was signed, in words ("" for nothing). */
export function uploadedText(u, lnsName) {
  if (!u) return "";
  const parts = [];
  if (u.descriptor_cid) parts.push(`app descriptor ${clean(u.descriptor_cid)}`);
  if (u.stub_cid) parts.push(`stub site ${clean(u.stub_cid)}`);
  if (!parts.length) return "";
  const name = lnsNameText(lnsName || "");
  return `On Logos Storage: ${parts.join(", ")}.` + (u.stub_cid ? ` Publish the stub at lns://${name || "<name>"} from the Names Wallet (site CID above).` : "");
}

/** The list item `u` with a fresh verdict (after Check now), so its row shows it too. */
export function withVerdict(u, v) {
  if (!u || !v) return u;
  // Verified only when the verdict is about exactly this entry, its module and the descriptor
  // the card shows (C1): an entry updated since the list was read is not the one checked.
  const out = Object.assign({}, u, { verdict: v, isVerified: verdictBoundTo(v, u) });
  if (v.repo_link) out.repoLink = v.repo_link;
  return out;
}

/** The list item `u` with a fresh repository-link result, so its row shows the pill too. */
export function withRepoLink(u, rl) {
  if (!u || !rl) return u;
  return Object.assign({}, u, { repoLink: rl });
}

/** "github.com/owner/repo" from an https repository URL, cleaned for display. */
export function repoSlug(url) {
  const s = String(url === undefined || url === null ? "" : url).trim().replace(/^https?:\/\//i, "").replace(/\/+$/, "").replace(/\.git$/i, "");
  return clean(s);
}

/** The "Repository" row in the detail pane for a `repo_link` result: `{show, text, tone}`. */
export function repoLinkRow(rl) {
  if (!rl || !rl.status || rl.status === "app") return { show: false, text: "", tone: "dim" };
  const slug = rl.repo ? repoSlug(rl.repo) : "";
  const rawRef = rl.ref ? String(rl.ref) : "";
  const ref = rawRef ? clean(rawRef.length > 12 ? rawRef.slice(0, 12) : rawRef) : "";
  const path = rl.path ? clean(rl.path) : "lezreg.toml";
  if (rl.status === "linked") {
    return { show: true, text: `Linked ✓ ${slug} (${path} at ${ref})`, tone: "good" };
  }
  if (rl.status === "off") {
    return { show: true, text: "Off (repository reads are turned off in Settings)", tone: "dim" };
  }
  if (rl.status === "other-author") {
    const where = slug ? ` (${slug}${rl.named ? ": " + shortId(clean(rl.named)) : ""})` : "";
    return { show: true, text: `Community entry: the repository names another author${where}`, tone: "dim" };
  }
  if (rl.status === "other-program") {
    const where = slug ? `${slug}'s ${path}` : `the repository's ${path}`;
    return { show: true, text: `Not linked: ${where} names another program${rl.named ? " (" + shortId(clean(rl.named)) + ")" : ""}`, tone: "warn" };
  }
  if (rl.status === "no-author") {
    const where = slug ? `${slug}'s ${path}` : `the repository's ${path}`;
    return { show: true, text: `Not linked: ${where} has no [deploy] author`, tone: "warn" };
  }
  if (rl.status === "no-file") {
    return { show: true, text: "Not linked: no lezreg.toml in the repository", tone: "warn" };
  }
  return { show: true, text: `Not linked: ${rl.reason ? clean(rl.reason) : "could not check the repository"}`, tone: "dim" };
}

/** Turns an `inspect_repo` reply into fields and a plain status line for the + Add form. */
export function repoFillResult(resp) {
  if (!resp || resp.status === "off") {
    return { off: true, statusText: "Off: repository reads are turned off in Settings.", module: "", version: "", description: "", program: "", lnsName: "", projectFound: false, projectPath: "", projectAuthor: "" };
  }
  const m = resp.metadata || null;
  const p = resp.project || null;
  const found = [];
  if (p) found.push(clean(p.path || "lezreg.toml"));
  if (m) found.push("metadata.json");
  let statusText = found.length ? `Filled from ${found.join(" and ")}.` : "No lezreg.toml or metadata.json found on the default branch.";
  const notes = [];
  if (resp.project_note) notes.push(`lezreg.toml: ${clean(resp.project_note)}`);
  if (resp.metadata_note) notes.push(`metadata.json: ${clean(resp.metadata_note)}`);
  if (notes.length) statusText += ` (${notes.join("; ")})`;
  return {
    off: false,
    statusText: statusText,
    module: clean((p && p.name) || (m && m.name) || ""),
    version: clean((p && p.version) || (m && m.version) || ""),
    description: clean((p && p.description) || (m && m.description) || ""),
    program: clean((p && p.program) || ""),
    lnsName: clean((m && m.lns_name) || ""),
    projectFound: !!p,
    projectPath: p ? clean(p.path || "lezreg.toml") : "",
    projectAuthor: p && p.author ? accountText(p.author) : "",
    projectAuthorRaw: p && p.author_raw ? clean(p.author_raw) : "",
  };
}

/** Note under the + Add form telling the author what to commit in `lezreg.toml` so their
 *  program entry shows as Linked instead of Not linked. */
export function repoLinkNote(fill, myAccount, programId) {
  if (!fill || fill.off) return { show: false, linked: false, text: "", copyText: "" };
  const hasProgram = !!accountText(programId) || fill.projectFound;
  if (!hasProgram) return { show: false, linked: false, text: "", copyText: "" };
  const acct = accountText(myAccount);
  const line = acct ? `author = "Public/${acct}"` : 'author = "Public/<your account>"';
  const file = fill.projectPath || "lezreg.toml";
  if (fill.projectFound) {
    if (acct && fill.projectAuthor === acct) {
      return { show: true, linked: true, text: `Linked: ${file} names your account under [deploy] author.`, copyText: "" };
    }
    if (!fill.projectAuthor && !fill.projectAuthorRaw) {
      return {
        show: true,
        linked: false,
        text: `This repository's ${file} has no [deploy] author, so the entry will show Not linked. Add ${line} under [deploy] and commit it.`,
        copyText: line,
      };
    }
    const other = fill.projectAuthor ? shortId(fill.projectAuthor) : clean(fill.projectAuthorRaw);
    return {
      show: true,
      linked: false,
      text: `This repository's ${file} names another author (${other}), so the entry will show Not linked. To link it to your account, put ${line} under [deploy] and commit it.`,
      copyText: line,
    };
  }
  return {
    show: true,
    linked: false,
    text: `This repository has no lezreg.toml, so the entry will show Not linked. Add a lezreg.toml with ${line} under [deploy] and commit it.`,
    copyText: line,
  };
}
