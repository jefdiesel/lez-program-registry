// node tools/browse/browse.test.mjs: builds the site from a hostile snapshot and checks that nothing
// from the chain reaches a page unescaped (entries are written by anyone).
import { readFileSync, readdirSync, statSync, mkdtempSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

const out = mkdtempSync(join(tmpdir(), "lezreg-browse-"));
process.argv.push("--out", out);
const { build, safeUrl, esc } = await import("./build.mjs");

let failed = 0;
const check = (what, ok) => {
  if (!ok) failed++;
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
};

const evil = `<script>alert(1)</script>"><img src=x onerror=alert(2)>‮gnp.exe`;
const A = "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry";
const base = {
  seq: 1, kind: "community", program: A, author: A, registrant: A, version: "1.0.0", authorLabel: evil, lns: "evil",
  tags: ["in-trust", "app"], inTrust: true, frozen: false, revision: 1, registeredAt: 1796837561963, updatedAt: 1796837561963,
  imageId: "00", build: { binary: evil }, idlRef: { sha256: "00", size: 1 }, isApp: false, header: null, freshness: "no-program",
  idl: { kind: "ok", status: "ok", format: evil, from: "git", calls: [{ name: evil, args: [{ name: evil, label: evil }] }] },
  repoLink: { status: "no-author", repo: "javascript:alert(3)", ref: "HEAD", path: evil },
};
const snap = {
  format: "lezreg-browse/1", takenAt: "2026-12-11T17:00:00Z", rpc: "https://testnet.lez.logos.co", registry: A, lastBlock: 1, total: 3, git: true,
  entries: [
    { ...base, address: A, name: "evil", description: evil, source: { repo: "javascript:alert(3)", commit: "ab", dockerRoot: "." },
      app: { title: evil, developer: evil, repo: null, catalog: "https://user:pw@evil.example/x", needs: [evil], release: { version: evil, page: "https://evil.example/\"onmouseover=alert(4)", files: [{ file: evil, sha256: evil }] }, note: evil, trust: { holder: evil, claimRepo: "https://github.com/o/r" } } },
    { ...base, address: "../../../etc", name: "x" },
    { ...base, address: "5bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "../x" },
  ],
};

const n = build(snap);
check("entries with a bad address or name get no page", n === 1);
const files = [];
const walk = (d) => readdirSync(d).forEach((f) => (statSync(join(d, f)).isDirectory() ? walk(join(d, f)) : files.push(join(d, f))));
walk(out);
const html = files.filter((f) => f.endsWith(".html")).map((f) => readFileSync(f, "utf8")).join("\n");
check("no injected script tag", !/<script>alert/i.test(html) && (html.match(/<script /g) ?? []).every(Boolean) && !html.includes("<script>"));
// Attribute values are escaped (no raw quote inside), so blanking them leaves only real markup.
const markup = html.replace(/="[^"]*"/g, '=""');
check("no injected element or attribute", !/<img|<[^>]*\son[a-z]+=/i.test(markup));
check("no javascript: link", !/href="javascript:/i.test(html));
check("no credentials in a link", !/href="[^"]*user:pw@/.test(html));
check("bidi override shown as an escape", !html.includes("‮") && html.includes("\\u{202e}"));
check("the claim box is there with 3-step flow and register link",
  html.includes('id="claim"') && html.includes("github.com/o/r") && html.includes('id="claim-step3"') && html.includes("../../register/?repo=https%3A%2F%2Fgithub.com%2Fo%2Fr") && html.includes("09:00 US Eastern") && html.includes("for one year, paid by us") && html.includes("Want it removed instead?"));
check("no inline script or handler anywhere", !/<script>[^<]/.test(html) && !/\son[a-z]+="/i.test(html));
check("safeUrl refuses odd URLs", [safeUrl("http://a.com"), safeUrl("https://127.0.0.1/x"), safeUrl("https://a.com/x?y"), safeUrl("https://a.com/\"x")].every((x) => x === null) && safeUrl("https://github.com/o/r") === "https://github.com/o/r");
check("esc escapes the five", esc(`<>&"'`) === "&lt;&gt;&amp;&quot;&#39;");
const lnsPage = join(out, "e", A, "lns-page.html");
check("an entry with an LNS name gets its page file and the set-page box",
  files.includes(lnsPage) && html.includes('id="lns-page"') && html.includes("names set-page evil lns-page.html") && html.includes("https://evil.lnsweb.online/") && html.includes(`../../e/${A}/lns-page.html`));
check("the LNS page file has no script and no link to itself", !/<script/i.test(readFileSync(lnsPage, "utf8")) && !readFileSync(lnsPage, "utf8").includes('href="lns://'));
check("a title with shell characters is left out of the command", !/set-page evil lns-page\.html --title/.test(html));
const headers = readFileSync(join(out, "_headers"), "utf8");
check("CSP header has no unsafe-inline", /script-src 'self'/.test(headers) && !/unsafe/.test(headers));
check("LNS page files download instead of opening, also at the redirected path without .html",
  headers.includes('/e/*/lns-page.html\n  Content-Disposition: attachment; filename="lns-page.html"') && headers.includes('/e/*/lns-page\n  Content-Disposition: attachment; filename="lns-page.html"'));
check("CSP connect-src allows self, raw GitHub, GitLab, Codeberg",
  /connect-src 'self' https:\/\/raw\.githubusercontent\.com https:\/\/gitlab\.com https:\/\/codeberg\.org/.test(headers));
const regHtml = readFileSync(join(out, "register", "index.html"), "utf8");
check("register page builds with register.js and no inline script",
  regHtml.includes('id="reg-form"') && regHtml.includes('src="../assets/register.js"') && !/<script>/.test(regHtml));
check("header has a Register your app button to register/",
  readFileSync(join(out, "index.html"), "utf8").includes('<a class="btn btn-go" href="./register/">Register your app</a>'));
check("agent.md is published as markdown and the register page offers the prompt",
  readFileSync(join(out, "agents.md"), "utf8").includes("Never add `--yes` yourself") && readFileSync(join(out, "_headers"), "utf8").includes("/agents.md\n  Content-Type: text/markdown") &&
  readFileSync(join(out, "register", "index.html"), "utf8").includes('id="agent-copy"'));
check("every entry has a fingerprint with no inline style",
  /<svg class="glyph g[0-5]"/.test(readFileSync(join(out, "index.html"), "utf8")) && !/ style=/.test(readFileSync(join(out, "index.html"), "utf8")));
check("sdk/js files copied to assets/",
  files.some((f) => f.endsWith("/assets/lezreg.js")) && files.some((f) => f.endsWith("/assets/app_registry.js")) && files.some((f) => f.endsWith("/assets/register.js")));

// ── developer pages ──
{
  const { devStatus, devPrompt, repoKey, repoUrl } = await import("./build.mjs");
  const E = (name, repo, inTrust, isApp = true, extra = {}) => ({ name, isApp, inTrust, tags: inTrust ? ["app", "in-trust"] : ["app"], source: { repo }, address: name + "Addr", lns: name, ...extra });
  const dev = { slug: "x", name: "X", github: "X", apps: [
    { title: "Bubble", module: "bubble", repo: "X/bubble2rln" },
    { title: "Arcade", module: "arcade", repo: "X/gamekit" },
    { title: "Skyway", module: "skyway", repo: "X/gamekit" },
    { title: "Kym", module: "kym", repo: "X/kym" },
  ], programs: [{ title: "wall", repo: "X/joke-wall" }] };
  const entries = [
    E("bubble", "https://github.com/x/bubble2rln/", true),
    E("arcade", "https://github.com/X/gamekit", false),
    E("other", "https://github.com/X/gamekit", false),
    E("kym_old", "https://github.com/X/kym", false, true, { tags: ["app", "delisted"] }),
    E("wallprog", "https://github.com/X/joke-wall.git", false, false),
  ];
  const { apps, programs } = devStatus(dev, entries);
  const st = Object.fromEntries(apps.map((a) => [a.module, a.state]));
  check("dev: held in trust", st.bubble === "held");
  check("dev: registered by module name in a shared repo", st.arcade === "registered");
  check("dev: shared repo, other module not matched", st.skyway === "new");
  check("dev: delisted entry doesn't count", st.kym === "new");
  check("dev: program by repo", programs[0].state === "registered");
  check("dev: repoKey normalises", repoKey("https://GitHub.com/X/a.git/") === repoKey("X/a") && repoUrl("X/a") === "https://github.com/X/a");
  const pr = devPrompt(apps, programs);
  check("dev prompt: claim first, then the rest, case kept", pr.includes("agents.md") && pr.includes("lns:bubble") && pr.includes("https://github.com/X/gamekit") && pr.includes("https://github.com/X/kym") && !pr.includes("joke-wall") && pr.indexOf("lns:bubble") < pr.indexOf("Not in the registry yet"));
}
{
  // Not updated in 90 days: labelled, left out of All, shown under its own chip; a bad date stays out of the page.
  const B = "5bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry";
  const plain = { ...base, authorLabel: "", inTrust: false, tags: ["app"], isApp: true, freshness: "app", description: "d", source: { repo: "https://github.com/o/r", commit: "ab", dockerRoot: "." }, app: null };
  build({ ...snap, total: 3, entries: [
    { ...plain, address: A, name: "live_app", activity: { pushedAt: "2026-12-01", state: "active" } },
    { ...plain, address: B, name: "quiet_app", activity: { pushedAt: "2026-01-05", state: "quiet" } },
    { ...plain, address: "4cfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", name: "gone_app", activity: { pushedAt: evil, state: "gone" } },
  ] });
  const ix = readFileSync(join(out, "index.html"), "utf8");
  const rowOf = (name) => ix.split("<li ").find((r) => r.includes(`e/`) && r.includes(name)) ?? "";
  check("quiet: hidden by default with the quiet filter", /^class="row tile" hidden data-f="app quiet"/.test(rowOf("quiet_app")));
  check("quiet: active app not hidden", !rowOf("live_app").includes(" hidden "));
  check("quiet: chip and All count", ix.includes("All 1</button>") && ix.includes('data-chip="quiet" aria-pressed="false">Not updated recently 2</button>'));
  check("quiet: label with month", ix.includes("Not updated since Jan 2026") && ix.includes("Repository gone"));
  const ep = readFileSync(join(out, "e", B, "index.html"), "utf8");
  check("quiet: entry page says why", ep.includes("Not updated since Jan 2026: it may no longer be maintained"));
  check("quiet: bad date never reaches a page", !readFileSync(join(out, "index.html"), "utf8").includes("<script>alert"));
}
console.log(failed ? `${failed} FAILED` : "ALL PASS");
process.exit(failed ? 1 : 0);
