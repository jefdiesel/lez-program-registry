#!/usr/bin/env node
// tools/browse/build.mjs: turns a snapshot.json (snapshot.mjs) into a static site: one index with
// search, one page per entry (/e/<entry address>/) and per name (/p/<name>/), plus the snapshot
// itself. Every string from the chain is untrusted: it is HTML-escaped, links are only https URLs
// that pass a strict check, and no page has inline script (CSP script-src 'self').
//
//   node tools/browse/build.mjs --in snapshot.json --out site/ [--live https://nameswallet.app/apps/]
import { readFileSync, writeFileSync, mkdirSync, rmSync, copyFileSync, readdirSync } from "node:fs";
import { join, dirname } from "node:path";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { pageHtml, isLnsName } from "./page.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (k, d = null) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const IN = opt("--in", "snapshot.json");
const OUT = opt("--out", "site");
const LIVE = opt("--live", "https://nameswallet.app/apps/");
const DEVS = opt("--devs", null);
const CLAIM_FORM = "https://github.com/jefdiesel/lez-program-registry/issues/new?template=claim-app.yml";

/**
 * HTML-escapes text for a page or an attribute. Bidi and other invisible controls are shown as
 * escapes too, so a name can't pretend to be another or reorder the text around it.
 */
export const esc = (s) =>
  String(s ?? "")
    .replace(/[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g, (c) => `\\u{${c.codePointAt(0).toString(16)}}`)
    .replace(/[&<>"'`]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;", "`": "&#96;" })[c]);
export const shown = esc;

/** An https URL without credentials, port, or odd characters; else null. */
export function safeUrl(u) {
  const s = String(u ?? "").trim();
  if (!/^https:\/\/[a-z0-9.-]+\.[a-z]{2,}(\/[A-Za-z0-9._~\/-]*)?$/i.test(s)) return null;
  if (/^https:\/\/(localhost|[0-9.]+)(\/|$)/i.test(s)) return null;
  return s;
}

const A = (href, text) => {
  const u = safeUrl(href);
  return u ? `<a href="${esc(u)}" rel="nofollow noopener">${text}</a>` : text;
};
const repoText = (u) => shown(String(u ?? "").replace(/^https:\/\//, "").replace(/\/+$/, ""));
const short = (id) => (id && id.length > 14 ? `${esc(id.slice(0, 6))}…${esc(id.slice(-4))}` : esc(id));
const day = (ms) => (ms ? new Date(ms).toISOString().slice(0, 10) : "");
const time = (ms) => (ms ? new Date(ms).toISOString().replace("T", " ").slice(0, 16) + " UTC" : "");
export const isB58 = (s) => /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(String(s ?? ""));
export const isName = (s) => /^[a-z0-9][a-z0-9._-]{0,31}$/.test(String(s ?? ""));
const isZero = (h) => /^0*$/.test(String(h ?? ""));

/** Left out of the default lists: the repository hasn't changed in 90 days, or is archived or gone. */
export const quiet = (e) => ["quiet", "archived", "gone"].includes(e.activity?.state);
const monthYear = (d) => {
  const t = Date.parse(d ?? "");
  return Number.isFinite(t) ? new Date(t).toLocaleDateString("en-US", { month: "short", year: "numeric", timeZone: "UTC" }) : "";
};
export const quietText = (e) =>
  e.activity?.state === "gone" ? "Repository gone" : e.activity?.state === "archived" ? "Repository archived" : `Not updated since ${monthYear(e.activity?.pushedAt)}`;

function badges(e) {
  const b = [];
  if (e.isApp) b.push(["app", "App"]);
  else b.push(["prog", "Program"]);
  if (e.kind === "deployer") b.push(["ok", "Deployer entry"]);
  else if (e.inTrust) b.push(["trust", "Held in trust"]);
  else b.push(["plain", "Community entry"]);
  if (e.repoLink?.status === "linked") b.push(["ok", "Repo linked"]);
  if (e.freshness === "stale") b.push(["warn", "Stale: runs other code"]);
  if (e.freshness === "no-program") b.push(["warn", "No program deployed"]);
  if (e.frozen) b.push(["plain", "Frozen"]);
  if (e.tags.includes("unreleased")) b.push(["plain", "Unreleased"]);
  if (quiet(e)) b.push(["warn", quietText(e)]);
  return b.map(([c, t]) => `<span class="b b-${c}">${t}</span>`).join(" ");
}

function filters(e) {
  const f = [e.isApp ? "app" : "program"];
  if (e.inTrust) f.push("trust");
  if (e.repoLink?.status === "linked") f.push("linked");
  if (e.kind === "deployer") f.push("deployer");
  if (quiet(e)) f.push("quiet");
  return f.join(" ");
}

const title = (e) => shown(e.app?.title || e.name);

/**
 * The entry's fingerprint: a 5x5 mirrored pattern drawn from the sha256 of its on-chain address,
 * in one of six warm colours (CSS classes g0-g5). The same entry always looks the same, and two
 * entries with the same name but different addresses (different signers) look different.
 * Decorative (hidden from screen readers) unless `label` is given: then it is role="img" with that name.
 */
export function glyph(seed, size = 48, label = null) {
  const h = createHash("sha256").update(String(seed)).digest();
  const on = (x, y) => (h[1 + y * 3 + x] & 1) !== 0;
  const cells = [];
  for (let y = 0; y < 5; y++)
    for (let x = 0; x < 3; x++)
      if (on(x, y) || (x === 2 && y === 2)) for (const cx of x === 2 ? [2] : [x, 4 - x]) cells.push(`<rect x="${4 + cx * 8}" y="${4 + y * 8}" width="8" height="8" rx="1.5"/>`);
  return `<svg class="glyph g${h[0] % 6}" width="${size}" height="${size}" viewBox="0 0 48 48" ${label ? `role="img" aria-label="${esc(label)}"` : `aria-hidden="true" focusable="false"`}><rect class="glyph-bg" width="48" height="48" rx="12"/>${cells.join("")}</svg>`;
}

function page({ title: t, body, depth, canonical = "", description = "", script = "browse.js", noindex = false }) {
  const up = depth ? "../".repeat(depth) : "./";
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${t}</title>
${description ? `<meta name="description" content="${description}">` : ""}
${canonical ? `<link rel="canonical" href="${esc(canonical)}">` : ""}
${noindex ? `<meta name="robots" content="noindex">` : ""}
<link rel="stylesheet" href="${up}assets/browse.css">
<script type="module" src="${up}assets/${esc(script)}"></script>
</head>
<body>
<header class="top"><div class="wrap top-in"><a class="home" href="${up}"><span class="home-mark" aria-hidden="true"></span>LEZ Program Registry</a><nav><a href="${up}#apps">Apps</a> <a href="${up}#programs">Programs</a> <a href="${up}about/">About</a> <a class="btn btn-go" href="${up}register/">Register your app</a></nav></div></header>
<main class="wrap">
${body}
</main>
</body>
</html>
`;
}

function snapLine(s) {
  return `Copied from the chain at ${esc(time(Date.parse(s.takenAt)))} (block ${esc(s.lastBlock)}), re-checked every 15 minutes. The chain is the source: Basecamp and <code>lezreg</code> read it live.`;
}

/** Search text: lower case, with _ - . / : as spaces, so "e-wallet" finds e_wallet_ui. */
const searchText = (parts) => parts.filter(Boolean).join(" ").toLowerCase().replace(/[_\-./:]+/g, " ").replace(/\s+/g, " ").trim();
/** A repository as owner and name only (no https, no github.com). */
const repoWords = (u) => String(u || "").replace(/^https?:\/\/(www\.)?github\.com\//, "").replace(/^https?:\/\//, "");
// data-qa: the names (module, title, LNS name), weighed highest. data-q: everything else worth
// searching. Left out: the trust holder text ("the Names Wallet apps directory", on every listing
// held in trust, so "wallet" would match them all) and the tags every app has.
const dataAttrs = (e) => {
  const inTrust = e.tags.includes("in-trust");
  const tags = e.tags.filter((t) => t !== "app" && t !== "in-trust");
  const qa = searchText([e.name, e.app?.title, e.lns]);
  const q = searchText([e.description, e.app?.developer, e.app?.note, inTrust ? "" : e.authorLabel, tags.join(" "), repoWords(e.source.repo)]);
  return `${quiet(e) ? "hidden " : ""}data-f="${esc(filters(e))}" data-qa="${esc(qa)}" data-q="${esc(q)}" data-id="${esc(String(e.program || "").toLowerCase())}"`;
};

/** A program (or any entry) as a list row: fingerprint, name, checks, one-line description. */
function row(e) {
  return `<li class="row prow" ${dataAttrs(e)}>
${glyph(e.address, 40)}
<div class="prow-main">
<p class="prow-head"><a class="row-name stretch" href="e/${esc(e.address)}/">${title(e)}</a> <span class="ver">${shown(e.version)}</span></p>
<p class="row-desc">${shown(e.description || e.app?.note || "")}</p>
</div>
<div class="prow-side"><div class="row-badges">${badges(e)}</div><p class="row-meta">${e.source.repo ? repoText(e.source.repo) : ""}</p></div>
</li>`;
}

/** An app as a tile: the whole tile opens its page. */
function tile(e) {
  return `<li class="row tile" ${dataAttrs(e)}>
<div class="tile-top">${glyph(e.address, 52)}<p class="tile-head"><a class="row-name stretch" href="e/${esc(e.address)}/">${title(e)}</a><span class="ver">${shown(e.version)}</span></p></div>
<p class="tile-desc">${shown(e.description || e.app?.note || "")}</p>
<div class="tile-foot"><div class="row-badges">${badges(e)}</div>${e.app?.developer ? `<p class="row-meta">by ${shown(e.app.developer)}</p>` : ""}</div>
</li>`;
}

function index(s) {
  const entries = s.entries.filter((e) => !e.tags.includes("delisted")).sort((a, b) => b.registeredAt - a.registeredAt);
  const apps = entries.filter((e) => e.isApp).sort((a, b) => Number(a.tags.includes("unreleased")) - Number(b.tags.includes("unreleased")));
  const programs = entries.filter((e) => !e.isApp);
  const n = (f) => entries.filter((e) => (f === "quiet" || !quiet(e)) && filters(e).split(" ").includes(f)).length;
  const shownCount = entries.filter((e) => !quiet(e)).length;
  const authors = new Set(entries.map((e) => e.author)).size;
  return page({
    title: "LEZ Program Registry",
    depth: 0,
    description: "Every program and app registered on Logos's LEZ testnet, with its interface, source and checks.",
    body: `<section class="hero">
<div class="hero-main">
<h1>Programs and apps on the LEZ testnet</h1>
<p class="lede">Everything registered in the LEZ Program Registry: what it does, who signed it, and where its source lives. ${entries.length} entries from ${authors} ${authors === 1 ? "author" : "authors"}.</p>
<form class="search" role="search" action="./">
<label class="sr" for="q">Search the registry</label><input id="q" type="search" placeholder="Search by name, description, account or repository" autocomplete="off">
<div class="chips" role="group" aria-label="Show">
<button type="button" data-chip="" aria-pressed="true">All ${shownCount}</button>
<button type="button" data-chip="app" aria-pressed="false">Apps ${n("app")}</button>
<button type="button" data-chip="program" aria-pressed="false">Programs ${n("program")}</button>
${n("linked") ? `<button type="button" data-chip="linked" aria-pressed="false">Repo linked ${n("linked")}</button>` : ""}
${n("trust") ? `<button type="button" data-chip="trust" aria-pressed="false">Held in trust ${n("trust")}</button>` : ""}
${n("quiet") ? `<button type="button" data-chip="quiet" aria-pressed="false">Not updated recently ${n("quiet")}</button>` : ""}
</div>
<p id="count" class="count" aria-live="polite"></p>
</form>
</div>
<aside class="cta" aria-labelledby="cta-h">
<h2 id="cta-h">Built something on LEZ?</h2>
<p>Register it from your repository. Paste the address, see what your entry will say, then approve it once in Basecamp.</p>
<p><a class="btn btn-go btn-big" href="register/">Register your app</a></p>
<div class="cta-agent">
<p class="cta-agent-h">Or let your coding agent do it</p>
<button type="button" id="agent-copy" class="icon-btn" aria-label="Copy the prompt for your coding agent" title="Copy the prompt for your coding agent"><svg class="i-copy" width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><rect x="8" y="8" width="12" height="12" rx="2.5"/><path d="M16 8V6.5A2.5 2.5 0 0 0 13.5 4h-7A2.5 2.5 0 0 0 4 6.5v7A2.5 2.5 0 0 0 6.5 16H8"/></svg><svg class="i-done" width="18" height="18" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg></button>
<span id="agent-result" role="status"></span>
<pre id="agent-prompt" class="mono" hidden>Help me register my project in the LEZ Program Registry on the Logos LEZ testnet. Read https://registry.nameswallet.app/agents.md first and follow it step by step. Never handle my keys, and stop at each dry run so I can send it myself.</pre>
</div>
<p class="cta-alt">We listed your app for you? <a href="?show=trust">Find it and claim it</a>.</p>
</aside>
</section>
<section class="list-sec" id="apps" data-sec>
<h2 class="sec-h">Apps <span class="sec-n">${apps.length}</span></h2>
<p class="sec-sub">Basecamp apps. Install them from the Registry app in Basecamp.</p>
<ul class="rows tiles" id="rows">
${apps.map(tile).join("\n")}
</ul>
</section>
<section class="list-sec" id="programs" data-sec>
<h2 class="sec-h">Programs <span class="sec-n">${programs.length}</span></h2>
<p class="sec-sub">Programs deployed on the LEZ testnet, each with its interface and source.</p>
<ul class="rows plist">
${programs.map(row).join("\n")}
</ul>
</section>
<p class="snap">${snapLine(s)}</p>`,
  });
}

function facts(rows) {
  return `<dl class="facts">${rows.filter(Boolean).map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join("")}</dl>`;
}

function repoLinkText(e) {
  const l = e.repoLink ?? {};
  const at = l.ref ? (l.ref === "HEAD" ? "on the default branch" : `at ${esc(l.ref.slice(0, 12))}`) : "";
  switch (l.status) {
    case "linked": return `<span class="b b-ok">Linked</span> ${repoText(l.repo)} names this entry's author in <code>${shown(l.path)}</code> ${at}.`;
    case "other-author": return `Not linked: the repository's <code>${shown(l.path)}</code> names another author (normal for a community entry).`;
    case "other-program": return `<span class="b b-warn">Mismatch</span> the repository names this author but another program (${short(l.named)}).`;
    case "no-author": return `Not linked: <code>${shown(l.path)}</code> has no <code>[deploy] author</code>. The author can add <code>author = "Public/${esc(e.author)}"</code> under <code>[deploy]</code> and commit it.`;
    case "no-file": return "Not linked: the repository has no <code>lezreg.toml</code> for this name.";
    case "app": return "An app: checked by its LNS name and its repository's <code>metadata.json</code> (see Basecamp).";
    case "off": return "Not checked (repository reads were off for this snapshot).";
    default: return `Not checked: ${shown(l.reason ?? "unknown")}`;
  }
}

function claimBox(e) {
  if (!e.inTrust || !e.lns) return "";
  const repo = e.app?.trust?.claimRepo || e.source.repo;
  const gh = /^https:\/\/github\.com\/([A-Za-z0-9-]{1,39})\/([A-Za-z0-9._-]{1,100})\/?$/.exec(repo ?? "");
  const canonicalRepo = gh ? `https://github.com/${gh[1]}/${gh[2]}` : "";
  const regHref = canonicalRepo ? `../../register/?repo=${encodeURIComponent(canonicalRepo)}` : "../../register/";
  const how = gh
    ? `<ol class="steps">
<li><label for="acct">Your account</label> (the one your wallet signs with)<br><input id="acct" class="mono" autocomplete="off" spellcheck="false" placeholder="Public/…"></li>
<li>Commit one file to <strong>${repoText(canonicalRepo)}</strong> on its default branch: <code>.well-known/lns-claim.txt</code> containing this one line:
<pre id="claim-line" class="mono">transfer lns:${esc(e.lns)} to &lt;your account&gt;</pre>
<div class="claim-btns"><button type="button" id="claim-copy" disabled>Copy the line</button> <button type="button" id="claim-check" disabled>Check my repository</button></div>
<span id="claim-result" role="status"></span></li>
<li id="claim-step3">At the next daily run (09:00 US Eastern), the directory sends <code>lns:${esc(e.lns)}</code> to that account. If nobody holds the name yet, it registers it first, for one year, paid by us. If someone else holds it, you still take over the listing. Then register the app from that same account — in Basecamp (the Registry app, + Add, one approval) or using the <a href="${esc(regHref)}">register page</a>. Once your entry exists, the daily run retires this directory listing so yours is the one shown.</li>
</ol>
<p class="small">The repository file is the only proof needed: only someone who can push there can write it. One repository can hold the lines for several apps, one line each.</p>`
    : `<p>This listing's repository isn't on GitHub, so it can't be checked here automatically. Use the <a href="${esc(CLAIM_FORM)}">claim form</a>.</p>`;
  return `<section class="claim" id="claim" data-name="${esc(e.lns)}" data-owner="${gh ? esc(gh[1]) : ""}" data-repo="${gh ? esc(gh[2]) : ""}">
<h2>Is this yours? Claim it</h2>
<p>The Names Wallet apps directory listed this app for its developer, in trust. Take it over in three steps, and get <code>lns:${esc(e.lns)}</code> with it. It costs you nothing.</p>
${how}
<p class="small">Want it removed instead? <a href="${esc(CLAIM_FORM)}">Ask here</a>.</p>
</section>`;
}

// The page the registry makes for an entry's own LNS name (page.mjs), and how its holder puts it there.
export const NAMES_INSTALL = "curl -fsSL https://logos-names.wrapit.workers.dev/install.sh | sh";
export const LNS_WEB = "lnsweb.online";
export const hasLnsPage = (e) => isLnsName(e.lns) && !e.tags.includes("delisted");
const shellTitle = (e) => {
  const t = String(e.app?.title || e.name || "").trim();
  return /^[A-Za-z0-9 .,:()'-]{1,64}$/.test(t) && !t.includes("'") ? t : "";
};
export function lnsPageCommand(e) {
  const t = shellTitle(e);
  return `names set-page ${e.lns} lns-page.html${t ? ` --title "${t}"` : ""}`;
}
function lnsPageBox(e, bytes) {
  if (!hasLnsPage(e)) return "";
  const n = esc(e.lns);
  return `<section class="lnspage" id="lns-page">
<h2>A web page for lns:${n}</h2>
<p>The registry made a page for this ${e.isApp || e.app ? "app" : "program"} from its entry. Whoever holds <code>lns:${n}</code> can put it on the name with one command. It then opens in Basecamp at <code>lns://${n}</code> and in any web browser at <a href="https://${n}.${LNS_WEB}/" rel="nofollow noopener">https://${n}.${LNS_WEB}</a>.</p>
<ol class="steps">
<li><a href="../../e/${esc(e.address)}/lns-page.html" download="lns-page.html">Download the page</a> (${esc(bytes)} bytes, plain HTML, no scripts).</li>
<li>If you don't have the <code>names</code> tool yet, install it:<pre class="mono">${esc(NAMES_INSTALL)}</pre></li>
<li>In the folder with the page, from the wallet that holds the name:<pre class="mono">${esc(lnsPageCommand(e))}</pre>
Pages are kept on chain, so this costs about ${esc(Math.ceil((bytes * 380) / 100000) / 10)}M test LEZ (about 380 per byte; measured 1.59M for 4,235 bytes on 28 December 2026). The <a href="https://nameswallet.app/lns/">LNS page</a> has a faucet.</li>
</ol>
<p class="small">It replaces any page already on the name. When the entry changes, download the page again and rerun the command. No LNS name yet? Register one at <a href="https://nameswallet.app/lns/">nameswallet.app/lns</a> and name it as your listing's author (<code>lns:&lt;name&gt;</code>).</p>
</section>`;
}

function entryPage(e, s) {
  const app = e.app;
  const idlCalls = e.idl.calls?.length
    ? `<h2>Interface</h2><p class="small">From its IDL (${esc(e.idl.format ?? "")}, read from ${esc(e.idl.from ?? "")}; checked against the hash on chain).</p>
<ul class="calls">${e.idl.calls.map((c) => `<li><code>${shown(c.name)}</code>(${c.args.map((a) => `<span class="arg">${shown(a.name)}: ${shown(a.label)}</span>`).join(", ")})</li>`).join("")}</ul>`
    : "";
  const release = app?.release
    ? `<h2>Release ${shown(app.release.version)}</h2>${app.release.page ? `<p>${A(app.release.page, repoText(app.release.page))}</p>` : ""}
<table class="files"><thead><tr><th>File</th><th>SHA-256</th></tr></thead><tbody>${app.release.files.map((f) => `<tr><td>${shown(f.file)}</td><td class="mono">${esc(f.sha256)}</td></tr>`).join("")}</tbody></table>`
    : "";
  const live = `lezreg show ${e.isApp ? `--entry ${e.address}` : e.program} --network testnet`;
  const src = safeUrl(e.source.repo);
  const body = `<p class="crumb"><a href="../../">All entries</a></p>
<section class="ehead">
${glyph(e.address, 96)}
<div class="ehead-main">
<h1>${title(e)} <span class="ver">${shown(e.version)}</span></h1>
<div class="row-badges">${badges(e)}</div>
<p class="ehead-actions">${e.inTrust && e.lns ? `<a class="btn btn-go" href="#claim">Claim this app</a> ` : ""}${src ? `<a class="btn" href="${esc(src)}" rel="nofollow noopener">View source</a> ` : ""}${app?.release?.page && safeUrl(app.release.page) ? `<a class="btn" href="${esc(safeUrl(app.release.page))}" rel="nofollow noopener">Release ${shown(app.release.version)}</a>` : ""}</p>
</div>
</section>
<div class="cols">
<div class="col-main">
${e.tags.includes("delisted") ? `<p class="retired">Retired by its author: this listing is no longer shown in the registry's lists.</p>` : ""}
${quiet(e) && !e.tags.includes("delisted") ? `<p class="retired">${quietText(e)}: it may no longer be maintained, so the registry's lists leave it out until its repository changes again.</p>` : ""}
${e.description ? `<p class="lede">${shown(e.description)}</p>` : ""}
${claimBox(e)}
${hasLnsPage(e) ? lnsPageBox(e, Buffer.byteLength(pageHtml(e))) : ""}
${idlCalls}
${!e.idl.calls?.length && !app ? `<h2>Interface</h2><p>The IDL is not readable right now (${shown(e.idl.status)}). Its hash is on chain; Basecamp and <code>lezreg</code> fetch it from Logos Storage.</p>` : ""}
${release}
${app?.note ? `<h2>Note</h2><p>${shown(app.note)}</p>` : ""}
<h2>Check it yourself</h2>
<p>This page is a copy. Read the entry live from the chain:</p>
<pre class="mono">${esc(live)}</pre>
${!e.isApp && e.source.repo ? `<p>Rebuild it from source and compare the bytecode: <code>lezreg verify ${esc(e.program)} --network testnet</code></p>` : ""}
<p>Or open the Registry app in Basecamp, or the <a href="${esc(LIVE)}">live directory</a>.</p>
</div>
<aside class="col-side">
<h2>Details</h2>
${facts([
    ["Name", `<code>${shown(e.name)}</code>`],
    app?.developer ? ["Developer", shown(app.developer)] : null,
    ["Kind", e.kind === "deployer" ? "Deployer entry: signed by the account that deployed the program" : e.inTrust ? "Held in trust: listed by the Names Wallet apps directory for its developer" : "Community entry: written by someone other than the deployer"],
    e.isApp ? ["Program", "None: an app with no on-chain program of its own"] : ["Program", `<code class="mono">${esc(e.program)}</code>`],
    !e.isApp ? ["On chain", e.freshness === "fresh" ? "Deployed, running the registered code" : e.freshness === "stale" ? "Deployed, but running other code than registered" : "No program deployed at this id"] : null,
    !e.isApp && e.header ? ["Upgradeable", e.header.immutable ? "No (immutable)" : "Yes"] : null,
    ["Author", `<code class="mono">${esc(e.author)}</code>${e.authorLabel ? ` <span class="small">(says “${shown(e.authorLabel)}”, unproven)</span>` : ""}`],
    e.lns ? ["LNS name", `lns:${esc(e.lns)}`] : null,
    e.source.repo ? ["Source", `${A(e.source.repo, repoText(e.source.repo))}${e.source.commit && !isZero(e.source.commit) ? ` at <code class="mono">${esc(String(e.source.commit).slice(0, 12))}</code>` : ""}`] : null,
    e.source.repo && !e.isApp ? ["Repository link", repoLinkText(e)] : null,
    !e.isApp && !isZero(e.imageId) ? ["Image id", `<code class="mono">${esc(e.imageId)}</code>`] : null,
    !e.isApp && e.build ? ["Build", `${shown(e.build.risc0Build ?? e.build.risc0_build ?? "")} in <code>${shown(e.build.imageTag ?? e.build.image_tag ?? "")}</code>, binary <code>${shown(e.build.binary ?? "")}</code>`] : null,
    app?.needs?.length ? ["Needs", app.needs.map((x) => `<code>${shown(x)}</code>`).join(" ")] : null,
    app?.catalog ? ["Basecamp catalog", A(app.catalog, repoText(app.catalog))] : null,
    e.tags.length ? ["Tags", e.tags.map((t) => `<span class="tag">${shown(t)}</span>`).join(" ")] : null,
    ["Registered", esc(time(e.registeredAt))],
    e.revision > 1 ? ["Updated", `${esc(time(e.updatedAt))} (revision ${esc(e.revision)})`] : null,
    ["Entry address", `<code class="mono">${esc(e.address)}</code>`],
  ])}
</aside>
</div>
<p class="snap">${snapLine(s)}</p>`;
  return page({ title: `${title(e)} · LEZ Program Registry`, depth: 2, body, description: shown((e.description || "").slice(0, 160)) });
}

function namePage(name, list, s) {
  const body = `<p class="crumb"><a href="../../">All entries</a></p>
<h1><code>${shown(name)}</code></h1>
<p>${list.length} entries are registered under this name. Each was written by a different account; the deployer entry, if any, is the one signed by the account that deployed the program.</p>
<ul class="rows">${list.map((e) => row(e).replace(`href="e/`, `href="../../e/`)).join("\n")}</ul>
<p class="snap">${snapLine(s)}</p>`;
  return page({ title: `${shown(name)} · LEZ Program Registry`, depth: 2, body });
}

function about(s) {
  const body = `<h1>About this site</h1>
<p>The LEZ Program Registry is a program on Logos's LEZ testnet (<code class="mono">${esc(s.registry)}</code>). It gives programs and apps a name, a version, an author, an interface and a pointer to their source. Anyone can register, and nobody approves or removes entries.</p>
<p>This site is a static copy of it, refreshed every 15 minutes when something changed. It reads the chain, then the IDLs from Logos Storage (or, as a fallback, the program's own repository, kept only if it matches the hash on chain).</p>
<h2>The checks</h2>
<ul>
<li><strong>Deployer entry</strong>: signed by the account that deployed the program. The chain proves it.</li>
<li><strong>Repo linked</strong>: the program's repository has a <code>lezreg.toml</code> that names the entry's author. Only someone who can push to that repository could have written it, and only the author's key could sign the entry.</li>
<li><strong>Stale</strong>: the program at that id now runs other code than the entry says.</li>
<li><strong>Held in trust</strong>: an app the Names Wallet apps directory listed for its developer, who can claim it for free.</li>
</ul>
<p>Rebuilding source to compare bytecode is something you do yourself (<code>lezreg verify</code> or the Basecamp app), so a page like this can't vouch for it.</p>
<h2>Run your own copy</h2>
<pre class="mono">node tools/browse/snapshot.mjs --rpc ${esc(s.rpc)} --registry ${esc(s.registry)} --out snapshot.json
node tools/browse/build.mjs --in snapshot.json --out site/</pre>
<p>From ${A("https://github.com/jefdiesel/lez-program-registry/tree/registry-web/tools/browse", "github.com/jefdiesel/lez-program-registry")}, branch <code>registry-web</code> (<code>tools/browse/</code>). The raw data is <a href="../snapshot.json">snapshot.json</a>. Repository reads (GitHub, GitLab, Codeberg) are third-party: <code>--no-git</code> turns them off.</p>
<p class="snap">${snapLine(s)}</p>`;
  return page({ title: "About · LEZ Program Registry", depth: 1, body });
}

function registerPage(s) {
  const body = `<p class="crumb"><a href="../">All entries</a></p>
<div class="cols reg-cols">
<div class="col-main">
<h1>Register your app or program</h1>
<p class="lede">Paste your repository. This page reads your project file and shows what your registry entry will say, what's missing, and the exact steps to publish it.</p>
<form id="reg-form" class="reg-form">
<label class="reg-label" for="reg-repo">Your repository</label>
<div class="reg-row">
<input id="reg-repo" type="url" class="mono" autocomplete="off" spellcheck="false" placeholder="https://github.com/owner/repo" required>
<button type="submit" id="reg-check" class="btn btn-go btn-big">Check repository</button>
</div>
<p class="small">GitHub, GitLab or Codeberg. Only your repository host and this site are contacted: no account, no login.</p>
<details class="reg-more"><summary>Several programs in one repository?</summary>
<div class="field">
<label for="reg-name">Program name</label>
<input id="reg-name" type="text" class="mono" autocomplete="off" spellcheck="false" placeholder="my-program">
<p class="small">Reads <code>lezreg/&lt;name&gt;.toml</code> instead of <code>lezreg.toml</code>.</p>
</div>
</details>
<p class="reg-actions"><span id="reg-status" role="status"></span></p>
</form>
<div id="reg-out"></div>
<section class="agent" aria-labelledby="agent-h">
<h2 id="agent-h">Using an AI coding agent?</h2>
<p>Paste this into the agent working in your repository. It reads our <a href="../agents.md">agent guide</a>, prepares everything, and stops before anything is sent: you approve.</p>
<pre id="agent-prompt" class="mono">Help me register this project in the LEZ Program Registry on the Logos LEZ testnet. Read https://registry.nameswallet.app/agents.md first and follow it step by step. My repository: this repository. Never handle my keys, and stop at each dry run so I can send it myself.</pre>
<p class="agent-btns"><button type="button" id="agent-copy" class="btn btn-go">Copy prompt for your agent</button> <span id="agent-result" role="status"></span></p>
</section>
</div>
<aside class="col-side how">
<h2>How it works</h2>
<ol class="how-steps">
<li><strong>Add a project file.</strong> A <code>lezreg.toml</code> at the top of your repository names your program and its interface. <code>lezreg init --detect</code> writes one.</li>
<li><strong>Name yourself as the author.</strong> Put your account under <code>[deploy] author</code>. It links your repository to your entry, so people can see the entry really is yours.</li>
<li><strong>Approve it once.</strong> In Basecamp, open the Registry app and press + Add. Or run <code>lezreg</code>. Your account signs, and the entry is live on the chain.</li>
</ol>
<pre class="mono">[program]
name = "my-program"
version = "0.1.0"
idl = "idl/my-program.json"

[deploy]
author = "Public/&lt;your account&gt;"</pre>
<p class="small">Anyone can register, and nobody approves entries. Already listed by the Names Wallet apps directory? <a href="../?show=trust">Claim your app</a> instead.</p>
</aside>
</div>
<p class="snap">${snapLine(s)}</p>`;
  return page({
    title: "Register your app · LEZ Program Registry",
    depth: 1,
    body,
    description: "Check a GitHub, GitLab or Codeberg repository and get the exact Basecamp or lezreg steps to register it.",
    script: "register.js",
  });
}

// ── Developer pages (/dev/<slug>/): one person's apps and programs, and how far along they are ──

/** A repository as `github.com/<owner>/<repo>`, lower case, for comparing. */
export const repoKey = (r) =>
  String(r ?? "").trim().toLowerCase().replace(/^https?:\/\//, "").replace(/^(?!github\.com\/)/, "github.com/").replace(/\/+$/, "").replace(/\.git$/, "");

/** A repository's https address, keeping its case (`owner/repo` means GitHub). */
export const repoUrl = (r) => `https://${String(r ?? "").trim().replace(/^https?:\/\//i, "").replace(/^(?!github\.com\/)/i, "github.com/").replace(/\/+$/, "").replace(/\.git$/, "")}`;

/**
 * Where each of a developer's apps and programs stands in the registry: `registered` (an entry
 * not held in trust), `held` (listed in trust by the directory, waiting for a claim) or `new`.
 * An app matches an entry from the same repository with its module name, or any app entry from
 * that repository when the repository holds only this one app. Retired (delisted) entries don't count.
 */
export function devStatus(dev, entries) {
  const live = entries.filter((e) => !e.tags.includes("delisted"));
  const perRepo = new Map();
  for (const a of dev.apps) perRepo.set(repoKey(a.repo), (perRepo.get(repoKey(a.repo)) ?? 0) + 1);
  const of = (list) => {
    const own = list.find((e) => !e.inTrust);
    const held = list.find((e) => e.inTrust);
    return own ? { state: "registered", entry: own } : held ? { state: "held", entry: held } : { state: "new", entry: null };
  };
  const apps = dev.apps.map((a) => {
    const k = repoKey(a.repo);
    const m = live.filter((e) => e.isApp && repoKey(e.source.repo) === k && (e.name === a.module || perRepo.get(k) === 1));
    return { ...a, siblings: perRepo.get(k), ...of(m) };
  });
  const programs = (dev.programs ?? []).map((p) => ({ ...p, ...of(live.filter((e) => !e.isApp && repoKey(e.source.repo) === repoKey(p.repo))) }));
  return { apps, programs };
}

/** The prompt that hands a developer's remaining repositories to their coding agent. */
export function devPrompt(apps, programs) {
  const url = repoUrl;
  const held = apps.filter((a) => a.state === "held");
  const todo = new Map();
  for (const x of [...apps, ...programs].filter((x) => x.state === "new")) {
    const k = url(x.repo);
    todo.set(k, [...(todo.get(k) ?? []), x.module ?? x.title]);
  }
  const lines = [
    "Help me register my projects in the LEZ Program Registry on the Logos LEZ testnet. Read https://registry.nameswallet.app/agents.md first and follow it for each repository below, one at a time. Never handle my keys, and stop at each dry run so I can send it myself.",
  ];
  if (held.length) {
    lines.push("", "Listed for me in trust: claim these first (agents.md step 5), then register them from my account:");
    for (const a of held) lines.push(`- ${url(a.repo)} (lns:${a.entry.lns}, module ${a.module})`);
  }
  if (todo.size) {
    lines.push("", "Not in the registry yet:");
    for (const [k, mods] of todo) lines.push(mods.length > 1 ? `- ${k} (${mods.length} apps: ${mods.join(", ")})` : `- ${k}`);
  }
  return lines.join("\n");
}

function devTile(x, isProgram = false) {
  const href = `../../register/?repo=${encodeURIComponent(repoUrl(x.repo))}`;
  const status =
    x.state === "registered"
      ? `<span class="b b-ok">Registered</span>`
      : x.state === "held"
        ? `<span class="b b-trust">Listed for you in trust</span>`
        : `<span class="b b-plain">Not registered yet</span>`;
  const action =
    x.state === "registered"
      ? `<a class="btn" href="../../e/${esc(x.entry.address)}/">See the entry</a>`
      : x.state === "held"
        ? `<a class="btn btn-go" href="../../e/${esc(x.entry.address)}/#claim">Claim it</a>`
        : `<a class="btn btn-go" href="${esc(href)}">Register</a>`;
  const seed = x.entry ? x.entry.address : `${repoKey(x.repo)}#${x.module ?? x.title}`;
  const more = !isProgram && x.siblings > 1 ? ` <span class="small">One of ${esc(x.siblings)} apps in this repository.</span>` : "";
  return `<li class="tile dev-tile dev-${esc(x.state)}">
<div class="tile-top">${glyph(seed, 52)}<p class="tile-head"><span class="row-name">${shown(x.title)}</span>${x.version ? `<span class="ver">${shown(x.version)}</span>` : isProgram ? `<span class="ver">LEZ program</span>` : ""}</p></div>
<p class="tile-desc">${shown(x.desc)}</p>
<p class="row-meta">${A(repoUrl(x.repo), repoText(repoUrl(x.repo)))}${more}</p>
<div class="tile-foot"><div class="row-badges">${status}</div>${action}</div>
</li>`;
}

function devPage(dev, s) {
  const { apps, programs } = devStatus(dev, s.entries);
  const all = [...apps, ...programs];
  const done = all.filter((x) => x.state === "registered").length;
  const held = apps.filter((a) => a.state === "held");
  const left = all.filter((x) => x.state !== "registered");
  const what = [apps.length ? `${apps.length} Basecamp app${apps.length === 1 ? "" : "s"}` : "", programs.length ? `${programs.length} LEZ program${programs.length === 1 ? "" : "s"}` : ""].filter(Boolean).join(" and ");
  const heldBox = held.length
    ? `<section class="dev-held" aria-labelledby="held-h">
<h2 id="held-h">Listed for you, waiting for your claim</h2>
<p>The Names Wallet apps directory listed ${held.length === 1 ? "this app" : "these apps"} for you, in trust. To take ${held.length === 1 ? "it" : "them"} over, commit a file <code>.well-known/lns-claim.txt</code> on the default branch, one line per app:</p>
${[...new Set(held.map((a) => repoKey(a.repo)))].map((k) => `<p class="small">In ${A(repoUrl(held.find((a) => repoKey(a.repo) === k).repo), repoText(repoUrl(held.find((a) => repoKey(a.repo) === k).repo)))}:</p>
<pre class="mono">${held.filter((a) => repoKey(a.repo) === k).map((a) => `transfer lns:${esc(a.entry.lns)} to &lt;your account&gt;`).join("\n")}</pre>`).join("\n")}
<p>At the next daily run (09:00 US Eastern), the directory sends ${held.map((a) => `<code>lns:${esc(a.entry.lns)}</code>`).join(", ")} to that account. Then register the app from that account, and our listing retires: the entry you sign is the one that counts as yours. ${held.length === 1 ? `<a href="../../e/${esc(held[0].entry.address)}/#claim">Check your claim file</a>.` : ""}</p>
</section>`
    : "";
  const body = `<p class="crumb"><a href="../../">All entries</a></p>
<section class="dev-hero">
<h1>${shown(dev.name)}: your work, ready for the LEZ Program Registry</h1>
<p class="lede">We went through ${(dev.scanned ?? [dev.github]).map((o) => A(`https://github.com/${o}`, `github.com/${shown(o)}`)).join(" and ")} and found ${esc(what)} that belong in the registry. Register each one from your own account: one approval, testnet gas only, and the entry shows as yours. This page updates within 15 minutes of each one.</p>
<div class="dev-progress"><progress id="dev-meter" max="${all.length}" value="${done}"></progress><label for="dev-meter"><strong>${done} of ${all.length}</strong> registered</label></div>
</section>
${heldBox}
${
  left.length
    ? `<section class="agent dev-agent" aria-labelledby="agent-h">
<h2 id="agent-h">Let your coding agent do the rest</h2>
<p>Paste this into an agent that can open your repositories. It follows our <a href="../../agents.md">agent guide</a>, prepares each entry and stops before anything is sent: you approve every one.</p>
<pre id="agent-prompt" class="mono">${devPrompt(apps, programs).split("\n").map(esc).join("\n")}</pre>
<p class="agent-btns"><button type="button" id="agent-copy" class="btn btn-go">Copy prompt</button> <span id="agent-result" role="status"></span></p>
</section>`
    : `<p class="lede">Everything here is registered. Thank you.</p>`
}
${apps.length ? `<section class="list-sec" aria-labelledby="apps-h"><h2 class="sec-h" id="apps-h">Your apps <span class="sec-n">${apps.length}</span></h2>
<p class="sec-lede">Register opens our register page with the repository filled in. It reads <code>metadata.json</code> and <code>lezreg.toml</code> and gives the exact command, or the Basecamp steps.</p>
<ul class="rows tiles">${apps.map((a) => devTile(a)).join("\n")}</ul></section>` : ""}
${programs.length ? `<section class="list-sec" aria-labelledby="progs-h"><h2 class="sec-h" id="progs-h">Your programs <span class="sec-n">${programs.length}</span></h2>
<p class="sec-lede">A deployed program is registered with <code>lezreg adopt</code>; one not deployed yet, with <code>lezreg publish</code>. The register page tells you which.</p>
<ul class="rows tiles">${programs.map((p) => devTile(p, true)).join("\n")}</ul></section>` : ""}
<p class="small dev-foot">Something missing or wrong here? Reply to the message that sent you this link. ${snapLine(s)}</p>`;
  return page({ title: `${esc(dev.name)} · LEZ Program Registry`, depth: 2, body, noindex: true });
}

function write(rel, text) {
  const p = join(OUT, rel);
  mkdirSync(dirname(p), { recursive: true });
  writeFileSync(p, text);
}

export function build(s, devs = []) {
  rmSync(OUT, { recursive: true, force: true });
  const entries = s.entries.filter((e) => isB58(e.address) && isName(e.name));
  write("index.html", index({ ...s, entries }));
  write("about/index.html", about(s));
  write("register/index.html", registerPage(s));
  const byName = new Map();
  for (const e of entries) {
    write(`e/${e.address}/index.html`, entryPage(e, s));
    if (hasLnsPage(e)) write(`e/${e.address}/lns-page.html`, pageHtml(e));
    byName.set(e.name, [...(byName.get(e.name) ?? []), e]);
  }
  for (const [name, list] of byName) {
    write(`p/${name}/index.html`, list.length === 1 ? entryPage(list[0], s).replace(`<link rel="stylesheet"`, `<link rel="canonical" href="../../e/${esc(list[0].address)}/">\n<link rel="stylesheet"`) : namePage(name, list, s));
  }
  for (const dev of devs) if (/^[a-z0-9-]{1,40}$/.test(dev.slug)) write(`dev/${dev.slug}/index.html`, devPage(dev, { ...s, entries }));
  write("snapshot.json", JSON.stringify(s));
  write(
    "404.html",
    page({ title: "Not found · LEZ Program Registry", depth: 0, body: `<h1>Not found</h1><p>No such page. <a href="/">All entries</a>.</p>` })
      .replaceAll('href="./assets/', 'href="/assets/')
      .replaceAll('src="./assets/', 'src="/assets/')
      .replaceAll('href="./register/', 'href="/register/')
      .replaceAll('href="./about/', 'href="/about/')
      .replaceAll('href="./"', 'href="/"')
      .replaceAll('href="./#', 'href="/#'),
  );
  write("robots.txt", "User-agent: *\nAllow: /\n");
  copyFileSync(join(HERE, "agent.md"), join(OUT, "agents.md"));
  copyFileSync(join(HERE, "agent.md"), join(OUT, "agent.md"));
  write("_headers", `/*\n  Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self' https://raw.githubusercontent.com https://gitlab.com https://codeberg.org; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: no-referrer\n  Cache-Control: public, max-age=300\n/e/*/lns-page.html\n  Content-Disposition: attachment; filename="lns-page.html"\n/e/*/lns-page\n  Content-Disposition: attachment; filename="lns-page.html"\n/agents.md\n  Content-Type: text/markdown; charset=utf-8\n/agent.md\n  Content-Type: text/markdown; charset=utf-8\n`);
  mkdirSync(join(OUT, "assets"), { recursive: true });
  for (const f of readdirSync(join(HERE, "assets"))) copyFileSync(join(HERE, "assets", f), join(OUT, "assets", f));
  const sdkJs = join(HERE, "..", "..", "sdk", "js");
  copyFileSync(join(sdkJs, "lezreg.js"), join(OUT, "assets", "lezreg.js"));
  copyFileSync(join(sdkJs, "app_registry.js"), join(OUT, "assets", "app_registry.js"));
  return entries.length;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const s = JSON.parse(readFileSync(IN, "utf8"));
  const devs = DEVS ? JSON.parse(readFileSync(DEVS, "utf8")).devs ?? [] : [];
  const n = build(s, devs);
  console.log(`${n} entry pages -> ${OUT}`);
}
