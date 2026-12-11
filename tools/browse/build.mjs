#!/usr/bin/env node
// tools/browse/build.mjs: turns a snapshot.json (snapshot.mjs) into a static site: one index with
// search, one page per entry (/e/<entry address>/) and per name (/p/<name>/), plus the snapshot
// itself. Every string from the chain is untrusted: it is HTML-escaped, links are only https URLs
// that pass a strict check, and no page has inline script (CSP script-src 'self').
//
//   node tools/browse/build.mjs --in snapshot.json --out site/ [--live https://nameswallet.app/apps/]
import { readFileSync, writeFileSync, mkdirSync, rmSync, copyFileSync, readdirSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const opt = (k, d = null) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const IN = opt("--in", "snapshot.json");
const OUT = opt("--out", "site");
const LIVE = opt("--live", "https://nameswallet.app/apps/");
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
const isB58 = (s) => /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(String(s ?? ""));
const isName = (s) => /^[a-z0-9][a-z0-9._-]{0,31}$/.test(String(s ?? ""));
const isZero = (h) => /^0*$/.test(String(h ?? ""));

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
  return b.map(([c, t]) => `<span class="b b-${c}">${t}</span>`).join(" ");
}

function filters(e) {
  const f = [e.isApp ? "app" : "program"];
  if (e.inTrust) f.push("trust");
  if (e.repoLink?.status === "linked") f.push("linked");
  if (e.kind === "deployer") f.push("deployer");
  return f.join(" ");
}

const title = (e) => shown(e.app?.title || e.name);

function page({ title: t, body, depth, canonical = "", description = "", script = "browse.js" }) {
  const up = depth ? "../".repeat(depth) : "./";
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${t}</title>
${description ? `<meta name="description" content="${description}">` : ""}
${canonical ? `<link rel="canonical" href="${esc(canonical)}">` : ""}
<link rel="stylesheet" href="${up}assets/browse.css">
<script type="module" src="${up}assets/${esc(script)}"></script>
</head>
<body>
<header class="top"><a class="home" href="${up}">LEZ Program Registry</a><nav><a href="${up}register/">Register yours</a> <a href="${up}about/">About</a></nav></header>
<main>
${body}
</main>
</body>
</html>
`;
}

function snapLine(s) {
  return `Copied from the chain at ${esc(time(Date.parse(s.takenAt)))} (block ${esc(s.lastBlock)}), re-checked every 15 minutes. The chain is the source: Basecamp and <code>lezreg</code> read it live.`;
}

function row(e) {
  return `<li class="row" data-f="${esc(filters(e))}" data-q="${esc([e.name, e.app?.title, e.description, e.authorLabel, e.lns, e.tags.join(" "), e.program, e.author, e.source.repo].join(" ").toLowerCase())}">
<a class="row-name" href="e/${esc(e.address)}/">${title(e)}</a> <span class="ver">${shown(e.version)}</span>
<div class="row-badges">${badges(e)}</div>
<p class="row-desc">${shown(e.description || e.app?.note || "")}</p>
<p class="row-meta">${e.source.repo ? repoText(e.source.repo) + " · " : ""}registered ${esc(day(e.registeredAt))}</p>
</li>`;
}

function index(s) {
  const entries = [...s.entries].sort((a, b) => b.registeredAt - a.registeredAt);
  const n = (f) => entries.filter((e) => filters(e).split(" ").includes(f)).length;
  return page({
    title: "LEZ Program Registry",
    depth: 0,
    description: "Every program and app registered on Logos's LEZ testnet, with its interface, source and checks.",
    body: `<h1>Programs and apps on the LEZ testnet</h1>
<p class="lede">Every entry in the LEZ Program Registry on Logos's official testnet: what it is, who signed it, its interface, and where its source lives. ${entries.length} entries.</p>
<p class="snap">${snapLine(s)}</p>
<form class="search" role="search" action="./">
<label for="q">Search</label> <input id="q" type="search" placeholder="name, description, tag, account or repository" autocomplete="off">
<div class="chips" role="group" aria-label="Show">
<button type="button" data-chip="" aria-pressed="true">All ${entries.length}</button>
<button type="button" data-chip="program" aria-pressed="false">Programs ${n("program")}</button>
<button type="button" data-chip="app" aria-pressed="false">Apps ${n("app")}</button>
<button type="button" data-chip="linked" aria-pressed="false">Repo linked ${n("linked")}</button>
<button type="button" data-chip="trust" aria-pressed="false">Held in trust ${n("trust")}</button>
</div>
<p id="count" class="count" aria-live="polite"></p>
</form>
<ul class="rows" id="rows">
${entries.map(row).join("\n")}
</ul>`,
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
<li id="claim-step3">At the next daily run (09:00 US Eastern), the directory account registers <code>lns:${esc(e.lns)}</code> (only if nobody holds it yet) and transfers it to that account, for free. Then register the app from that same account — in Basecamp (Registry, + Add, Fill from repository, one approval) or using the <a href="${esc(regHref)}">register page</a>. Once your entry exists, the daily run retires this directory listing so yours is the one shown.</li>
</ol>
<p class="small">The repository file is the only proof needed: only someone who can push there can write it. <code>lns:${esc(e.lns)}</code> is registered and sent only if nobody holds it yet.</p>`
    : `<p>This listing's repository isn't on GitHub, so it can't be checked here automatically. Use the <a href="${esc(CLAIM_FORM)}">claim form</a>.</p>`;
  return `<section class="claim" id="claim" data-name="${esc(e.lns)}" data-owner="${gh ? esc(gh[1]) : ""}" data-repo="${gh ? esc(gh[2]) : ""}">
<h2>Is this yours? Claim it</h2>
<p>The Names Wallet apps directory listed this app for its developer, in trust. Take it over for free in three steps. <code>lns:${esc(e.lns)}</code> is not registered yet; it is registered and sent to you only if nobody holds it yet.</p>
${how}
<p class="small">Want it removed instead? <a href="${esc(CLAIM_FORM)}">Ask here</a>.</p>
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
  const body = `<p class="crumb"><a href="../../">All entries</a></p>
<h1>${title(e)} <span class="ver">${shown(e.version)}</span></h1>
<div class="row-badges">${badges(e)}</div>
${e.description ? `<p class="lede">${shown(e.description)}</p>` : ""}
${claimBox(e)}
<h2>Facts</h2>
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
${idlCalls}
${!e.idl.calls?.length && !app ? `<h2>Interface</h2><p>The IDL is not readable right now (${shown(e.idl.status)}). Its hash is on chain; Basecamp and <code>lezreg</code> fetch it from Logos Storage.</p>` : ""}
${release}
${app?.note ? `<h2>Note</h2><p>${shown(app.note)}</p>` : ""}
<h2>Check it yourself</h2>
<p>This page is a copy. Read the entry live from the chain:</p>
<pre class="mono">${esc(live)}</pre>
${!e.isApp && e.source.repo ? `<p>Rebuild it from source and compare the bytecode: <code>lezreg verify ${esc(e.program)} --network testnet</code></p>` : ""}
<p>Or open the Registry app in Basecamp, or the <a href="${esc(LIVE)}">live directory</a>.</p>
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
<p>From ${A("https://github.com/jefdiesel/lez-program-registry", "github.com/jefdiesel/lez-program-registry")} (<code>tools/browse/</code>). The raw data is <a href="../snapshot.json">snapshot.json</a>. Repository reads (GitHub, GitLab, Codeberg) are third-party: <code>--no-git</code> turns them off.</p>
<p class="snap">${snapLine(s)}</p>`;
  return page({ title: "About · LEZ Program Registry", depth: 1, body });
}

function registerPage(s) {
  const body = `<p class="crumb"><a href="../">All entries</a></p>
<h1>Register your program or app</h1>
<p class="lede">Paste your repository address to check its project file, author link, IDL and registry status, and get the exact steps to register it.</p>
<p class="small">Nothing is sent anywhere except your repository host (GitHub, GitLab or Codeberg) and this site's own snapshot. No account, no login, no server.</p>
<form id="reg-form" class="reg-form">
<div class="field">
<label for="reg-repo">Repository URL</label>
<input id="reg-repo" type="url" class="mono" autocomplete="off" spellcheck="false" placeholder="https://github.com/owner/repo" required>
<p class="small">GitHub, GitLab or Codeberg https:// address.</p>
</div>
<div class="field">
<label for="reg-name">Program name (optional)</label>
<input id="reg-name" type="text" class="mono" autocomplete="off" spellcheck="false" placeholder="my-program">
<p class="small">Only needed when one repository holds several programs (reads <code>lezreg/&lt;name&gt;.toml</code>).</p>
</div>
<div class="reg-actions">
<button type="submit" id="reg-check" class="btn-primary">Check repository</button>
<span id="reg-status" role="status"></span>
</div>
</form>
<div id="reg-out"></div>
<p class="snap">${snapLine(s)}</p>`;
  return page({
    title: "Register yours · LEZ Program Registry",
    depth: 1,
    body,
    description: "Check a GitHub, GitLab or Codeberg repository and get the exact Basecamp or lezreg steps to register it.",
    script: "register.js",
  });
}

function write(rel, text) {
  const p = join(OUT, rel);
  mkdirSync(dirname(p), { recursive: true });
  writeFileSync(p, text);
}

export function build(s) {
  rmSync(OUT, { recursive: true, force: true });
  const entries = s.entries.filter((e) => isB58(e.address) && isName(e.name));
  write("index.html", index({ ...s, entries }));
  write("about/index.html", about(s));
  write("register/index.html", registerPage(s));
  const byName = new Map();
  for (const e of entries) {
    write(`e/${e.address}/index.html`, entryPage(e, s));
    byName.set(e.name, [...(byName.get(e.name) ?? []), e]);
  }
  for (const [name, list] of byName) {
    write(`p/${name}/index.html`, list.length === 1 ? entryPage(list[0], s).replace(`<link rel="stylesheet"`, `<link rel="canonical" href="../../e/${esc(list[0].address)}/">\n<link rel="stylesheet"`) : namePage(name, list, s));
  }
  write("snapshot.json", JSON.stringify(s));
  write(
    "404.html",
    page({ title: "Not found · LEZ Program Registry", depth: 0, body: `<h1>Not found</h1><p>No such page. <a href="/">All entries</a>.</p>` })
      .replaceAll('href="./assets/', 'href="/assets/')
      .replaceAll('src="./assets/', 'src="/assets/')
      .replaceAll('href="./register/', 'href="/register/')
      .replaceAll('href="./about/', 'href="/about/')
      .replaceAll('href="./"', 'href="/"'),
  );
  write("robots.txt", "User-agent: *\nAllow: /\n");
  write("_headers", `/*\n  Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self' https://raw.githubusercontent.com https://gitlab.com https://codeberg.org; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: no-referrer\n  Cache-Control: public, max-age=300\n`);
  mkdirSync(join(OUT, "assets"), { recursive: true });
  for (const f of readdirSync(join(HERE, "assets"))) copyFileSync(join(HERE, "assets", f), join(OUT, "assets", f));
  const sdkJs = join(HERE, "..", "..", "sdk", "js");
  copyFileSync(join(sdkJs, "lezreg.js"), join(OUT, "assets", "lezreg.js"));
  copyFileSync(join(sdkJs, "app_registry.js"), join(OUT, "assets", "app_registry.js"));
  return entries.length;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const s = JSON.parse(readFileSync(IN, "utf8"));
  const n = build(s);
  console.log(`${n} entry pages -> ${OUT}`);
}
