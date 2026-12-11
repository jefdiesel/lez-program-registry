// LEZ Program Registry browse site: search and filters on the index, the claim check on held-in-trust
// entries. Everything else works without this script. Text is set with textContent only.
const $ = (id) => document.getElementById(id);

// ── Search and filters ─────────────────────────────────────────────────────────────────────
const q = $("q");
const rows = [...document.querySelectorAll("#rows .row")];
if (q && rows.length) {
  let chip = "";
  const chips = [...document.querySelectorAll("[data-chip]")];
  const apply = () => {
    const words = q.value.toLowerCase().split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const r of rows) {
      const ok = (!chip || r.dataset.f.split(" ").includes(chip)) && words.every((w) => r.dataset.q.includes(w));
      r.hidden = !ok;
      if (ok) shown++;
    }
    $("count").textContent = shown === rows.length ? "" : `Showing ${shown} of ${rows.length}.`;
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

// ── Claim a held-in-trust name ─────────────────────────────────────────────────────────────
// The same rule as the Rust SDK's parse_claim_proof: exactly one line
// `transfer lns:<name> to <account>` (blank lines and # comments aside).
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
      if (lines.length !== 1) return say("The file must hold exactly one line: the transfer line above.", false);
      const parts = lines[0].split(/\s+/);
      if (parts.length !== 4 || parts[0].toLowerCase() !== "transfer" || parts[2].toLowerCase() !== "to") return say("The file's line isn't in the form: transfer lns:<name> to <account>.", false);
      if (parts[1].toLowerCase() !== `lns:${name}`) return say(`The file names ${parts[1]}, not lns:${name}.`, false);
      if (bare(parts[3]) !== bare(acct.value)) return say("The file names a different account than the one you typed. The name goes to the account in the file.", false);
      if (step3) step3.classList.add("step-ready");
      say(`Found ✓ Your repository names ${bare(acct.value).slice(0, 6)}… for lns:${name}. At 09:00 US Eastern we register lns:${name} (if nobody holds it yet) and transfer it to that account for free. Next: step 3 below.`, true);
    } catch {
      say("Couldn't reach GitHub. Check your connection and try again.", false);
    } finally {
      check.textContent = label;
      check.disabled = !valid();
    }
  });
}
