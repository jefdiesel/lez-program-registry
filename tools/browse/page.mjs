#!/usr/bin/env node
// tools/browse/page.mjs: one small, self-contained web page per registry entry, made to be published
// as an LNS site and served over https by the LNS gateway (https://<label>.lnsweb.online).
//
// The gateway serves pages with CSP "default-src 'none'; style-src 'unsafe-inline'; img-src 'none';
// script-src 'none'; sandbox", so a page has no script, no external file and no <img>: one inline
// <style>, and the entry's fingerprint as inline <svg>. Each page:
//   - is deterministic: the same entry gives the same bytes (no build time, no random ids), so a
//     page only changes, and only costs a write, when its entry does;
//   - uses only text from the snapshot (never a README), every field escaped and cut to length;
//   - stays well under 10 KB.
//
//   node tools/browse/page.mjs <snapshot.json> <outdir>
//
// writes <outdir>/<label>/index.html per entry, and <outdir>/manifest.json (label, entry address,
// sha256 and size of each page, sorted by label). Nothing is published.
import { readFileSync, writeFileSync, mkdirSync, rmSync, existsSync } from "node:fs";
import { join } from "node:path";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { esc, safeUrl, glyph, quiet, quietText, isB58, isName } from "./build.mjs";

export const REGISTRY = "https://registry.nameswallet.app";
export const INSTALL = "https://nameswallet.app/apps/#install";

/**
 * Longest page label. LNS names are at most 32 bytes (logos-names core MAX_NAME_LEN, and the
 * gateway's name check), so a label never goes past that.
 */
export const MAX_LABEL = 32;
/** A valid label: a-z, 0-9 and single '-' between them, 1 to MAX_LABEL characters. */
export const LABEL_RE = /^(?=.{1,32}$)[a-z0-9]+(?:-[a-z0-9]+)*$/;
export const isLabel = (s) => typeof s === "string" && LABEL_RE.test(s);
/** A registered LNS name (logos-names validate_name): like a label, but '--' inside is allowed. */
export const isLnsName = (s) => typeof s === "string" && /^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$/.test(s);

const sha256 = (s) => createHash("sha256").update(s).digest("hex");
const ELLIPSIS = "…";

/**
 * Text for the page: whitespace collapsed, HTML-escaped, and cut to at most `chars` characters and
 * `bytes` bytes of escaped UTF-8 (a word boundary when there is one, then an ellipsis). Cut before
 * the end of an escape is impossible: it counts and cuts whole characters.
 */
export function fit(s, chars, bytes = chars * 3) {
  const cps = Array.from(String(s ?? "").replace(/\s+/g, " ").trim());
  const parts = cps.map(esc);
  const total = parts.reduce((n, p) => n + Buffer.byteLength(p), 0);
  if (cps.length <= chars && total <= bytes) return parts.join("");
  let out = "";
  let n = 0;
  let b = 0;
  for (const p of parts) {
    const pb = Buffer.byteLength(p);
    if (n + 1 > chars - 1 || b + pb > bytes - 3) break;
    out += p;
    n += 1;
    b += pb;
  }
  const sp = out.lastIndexOf(" ");
  if (sp > out.length * 0.6) out = out.slice(0, sp);
  return out.replace(/[ .,:!?-]+$/, "") + ELLIPSIS;
}

/** A label piece from free text: accents dropped, lower case, runs of anything else as one '-'. */
export function slug(s) {
  return String(s ?? "")
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}
const trimTo = (s, n) => s.slice(0, n).replace(/-+$/, "");

/**
 * The page label of each entry (an array, in the order given), each a valid LNS label:
 *   1. the entry's LNS name, when no other entry uses it (a retired entry gives way to a live one
 *      with the same name, so a claimed listing doesn't take the name from its new owner);
 *   2. else the app title as a slug, else the entry name ('_' becomes '-');
 *   3. two entries with the same label: each one that doesn't own it as its LNS name gets '-' and
 *      the first 4 characters of its entry address, lower case (8, 12, 16 if those clash too).
 * Labels depend only on the set of entries, never on their order.
 */
export function pageLabels(entries) {
  const list = entries.map((e) => e ?? {});
  const live = (e) => !(Array.isArray(e.tags) && e.tags.includes("delisted"));
  const count = (pick) => {
    const m = new Map();
    for (const e of list) if (pick(e)) m.set(e.lns, (m.get(e.lns) ?? 0) + 1);
    return m;
  };
  const all = count((e) => isLabel(e.lns));
  const liveCount = count((e) => isLabel(e.lns) && live(e));
  const owns = list.map((e) => isLabel(e.lns) && (live(e) ? liveCount.get(e.lns) === 1 : all.get(e.lns) === 1));
  const base = list.map((e, i) => (owns[i] ? e.lns : trimTo(slug(e.app?.title), MAX_LABEL) || trimTo(slug(e.name), MAX_LABEL) || "entry"));
  const tag = list.map((e) => String(e.address ?? "").toLowerCase().replace(/[^a-z0-9]/g, "") || sha256(JSON.stringify(e)));
  const label = base.slice();
  const groups = () => {
    const m = new Map();
    label.forEach((l, i) => m.set(l, [...(m.get(l) ?? []), i]));
    return [...m.values()].filter((g) => g.length > 1);
  };
  for (const k of [4, 8, 12, 16]) {
    const clashes = groups();
    if (!clashes.length) return label;
    for (const g of clashes) for (const i of g) if (!(owns[i] && label[i] === list[i].lns)) label[i] = `${trimTo(base[i], MAX_LABEL - 1 - k)}-${tag[i].slice(0, k)}`;
  }
  // Only entries with the same address are left: number them by content, which doesn't depend on order.
  for (const g of groups()) {
    const keep = g.filter((i) => owns[i] && label[i] === list[i].lns);
    const rest = g.filter((i) => !keep.includes(i)).sort((a, b) => (JSON.stringify(list[a]) < JSON.stringify(list[b]) ? -1 : 1));
    rest.forEach((i, n) => (label[i] = `${trimTo(label[i], MAX_LABEL - 4)}-n${n + 1}`));
  }
  if (groups().length) throw new Error("page labels are not unique");
  return label;
}

const day = (ms) => {
  const n = Number(ms);
  if (!Number.isFinite(n) || n <= 0) return "";
  try {
    return new Date(n).toISOString().slice(0, 10);
  } catch {
    return "";
  }
};
const code = (s, max = 64) => `<code>${fit(s, max)}</code>`;
/** An https repository URL for a link (same check as the browse site), or null. */
const repoOf = (e) => {
  for (const u of [e.app?.repo, e.repoLink?.repo, e.source?.repo]) {
    const s = safeUrl(u);
    if (s && s.length <= 200) return s;
  }
  return null;
};

const CSS = `html{color-scheme:light dark;--bg:#f4f2ec;--card:#fffefb;--ink:#1b1a17;--dim:#5f5b53;--line:#d6d1c4;--acc:#b4481c;--warn:#6b4e0a;--wbg:#f2e7c9;--g0:#e8662f;--g1:#b4481c;--g2:#b9861a;--g3:#1b1a17;--g4:#7a4b2a;--g5:#c2566b;background:var(--bg);color:var(--ink);font:16px/1.55 "Avenir Next","Helvetica Neue",Helvetica,Arial,sans-serif;-webkit-text-size-adjust:100%}
@media (prefers-color-scheme:dark){html{--bg:#11110f;--card:#1c1b18;--ink:#edeae2;--dim:#a29d91;--line:#3a3832;--acc:#f0794a;--warn:#e2c27a;--wbg:#2c2617;--g0:#f0794a;--g1:#e0754a;--g2:#d9a640;--g3:#edeae2;--g4:#c99a6e;--g5:#e07c8f}}
body{margin:0;background:var(--bg);color:var(--ink)}
main,footer{max-width:40rem;margin:0 auto;padding:24px 16px}
.top{display:flex;gap:14px;align-items:center}.top>div{min-width:0}
.glyph{flex:none;color:var(--g0);fill:currentColor}.glyph-bg{fill-opacity:.14}.g1{color:var(--g1)}.g2{color:var(--g2)}.g3{color:var(--g3)}.g4{color:var(--g4)}.g5{color:var(--g5)}
.kind{margin:0 0 2px;color:var(--dim);font-size:.875rem}
h1{margin:0;font-size:1.75rem;line-height:1.2;overflow-wrap:anywhere}
.ver{color:var(--dim);font-weight:400;font-size:.6em}
h2{font-size:1.0625rem;margin:28px 0 8px}
p{overflow-wrap:anywhere}
a{color:var(--ink);text-decoration-color:var(--acc);text-underline-offset:3px;overflow-wrap:anywhere}
a:focus-visible{outline:3px solid var(--acc);outline-offset:2px}
.flags{list-style:none;padding:0;margin:16px 0 0}.flags li{display:inline-block;margin:0 6px 6px 0;padding:2px 10px;border-radius:999px;background:var(--wbg);color:var(--warn);font-size:.875rem;font-weight:600}
.links{padding-left:1.2em}.links li{margin:6px 0}
dl{margin:0;font-size:.875rem}dt{color:var(--dim);margin-top:10px}dd{margin:2px 0 0}
code{font-family:ui-monospace,"SF Mono",Menlo,Consolas,monospace;font-size:.8125rem;overflow-wrap:anywhere;word-break:break-all;background:var(--card);color:var(--ink)}
footer{border-top:1px solid var(--line);color:var(--dim);font-size:.875rem}`;

/** What the entry is, in one line: an app or a program, and who wrote the entry. */
function kindLine(e) {
  const what = e.isApp || e.app ? "Basecamp app" : "LEZ program";
  const who = e.kind === "deployer" ? "registered by its deployer" : e.inTrust ? "listed in trust for its developer" : "community listing";
  return `${what} · ${who}`;
}

/** The entry's warnings, as short badges (same states as the browse site). */
function flags(e) {
  const f = [];
  if (e.tags.includes("delisted")) f.push("Retired by its author");
  else if (quiet(e)) f.push(esc(quietText(e)));
  if (e.freshness === "stale") f.push("Stale: the program runs other code than registered");
  if (e.freshness === "no-program") f.push("No program deployed");
  if (e.tags.includes("unreleased")) f.push("Unreleased");
  if (e.frozen === true) f.push("Frozen");
  return f.length ? `<ul class="flags">${f.map((x) => `<li>${x}</li>`).join("")}</ul>\n` : "";
}

/**
 * The page for one snapshot entry. `opts.registry` (the browse site) and `opts.install` (the
 * Basecamp install page) default to the public ones. Only the entry's own fields are read, so a
 * page never changes when another entry or the snapshot's time does.
 */
export function pageHtml(entry, opts = {}) {
  const e = { ...(entry ?? {}), tags: Array.isArray(entry?.tags) ? entry.tags.map(String) : [] };
  if (e.app !== null && typeof e.app !== "object") e.app = null;
  const registry = opts.registry ?? REGISTRY;
  const install = opts.install ?? INSTALL;
  const isApp = !!(e.isApp || e.app);
  const t = fit(e.app?.title || e.name || "Unnamed entry", 80, 240);
  const ver = fit(e.version, 24, 72);
  const lns = isLnsName(e.lns) ? e.lns : null;
  const desc = fit(e.description || e.app?.note || "", 480, 1440);
  const label = String(e.authorLabel ?? "").trim();
  const dev = e.app?.developer ? fit(e.app.developer, 48, 144) : "";
  const byLabel = label && label !== `lns:${lns}` ? fit(label, 64, 192) : "";
  const by = [dev || byLabel ? `By ${dev || byLabel}` : "", lns ? `LNS name lns:${lns}` : ""].filter(Boolean).join(" · ");
  const repo = repoOf(e);
  const addrOk = isB58(e.address);
  const links = [
    addrOk ? `<li><a href="${esc(`${registry}/e/${e.address}/`)}" rel="nofollow noopener">${t} in the LEZ Program Registry</a></li>` : "",
    repo ? `<li><a href="${esc(repo)}" rel="nofollow noopener">Source code: ${fit(repo.replace(/^https:\/\//, "").replace(/\/+$/, ""), 120)}</a></li>` : "",
    isApp ? `<li><a href="${esc(install)}" rel="nofollow noopener">Install ${t} in Basecamp</a></li>` : "",
    lns ? `<li><a href="lns://${lns}" rel="nofollow noopener">Open lns://${lns} in the Names Browser</a></li>` : "",
  ].filter(Boolean);
  const idl = e.idlRef && /^[0-9a-f]{64}$/.test(String(e.idlRef.sha256 ?? "")) ? `<code>sha256 ${e.idlRef.sha256}</code>${Number.isSafeInteger(e.idlRef.size) && e.idlRef.size > 0 ? `, ${e.idlRef.size} bytes` : ""}` : "";
  const reg = day(e.registeredAt);
  const upd = Number(e.revision) > 1 ? day(e.updatedAt) : "";
  const details = [
    e.name ? ["Name", code(e.name, 48)] : null,
    e.program ? [e.isApp ? "App id (no program of its own)" : "Program id", code(e.program)] : null,
    e.address ? ["Entry address", code(e.address)] : null,
    e.author ? ["Author account", code(e.author)] : null,
    idl ? ["IDL", idl] : null,
    reg ? ["Registered", `${reg}${upd && upd !== reg ? `, updated ${upd}` : ""}`] : null,
  ].filter(Boolean);
  const mark = glyph(String(e.address ?? ""), 56, `Fingerprint pattern of entry ${String(e.address ?? "").slice(0, 6)}`.trim());
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex">
<meta name="referrer" content="no-referrer">
<title>${t} · LEZ Program Registry</title>
<style>
${CSS}
</style>
</head>
<body>
<main>
<div class="top">${mark}<div><p class="kind">${kindLine(e)}</p>
<h1>${t}${ver ? ` <span class="ver">${ver}</span>` : ""}</h1></div></div>
${flags(e)}${desc ? `<p>${desc}</p>\n` : ""}${by ? `<p>${by}</p>\n` : ""}${links.length ? `<h2>Links</h2>\n<ul class="links">\n${links.join("\n")}\n</ul>\n` : ""}${details.length ? `<h2>Details</h2>\n<dl>${details.map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join("")}</dl>\n` : ""}</main>
<footer><p>Listed in the LEZ Program Registry. <a href="${esc(`${registry}/register/`)}" rel="nofollow noopener">List your own program</a></p></footer>
</body>
</html>
`;
}

/**
 * Writes one page per entry (entries the browse site would skip, with a bad address or name, get
 * none) and a manifest, sorted by label. Directories listed in an earlier manifest are removed
 * first, so a renamed label leaves no old page behind. Returns the manifest.
 */
export function writePages(snapshot, outDir, opts = {}) {
  const entries = (snapshot?.entries ?? []).filter((e) => isB58(e?.address) && isName(e?.name));
  const labels = pageLabels(entries);
  const manifestPath = join(outDir, "manifest.json");
  if (existsSync(manifestPath)) {
    let old = [];
    try {
      old = JSON.parse(readFileSync(manifestPath, "utf8")).pages ?? [];
    } catch {
      old = [];
    }
    for (const p of old) if (isLabel(p?.label)) rmSync(join(outDir, p.label), { recursive: true, force: true });
  }
  const pages = entries.map((e, i) => {
    const html = pageHtml(e, opts);
    mkdirSync(join(outDir, labels[i]), { recursive: true });
    writeFileSync(join(outDir, labels[i], "index.html"), html);
    return { label: labels[i], address: e.address, sha256: sha256(html), bytes: Buffer.byteLength(html) };
  });
  pages.sort((a, b) => (a.label < b.label ? -1 : a.label > b.label ? 1 : 0));
  const manifest = { format: "lezreg-pages/1", pages };
  writeFileSync(manifestPath, JSON.stringify(manifest, null, 1) + "\n");
  return manifest;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const [inPath, outDir] = process.argv.slice(2);
  if (!inPath || !outDir) {
    console.error("usage: node tools/browse/page.mjs <snapshot.json> <outdir>");
    process.exit(2);
  }
  const m = writePages(JSON.parse(readFileSync(inPath, "utf8")), outDir);
  const sizes = m.pages.map((p) => p.bytes);
  console.log(`${m.pages.length} pages -> ${outDir} (${Math.min(...sizes)}-${Math.max(...sizes)} bytes)`);
}
