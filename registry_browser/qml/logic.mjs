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

/** A value a change writes, as one line of text. */
function valueText(key, v) {
  if (v === null || v === undefined) return "";
  if (key === "idl" || key === "archive") return `CID ${clean(v.cid)}, sha256 ${clean(v.sha256)}, ${v.size} bytes${v.peer_hint ? `, peer ${clean(v.peer_hint)}` : ""}`;
  if (key === "source") return `${clean(v.repo) || "(no repo)"} @ ${clean(v.commit)} in ${clean(v.docker_root)}${v.archive ? `; archive ${valueText("archive", v.archive)}` : ""}`;
  if (key === "build") return `binary ${clean(v.binary)} from ${clean(v.manifest_path)}; builder image ${clean(v.image_digest)} (${clean(v.image_tag)}), risc0-build ${clean(v.risc0_build)}, rust ${clean(v.host_risc0_rust)}, Cargo.lock ${clean(v.lock_sha256)}${list(v.features).length ? `, features ${list(v.features).map(clean).join(" ")}` : ""}${list(v.docker_env).length ? `, build environment ${list(v.docker_env).map((e) => `${clean(e.key)}=${clean(e.value)}`).join(" ")}` : ", no build environment"}`;
  if (Array.isArray(v) || (typeof v === "object" && typeof v.length === "number")) return list(v).map(clean).join(", ") || "(none)";
  if (typeof v === "object") return clean(JSON.stringify(v));
  return clean(v) === "" ? "(empty)" : clean(v);
}

const VALUE_ORDER = ["name", "version", "description", "tags", "author_label", "author", "new_author", "program", "image_id", "idl", "source", "build", "revision", "frozen"];

/** Lines for the confirm sheet of a prepared change: everything that will be signed, from the
 * module's own decoding of it (summary.values), with full ids. */
export function changeLines(change) {
  if (!change) return [];
  const s = change.summary || {};
  // What matters most comes first, before any long value: where it spends, whether it can be
  // undone, what it can cost, who pays and signs.
  const lines = [`${clean(change.what)} of entry ${clean(change.entry)}`];
  lines.push(s.spends_real_funds ? `This spends real funds on ${clean(change.sequencer)}` : `Sent to ${clean(change.sequencer)}`);
  if (s.irreversible) lines.push("This can't be undone: a frozen entry never changes again.");
  if (s.max_gas) lines.push(`At most ${s.max_gas} gas${s.max_fee ? `, at most ${clean(s.max_fee)} in fees` : ""}`);
  lines.push(s.payer ? `Fee paid by ${clean(s.payer)}` : "Fee paid by the first signer");
  lines.push(`Signed by ${list(change.signers).map(clean).join(" and ")} with your lezreg wallet`);
  if (s.current) lines.push(`Now: ${clean(s.current.name)} v${clean(s.current.version)} (${clean(s.current.kind)}, revision ${s.current.revision}), author ${clean(s.current.author)}`);
  else if (/^Register/.test(change.what || "")) lines.push("Now: no entry (this creates it)");
  const values = s.values || {};
  for (const k of VALUE_ORDER.concat(Object.keys(values).filter((k) => !VALUE_ORDER.includes(k))))
    if (k in values && k !== "frozen") lines.push(`${k.replace(/_/g, " ")}: ${valueText(k, values[k])}`);
  return lines;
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
    isVerified: !!it.is_verified,
    isDelisted: !!it.is_delisted,
    frozen: !!(e && e.frozen),
    descriptor: desc,
    verdict: it.verdict || null,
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
    out.push({ text: b.text, tone: b.tone });
  }
  if (u.hasProgram) {
    const k = kindBadge(u.kind);
    out.push({ text: k.text, tone: k.proven ? "good" : "warn" });
    if (u.programStatus === "fresh") out.push({ text: "Fresh", tone: "good" });
    else if (u.programStatus === "stale") out.push({ text: "Stale", tone: "warn" });
    else if (u.programStatus === "no-program") out.push({ text: "No program", tone: "warn" });
  }
  if (u.frozen) out.push({ text: "frozen", tone: "dim" });
  if (u.alternatives.length) out.push({ text: `+${u.alternatives.length} listing${u.alternatives.length === 1 ? "" : "s"}`, tone: "dim" });
  if (u.sameModule > 0) out.push({ text: `${u.sameModule} other listing${u.sameModule === 1 ? "" : "s"} of ${clean(u.module)}`, tone: "warn" });
  if (hasConfusableTitle(u.title)) out.push({ text: "look-alike letters in its title", tone: "warn" });
  return out;
}

/** The row's second line: lns://name · program id (or "app") · #seq. */
export function rowSubtitle(u) {
  const parts = [];
  if (u.lnsName) parts.push(`lns://${clean(u.lnsName)}`);
  parts.push(u.isPureApp ? "app (no program)" : `program ${shortId(u.program)}`);
  if (u.seq !== "") parts.push(`#${clean(u.seq)}`);
  return parts.join("  ·  ");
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
  else input.publish_stub = false;
  const program = accountText(f.program);
  if (program) { input.program = program; input.third_party = !f.deployer; if (f.deployer) { delete input.publisher; input.author = accountText(f.publisher); } }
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

/** Lines for a plan_add answer, above the confirm sheet's own lines. */
export function planLines(plan) {
  if (!plan) return [];
  const lines = [];
  const d = plan.descriptor || {};
  lines.push(plan.is_pure_app
    ? `An app with no program of its own: entry ${clean(plan.entry)} for ${clean(d.module)}, at its derived app ID ${clean(plan.program)}`
    : `An entry for program ${clean(plan.program)}: ${clean(plan.entry)}`);
  if (plan.descriptor_ref) lines.push(`Descriptor (lezreg-app/1): CID ${clean(plan.descriptor_ref.cid)}, sha256 ${clean(plan.descriptor_ref.sha256)}, ${plan.descriptor_ref.size} bytes`);
  lines.push("This approval signs the registry entry only. Basecamp does not upload the descriptor or the stub site to Logos Storage yet: until they are there, apps show the entry's own fields.");
  if (plan.metadata_author_snippet) lines.push(`Add to the repository's metadata.json: ${clean(plan.metadata_author_snippet)}`);
  for (const w of list(plan.warnings)) lines.push(`Note: ${clean(w)}`);
  return lines;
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
  return out;
}
