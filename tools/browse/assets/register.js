// LEZ Program Registry browse site: "Register yours" page.
// Reads a repository's lezreg.toml (or lezreg/<name>.toml), its IDL file, and metadata.json at
// HEAD straight from the forge (GitHub, GitLab, or Codeberg), and checks the site's own
// snapshot.json. No account, no login, no server. Text is set with textContent only.
import {
  gitForge,
  gitRawUrl,
  resolveRepoPath,
  parseProjectFile,
  projectAccount,
  parseIdl,
  readCapped,
  MAX_PROJECT_FILE,
  MAX_IDL,
} from "./lezreg.js";
import {
  parseRepoMetadata,
  parseLnsAuthorClaim,
  cleanInlineText,
  shellQuote,
  MAX_METADATA_BYTES,
} from "./app_registry.js";

const REGISTRY_NAME = /^[a-z0-9][a-z0-9._-]{0,31}$/;
const B58 = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const UTF8 = new TextDecoder("utf-8", { fatal: true });

export function cleanText(s) {
  return cleanInlineText(String(s ?? ""));
}

/** Canonical https repository URL for a parsed forge. */
export function canonicalRepoUrl(forge) {
  if (!forge) return "";
  if (forge.kind === "github") return `https://github.com/${forge.owner}/${forge.repo}`;
  return forge.base;
}

function isRateLimited(res) {
  if (res.status === 429) return true;
  if (res.status === 403) {
    const rem = res.headers?.get?.("x-ratelimit-remaining");
    if (rem !== null && rem !== undefined && String(rem).trim() === "0") return true;
  }
  return false;
}

async function fetchForgeFile(get, url, cap) {
  let res;
  try {
    res = await get(url, { cache: "no-store", credentials: "omit", redirect: "error" });
  } catch {
    return { status: "error", error: "Couldn't reach the repository host. Check the URL and your connection, or use lezreg on the command line." };
  }
  if (res.status === 404) return { status: "missing" };
  if (isRateLimited(res)) return { status: "rate-limited", error: "Rate-limited by the repository host. Wait a minute and try again." };
  if (res.status >= 300 && res.status < 400) {
    return { status: "error", error: `The host answered HTTP ${res.status} (redirects are not followed; the repository may have moved).` };
  }
  if (!res.ok) return { status: "error", error: `The host answered HTTP ${res.status}.` };
  try {
    const bytes = await readCapped(res, cap);
    return { status: "ok", bytes };
  } catch (e) {
    return { status: "error", error: cleanText(e?.message || "file is too large") };
  }
}

/** Look up an entry in snapshot.json by program id or entry name (case-insensitive). */
const sameRepo = (a, b) => {
  const norm = (u) => String(u ?? "").trim().toLowerCase().replace(/\/+$/, "").replace(/\.git$/, "");
  return Boolean(norm(a)) && norm(a) === norm(b);
};

export function findInSnapshot(snapshot, { programId = "", name = "", repo = "" } = {}) {
  if (!snapshot || !Array.isArray(snapshot.entries)) return [];
  const wantProg = B58.test(programId) ? programId : "";
  const wantName = name ? name.toLowerCase() : "";
  if (!wantProg && !wantName && !repo) return [];
  const matches = [];
  for (const e of snapshot.entries) {
    if (!e || !B58.test(String(e.address ?? ""))) continue;
    const byProg = Boolean(wantProg && e.program === wantProg);
    const byName = Boolean(wantName && String(e.name ?? "").toLowerCase() === wantName);
    const byRepo = Boolean(repo && sameRepo(e.source?.repo, repo));
    if (!byProg && !byName && !byRepo) continue;
    const kind = e.kind === "deployer" ? "deployer entry" : e.inTrust ? "held in trust" : "community entry";
    matches.push({
      address: String(e.address),
      name: cleanText(e.name),
      version: cleanText(e.version),
      kind,
      matchedBy: byProg ? "program" : byName ? "name" : "repository",
      href: `../e/${String(e.address)}/`,
    });
  }
  return matches;
}

/**
 * Inspects a repository at HEAD using the given `fetch` and optional registry `snapshot`.
 * Pure logic: no DOM access, never throws.
 */
export async function inspectRepository({ repoUrl, programName = "", snapshot = null, fetch: f } = {}) {
  const get = f ?? globalThis.fetch.bind(globalThis);
  const rawUrl = String(repoUrl ?? "").trim();
  const forge = gitForge(rawUrl);
  if (!forge) {
    return {
      ok: false,
      error: "Not a repository URL. Paste an https:// address on GitHub, GitLab or Codeberg (for example https://github.com/owner/repo).",
    };
  }
  const progName = String(programName ?? "").trim();
  if (progName && !REGISTRY_NAME.test(progName)) {
    return {
      ok: false,
      error: "Program name must be 1–32 lowercase letters, digits, '.', '_' or '-', starting with a letter or digit.",
    };
  }
  const repo = canonicalRepoUrl(forge);
  const slug = repo.replace(/^https:\/\//, "");

  // 1. Project file: lezreg/<name>.toml (if programName given), else lezreg.toml.
  const candidates = progName ? [`lezreg/${progName}.toml`, "lezreg.toml"] : ["lezreg.toml"];
  let projectState = { status: "missing", path: candidates[0] };
  for (const path of candidates) {
    const res = await fetchForgeFile(get, gitRawUrl(forge, "HEAD", path), MAX_PROJECT_FILE);
    if (res.status === "rate-limited") return { ok: false, rateLimited: true, error: res.error };
    if (res.status === "missing") continue;
    if (res.status === "error") {
      projectState = { status: "error", path, error: res.error };
      break;
    }
    let text;
    try {
      text = UTF8.decode(res.bytes);
    } catch {
      projectState = { status: "invalid", path, error: "file is not valid UTF-8 text" };
      break;
    }
    let parsed;
    try {
      parsed = parseProjectFile(text);
    } catch (e) {
      projectState = { status: "invalid", path, error: cleanText(e?.message || "invalid TOML") };
      break;
    }
    if (progName && path === "lezreg.toml" && parsed.name && parsed.name !== progName) {
      projectState = { status: "other-program", path, foundName: cleanText(parsed.name), wantedName: progName };
      break;
    }
    projectState = { status: "found", path, data: parsed };
    break;
  }

  // 2. metadata.json at HEAD (for Basecamp apps).
  let metaState = { status: "missing" };
  const metaRes = await fetchForgeFile(get, gitRawUrl(forge, "HEAD", "metadata.json"), MAX_METADATA_BYTES);
  if (metaRes.status === "rate-limited") return { ok: false, rateLimited: true, error: metaRes.error };
  if (metaRes.status === "error") {
    metaState = { status: "error", error: metaRes.error };
  } else if (metaRes.status === "ok") {
    try {
      const text = UTF8.decode(metaRes.bytes);
      metaState = { status: "found", data: parseRepoMetadata(text) };
    } catch (e) {
      metaState = { status: "invalid", error: cleanText(e?.message || "invalid metadata.json") };
    }
  }

  // 3. IDL file referenced by [program] idl (when project file was found).
  let idlState = null;
  if (projectState.status === "found") {
    const rawIdl = projectState.data.idl;
    if (!rawIdl) {
      idlState = { status: "not-set" };
    } else {
      const baseDir = projectState.path.includes("/") ? projectState.path.split("/").slice(0, -1) : [];
      let idlPath = "";
      try {
        idlPath = resolveRepoPath(baseDir, rawIdl).join("/");
      } catch (e) {
        idlState = { status: "invalid-path", rawPath: cleanText(rawIdl), error: cleanText(e?.message || "invalid path") };
      }
      if (idlPath) {
        const idlRes = await fetchForgeFile(get, gitRawUrl(forge, "HEAD", idlPath), MAX_IDL);
        if (idlRes.status === "rate-limited") return { ok: false, rateLimited: true, error: idlRes.error };
        if (idlRes.status === "missing") {
          idlState = { status: "missing", path: idlPath };
        } else if (idlRes.status === "error") {
          idlState = { status: "error", path: idlPath, error: idlRes.error };
        } else {
          const parsedIdl = parseIdl(idlRes.bytes);
          if (parsedIdl.kind === "ok") {
            idlState = { status: "ok", path: idlPath, format: parsedIdl.format, calls: parsedIdl.calls.length };
          } else if (parsedIdl.kind === "unknown-format") {
            idlState = { status: "unknown-format", path: idlPath };
          } else {
            idlState = { status: "invalid", path: idlPath, error: cleanText(parsedIdl.status) };
          }
        }
      }
    }
  }

  // 4. Entry summary.
  const proj = projectState.status === "found" ? projectState.data : null;
  const meta = metaState.status === "found" ? metaState.data : null;
  const kind = proj && meta
    ? "both"
    : proj
      ? "program"
      : meta
        ? "app"
        : projectState.status === "invalid"
          ? "invalid-project"
          : "none";

  const programId = proj && proj.program ? (projectAccount(proj.program) ?? "") : "";
  const programIdRaw = proj && proj.program ? cleanText(proj.program) : "";
  const author = proj && proj.author ? (projectAccount(proj.author) ?? "") : "";
  const authorRaw = proj && proj.author ? cleanText(proj.author) : "";
  const metaClaim = meta?.author ? parseLnsAuthorClaim(meta.author) : { ok: true, name: null };
  const lnsName = metaClaim.ok && metaClaim.name ? metaClaim.name : "";

  const entry = {
    kind,
    name: cleanText(proj?.name || meta?.name || progName || ""),
    version: cleanText(proj?.version || meta?.version || ""),
    description: cleanText(proj?.description || meta?.description || ""),
    idlPath: idlState?.path || cleanText(proj?.idl || ""),
    programId,
    programIdRaw,
    author,
    authorRaw,
    metadataAuthor: cleanText(meta?.author || ""),
    lnsName,
  };

  const snapshotLoaded = Boolean(snapshot && Array.isArray(snapshot.entries));
  const matches = snapshotLoaded ? findInSnapshot(snapshot, { programId: entry.programId, name: entry.name, repo }) : [];

  const result = {
    ok: true,
    repo,
    slug,
    forgeKind: forge.kind,
    project: projectState,
    metadata: metaState,
    idl: idlState,
    entry,
    snapshotLoaded,
    matches,
  };
  result.checks = buildChecks(result);
  result.instructions = buildInstructions(result);
  return result;
}

/** Plain-language check rows for an inspection result. */
export function buildChecks(r) {
  const checks = [];
  const { entry, project, metadata, idl, snapshotLoaded, matches } = r;

  // 1. Project file found.
  if (project.status === "found") {
    checks.push({ id: "project", ok: true, tone: "ok", text: `Project file found (${cleanText(project.path)}).` });
  } else if (project.status === "invalid") {
    checks.push({ id: "project", ok: false, tone: "bad", text: `Project file ${cleanText(project.path)} could not be read: ${project.error}.` });
  } else if (project.status === "other-program") {
    checks.push({
      id: "project",
      ok: false,
      tone: "bad",
      text: `lezreg.toml is for "${project.foundName}", not "${project.wantedName}". Put "${project.wantedName}" in lezreg/${project.wantedName}.toml.`,
    });
  } else if (project.status === "error") {
    checks.push({ id: "project", ok: false, tone: "bad", text: `Couldn't read ${cleanText(project.path)}: ${project.error}` });
  } else if (entry.kind === "app") {
    checks.push({ id: "project", ok: true, tone: "ok", text: "No lezreg.toml (not needed for a Basecamp app with no LEZ program)." });
  } else {
    checks.push({ id: "project", ok: false, tone: "bad", text: `No ${cleanText(project.path)} found on the default branch. Run lezreg init --detect to create one.` });
  }

  // 2. [deploy] author set (or metadata.json author for app-only).
  const authorLine = 'author = "Public/<your account>"';
  if (project.status === "found") {
    if (entry.author) {
      checks.push({ id: "author", ok: true, tone: "ok", text: `[deploy] author is set (Public/${entry.author}) — the entry will show Repo linked.` });
    } else if (entry.authorRaw) {
      checks.push({
        id: "author",
        ok: false,
        tone: "bad",
        text: `[deploy] author ("${entry.authorRaw}") is not a valid public account id — the entry would show "Not linked". Replace it under [deploy] in ${cleanText(project.path)} with:`,
        copyText: authorLine,
        copyLabel: "Copy author line",
      });
    } else {
      checks.push({
        id: "author",
        ok: false,
        tone: "bad",
        text: `[deploy] author is not set — the entry would show "Not linked". Add this line under [deploy] in ${cleanText(project.path)} and commit it:`,
        copyText: authorLine,
        copyLabel: "Copy author line",
      });
    }
    if (entry.programIdRaw && !entry.programId) {
      checks.push({
        id: "program-id",
        ok: false,
        tone: "bad",
        text: `[deploy] program ("${entry.programIdRaw}") is not a valid account id.`,
      });
    }
  } else if (entry.kind === "app") {
    if (entry.lnsName) {
      checks.push({ id: "author", ok: true, tone: "ok", text: `metadata.json names publisher lns:${entry.lnsName}.` });
    } else {
      checks.push({
        id: "author",
        ok: false,
        tone: "warn",
        text: 'metadata.json has no "author": "lns:<name>" yet — the app will show as Listed until you add your LNS name:',
        copyText: '"author": "lns:<your-name>"',
        copyLabel: "Copy author field",
      });
    }
  } else {
    checks.push({
      id: "author",
      ok: false,
      tone: "bad",
      text: 'No [deploy] author yet — without it, a program entry shows "Not linked". Add this under [deploy] in lezreg.toml:',
      copyText: authorLine,
      copyLabel: "Copy author line",
    });
  }

  // 3. IDL file exists at its path.
  if (project.status === "found") {
    if (idl?.status === "ok") {
      checks.push({
        id: "idl",
        ok: true,
        tone: "ok",
        text: `IDL file found at ${cleanText(idl.path)} (${idl.format}, ${idl.calls} ${idl.calls === 1 ? "call" : "calls"}).`,
      });
    } else if (idl?.status === "unknown-format") {
      checks.push({ id: "idl", ok: true, tone: "ok", text: `IDL file found at ${cleanText(idl.path)} (valid JSON, format not recognised).` });
    } else if (idl?.status === "not-set") {
      checks.push({ id: "idl", ok: false, tone: "bad", text: `[program] idl is not set in ${cleanText(project.path)}. Add idl = "idl/<name>.json" under [program].` });
    } else if (idl?.status === "invalid-path") {
      checks.push({ id: "idl", ok: false, tone: "bad", text: `[program] idl path ("${idl.rawPath}") is not valid: ${idl.error}.` });
    } else if (idl?.status === "missing") {
      checks.push({ id: "idl", ok: false, tone: "bad", text: `IDL file not found at ${cleanText(idl.path)}. Commit it at that path or update [program] idl.` });
    } else if (idl?.status === "invalid") {
      checks.push({ id: "idl", ok: false, tone: "bad", text: `IDL file at ${cleanText(idl.path)} is not a usable JSON IDL: ${idl.error}.` });
    } else if (idl?.status === "error") {
      checks.push({ id: "idl", ok: false, tone: "bad", text: `Couldn't read IDL file at ${cleanText(idl.path)}: ${idl.error}` });
    }
  } else if (entry.kind === "app") {
    checks.push({ id: "idl", ok: true, tone: "ok", text: "No program IDL needed (Basecamp apps use an app descriptor instead)." });
  } else {
    checks.push({ id: "idl", ok: false, tone: "bad", text: "No IDL path to check until lezreg.toml is committed." });
  }

  // 4. Already in the registry?
  if (!snapshotLoaded) {
    checks.push({ id: "registry", ok: false, tone: "warn", text: "Couldn't check the registry snapshot right now." });
  } else if (matches.length > 0) {
    checks.push({
      id: "registry",
      ok: true,
      tone: "ok",
      text: `Already in the registry (${matches.length === 1 ? "1 matching entry" : `${matches.length} matching entries`}):`,
      links: matches,
    });
  } else {
    checks.push({ id: "registry", ok: true, tone: "ok", text: "Not in the registry yet." });
  }

  // 5. Program or app.
  if (entry.kind === "both") {
    checks.push({ id: "kind", ok: true, tone: "ok", text: `Program and Basecamp app (has both ${cleanText(project.path)} and metadata.json).` });
  } else if (entry.kind === "program") {
    checks.push({ id: "kind", ok: true, tone: "ok", text: `LEZ program (${cleanText(project.path)} found).` });
  } else if (entry.kind === "app") {
    checks.push({ id: "kind", ok: true, tone: "ok", text: "Basecamp app (metadata.json only — no on-chain program of its own)." });
  } else if (metadata.status === "invalid") {
    checks.push({ id: "kind", ok: false, tone: "bad", text: `metadata.json is not valid: ${metadata.error}.` });
  } else if (metadata.status === "error") {
    checks.push({ id: "kind", ok: false, tone: "bad", text: `Couldn't read metadata.json: ${metadata.error}` });
  } else {
    checks.push({ id: "kind", ok: false, tone: "bad", text: "Neither lezreg.toml nor metadata.json was found on the default branch." });
  }

  return checks;
}

/**
 * The prompt a developer pastes into their coding agent: it points the agent at agent.md and
 * names the repository (or "this repository"). Only a canonical forge URL is put in.
 */
export function agentPrompt(repoUrl = "") {
  const forge = gitForge(String(repoUrl ?? "").trim());
  const repo = forge ? canonicalRepoUrl(forge) : "";
  return `Help me register this project in the LEZ Program Registry on the Logos LEZ testnet. Read https://registry.nameswallet.app/agents.md first and follow it step by step. My repository: ${repo || "this repository"}. Never handle my keys, and stop at each dry run so I can send it myself.`;
}

/** Plain Basecamp and command-line instructions for registering this repository. */
export function buildInstructions(r) {
  const { repo, project, entry } = r;
  const basecamp = {
    steps: [
      "Open the Registry app in Basecamp and press + Add.",
      "Fill in the form from this repository (newer versions of the app fill it for you).",
      "Check what would be written and approve once.",
    ],
    copyRepo: repo,
  };

  const commands = [];
  const configFlag = project.status === "found" && project.path && project.path !== "lezreg.toml"
    ? ` --config ${shellQuote(project.path)}`
    : "";

  if (entry.kind === "app") {
    commands.push({
      label: "Register this Basecamp app (dry run by default)",
      command: `lezreg add ${shellQuote(repo)} --network testnet`,
    });
  } else {
    if (project.status !== "found") {
      commands.push({
        label: "1. Create lezreg.toml in your repository and commit it",
        command: "lezreg init --detect --author Public/<your-account>",
      });
    }
    if (entry.programId) {
      commands.push({
        label: "Preview registering this deployed program",
        command: `lezreg adopt ${shellQuote(entry.programId)}${configFlag} --network testnet --dry-run`,
      });
    } else {
      commands.push({
        label: project.status !== "found"
          ? "2. Preview publishing it (or use lezreg adopt <PROGRAM_ID> --network testnet --dry-run if already deployed)"
          : "Preview publishing this program (or use lezreg adopt <PROGRAM_ID> --network testnet --dry-run if already deployed)",
        command: `lezreg publish${configFlag} --network testnet --dry-run`,
      });
    }
  }

  const note = entry.kind === "app"
    ? "The dry run sends nothing and prints a plan SHA-256. Read what it would write and its fee, then add --yes --plan-sha256 <hash> yourself when you are ready to send it."
    : "The dry run sends nothing. Read what it would write and its fee, then add --yes yourself when you are ready to send it.";

  return { basecamp, cli: { commands, note } };
}

// ── Browser UI ───────────────────────────────────────────────────────────────────────────

if (typeof document !== "undefined") {
  const $ = (id) => document.getElementById(id);
  const form = $("reg-form");
  const repoInput = $("reg-repo");
  const nameInput = $("reg-name");
  const checkBtn = $("reg-check");
  const statusEl = $("reg-status");
  const outEl = $("reg-out");

  if (form && repoInput && checkBtn && statusEl && outEl) {
    let snapshotPromise = null;
    const loadSnapshot = () => {
      if (!snapshotPromise) {
        snapshotPromise = fetch("../snapshot.json", { credentials: "omit", redirect: "error" })
          .then((res) => (res.ok ? res.json() : null))
          .catch(() => null);
      }
      return snapshotPromise;
    };

    const el = (tag, cls, text) => {
      const node = document.createElement(tag);
      if (cls) node.className = cls;
      if (text !== undefined) node.textContent = text;
      return node;
    };

    const makeCopyButton = (label, value) => {
      const wrap = el("span", "copy-wrap");
      const btn = el("button", "btn-copy", label);
      btn.type = "button";
      const note = el("span", "copy-note");
      note.setAttribute("role", "status");
      btn.addEventListener("click", async () => {
        btn.disabled = true;
        try {
          await navigator.clipboard.writeText(value);
          note.textContent = "Copied.";
          note.className = "copy-note res-ok";
        } catch {
          note.textContent = "Couldn't copy: select the text and copy it by hand.";
          note.className = "copy-note res-bad";
        } finally {
          btn.disabled = false;
        }
      });
      wrap.append(btn, note);
      return wrap;
    };

    const renderResult = (r) => {
      outEl.replaceChildren();
      if (!r.ok) {
        statusEl.textContent = r.error;
        statusEl.className = "res-bad";
        return;
      }
      statusEl.textContent = `Read ${r.slug} at HEAD.`;
      statusEl.className = "res-ok";

      // Section 1: What the entry would hold.
      const secEntry = el("section", "reg-card");
      secEntry.append(el("h2", "", "What the entry would hold"));
      const dl = el("dl", "facts");
      const addFact = (k, v, mono = false) => {
        dl.append(el("dt", "", k));
        dl.append(el("dd", mono ? "mono" : "", v || "(not set)"));
      };
      addFact("Name", r.entry.name, true);
      addFact("Version", r.entry.version);
      addFact("Description", r.entry.description);
      addFact("IDL path", r.entry.kind === "app" ? "(app descriptor — no program IDL)" : r.entry.idlPath, true);
      addFact("Program id", r.entry.programId || (r.entry.programIdRaw ? `${r.entry.programIdRaw} (invalid)` : r.entry.kind === "app" ? "(none — Basecamp app)" : "(not set)"), true);
      addFact(
        "Author",
        r.entry.author
          ? `Public/${r.entry.author}`
          : r.entry.authorRaw
            ? `${r.entry.authorRaw} (invalid)`
            : r.entry.metadataAuthor || "(not set)",
        Boolean(r.entry.author || r.entry.authorRaw),
      );
      secEntry.append(dl);
      outEl.append(secEntry);

      // Section 2: Checks.
      const secChecks = el("section", "reg-card");
      secChecks.append(el("h2", "", "Checks"));
      const ul = el("ul", "check-list");
      for (const c of r.checks) {
        const li = el("li", `check-item check-${c.tone}`);
        const mark = c.tone === "ok" ? "✓ " : c.tone === "warn" ? "! " : "✗ ";
        li.append(el("span", "check-text", mark + c.text));
        if (c.links && c.links.length) {
          const linkList = el("ul", "match-list");
          for (const m of c.links) {
            const mli = el("li");
            const a = el("a", "", `${m.name}${m.version ? ` ${m.version}` : ""} (${m.kind})`);
            a.href = m.href;
            mli.append(a);
            linkList.append(mli);
          }
          li.append(linkList);
        }
        if (c.copyText) {
          const pre = el("pre", "mono", c.copyText);
          li.append(pre, makeCopyButton(c.copyLabel || "Copy", c.copyText + "\n"));
        }
        ul.append(li);
      }
      secChecks.append(ul);
      outEl.append(secChecks);

      // Section 3: Register it.
      const secReg = el("section", "reg-card");
      secReg.append(el("h2", "", "Register it"));

      secReg.append(el("h3", "", "In Basecamp"));
      const ol = el("ol", "steps");
      for (const step of r.instructions.basecamp.steps) {
        ol.append(el("li", "", step));
      }
      secReg.append(ol);
      secReg.append(el("pre", "mono", r.instructions.basecamp.copyRepo));
      secReg.append(makeCopyButton("Copy repository URL", r.instructions.basecamp.copyRepo));

      secReg.append(el("h3", "", "On the command line"));
      for (const cmd of r.instructions.cli.commands) {
        secReg.append(el("p", "small", cmd.label));
        secReg.append(el("pre", "mono", cmd.command));
        secReg.append(makeCopyButton("Copy command", cmd.command));
      }
      secReg.append(el("p", "small", r.instructions.cli.note));
      outEl.append(secReg);
    };

    const runCheck = async () => {
      checkBtn.disabled = true;
      const origLabel = checkBtn.textContent;
      checkBtn.textContent = "Reading…";
      statusEl.textContent = "Reading repository…";
      statusEl.className = "small";
      try {
        const snapshot = await loadSnapshot();
        const result = await inspectRepository({
          repoUrl: repoInput.value,
          programName: nameInput ? nameInput.value : "",
          snapshot,
          fetch: globalThis.fetch.bind(globalThis),
        });
        renderResult(result);
      } catch {
        statusEl.textContent = "Something went wrong while reading the repository. Try again.";
        statusEl.className = "res-bad";
      } finally {
        checkBtn.textContent = origLabel;
        checkBtn.disabled = false;
      }
    };

    form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      runCheck();
    });

    // Pre-fill from ?repo=<url> (and optional ?name=<name>).
    const params = new URLSearchParams(location.search);
    const qRepo = params.get("repo");
    const qName = params.get("name");
    if (qRepo) repoInput.value = qRepo.trim();
    if (qName && nameInput) nameInput.value = qName.trim();
  }

  // The prompt for a coding agent, with the repository typed above, and its Copy button.
  const promptEl = $("agent-prompt");
  const agentCopy = $("agent-copy");
  const agentResult = $("agent-result");
  if (promptEl && agentCopy && agentResult) {
    const refresh = () => { promptEl.textContent = agentPrompt(repoInput ? repoInput.value : ""); };
    if (repoInput) repoInput.addEventListener("input", refresh);
    refresh();
    agentCopy.addEventListener("click", async () => {
      agentCopy.disabled = true;
      try {
        await navigator.clipboard.writeText(promptEl.textContent);
        agentResult.textContent = "Copied. Paste it into your agent.";
        agentResult.className = "res-ok";
      } catch {
        agentResult.textContent = "Couldn't copy: select the text above and copy it by hand.";
        agentResult.className = "res-bad";
      } finally {
        agentCopy.disabled = false;
      }
    });
  }
}
