// node tools/browse/register.test.mjs: tests register.js's pure functions against mocked forge
// answers (built via build.mjs so the copied sdk/js imports are exercised too).
import { mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { pathToFileURL } from "node:url";

const out = mkdtempSync(join(tmpdir(), "lezreg-register-test-"));
process.argv.push("--out", out);
const { build } = await import("./build.mjs");

const AUTHOR = "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi";
const PROGRAM = "CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8";
const ENTRY_ADDR = "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry";

const SNAPSHOT = {
  format: "lezreg-browse/1",
  takenAt: "2026-12-11T17:00:00Z",
  rpc: "https://testnet.lez.logos.co",
  registry: ENTRY_ADDR,
  lastBlock: 100,
  total: 1,
  git: true,
  entries: [
    {
      address: ENTRY_ADDR,
      seq: 1,
      kind: "deployer",
      program: PROGRAM,
      author: AUTHOR,
      registrant: AUTHOR,
      name: "vest",
      version: "0.2.0",
      description: "Token vesting",
      authorLabel: "",
      lns: null,
      tags: [],
      inTrust: false,
      frozen: false,
      revision: 1,
      registeredAt: 1796837561963,
      updatedAt: 1796837561963,
      imageId: "00",
      source: { repo: "https://github.com/o/vest", commit: "ab", dockerRoot: "." },
      build: null,
      idlRef: { sha256: "00", size: 1 },
      isApp: false,
      header: null,
      freshness: "fresh",
      idl: { kind: "ok", status: "ok", format: "spel-v2", from: "git", calls: [] },
      app: null,
      repoLink: { status: "linked", repo: "https://github.com/o/vest", ref: "HEAD", path: "lezreg.toml" },
    },
  ],
};

build(SNAPSHOT);
const { inspectRepository, findInSnapshot, agentPrompt } = await import(pathToFileURL(join(out, "assets", "register.js")).href);

let failed = 0;
const check = (what, ok, detail = "") => {
  if (!ok) failed++;
  console.log(`${ok ? "ok  " : "FAIL"} ${what}${ok || !detail ? "" : ` (${detail})`}`);
};

const enc = new TextEncoder();
const mockFetch = (map, asked = []) => async (url, opts) => {
  asked.push(url);
  if (opts?.redirect !== "error" || opts?.credentials !== "omit") {
    throw new Error("fetch must pass redirect: error and credentials: omit");
  }
  const hit = map[url];
  if (hit === undefined) return { ok: false, status: 404 };
  if (typeof hit === "number") return { ok: false, status: hit, headers: new Headers() };
  if (typeof hit === "object" && hit.status) {
    const body = hit.body ? enc.encode(hit.body) : new Uint8Array();
    return {
      ok: hit.status >= 200 && hit.status < 300,
      status: hit.status,
      headers: new Headers(hit.headers ?? {}),
      arrayBuffer: async () => body.buffer.slice(body.byteOffset, body.byteOffset + body.length),
    };
  }
  const body = enc.encode(hit);
  return {
    ok: true,
    status: 200,
    headers: new Headers(),
    arrayBuffer: async () => body.buffer.slice(body.byteOffset, body.byteOffset + body.length),
  };
};

const SAMPLE_IDL = JSON.stringify({
  version: "2",
  name: "vest",
  messages: [{ name: "create", tag: 0, fields: [{ name: "amount", type: "u64" }] }],
});

// 1. Program repository WITH [deploy] author (GitHub), already in snapshot by program id.
{
  const asked = [];
  const files = {
    "https://raw.githubusercontent.com/o/vest/HEAD/lezreg.toml":
      `[program]\nname = "vest"\nversion = "0.2.0"\ndescription = "Token vesting"\nidl = "idl/vest.json"\n[deploy]\nauthor = "Public/${AUTHOR}"\nprogram = "${PROGRAM}"\n`,
    "https://raw.githubusercontent.com/o/vest/HEAD/idl/vest.json": SAMPLE_IDL,
  };
  const r = await inspectRepository({ repoUrl: "https://github.com/o/vest", snapshot: SNAPSHOT, fetch: mockFetch(files, asked) });
  check("program with author: ok and kind=program", r.ok && r.entry.kind === "program");
  check("program with author: fields read", r.entry.name === "vest" && r.entry.version === "0.2.0" && r.entry.description === "Token vesting" && r.entry.idlPath === "idl/vest.json" && r.entry.programId === PROGRAM && r.entry.author === AUTHOR);
  const byId = Object.fromEntries(r.checks.map((c) => [c.id, c]));
  check("program with author: project, author, idl all ok", byId.project.ok && byId.author.ok && byId.idl.ok && byId.idl.text.includes("spel-v2") && byId.idl.text.includes("1 call"));
  check("program with author: found in snapshot with link", byId.registry.links?.length === 1 && byId.registry.links[0].href === `../e/${ENTRY_ADDR}/`);
  check("program with author: CLI suggests lezreg adopt --dry-run (no init)", r.instructions.cli.commands.length === 1 && r.instructions.cli.commands[0].command.includes(`lezreg adopt ${PROGRAM} --network testnet --dry-run`) && r.instructions.cli.note.includes("--yes"));
}

// 2. Program repository WITHOUT [deploy] author (GitLab) and no [deploy] program.
{
  const files = {
    "https://gitlab.com/team/toy/-/raw/HEAD/lezreg.toml":
      `[program]\nname = "toy"\nversion = "0.1.0"\ndescription = "A toy"\nidl = "idl/toy.json"\n`,
    "https://gitlab.com/team/toy/-/raw/HEAD/idl/toy.json": SAMPLE_IDL,
  };
  const r = await inspectRepository({ repoUrl: "https://gitlab.com/team/toy", snapshot: SNAPSHOT, fetch: mockFetch(files) });
  const byId = Object.fromEntries(r.checks.map((c) => [c.id, c]));
  check("program without author (GitLab): ok, forgeKind=gitlab", r.ok && r.forgeKind === "gitlab" && r.entry.kind === "program");
  check("program without author: warns Not linked and provides exact copy line", !byId.author.ok && byId.author.text.includes("Not linked") && byId.author.copyText === 'author = "Public/<your account>"');
  check("program without author: not in registry yet", byId.registry.ok && !byId.registry.links && byId.registry.text.includes("Not in the registry yet"));
  check("program without author: CLI suggests lezreg publish --dry-run", r.instructions.cli.commands[0].command === "lezreg publish --network testnet --dry-run");
}

// 3. Multi-program repository (Codeberg) using lezreg/<name>.toml.
{
  const files = {
    "https://codeberg.org/dev/suite/raw/commit/HEAD/lezreg/vest-token.toml":
      `[program]\nname = "vest-token"\nversion = "0.2.0"\nidl = "../idl/vest_token.json"\n[deploy]\nauthor = "${AUTHOR}"\n`,
    "https://codeberg.org/dev/suite/raw/commit/HEAD/idl/vest_token.json": SAMPLE_IDL,
  };
  const r = await inspectRepository({ repoUrl: "https://codeberg.org/dev/suite", programName: "vest-token", snapshot: SNAPSHOT, fetch: mockFetch(files) });
  const byId = Object.fromEntries(r.checks.map((c) => [c.id, c]));
  check("multi-program (Codeberg): reads lezreg/vest-token.toml and resolves ../idl", r.ok && r.project.path === "lezreg/vest-token.toml" && byId.idl.ok && r.entry.idlPath === "idl/vest_token.json");
  check("multi-program: CLI passes --config lezreg/vest-token.toml", r.instructions.cli.commands[0].command.includes("--config lezreg/vest-token.toml"));
}

// 4. App-only repository (metadata.json only).
{
  const files = {
    "https://raw.githubusercontent.com/alice/chat-app/HEAD/metadata.json":
      JSON.stringify({ name: "chat_ui", version: "0.4.0", description: "Chat for Basecamp", author: "lns:chatapp" }),
  };
  const r = await inspectRepository({ repoUrl: "https://github.com/alice/chat-app", snapshot: SNAPSHOT, fetch: mockFetch(files) });
  const byId = Object.fromEntries(r.checks.map((c) => [c.id, c]));
  check("app-only: kind=app and reads metadata fields", r.ok && r.entry.kind === "app" && r.entry.name === "chat_ui" && r.entry.version === "0.4.0" && r.entry.lnsName === "chatapp");
  check("app-only: checks recognise Basecamp app without lezreg.toml", byId.kind.ok && byId.kind.text.includes("Basecamp app") && byId.project.ok && byId.author.ok);
  check("app-only: CLI uses lezreg add", r.instructions.cli.commands[0].command === "lezreg add https://github.com/alice/chat-app --network testnet");
}

// 5. Missing files (both lezreg.toml and metadata.json 404, or IDL 404).
{
  const rNone = await inspectRepository({ repoUrl: "https://github.com/o/empty", snapshot: SNAPSHOT, fetch: mockFetch({}) });
  const byIdNone = Object.fromEntries(rNone.checks.map((c) => [c.id, c]));
  check("missing both files: ok=true with kind=none and clear project/kind failures", rNone.ok && rNone.entry.kind === "none" && !byIdNone.project.ok && !byIdNone.kind.ok);
  check("missing both files: CLI includes lezreg init --detect --author", rNone.instructions.cli.commands[0].command.startsWith("lezreg init --detect --author "));

  const rNoIdl = await inspectRepository({
    repoUrl: "https://github.com/o/noidl",
    snapshot: SNAPSHOT,
    fetch: mockFetch({
      "https://raw.githubusercontent.com/o/noidl/HEAD/lezreg.toml": `[program]\nname = "noidl"\nidl = "idl/missing.json"\n[deploy]\nauthor = "Public/${AUTHOR}"\n`,
    }),
  });
  const byIdNoIdl = Object.fromEntries(rNoIdl.checks.map((c) => [c.id, c]));
  check("missing IDL file: flagged plainly", rNoIdl.ok && byIdNoIdl.project.ok && !byIdNoIdl.idl.ok && byIdNoIdl.idl.text.includes("IDL file not found at idl/missing.json"));
}

// 6. Rate-limited (429) and invalid repository URL.
{
  const r429 = await inspectRepository({
    repoUrl: "https://github.com/o/busy",
    snapshot: SNAPSHOT,
    fetch: mockFetch({ "https://raw.githubusercontent.com/o/busy/HEAD/lezreg.toml": 429 }),
  });
  check("429: returns plain rate-limit error", !r429.ok && r429.rateLimited === true && /rate-limited/i.test(r429.error));

  const rBadUrl = await inspectRepository({ repoUrl: "http://127.0.0.1/o/r", snapshot: SNAPSHOT, fetch: mockFetch({}) });
  check("invalid URL: refused before any fetch", !rBadUrl.ok && /Not a repository URL/i.test(rBadUrl.error));
}

// 7. Hostile lezreg.toml: path traversal in idl, bidi/HTML/shell metacharacters, duplicate keys.
{
  const asked = [];
  const hostileTraversal = {
    "https://raw.githubusercontent.com/evil/repo/HEAD/lezreg.toml":
      `[program]\nname = "evil"\nversion = "<script>alert(1)</script>\\u202e"\ndescription = "bad\\nline"\nidl = "../../etc/passwd"\n[deploy]\nauthor = "$(rm -rf /)"\nprogram = "; id"\n`,
  };
  const r = await inspectRepository({ repoUrl: "https://github.com/evil/repo", snapshot: SNAPSHOT, fetch: mockFetch(hostileTraversal, asked) });
  const byId = Object.fromEntries(r.checks.map((c) => [c.id, c]));
  check("hostile idl traversal: refused and NEVER fetched", r.ok && !byId.idl.ok && byId.idl.text.includes("leaves the repository") && !asked.some((u) => u.includes("passwd")));
  check("hostile bidi and newline cleaned in summary", !r.entry.version.includes("\u202e") && !r.entry.description.includes("\n"));
  check("hostile program/author rejected, never injected into CLI command", r.entry.programId === "" && r.entry.author === "" && !r.instructions.cli.commands.some((c) => c.command.includes("; id") || c.command.includes("rm -rf")));

  const hostileDup = {
    "https://raw.githubusercontent.com/evil/dup/HEAD/lezreg.toml":
      `[program]\nname = "a"\n[deploy]\nauthor = "Public/${AUTHOR}"\nauthor = "Public/${PROGRAM}"\n`,
  };
  const rDup = await inspectRepository({ repoUrl: "https://github.com/evil/dup", snapshot: SNAPSHOT, fetch: mockFetch(hostileDup) });
  const byIdDup = Object.fromEntries(rDup.checks.map((c) => [c.id, c]));
  check("hostile duplicate key: rejected cleanly", rDup.ok && rDup.project.status === "invalid" && !byIdDup.project.ok && byIdDup.project.text.includes("given twice"));
}

// 8. findInSnapshot matches by name (case-insensitive) and skips bad addresses.
{
  const m = findInSnapshot({ entries: [...SNAPSHOT.entries, { address: "../../../etc", name: "vest", program: PROGRAM }] }, { name: "VEST" });
  check("findInSnapshot matches by name and ignores invalid addresses", m.length === 1 && m[0].address === ENTRY_ADDR);
  const r = findInSnapshot({ entries: [{ address: ENTRY_ADDR, name: "other", program: PROGRAM, source: { repo: "https://github.com/Jef/Vest" } }] }, { repo: "https://github.com/jef/vest.git/" });
  check("findInSnapshot matches by repository address", r.length === 1 && r[0].matchedBy === "repository");
  check("agent prompt names a real repository and the guide", agentPrompt("https://github.com/o/r/").includes("My repository: https://github.com/o/r.") && agentPrompt("").includes("agents.md") && agentPrompt("").includes("this repository"));
  check("agent prompt never carries junk", agentPrompt('javascript:alert(1)<b>').includes("this repository") && !agentPrompt('javascript:alert(1)<b>').includes("<b>"));
}

rmSync(out, { recursive: true, force: true });
console.log(failed ? `${failed} FAILED` : "ALL PASS");
process.exit(failed ? 1 : 0);
