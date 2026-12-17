// LEZ Program Registry browse site: search and filters on the index, the claim check on held-in-trust
// entries. Everything else works without this script. Text is set with textContent only.
const $ = (id) => document.getElementById(id);

// ── Search and filters ─────────────────────────────────────────────────────────────────────
const q = $("q");
const rows = [...document.querySelectorAll("[data-sec] .row")];
const secs = [...document.querySelectorAll("[data-sec]")];
/** How well a row matches the words (0 = not at all). Every word must start a word of the row's
 *  names (data-qa, 50 each) or other text (data-q, 10 each); the whole query equal to its names
 *  adds 100; a program id needs an exact prefix of 4+ characters (40). */
function score(qa, qt, id, words, whole) {
  const A = (" " + qa), T = (" " + qt);
  let s = 0;
  for (const w of words) {
    if (A.includes(" " + w)) s += 50;
    else if (T.includes(" " + w)) s += 10;
    else if (w.length >= 4 && id && id.startsWith(w)) s += 40;
    else return 0;
  }
  if (whole && qa === whole) s += 100;
  else if (whole && (" " + qa + " ").includes(" " + whole + " ")) s += 60;
  return s;
}
const norm = (v) => v.toLowerCase().replace(/[_\-./:]+/g, " ").replace(/\s+/g, " ").trim();
if (q && rows.length) {
  let chip = "";
  const chips = [...document.querySelectorAll("[data-chip]")];
  rows.forEach((r, i) => { r.dataset.i = String(i); });
  const apply = () => {
    const whole = norm(q.value);
    const words = whole ? whole.split(" ") : [];
    let shown = 0;
    for (const r of rows) {
      const f = r.dataset.f.split(" ");
      const sc = words.length ? score(r.dataset.qa || "", r.dataset.q || "", r.dataset.id || "", words, whole) : 1;
      r.dataset.s = String(sc);
      // Not-updated entries show under their own chip, or when searched for.
      const ok = sc > 0 && (!chip || f.includes(chip)) && (chip === "quiet" || words.length > 0 || !f.includes("quiet"));
      r.hidden = !ok;
      if (ok) shown++;
    }
    // Best matches first within each list; the original order otherwise.
    for (const list of new Set(rows.map((r) => r.parentElement))) {
      const kids = [...list.children].filter((c) => c.classList.contains("row"));
      kids.sort((a, b) => (words.length ? Number(b.dataset.s) - Number(a.dataset.s) : 0) || Number(a.dataset.i) - Number(b.dataset.i));
      for (const k of kids) list.appendChild(k);
    }
    for (const sec of secs) sec.hidden = !sec.querySelector(".row:not([hidden])");
    $("count").textContent = !chip && !words.length ? "" : shown ? `Showing ${shown} of ${rows.length}.` : "Nothing matches. Try fewer words, or show All.";
    const u = new URL(location.href);
    if (q.value) u.searchParams.set("q", q.value); else u.searchParams.delete("q");
    if (chip) u.searchParams.set("show", chip); else u.searchParams.delete("show");
    history.replaceState(null, "", u);
  };
  for (const b of chips) {
    b.addEventListener("click", () => {
      chip = b.dataset.chip;
      for (const c of chips) c.setAttribute("aria-pressed", String(c === b));
      apply();
    });
  }
  q.closest("form").addEventListener("submit", (ev) => ev.preventDefault());
  q.addEventListener("input", apply);
  const p = new URLSearchParams(location.search);
  if (p.get("q")) q.value = p.get("q");
  const start = chips.find((c) => c.dataset.chip === (p.get("show") ?? ""));
  if (start) start.click(); else apply();
}

// ── Copy the prompt for a coding agent ─────────────────────────────────────────────────────
{
  const btn = $("agent-copy");
  const text = $("agent-prompt");
  const res = $("agent-result");
  if (btn && text && res) {
    btn.addEventListener("click", async () => {
      btn.disabled = true;
      try {
        await navigator.clipboard.writeText(text.textContent);
        res.textContent = "Copied. Paste it into your agent.";
        btn.classList.add("done");
        setTimeout(() => btn.classList.remove("done"), 2500);
      } catch {
        text.hidden = false;
        res.textContent = "Couldn't copy: select the text and copy it by hand.";
      } finally {
        btn.disabled = false;
      }
    });
  }
}

// ── Claim a held-in-trust name ─────────────────────────────────────────────────────────────
// The same rule as the daily claim run: every line is `transfer lns:<name> to <account>` (blank
// lines and # comments aside), one per name, so one repository can hold the claims of several apps.
const claim = $("claim");
if (claim && claim.dataset.owner) {
  const name = claim.dataset.name;
  const acct = $("acct");
  const line = $("claim-line");
  const copy = $("claim-copy");
  const check = $("claim-check");
  const out = $("claim-result");
  const step3 = $("claim-step3");
  const B58 = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
  const bare = (s) => s.trim().replace(/^Public\//, "");
  const valid = () => B58.test(bare(acct.value));
  const text = () => `transfer lns:${name} to ${bare(acct.value)}`;
  const say = (msg, good) => { out.textContent = msg; out.className = good ? "res-ok" : "res-bad"; };
  acct.addEventListener("input", () => {
    const ok = valid();
    line.textContent = ok ? text() : `transfer lns:${name} to <your account>`;
    copy.disabled = check.disabled = !ok;
    if (step3) step3.classList.remove("step-ready");
    out.textContent = acct.value.trim() && !ok ? "That doesn't look like an account (Public/ followed by about 44 letters and digits)." : "";
    out.className = "res-bad";
  });
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(text() + "\n");
      say("Copied. Save it as .well-known/lns-claim.txt in your repository and commit it to the default branch.", true);
    } catch {
      say("Couldn't copy: select the line above and copy it by hand.", false);
    }
  });
  check.addEventListener("click", async () => {
    check.disabled = true;
    const label = check.textContent;
    check.textContent = "Checking…";
    if (step3) step3.classList.remove("step-ready");
    say("", true);
    try {
      const url = `https://raw.githubusercontent.com/${claim.dataset.owner}/${claim.dataset.repo}/HEAD/.well-known/lns-claim.txt`;
      const res = await fetch(url, { cache: "no-store", credentials: "omit", redirect: "error" });
      if (res.status === 404) return say("Not there yet: the repository has no .well-known/lns-claim.txt on its default branch. GitHub can take a minute to show a new commit.", false);
      if (res.status === 429) return say("GitHub is rate-limiting requests right now. Wait a minute and try again.", false);
      if (!res.ok) return say(`GitHub answered ${res.status}. Try again in a minute.`, false);
      const body = (await res.text()).slice(0, 4096);
      const lines = body.split(/\r?\n/).map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
      const accounts = new Set();
      for (const l of lines) {
        const parts = l.split(/\s+/);
        if (parts.length !== 4 || parts[0].toLowerCase() !== "transfer" || parts[2].toLowerCase() !== "to" || !parts[1].toLowerCase().startsWith("lns:"))
          return say("A line in the file isn't in the form: transfer lns:<name> to <account>. Every line must be.", false);
        if (parts[1].toLowerCase() === `lns:${name}`) accounts.add(bare(parts[3]));
      }
      if (!accounts.size) return say(`The file has no line for lns:${name}. Add the line above (one line per app).`, false);
      if (accounts.size > 1) return say(`The file names two different accounts for lns:${name}. Keep one line for it.`, false);
      if (![...accounts][0] || [...accounts][0] !== bare(acct.value)) return say("The file names a different account than the one you typed. The name goes to the account in the file.", false);
      if (step3) step3.classList.add("step-ready");
      say(`Found ✓ Your repository names ${bare(acct.value).slice(0, 6)}… for lns:${name}. At the next daily run (09:00 US Eastern) we register lns:${name} for a year and send it to that account, if nobody holds the name yet. Next: step 3 below.`, true);
    } catch {
      say("Couldn't reach GitHub. Check your connection and try again.", false);
    } finally {
      check.textContent = label;
      check.disabled = !valid();
    }
  });
}
