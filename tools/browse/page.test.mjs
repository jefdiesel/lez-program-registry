// node --test tools/browse/page.test.mjs: the per-entry LNS pages (page.mjs). Runs on a frozen,
// trimmed copy of the real registry snapshot (testdata/) and on hostile entries.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, mkdtempSync, existsSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { pageHtml, pageLabels, writePages, fit, slug, LABEL_RE, MAX_LABEL } from "./page.mjs";

const HERE = fileURLToPath(new URL(".", import.meta.url));
const FIXTURE = join(HERE, "testdata", "snapshot-2026-12-28.json");
const real = JSON.parse(readFileSync(FIXTURE, "utf8"));
const byAddr = (labels, entries) => Object.fromEntries(entries.map((e, i) => [e.address, labels[i]]));
const labelOf = (name, pick = () => true) => {
  const labels = pageLabels(real.entries);
  return real.entries.map((e, i) => [e, labels[i]]).filter(([e]) => e.name === name && pick(e)).map(([, l]) => l);
};
const sha = (s) => createHash("sha256").update(s).digest("hex");
const KB10 = 10 * 1024;

// ── labels ──

test("real snapshot: 47 labels, all unique and valid LNS labels", () => {
  const labels = pageLabels(real.entries);
  assert.equal(real.entries.length, 47);
  assert.equal(labels.length, 47);
  assert.equal(new Set(labels).size, 47);
  for (const l of labels) {
    assert.match(l, LABEL_RE);
    assert.ok(l.length <= MAX_LABEL && !l.startsWith("-") && !l.endsWith("-") && !l.includes("--"), l);
  }
});

test("real snapshot: a shared LNS name goes to nobody; titles are used instead", () => {
  const shared = real.entries.filter((e) => e.lns === "nameswallet");
  assert.ok(shared.length >= 5);
  const labels = byAddr(pageLabels(real.entries), real.entries);
  assert.ok(!Object.values(labels).includes("nameswallet"));
  assert.deepEqual(shared.map((e) => labels[e.address]).sort(), ["chunktech", "logos-pioneers", "names-browser", "names-wallet", "program-registry"]);
});

test("real snapshot: same names (vest x2, vesting_ui x2) get distinct labels", () => {
  // vesting_ui A1LF5Y holds lns:vest alone, so it keeps "vest"; the two `vest` entries slug to it too.
  assert.deepEqual(labelOf("vesting_ui").sort(), ["vest", "yayvesting"]);
  assert.deepEqual(labelOf("vest").sort(), ["vest-ag79", "vest-h4be"]);
  assert.deepEqual(labelOf("tablic"), ["tablic"]);
  assert.deepEqual(labelOf("lez_program_registry"), ["lez-program-registry"]);
  assert.deepEqual(labelOf("field_testimonial"), ["terricola"]);
});

test("labels don't depend on the order of the entries", () => {
  const want = byAddr(pageLabels(real.entries), real.entries);
  const rev = real.entries.slice().reverse();
  assert.deepEqual(byAddr(pageLabels(rev), rev), want);
  // A fixed shuffle (no Math.random, so a failure can be replayed).
  const shuffled = real.entries.map((e, i) => [sha(String(i)), e]).sort((a, b) => (a[0] < b[0] ? -1 : 1)).map(([, e]) => e);
  assert.deepEqual(byAddr(pageLabels(shuffled), shuffled), want);
});

test("labels: odd LNS names, titles and names still give valid, unique labels", () => {
  const A = "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry";
  const entries = [
    { address: A, name: "x_one", lns: "-bad" },
    { address: "4bfmZZZZyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "x_one", lns: "a--b" },
    { address: "9xyz5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "y", lns: "a".repeat(40) },
    { address: "8abc5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "../evil", app: { title: "日本語" } },
    { address: "7abc5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "z", app: { title: "A very long app title, much longer than any LNS label could be" } },
    { address: "6abc5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "" },
    {},
    null,
  ];
  const labels = pageLabels(entries);
  assert.equal(new Set(labels).size, entries.length);
  for (const l of labels) assert.match(l, LABEL_RE);
  // Two x_one entries whose addresses share the first 4 characters (lower case): 8 are used.
  assert.deepEqual(labels.slice(0, 2), ["x-one-4bfm5whu", "x-one-4bfmzzzz"]);
  assert.equal(labels[2], "y");
  assert.equal(labels[3], "evil");
  assert.ok(labels[4].length <= MAX_LABEL && labels[4].startsWith("a-very-long-app-title"));
  assert.equal(slug("Tablić"), "tablic");
  assert.equal(slug("lez_atomic_swap_maker"), "lez-atomic-swap-maker");
});

test("labels: a retired listing gives its LNS name to the live entry that shares it", () => {
  const live = { address: "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "tablic", lns: "tablic", tags: ["app"] };
  const retired = { address: "76U3J6BAB2pU5DdpdRDJ78rVNBzS5QriRfPdoiJZwChf", name: "tablic", lns: "tablic", tags: ["app", "in-trust", "delisted"] };
  assert.deepEqual(pageLabels([live, retired]), ["tablic", "tablic-76u3"]);
  assert.deepEqual(pageLabels([retired, live]), ["tablic-76u3", "tablic"]);
  // Two live entries with the same LNS name: neither gets it.
  assert.deepEqual(pageLabels([live, { ...retired, tags: ["app"] }]), ["tablic-4bfm", "tablic-76u3"]);
});

// ── pages ──

test("real snapshot: every page is under 10 KB, deterministic, and self-contained", () => {
  for (const e of real.entries) {
    const html = pageHtml(e);
    assert.ok(Buffer.byteLength(html) < KB10, `${e.name}: ${Buffer.byteLength(html)} bytes`);
    assert.equal(pageHtml(structuredClone(e)), html, `${e.name}: not deterministic`);
    assert.ok(!/<script|<img|<link|<iframe|<object|<embed|\ssrc=|\sstyle=|url\(|@import/i.test(html), `${e.name}: loads something`);
    assert.ok(!/<[^>]*\son[a-z]+=/i.test(html.replace(/="[^"]*"/g, '=""')), `${e.name}: event handler`);
    assert.ok(!html.includes(real.takenAt.slice(0, 16)) && !/generated/i.test(html), `${e.name}: snapshot time in page`);
  }
});

test("real snapshot: required parts (a11y basics, robots, links, details)", () => {
  for (const e of real.entries) {
    const html = pageHtml(e);
    assert.match(html, /^<!doctype html>\n<html lang="en">/);
    assert.match(html, /<title>[^<]+ · LEZ Program Registry<\/title>/);
    assert.equal((html.match(/<h1[ >]/g) ?? []).length, 1);
    assert.ok(!/<h[3-6][ >]/.test(html), "headings stay at h1/h2");
    assert.ok(html.includes('<meta name="viewport" content="width=device-width, initial-scale=1">'));
    assert.ok(html.includes('<meta name="robots" content="noindex">'));
    assert.match(html, /<svg [^>]*role="img" aria-label="Fingerprint pattern of entry [^"]+"/);
    assert.ok(html.includes("@media (prefers-color-scheme:dark)"));
    assert.ok(html.includes(`<a href="https://registry.nameswallet.app/e/${e.address}/" rel="nofollow noopener">`));
    assert.ok(html.includes('<a href="https://registry.nameswallet.app/register/" rel="nofollow noopener">List your own program</a>'));
    assert.ok(html.includes("Listed in the LEZ Program Registry."));
    // The page goes on the entry's own LNS name, so it never links to itself by lns://.
    assert.ok(!html.includes('href="lns://'));
    assert.equal(html.includes(`LNS name lns:${e.lns}`), !!e.lns);
    assert.equal(html.includes("https://nameswallet.app/apps/#install"), !!(e.isApp || e.app));
    for (const id of [e.program, e.address, e.idlRef.sha256]) assert.ok(html.includes(id));
    // Every link is https or lns://, and no two links share text.
    const hrefs = [...html.matchAll(/<a href="([^"]*)"/g)].map((m) => m[1]);
    assert.ok(hrefs.every((h) => /^(https:\/\/|lns:\/\/)/.test(h)), hrefs.join(" "));
    const texts = [...html.matchAll(/<a [^>]*>([^<]*)<\/a>/g)].map((m) => m[1]);
    assert.equal(new Set(texts).size, texts.length);
  }
});

test("real snapshot: repository links, flags and kinds", () => {
  const get = (name, pick = () => true) => pageHtml(real.entries.find((e) => e.name === name && pick(e)));
  assert.ok(get("tablic").includes('<a href="https://github.com/uNexpectedR/tablic" rel="nofollow noopener">Source code: github.com/uNexpectedR/tablic</a>'));
  // No app.repo or repoLink.repo: the entry's own source repository.
  assert.ok(get("ata").includes("Source code: github.com/logos-blockchain/lez-programs"));
  assert.ok(get("ridge_fire").includes("<li>Repository gone</li>"));
  assert.ok(get("parallel_shelf").includes("<li>Retired by its author</li>"));
  assert.ok(get("bubble").includes("<li>Unreleased</li>"));
  assert.ok(get("tablic").includes("Basecamp app · listed in trust for its developer"));
  assert.ok(get("lez_program_registry").includes("LEZ program · registered by its deployer"));
  assert.ok(get("ata").includes("LEZ program · community listing"));
  assert.ok(get("tablic").includes("By uNexpectedR · LNS name lns:tablic"));
  assert.ok(get("field_testimonial").includes("<p>LNS name lns:terricola</p>"));
  assert.ok(get("ata").includes("<p>By Logos (lez-programs)</p>"));
});

test("an LNS name with '--' (valid in LNS, not as a label) is named on the page; a bad one is not", () => {
  const e = { ...real.entries.find((x) => x.name === "tablic"), lns: "a--b" };
  assert.ok(pageHtml(e).includes("LNS name lns:a--b"));
  assert.ok(!pageHtml({ ...e, lns: "-ab" }).includes("lns:-ab"));
  assert.ok(!pageHtml({ ...e, lns: "a".repeat(33) }).includes("lns:aaaa"));
});

test("a page changes only when its entry does", () => {
  const e = real.entries.find((x) => x.name === "tablic");
  const html = pageHtml(e);
  // A push to an active repository moves pushedAt, which the page doesn't show.
  assert.equal(pageHtml({ ...e, activity: { pushedAt: "2026-12-27", state: "active" } }), html);
  assert.notEqual(pageHtml({ ...e, version: "0.6.4" }), html);
  assert.notEqual(pageHtml({ ...e, description: e.description + " More." }), html);
});

const evil = `<script>alert(1)</script>"><img src=x onerror=alert(2)>‮gnp.exe`;
const hostile = {
  address: "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry",
  kind: "community", program: evil, author: evil, name: evil, version: evil.repeat(10), description: evil.repeat(200),
  authorLabel: evil.repeat(20), lns: "evil", tags: ["app", evil], inTrust: true, frozen: true, revision: 2,
  registeredAt: 1796837561963, updatedAt: 9e99, isApp: false, freshness: "stale", idlRef: { sha256: evil, size: evil },
  source: { repo: "javascript:alert(3)" }, repoLink: { status: "linked", repo: "http://github.com/o/r" },
  activity: { pushedAt: evil, state: "quiet" },
  app: { title: evil.repeat(50), developer: evil.repeat(20), repo: "https://user:pw@evil.example/x", note: evil },
};

test("hostile entry: escaped, cut to length, no bad links, under 10 KB", () => {
  const html = pageHtml(hostile);
  assert.ok(Buffer.byteLength(html) < KB10, `${Buffer.byteLength(html)} bytes`);
  assert.ok(!/<script|<img/i.test(html));
  assert.ok(!/<[^>]*\son[a-z]+=/i.test(html.replace(/="[^"]*"/g, '=""')));
  assert.ok(!html.includes("‮") && html.includes("\\u{202e}"));
  assert.ok(!/href="(javascript:|http:|[^"]*user:pw@)/.test(html));
  assert.ok(!html.includes("Source code:"));
  assert.ok(html.includes("…"), "long text is cut");
  assert.ok(!html.includes("sha256 <"), "a bad IDL hash is left out");
  // Cutting never splits an escape: every & starts a whole entity.
  assert.ok(!/&(?!(amp|lt|gt|quot|#39|#96);)/.test(html.replace(/<style>[\s\S]*?<\/style>/, "")));
});

test("missing fields: a page still renders", () => {
  for (const e of [{}, null, { name: "x" }, { address: "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", tags: "nope", app: "nope", idlRef: null }]) {
    const html = pageHtml(e);
    assert.match(html, /<h1>[^<]+/);
    assert.ok(Buffer.byteLength(html) < KB10);
  }
  assert.ok(pageHtml({}).includes("<h1>Unnamed entry</h1>"));
  // Without a valid address there is no registry link (only the footer's register link).
  assert.ok(!pageHtml({ name: "x", address: "../../etc" }).includes("/e/"));
});

test("fit: whitespace collapsed, word boundary, whole escapes", () => {
  assert.equal(fit("a\n\n b\tc", 20), "a b c");
  assert.equal(fit("one two three four", 12), "one two…");
  assert.equal(fit("<<<<<<", 4, 100), "&lt;&lt;&lt;…");
  assert.equal(fit("<<<<<<", 4), "&lt;&lt;…", "the byte budget counts escaped bytes");
  assert.equal(fit("x".repeat(30), 10, 6), "xxx…");
});

// ── CLI ──

test("CLI: writes <label>/index.html and a sorted, deterministic manifest", () => {
  const out = mkdtempSync(join(tmpdir(), "lezreg-pages-"));
  try {
    const run = () => execFileSync(process.execPath, [join(HERE, "page.mjs"), FIXTURE, out], { encoding: "utf8" });
    assert.match(run(), /^47 pages -> /);
    const m1 = readFileSync(join(out, "manifest.json"), "utf8");
    const { pages } = JSON.parse(m1);
    assert.equal(pages.length, 47);
    assert.deepEqual(pages.map((p) => p.label), pages.map((p) => p.label).slice().sort());
    for (const p of pages) {
      const html = readFileSync(join(out, p.label, "index.html"), "utf8");
      assert.equal(sha(html), p.sha256);
      assert.equal(Buffer.byteLength(html), p.bytes);
      assert.ok(p.bytes < KB10);
    }
    // A label from an earlier run that no longer exists is removed; the same input gives the same bytes.
    const old = JSON.parse(m1);
    old.pages.push({ label: "gone-label", address: "x", sha256: "0", bytes: 0 });
    mkdirSync(join(out, "gone-label"));
    writeFileSync(join(out, "gone-label", "index.html"), "old");
    writeFileSync(join(out, "manifest.json"), JSON.stringify(old));
    run();
    assert.equal(readFileSync(join(out, "manifest.json"), "utf8"), m1);
    assert.ok(!existsSync(join(out, "gone-label")));
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});

test("writePages skips entries the browse site would skip (bad address or name)", () => {
  const out = mkdtempSync(join(tmpdir(), "lezreg-pages-"));
  try {
    const ok = real.entries[0];
    const m = writePages({ entries: [ok, { ...ok, address: "../../../etc" }, { ...ok, address: "5bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "../x" }] }, out);
    assert.deepEqual(m.pages.map((p) => p.address), [ok.address]);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
