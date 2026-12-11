// node sdk/js/lezreg.test.mjs — the JS SDK against the Rust SDK's vectors (vectors.json, written
// by sdk/rust/tests/js_vectors.rs), plus a mocked sequencer and Storage node.
import { readFileSync } from "node:fs";
import {
  typeLabel,
  LOADER, Registry, addr, accountId, decodeEntry, decodeHead, decodeLink, decodeRelease, fetchIdl,
  fromBase58, fromHex, hex, idlFormat, parseIdl, sha256, toBase58,
} from "./lezreg.js";

const v = JSON.parse(readFileSync(new URL("./vectors.json", import.meta.url)));
let failed = 0;
// Compares as JSON with object keys sorted (the Rust side writes sorted keys).
const canon = (x) => JSON.stringify(x, (_, val) => (val && typeof val === "object" && !Array.isArray(val) ? Object.fromEntries(Object.entries(val).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) : val));
const check = (what, got, want) => {
  const ok = canon(got) === canon(want);
  if (!ok) failed++;
  console.log(`${ok ? "ok  " : "FAIL"} ${what}${ok ? "" : `\n     got  ${JSON.stringify(got)}\n     want ${JSON.stringify(want)}`}`);
};
const throws = async (what, f) => {
  try {
    await f();
    failed++;
    console.log(`FAIL ${what}: did not throw`);
  } catch {
    console.log(`ok   ${what}`);
  }
};

const reg = accountId(v.registry);
const id = (b) => new Uint8Array(32).fill(b);

check("sha256", hex(await sha256(new TextEncoder().encode("abc"))), v["sha256:abc"]);
check("base58 round trip", toBase58(fromBase58(v.registry)), v.registry);
// The loader is 32 bytes of 0xFE (lee_core PROGRAM_LOADER_ACCOUNT_ID; Rust SDK read::LOADER).
check("loader id", LOADER, toBase58(new Uint8Array(32).fill(0xfe)));
check("global head", toBase58(await addr.globalHead(reg)), v.addresses.global_head);
check("name head", toBase58(await addr.nameHead(reg, "alice")), v.addresses["name_head:alice"]);
check("author head", toBase58(await addr.authorHead(reg, id(8))), v.addresses["author_head:08"]);
check("program head", toBase58(await addr.programHead(reg, id(7))), v.addresses["program_head:07"]);
check("link", toBase58(await addr.link(reg, id(7))), v.addresses["link:07"]);
check("release", toBase58(await addr.release(reg, id(7), 2)), v.addresses["release:07:2"]);
check("third-party entry", toBase58(await addr.thirdParty(reg, id(7), id(9))), v.addresses["third_party:07:09"]);

const e = decodeEntry(fromHex(v.entry.borsh));
check("entry fields", [e.program, e.name, e.revision, e.imageId, e.idl.size, e.updatedAt.toString(), e.bornWithDeploy, e.frozen],
  [v.entry.program, v.entry.name, v.entry.revision, v.entry.image_id, v.entry.idl_size, v.entry.updated_at, true, false]);
check("entry nested", [e.tags, e.source.repo, e.build.binary, e.build.dockerEnv, e.idl.peerHint?.length], [["token", "defi"], "https://github.com/acme/token", "token", [{ key: "K", value: "v" }], 4]);
const l = decodeLink(fromHex(v.link.borsh));
check("link fields", [Number(l.seq), l.prevGlobal, l.prevName], [v.link.seq, v.link.prev_global, null]);
const h = decodeHead(fromHex(v.head.borsh));
check("head fields", [Number(h.count), h.newest], [v.head.count, v.head.newest]);
const r = decodeRelease(fromHex(v.release.borsh));
check("release fields", [r.revision, r.at.toString(), r.buildHash], [v.release.revision, v.release.at, v.entry.build_hash]);
await throws("truncated entry refused", () => decodeEntry(fromHex(v.entry.borsh).slice(0, 100)));
await throws("trailing bytes refused", () => decodeHead(fromHex(v.head.borsh + "00")));

// A mocked sequencer holding one deployer entry with a matching header, and its IDL on Storage.
const program = toBase58(id(7));
const entryBytes = fromHex(v.entry.borsh);
const header = new Uint8Array(66); // tag 0 = LoaderEntry::Header
header.set(fromHex(v.entry.image_id), 1);
const idlBytes = new TextEncoder().encode('{"name":"token","version":"1.2.0","instructions":[]}');
const fakeFetch = async (url, init) => {
  if (init?.method === "POST") {
    const { method, params } = JSON.parse(init.body);
    if (method === "getAccount" && params[0] === program)
      return { json: async () => ({ result: { nonce: 0, data: { actor_states: { [v.registry]: [...entryBytes], [LOADER]: [...header] } } } }) };
    return { json: async () => ({ result: null }) };
  }
  return { ok: true, arrayBuffer: async () => idlBytes.buffer };
};
const registry = new Registry({ rpc: "http://127.0.0.1:3062", registry: v.registry, fetch: fakeFetch });
const res = await registry.resolve(program);
check("resolve: fresh deployer", [res.freshness, res.deployer.name], ["fresh", "token-é"]);
check("label", (await registry.programLabel(program)).text, "token-é 1.2.0");
check("unregistered label", (await registry.programLabel(toBase58(id(6)))).kind, "unregistered");
const goodRef = { ...e.idl, sha256: hex(await sha256(idlBytes)), size: idlBytes.length };
check("IDL ok", (await fetchIdl({ idl: goodRef }, { fetch: fakeFetch })).status, "ok");
check("IDL ok: SPEL v1, no calls", (({ kind, format, calls }) => [kind, format, calls])(await fetchIdl({ idl: goodRef }, { fetch: fakeFetch })), ["ok", "spel-v1", []]);
check("IDL hash mismatch refused", (await fetchIdl({ idl: e.idl }, { fetch: fakeFetch })).status.startsWith("hash mismatch"), true);

// IDL formats: every sample classified as the Rust SDK classifies it (status, format, calls).
const sample = (path) => new Uint8Array(readFileSync(new URL(`../../${path}`, import.meta.url)));
for (const [path, want] of Object.entries(v.idl_formats)) {
  const bytes = sample(path);
  check(`IDL sample sha256 ${path}`, hex(await sha256(bytes)), want.sha256);
  const r = parseIdl(bytes);
  const info = r.idl ? idlFormat(r.idl) : null;
  check(`IDL format ${path}`, [r.kind, info && { format: info.format, format_version: info.formatVersion, name: info.name, program_version: info.programVersion }], [want.status, want.info]);
  check(`IDL calls ${path}`, r.calls, want.calls);
}
check("IDL samples cover every kind", [...new Set(Object.values(v.idl_formats).map((x) => x.info?.format ?? x.status))].sort(), ["spel-v1", "spel-v2", "unknown", "unparseable"]);

// The fetch keeps exactly the bytes the chain names, in any format, and only then classifies.
for (const [path, kind, format] of [
  ["sdk/fixtures/idl/spel-v2-state-entry.json", "ok", "spel-v2"],
  ["sdk/fixtures/idl/unknown-object.json", "unknown-format", "unknown"],
  ["sdk/fixtures/idl/garbage.json", "unparseable", null],
]) {
  const bytes = sample(path);
  const serve = async () => ({ ok: true, arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.length) });
  const ref = { ...e.idl, sha256: hex(await sha256(bytes)), size: bytes.length };
  const got = await fetchIdl({ idl: ref }, { fetch: serve });
  check(`fetch ${format ?? "garbage"}: kind, format`, [got.kind, got.format, got.idl !== null], [kind, format, kind !== "unparseable"]);
  const wrong = await fetchIdl({ idl: { ...ref, sha256: hex(await sha256(idlBytes)) } }, { fetch: serve });
  check(`fetch ${format ?? "garbage"}: other bytes refused before parsing`, [wrong.kind, wrong.idl], ["hash-mismatch", null]);
}

// ── writes: every JS encoder checked byte for byte against the Rust-built vectors ─────────
const { encodeRegister, encodeRegisterThirdParty, encodeUpdate, buildChange, revisionSeed } = await import("./writes.js");
check("revision seed is little-endian", hex(revisionSeed(0x01020304)), "04030201" + "00".repeat(28));
const encoders = { register: encodeRegister, register_third_party: encodeRegisterThirdParty, update: encodeUpdate };
let writesChecked = 0;
for (const c of v.writes.cases) {
  const encode = encoders[c.op];
  if (!encode) continue; // transfer/freeze are outside this job's scope
  const opts = { now: v.writes.now, liveImage: c.input.image_id, storedRevision: c.stored_revision };
  const got = encode(c.input, opts);
  check(`write message ${c.op} #${writesChecked}`, hex(got), c.message);
  const change = await buildChange(c.op, c.input, { registry: v.writes.registry, ...opts });
  check(`write accounts ${c.op} #${writesChecked}`, change.accounts.map((a) => a.account), c.accounts.map((a) => a[0]));
  check(`write signers ${c.op} #${writesChecked}`, change.signers, c.signers);
  check(`write entry ${c.op} #${writesChecked}`, change.entry, c.entry);
  writesChecked += 1;
}
check("write vectors cover all three encoders", writesChecked >= 4, true);
await throws("signing needs an explicit signer", async () => {
  const { signAndSend } = await import("./writes.js");
  await signAndSend({ message: "" }, { rpc: {} });
});

// ── discovery parity: name/author/third-party search and IDL status names ────────────────
check("pending IDL has Rust's status name", (await import("./lezreg.js")).pendingIdl().statusKind, "Pending");
const enc = new TextEncoder();
check("garbage IDL is ParseError", parseIdl(enc.encode('not json')).statusKind, "ParseError");
check("unknown object is UnknownFormat", parseIdl(enc.encode('{"a":1}')).statusKind, "UnknownFormat");
check("valid v2 IDL is Ok", parseIdl(enc.encode('{"version":"2","name":"x","messages":[]}')).statusKind, "Ok");
check("author search is on the registry", typeof registry.byAuthor, "function");
check("third-party search is on the registry", typeof registry.thirdParty, "function");

// ── IDL from git when Storage cannot serve it (sdk/rust/src/git_idl.rs rules) ─────────────
{
  const { fetchIdlFromGit, gitForge, gitRawUrl, resolveRepoPath, projectIdl } = await import("./lezreg.js");
  check("forge: GitHub raw URL", gitRawUrl(gitForge("https://github.com/o/r.git/"), "HEAD", "a/lezreg.toml"), "https://raw.githubusercontent.com/o/r/HEAD/a/lezreg.toml");
  check("forge: GitLab raw URL", gitRawUrl(gitForge("https://gitlab.com/g/sub/r"), "HEAD", "lezreg.toml"), "https://gitlab.com/g/sub/r/-/raw/HEAD/lezreg.toml");
  check("forge: Codeberg raw URL", gitRawUrl(gitForge("https://Codeberg.org/o/r"), "ab".repeat(20), "x.json"), `https://codeberg.org/o/r/raw/commit/${"ab".repeat(20)}/x.json`);
  check("forge: refusals", ["http://github.com/o/r", "https://user@github.com/o/r", "https://codeberg.org:8443/o/r", "https://127.0.0.1/o/r", "https://localhost/o/r", "https://codeberg.org/o", "https://github.com/o/r/tree/x", "https://codeberg.org/o/%2e%2e"].map(gitForge), Array(8).fill(null));
  check("path: ../ inside the repo resolves", resolveRepoPath(["lezreg"], "../idl/x.json"), ["idl", "x.json"]);
  for (const bad of ["../x", "/etc/passwd", "a/../../x", "a\\b", "a b"]) await throws(`path refused: ${bad}`, async () => resolveRepoPath([], bad));
  check("project file: name and idl, comments and other tables ignored",
    projectIdl('# x\n[program]\nname = "toy"\nversion = "1"\nidl = "idl/toy.json"   # the IDL\n[build]\nidl = "nope"\n'), { name: "toy", idl: "idl/toy.json" });
  await throws("project file without [program] idl", async () => projectIdl('[program]\nname = "toy"\n'));

  const pretty = enc.encode('{\n  "version": "0.1.0",\n  "name": "toy",\n  "instructions": []\n}\n');
  const canonical = enc.encode('{"instructions":[],"name":"toy","version":"0.1.0"}');
  const commit = "cd".repeat(20);
  const ref = { cid: e.idl.cid, sha256: hex(await sha256(canonical)), size: canonical.length, peerHint: null };
  const entry = (name = "toy", dockerRoot = ".") => ({ name, idl: ref, source: { repo: "https://github.com/o/r", commit, dockerRoot } });
  const gh = (at, path) => `https://raw.githubusercontent.com/o/r/${at}/${path}`;
  // Storage is down; the repository answers from `files`; every URL asked for is recorded.
  const repoFetch = (files, asked = []) => async (url) => {
    asked.push(url);
    if (url.includes("/network/stream")) throw new Error("connection refused");
    const body = files[url];
    return body ? { ok: true, status: 200, arrayBuffer: async () => body.buffer.slice(body.byteOffset, body.byteOffset + body.length) } : { ok: false, status: 404 };
  };
  const toml = (name, idl) => enc.encode(`[program]\nname = "${name}"\nidl = "${idl}"\n`);

  const ok = await fetchIdl(entry(), { fetch: repoFetch({ [gh(commit, "lezreg.toml")]: toml("toy", "idl/toy.json"), [gh(commit, "idl/toy.json")]: pretty }) });
  check("git: a matching copy is accepted (canonicalized)", [ok.kind, ok.source, ok.idl?.name], ["ok", { kind: "git", repo: "https://github.com/o/r", ref: commit, path: "idl/toy.json" }, "toy"]);

  const other = enc.encode('{"instructions":[],"name":"toy","version":"0.2.0"}');
  const wrong = await fetchIdl(entry(), { fetch: repoFetch({ [gh(commit, "lezreg.toml")]: toml("toy", "idl/toy.json"), [gh(commit, "idl/toy.json")]: other, [gh("HEAD", "lezreg.toml")]: toml("toy", "idl/toy.json"), [gh("HEAD", "idl/toy.json")]: other }) });
  check("git: a wrong hash is refused, Storage's status kept", [wrong.kind, wrong.idl, wrong.source, wrong.git?.includes("not the IDL the chain names")], ["unavailable", null, null, true]);

  const asked = [];
  const escape = await fetchIdl(entry(), { fetch: repoFetch({ [gh(commit, "lezreg.toml")]: toml("toy", "../../other/r/HEAD/x.json"), [gh("HEAD", "lezreg.toml")]: toml("toy", "../x.json") }, asked) });
  check("git: an idl path with .. leaving the repository is refused, never fetched", [escape.kind, asked.filter((u) => !u.includes("/network/") && !u.endsWith(".toml")), escape.git?.includes("leaves the repository")], ["unavailable", [], true]);

  const head = await fetchIdl(entry("toy", "prog"), { fetch: repoFetch({ [gh("HEAD", "prog/lezreg.toml")]: toml("toy", "toy.json"), [gh("HEAD", "prog/toy.json")]: canonical }) });
  check("git: HEAD is read when the commit has no lezreg.toml", [head.kind, head.source?.ref, head.source?.path], ["ok", "HEAD", "prog/toy.json"]);

  const several = await fetchIdlFromGit(entry("vest-token"), { fetch: repoFetch({ [gh(commit, "lezreg.toml")]: toml("vest", "idl/vest.json"), [gh(commit, "lezreg/vest-token.toml")]: toml("vest-token", "../idl/vest_token.json"), [gh(commit, "idl/vest_token.json")]: canonical }) });
  check("git: lezreg/<name>.toml for one of several programs", [several.path, several.ref], ["idl/vest_token.json", commit]);
  const notMine = await fetchIdlFromGit(entry("vest-token"), { fetch: repoFetch({ [gh(commit, "lezreg.toml")]: toml("vest", "idl/vest.json"), [gh(commit, "idl/vest.json")]: canonical }) });
  check("git: a lezreg.toml for another program is not used", [notMine.bytes, notMine.error?.includes("is for 'vest'")], [undefined, true]);

  const off = [];
  const noGit = await fetchIdl(entry(), { fetch: repoFetch({}, off), git: false });
  check("git: off means Storage only", [noGit.kind, noGit.git, off.length], ["unavailable", null, 1]);
}

// ── Repository link: the repo's lezreg.toml names the entry's author (repo-link-vectors.json) ──
{
  const { repoLink, projectDeploy } = await import("./lezreg.js");
  const rv = JSON.parse(readFileSync(new URL("./repo-link-vectors.json", import.meta.url)));
  for (const c of rv.cases) {
    const asked = [];
    const get = async (url, opts) => {
      asked.push(url);
      if (opts?.redirect !== "error" || opts?.credentials !== "omit") throw new Error("fetch without redirect: error / credentials: omit");
      const body = c.files[url];
      if (body === undefined) return { ok: false, status: 404 };
      const b = enc.encode(body);
      return { ok: true, status: 200, arrayBuffer: async () => b.buffer.slice(b.byteOffset, b.byteOffset + b.length) };
    };
    const got = await repoLink(c.entry, { fetch: get, git: c.git ?? true });
    check(`repo link: ${c.what}`, c.want.status === "unchecked" ? { status: got.status } : got, c.want);
    if (c.fetched !== undefined) check(`repo link: ${c.what}: fetches`, asked.length, c.fetched);
  }
  check("project file: [deploy] author and program, other tables ignored",
    projectDeploy('[program]\nname = "toy"\n[build]\nauthor = "x"\n[deploy]\nprogram = "P"\nauthor = \'Public/A\' # me\n'), { name: "toy", author: "Public/A", program: "P" });
  await throws("project file: a multi-line author is refused", async () => projectDeploy('[deploy]\nauthor = """A"""\n'));
  const { parseProjectFile, projectAccount } = await import("./lezreg.js");
  check("parseProjectFile reads program and deploy fields",
    parseProjectFile('[program]\nname = "vest"\nversion = "0.2.0"\ndescription = "Token vesting"\nidl = "idl/vest.json"\n[deploy]\nauthor = "Public/4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry"\nprogram = "CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8"\n'),
    { name: "vest", version: "0.2.0", description: "Token vesting", idl: "idl/vest.json", author: "Public/4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", program: "CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8" });
  await throws("parseProjectFile refuses duplicate version", async () => parseProjectFile('[program]\nversion = "1"\nversion = "2"\n'));
  check("projectAccount accepts Public/ and bare base58, rejects Private/",
    [projectAccount("Public/4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry"), projectAccount("4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry"), projectAccount("Private/4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry"), projectAccount("bad")],
    ["4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", "4bfm5whUyngutaHD2uj1kwa6PWtKK6U7URfwq3vHypry", null, null]);
}

// A registrant writes the IDL: deep nesting shows "…" instead of overflowing the stack.
{
  let deep = "u8";
  for (let i = 0; i < 200000; i++) deep = { vec: deep };
  const label = typeLabel(deep);
  check("typeLabel: 200,000 levels deep ends in …", [label.startsWith("vec<vec<"), label.includes("…"), label.length < 1000], [true, true, true]);
  check("typeLabel: ordinary types unchanged", [typeLabel({ option: { array: ["u8", 32] } }), typeLabel({ defined: "ContentRef" })], ["option<[u8; 32]>", "ContentRef"]);
}

console.log(failed ? `${failed} FAILED` : "ALL PASS");
process.exit(failed ? 1 : 0);
