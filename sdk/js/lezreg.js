// @lezreg/sdk: read the LEZ Program Registry from a browser or Node, with no dependencies
// (DESIGN §7.1, M7). Mirrors the Rust SDK's reads: addresses by SPEL's compute_pda rule under
// LEZ's for_public_pda, borsh decoders for every record, resolve / label / list / search, and
// the IDL fetch with its sha256 check. sdk/rust/tests/js_vectors.rs pins the two together.
//
//   import { Registry } from "./lezreg.js";
//   const reg = new Registry({ rpc: "http://127.0.0.1:3062", registry: "<registry id>" });
//   const label = await reg.programLabel("<program id>");   // { text, kind, stale, ... }
//
// It talks only to the sequencer (and Storage node) the caller names.

const SEEDS = {
  thirdParty: "lezreg/v1/tp",
  release: "lezreg/v1/rel",
  link: "lezreg/v1/link",
  head: "lezreg/v1/head",
  name: "lezreg/v1/name",
  author: "lezreg/v1/author",
  programHead: "lezreg/v1/tphead",
  authorNode: "lezreg/v1/anode",
};
const PDA_PREFIX = new TextEncoder().encode("/LEE/v0.2/AccountId/PDA/\0\0\0\0\0\0\0\0");
/** The loader program's id (`lee_core::program::PROGRAM_LOADER_ACCOUNT_ID`, 32 bytes of 0xFE):
 * program headers live under it. */
export const LOADER = "JAQ5MVHbCkSYRzXunsrNuM2m1LS859PGveHfoYPAmcvZ";
/** IDLs above this are refused before parsing (DESIGN §5.2). */
export const MAX_IDL = 120 * 1024;
const FLAG_FROZEN = 1;
const FLAG_BORN_WITH_DEPLOY = 2;

// ── bytes ──────────────────────────────────────────────────────────────────────────────

export function hex(bytes) {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function fromHex(s) {
  const clean = s.startsWith("0x") ? s.slice(2) : s;
  if (clean.length % 2 || /[^0-9a-f]/i.test(clean)) throw new Error(`not hex: ${s}`);
  return Uint8Array.from(clean.match(/../g) ?? [], (h) => parseInt(h, 16));
}

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

export function toBase58(bytes) {
  let n = 0n;
  for (const b of bytes) n = (n << 8n) | BigInt(b);
  let out = "";
  while (n > 0n) {
    out = B58[Number(n % 58n)] + out;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    out = "1" + out;
  }
  return out;
}

export function fromBase58(s) {
  let n = 0n;
  for (const c of s) {
    const i = B58.indexOf(c);
    if (i < 0) throw new Error(`not base58: ${s}`);
    n = n * 58n + BigInt(i);
  }
  const out = [];
  while (n > 0n) {
    out.unshift(Number(n & 0xffn));
    n >>= 8n;
  }
  for (const c of s) {
    if (c !== "1") break;
    out.unshift(0);
  }
  return Uint8Array.from(out);
}

/** A 32-byte account id from base58; throws otherwise. */
export function accountId(s) {
  const b = fromBase58(String(s).trim());
  if (b.length !== 32) throw new Error(`'${s}' is not an account id`);
  return b;
}

export async function sha256(bytes) {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) throw new Error("no WebCrypto (crypto.subtle): needs a browser or Node 19+");
  return new Uint8Array(await subtle.digest("SHA-256", bytes));
}

function concat(...parts) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

// ── addresses ─────────────────────────────────────────────────────────────────────────

/** A string seed component: UTF-8, zero-padded to 32 bytes. */
export function seedStr(s) {
  const b = new TextEncoder().encode(s);
  if (b.length > 32) throw new Error(`seed '${s}' is longer than 32 bytes`);
  const out = new Uint8Array(32);
  out.set(b);
  return out;
}

/** SPEL compute_pda: one component is the seed, several are sha256(c1 ‖ c2 ‖ …). */
export async function combine(parts) {
  return parts.length === 1 ? parts[0] : sha256(concat(...parts));
}

/** LEZ AccountId::for_public_pda. */
export async function forPublicPda(program, seed) {
  return sha256(concat(PDA_PREFIX, program, seed));
}

function revisionSeed(revision) {
  const s = new Uint8Array(32);
  new DataView(s.buffer).setUint32(0, revision, true);
  return s;
}

/** Every registry-owned address, as bytes. `reg` and ids are byte arrays. */
export const addr = {
  globalHead: async (reg) => forPublicPda(reg, await combine([seedStr(SEEDS.head)])),
  nameHead: async (reg, name) => forPublicPda(reg, await combine([seedStr(SEEDS.name), seedStr(name)])),
  authorHead: async (reg, author) => forPublicPda(reg, await combine([seedStr(SEEDS.author), author])),
  programHead: async (reg, program) => forPublicPda(reg, await combine([seedStr(SEEDS.programHead), program])),
  link: async (reg, entry) => forPublicPda(reg, await combine([seedStr(SEEDS.link), entry])),
  release: async (reg, entry, revision) => forPublicPda(reg, await combine([seedStr(SEEDS.release), entry, revisionSeed(revision)])),
  thirdParty: async (reg, program, publisher) => forPublicPda(reg, await combine([seedStr(SEEDS.thirdParty), program, publisher])),
  authorNode: async (reg, newAuthor, entry) => forPublicPda(reg, await combine([seedStr(SEEDS.authorNode), newAuthor, entry])),
};

/** AuthorNode (types/src/records.rs): schema, entry account, previous entry. */
export function decodeAuthorNode(bytes) {
  const r = new Reader(bytes);
  return finish(r, { schema: r.u8(), entry: r.id(), prev: r.option(() => r.id()) });
}

// ── borsh ─────────────────────────────────────────────────────────────────────────────

class Reader {
  constructor(bytes) {
    this.b = bytes;
    this.at = 0;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }
  need(n) {
    if (this.at + n > this.b.length) throw new Error("record is truncated");
  }
  u8() {
    this.need(1);
    return this.b[this.at++];
  }
  u32() {
    this.need(4);
    const v = this.view.getUint32(this.at, true);
    this.at += 4;
    return v;
  }
  u64() {
    this.need(8);
    const v = this.view.getBigUint64(this.at, true);
    this.at += 8;
    return v;
  }
  fixed(n) {
    this.need(n);
    const v = this.b.slice(this.at, this.at + n);
    this.at += n;
    return v;
  }
  bytes(max = 1 << 20) {
    const n = this.u32();
    if (n > max) throw new Error(`byte field of ${n} is over its limit`);
    return this.fixed(n);
  }
  str(max = 4096) {
    return new TextDecoder("utf-8", { fatal: true }).decode(this.bytes(max));
  }
  vec(read, max = 1024) {
    const n = this.u32();
    if (n > max) throw new Error(`list of ${n} is over its limit`);
    return Array.from({ length: n }, () => read());
  }
  option(read) {
    const tag = this.u8();
    if (tag > 1) throw new Error("bad option tag");
    return tag === 1 ? read() : null;
  }
  id() {
    return toBase58(this.fixed(32));
  }
  end() {
    if (this.at !== this.b.length) throw new Error(`${this.b.length - this.at} trailing bytes`);
  }
}

function contentRef(r) {
  return { cid: r.bytes(64), sha256: hex(r.fixed(32)), size: r.u32(), peerHint: r.option(() => r.bytes(48)) };
}

function sourceRef(r) {
  return { repo: r.str(), commit: hex(r.bytes(32)), dockerRoot: r.str(), archive: r.option(() => contentRef(r)) };
}

function buildConfig(r) {
  return {
    schema: r.u8(),
    builder: r.u8(),
    imageDigest: hex(r.fixed(32)),
    imageTag: r.str(),
    risc0Build: r.str(),
    hostRisc0Rust: r.str(),
    manifestPath: r.str(),
    binary: r.str(),
    features: r.vec(() => r.str()),
    lockSha256: hex(r.fixed(32)),
    dockerEnv: r.vec(() => ({ key: r.str(), value: r.str() })),
  };
}

function finish(r, v) {
  r.end();
  return v;
}

export function decodeEntry(bytes) {
  const r = new Reader(bytes);
  const e = {
    schema: r.u8(),
    kind: r.u8(),
    flags: r.u8(),
    program: r.id(),
    author: r.id(),
    registrant: r.id(),
    name: r.str(32),
    version: r.str(32),
    authorLabel: r.str(64),
    description: r.str(512),
    tags: r.vec(() => r.str(24), 8),
    idl: contentRef(r),
    source: sourceRef(r),
    build: buildConfig(r),
    imageId: hex(r.fixed(32)),
    registeredAt: r.u64(),
    updatedAt: r.u64(),
    revision: r.u32(),
  };
  e.frozen = (e.flags & FLAG_FROZEN) !== 0;
  e.bornWithDeploy = (e.flags & FLAG_BORN_WITH_DEPLOY) !== 0;
  return finish(r, e);
}

export function decodeRelease(bytes) {
  const r = new Reader(bytes);
  return finish(r, {
    schema: r.u8(),
    entry: r.id(),
    revision: r.u32(),
    version: r.str(32),
    idl: contentRef(r),
    source: sourceRef(r),
    build: buildConfig(r),
    imageId: hex(r.fixed(32)),
    buildHash: hex(r.fixed(32)),
    at: r.u64(),
  });
}

export function decodeLink(bytes) {
  const r = new Reader(bytes);
  return finish(r, {
    schema: r.u8(),
    seq: r.u64(),
    kind: r.u8(),
    program: r.id(),
    name: r.str(32),
    author: r.id(),
    prevGlobal: r.option(() => r.id()),
    prevName: r.option(() => r.id()),
    prevAuthor: r.option(() => r.id()),
    prevProgram: r.option(() => r.id()),
  });
}

export function decodeHead(bytes) {
  if (bytes.length === 0) return { schema: 1, count: 0n, newest: null };
  const r = new Reader(bytes);
  return finish(r, { schema: r.u8(), count: r.u64(), newest: r.option(() => r.id()) });
}

/** A loader program header (LEZ rc3 `LoaderEntry::Header`): tag 0, 32-byte image id, first
 * segment, immutable flag. A segment (tag 1) or anything else is not a header. */
export function decodeHeader(bytes) {
  if (bytes.length !== 66 || bytes[0] !== 0 || bytes[65] > 1) return null;
  return { imageId: hex(bytes.slice(1, 33)), firstSegment: toBase58(bytes.slice(33, 65)), immutable: bytes[65] === 1 };
}

// ── the registry ──────────────────────────────────────────────────────────────────────

/** `getAccount`'s reply: program id (base58) → state bytes. */
function actorStates(account) {
  const out = new Map();
  for (const [program, bytes] of Object.entries(account?.data?.actor_states ?? {})) {
    if (!Array.isArray(bytes) || bytes.some((b) => !Number.isInteger(b) || b < 0 || b > 255)) throw new Error("bad state bytes");
    out.set(program, Uint8Array.from(bytes));
  }
  return out;
}

export class Registry {
  /** `rpc`: the sequencer URL; `registry`: its program id (base58); `fetch`: optional. */
  constructor({ rpc, registry, fetch: f } = {}) {
    if (!rpc || !registry) throw new Error("Registry needs { rpc, registry }");
    this.rpc = rpc;
    this.reg = accountId(registry);
    this.regText = registry;
    this.fetch = f ?? globalThis.fetch.bind(globalThis);
  }

  async call(method, params) {
    const res = await this.fetch(this.rpc, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
      redirect: "error",
    });
    const reply = JSON.parse(new TextDecoder().decode(await readCapped(res, MAX_RPC_RESPONSE_BYTES)));
    if (reply.error) throw new Error(`${method}: ${JSON.stringify(reply.error)}`);
    return reply.result;
  }

  /** The registry's state on `address` (bytes; empty if none). */
  async state(address) {
    const result = await this.call("getAccountView", [{ account_id: address, program_account_id: this.regText }]);
    return actorStates(result).get(this.regText) ?? new Uint8Array();
  }

  /** `{program, deployer, header, freshness}` in one `getAccount`. */
  async resolve(programId) {
    accountId(programId);
    const account = await this.call("getAccount", [programId]);
    const states = actorStates(account);
    const entryBytes = states.get(this.regText);
    const headerBytes = states.get(LOADER);
    const deployer = entryBytes?.length ? decodeEntry(entryBytes) : null;
    const header = headerBytes ? decodeHeader(headerBytes) : null;
    const freshness = !deployer ? null : !header ? "no-program" : header.imageId === deployer.imageId ? "fresh" : "stale";
    return { program: programId, deployer, header, freshness };
  }

  /** A one-line label for a wallet prompt: `{text, kind, stale, upgradeable, name, version, author}`. */
  async programLabel(programId) {
    const r = await this.resolve(programId);
    const short = `${programId.slice(0, 6)}…${programId.slice(-4)}`;
    const upgradeable = !!r.header && !r.header.immutable;
    if (!r.deployer) return { text: `${short} (not in the registry)`, kind: "unregistered", stale: false, upgradeable, deployed: !!r.header };
    const stale = r.freshness !== "fresh";
    const e = r.deployer;
    return {
      text: `${e.name} ${e.version}${stale ? " (stale: the program runs other code than registered)" : ""}`,
      kind: "deployer",
      stale,
      upgradeable,
      name: e.name,
      version: e.version,
      author: e.author,
      authorLabelUnproven: e.authorLabel,
    };
  }

  /** Walks `Link`s from `start` along `prev`, up to `limit`, decoding each entry too. */
  async walk(start, limit, prev) {
    const items = [];
    let at = start;
    const seen = new Set();
    while (at && items.length < limit) {
      if (seen.has(at)) throw new Error(`the list loops at ${at}`);
      seen.add(at);
      const linkAt = toBase58(await addr.link(this.reg, accountId(at)));
      const linkBytes = await this.state(linkAt);
      if (!linkBytes.length) throw new Error(`entry ${at} has no link (private or unverifiable)`);
      const link = decodeLink(linkBytes);
      const entryBytes = await this.state(at);
      items.push({ address: at, link, entry: entryBytes.length ? decodeEntry(entryBytes) : null });
      at = link[prev];
    }
    return { items, next: at && items.length === limit ? items[items.length - 1].address : null };
  }

  /** The global list, newest first. Pass `next` back as `after`. */
  async list({ after = null, limit = 20 } = {}) {
    const head = decodeHead(await this.state(toBase58(await addr.globalHead(this.reg))));
    const start = after ? decodeLink(await this.state(toBase58(await addr.link(this.reg, accountId(after))))).prevGlobal : head.newest;
    const page = await this.walk(start, limit, "prevGlobal");
    return { ...page, total: head.count };
  }

  /** Every entry registered under exactly `name`, newest first. */
  async byName(name, limit = 50) {
    const head = decodeHead(await this.state(toBase58(await addr.nameHead(this.reg, name.toLowerCase()))));
    return (await this.walk(head.newest, limit, "prevName")).items;
  }

  /** Third-party entries made for `program`, newest first (Rust `Registry::third_party`). */
  async thirdParty(program, limit = 50) {
    const head = decodeHead(await this.state(toBase58(await addr.programHead(this.reg, accountId(program)))));
    return (await this.walk(head.newest, limit, "prevProgram")).items;
  }

  /**
   * Entries `author` holds now, newest first (Rust `Registry::by_author`). A transferred entry
   * is reached through an AuthorNode; one the author transferred away is skipped.
   */
  async byAuthor(author, { limit = 50, scan = 1000 } = {}) {
    const who = accountId(author);
    const whoText = typeof author === "string" ? author.trim() : toBase58(who);
    const head = decodeHead(await this.state(toBase58(await addr.authorHead(this.reg, who))));
    const out = [];
    const seen = new Set();
    let next = head.newest;
    let scanned = 0;
    while (next && out.length < limit && scanned < scan) {
      if (seen.has(next)) throw new Error(`the author list loops at ${next}`);
      seen.add(next);
      scanned += 1;
      const at = next;
      const link = decodeLink(await this.state(toBase58(await addr.link(this.reg, accountId(at)))));
      if (link.author === whoText) {
        next = link.prevAuthor;
      } else {
        const nodeBytes = await this.state(toBase58(await addr.authorNode(this.reg, who, accountId(at))));
        if (!nodeBytes.length) throw new Error(`entry ${at} has no author node`);
        next = decodeAuthorNode(nodeBytes).prev;
      }
      const entryBytes = await this.state(at);
      if (entryBytes.length) {
        const entry = decodeEntry(entryBytes);
        if (entry.author === whoText) out.push({ address: at, link, entry });
      }
    }
    return { items: out, scanned, truncated: Boolean(next && out.length < limit) };
  }
}

// ── IDL formats ───────────────────────────────────────────────────────────────────────
// The same classification as sdk/rust/src/idl_format.rs (pinned by vectors.json): SPEL v1
// (`instructions[]`), SPEL v2 (logos-co/spel#301: `version: "2"`, `messages[]`), and any other
// JSON object as "unknown" (available, format not recognised). A file counts as a known format
// only if every part read here has the right shape. To add a format: one entry in
// IDL_FORMATS, mirroring the Rust table, plus a fixture in sdk/fixtures/idl/.

const isObj = (x) => x !== null && typeof x === "object" && !Array.isArray(x);
const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
const isU64 = (x) => Number.isSafeInteger(x) && x >= 0;
const str = (o, k) => (has(o, k) && typeof o[k] === "string" ? o[k] : null);

/** `items` is an array of objects, each with a string `name`, and each passing `each`. */
function namedList(items, each) {
  return Array.isArray(items) && items.every((x) => isObj(x) && typeof x.name === "string" && each(x));
}
/** Absent, or a list of `{name, type}`. */
const fieldsOk = (o, k) => !has(o, k) || namedList(o[k], (a) => has(a, "type"));
const args = (list) => (list ?? []).map((a) => ({ name: a.name, type: has(a, "type") ? a.type : null, label: typeLabel(has(a, "type") ? a.type : null) }));

/**
 * A short display form of an IDL type, identical to the Rust SDK's `type_label`. A registrant
 * writes the IDL, so nesting deeper than serde_json would even parse (128) shows as "…" instead
 * of overflowing the stack of whatever is rendering it.
 */
export function typeLabel(t, depth = 0) {
  if (depth > 128) return "…";
  if (typeof t === "string") return t;
  if (isObj(t)) {
    const keys = Object.keys(t);
    if (keys.length === 1) {
      const k = keys[0];
      const inner = t[k];
      if (k === "defined" && typeof inner === "string") return inner;
      if (k === "defined" && isObj(inner) && typeof inner.name === "string") return inner.name;
      if (k === "array" && Array.isArray(inner) && inner.length === 2 && isU64(inner[1])) return `[${typeLabel(inner[0], depth + 1)}; ${inner[1]}]`;
      return `${k}<${typeLabel(inner, depth + 1)}>`;
    }
  }
  return "?";
}

/** The known formats; the first whose `claims` accepts a file wins. */
export const IDL_FORMATS = [
  {
    id: "spel-v1",
    claims: (o) => namedList(o.instructions, (ix) => fieldsOk(ix, "args")),
    info: (o) => ({ formatVersion: str(o, "spec"), name: str(o, "name"), programVersion: str(o, "version") }),
    calls: (o) =>
      o.instructions.map((ix) => {
        const d = ix.discriminator;
        return { name: ix.name, tag: Array.isArray(d) && d.length === 1 && isU64(d[0]) && d[0] <= 255 ? d[0] : null, args: args(ix.args) };
      }),
  },
  {
    id: "spel-v2",
    claims: (o) => str(o, "version") === "2" && namedList(o.messages, (m) => (!has(m, "tag") || isU64(m.tag)) && fieldsOk(m, "fields")),
    info: (o) => ({ formatVersion: "2", name: str(o, "name"), programVersion: null }),
    calls: (o) => o.messages.map((m) => ({ name: m.name, tag: has(m, "tag") ? m.tag : null, args: args(m.fields) })),
  },
];

/**
 * An IDL's format: `{format: "spel-v1"|"spel-v2"|"unknown", formatVersion, name,
 * programVersion}`, or null if it is not a JSON object (not an IDL at all).
 */
export function idlFormat(idl) {
  if (!isObj(idl)) return null;
  const f = IDL_FORMATS.find((f) => f.claims(idl));
  return f ? { format: f.id, ...f.info(idl) } : { format: "unknown", formatVersion: null, name: str(idl, "name"), programVersion: null };
}

/** The calls a known-format IDL lists: `[{name, tag, args: [{name, type, label}]}]`; else []. */
export function idlCalls(idl) {
  if (!isObj(idl)) return [];
  const f = IDL_FORMATS.find((f) => f.claims(idl));
  return f ? f.calls(idl) : [];
}

/**
 * The Rust IdlStatus name is returned as `statusKind`, so callers can branch on the same five
 * cases as `sdk/rust/src/idl.rs` (Ok, UnknownFormat, Unavailable, HashMismatch, ParseError),
 * plus Pending. `status`/`kind` are kept for existing consumers and the committed vectors.
 */
function idlResult(status, kind, idl = null, statusKind) {
  const info = idl ? idlFormat(idl) : null;
  const names = { ok: "Ok", "unknown-format": "UnknownFormat", unavailable: "Unavailable", "hash-mismatch": "HashMismatch", unparseable: "ParseError", pending: "Pending" };
  return {
    status, kind, statusKind: statusKind ?? names[kind] ?? "ParseError",
    idl, format: info?.format ?? null, formatVersion: info?.formatVersion ?? null,
    calls: idl ? idlCalls(idl) : [],
    // Where the bytes came from (`{kind: "storage"}` or `{kind: "git", repo, ref, path}`) and
    // why the git fallback could not serve them; set by fetchIdl.
    source: null, git: null,
  };
}

/** A fetch that has not started yet (Rust IdlStatus::Pending). */
export const pendingIdl = () => idlResult("pending", "pending", null, "Pending");

/**
 * Classifies IDL bytes that already passed the hash check. `kind` is `ok` (a known format),
 * `unknown-format` (a JSON object in no known format: available, `idl` is set) or
 * `unparseable` (not JSON, not an object, or too large).
 */
export function parseIdl(bytes) {
  if (bytes.length > MAX_IDL) return idlResult("not a usable IDL: too large", "unparseable");
  let idl;
  try {
    // Each key once and a depth cap, as the Rust SDK reads IDLs (H3).
    idl = parseStrictJson(new TextDecoder("utf-8", { fatal: true }).decode(bytes), { maxBytes: MAX_IDL });
  } catch (e) {
    return idlResult(`not a usable IDL: ${e.message}`, "unparseable");
  }
  const info = idlFormat(idl);
  if (!info) return idlResult("not a usable IDL: not a JSON object", "unparseable");
  return info.format === "unknown" ? idlResult("available, format not recognised", "unknown-format", idl) : idlResult("ok", "ok", idl);
}

/**
 * Fetches IDL bytes from a Logos Storage node and keeps them only if they match the entry's
 * sha256 and size; then parses. If Storage cannot serve them and the entry records a source
 * repository, reads the IDL from git instead (`fetchIdlFromGit`, same hash check; `git: false`
 * turns it off). Never throws for the IDL itself. Returns
 * `{status, kind, idl, format, formatVersion, calls, source, git}`: `status` is "ok" or the
 * reason as text (as in the Rust SDK's `IdlStatus` Display), `kind` one of `ok`,
 * `unknown-format`, `unavailable`, `hash-mismatch`, `unparseable`. `idl` is set for `ok` and
 * `unknown-format`. `source` is `{kind: "storage"}` or `{kind: "git", repo, ref, path}` when
 * bytes were kept; `git` is why the git fallback failed, if it was tried. A failed fallback
 * leaves Storage's status as it was.
 */
export async function fetchIdl(entry, { storageApi = "http://127.0.0.1:8080/api/storage/v1", fetch: f, git = true } = {}) {
  const get = f ?? globalThis.fetch.bind(globalThis);
  const ref = entry.idl;
  if (ref.size > MAX_IDL) return idlResult("unavailable: too large", "unavailable");
  const storage = await fromStorage(ref, storageApi, get);
  if (storage.bytes) return { ...parseIdl(storage.bytes), source: { kind: "storage" } };
  if (!git || !entry.source?.repo) return storage.result;
  const g = await fetchIdlFromGit(entry, { fetch: get });
  if (g.bytes) return { ...parseIdl(g.bytes), source: { kind: "git", repo: g.repo, ref: g.ref, path: g.path } };
  return { ...storage.result, git: g.error };
}

/** `{bytes}` that match `ref`, or `{result}` saying why not. */
async function fromStorage(ref, storageApi, get) {
  const cid = "z" + toBase58(ref.cid);
  let bytes;
  try {
    const res = await get(`${storageApi}/data/${cid}/network/stream?advertise=false`, { redirect: "error" });
    if (!res.ok) return { result: idlResult(`unavailable: HTTP ${res.status}`, "unavailable") };
    bytes = await readCapped(res, MAX_IDL);
  } catch (e) {
    return { result: idlResult(`unavailable: ${e.message}`, "unavailable") };
  }
  if (bytes.length > MAX_IDL) return { result: idlResult("unavailable: too large", "unavailable") };
  const got = hex(await sha256(bytes));
  if (got !== ref.sha256 || bytes.length !== ref.size) return { result: idlResult(`hash mismatch: the chain names ${ref.sha256}, the bytes hash to ${got}`, "hash-mismatch") };
  return { bytes };
}

// ── IDLs from git (the same rules as sdk/rust/src/git_idl.rs) ─────────────────────────────
// Git is a mirror: the bytes are kept only if they, or their RFC 8785 canonical form (what
// `lezreg publish` hashes), match the on-chain sha256 and size.

/** Largest project file (`lezreg.toml`) read. */
export const MAX_PROJECT_FILE = 64 * 1024;
const SEGMENT = /^[A-Za-z0-9._-]{1,255}$/;

function hostOk(host) {
  return host.length > 0 && host.length <= 253 && host.includes(".") && !host.startsWith(".") && !host.endsWith(".")
    && !host.includes("..") && /^[a-z0-9.-]+$/.test(host) && !/^[0-9.]+$/.test(host)
    && !host.endsWith(".localhost") && /[a-z]/.test(host.split(".").pop());
}

const segmentOk = (s) => SEGMENT.test(s) && s !== "." && s !== "..";

/**
 * The forge of a repository URL: `{kind: "github", owner, repo}`, `{kind: "gitlab", base}` or
 * `{kind: "gitea", base}`; null for anything this client does not read (not https, credentials,
 * a port, a query or fragment, an IP or dotless host, fewer than two plain path segments).
 */
export function gitForge(url) {
  const u = String(url ?? "").trim();
  if (!u.startsWith("https://")) return null;
  const rest = u.slice("https://".length);
  if (/[?#@\\%\s]/.test(rest) || /[\x00-\x1f\x7f]/.test(rest)) return null;
  const slash = rest.indexOf("/");
  if (slash < 0) return null;
  const host = rest.slice(0, slash).toLowerCase();
  if (!hostOk(host)) return null;
  let path = rest.slice(slash + 1).replace(/\/+$/, "");
  if (path.endsWith(".git")) path = path.slice(0, -4);
  const segs = path.split("/");
  if (segs.length < 2 || !segs.every(segmentOk)) return null;
  if (host === "github.com" || host === "www.github.com") {
    if (segs.length !== 2) return null;
    const [owner, repo] = segs;
    if (!/^[A-Za-z0-9][A-Za-z0-9-]{0,38}$/.test(owner) || repo.length > 100) return null;
    return { kind: "github", owner, repo };
  }
  const base = `https://${host}/${segs.join("/")}`;
  return host === "gitlab.com" || host.startsWith("gitlab.") ? { kind: "gitlab", base } : { kind: "gitea", base };
}

/** The URL of one file at one ref (`HEAD` or a commit). `path` must come from resolveRepoPath. */
export function gitRawUrl(forge, ref, path) {
  if (forge.kind === "github") return `https://raw.githubusercontent.com/${forge.owner}/${forge.repo}/${ref}/${path}`;
  if (forge.kind === "gitlab") return `${forge.base}/-/raw/${ref}/${path}`;
  return `${forge.base}/raw/commit/${ref}/${path}`;
}

/**
 * Resolves `rel` against the directory `base` (segments from the repository root), lexically:
 * `..` may go up but never above the root; absolute paths, backslashes and segments outside
 * `[A-Za-z0-9._-]` throw. Returns the segments.
 */
export function resolveRepoPath(base, rel) {
  if (typeof rel !== "string" || rel === "") throw new Error("empty path");
  if (rel.startsWith("/") || rel.includes("\\") || rel.includes(":")) throw new Error(`'${rel}' is not a relative path inside the repository`);
  const out = [...base];
  for (const seg of rel.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      if (out.length === 0) throw new Error(`'${rel}' leaves the repository`);
      out.pop();
    } else if (segmentOk(seg)) out.push(seg);
    else throw new Error(`'${rel}' has a segment that is not a plain file name`);
  }
  if (out.length === 0) throw new Error(`'${rel}' names no file`);
  if (out.reduce((n, s) => n + s.length + 1, 0) > 512) throw new Error(`'${rel}' is too long`);
  return out;
}

/** One TOML string value (basic or literal, one line) and an optional trailing comment; else null. */
function tomlString(v) {
  v = v.trim();
  let out = "";
  let i;
  if (v.startsWith("'")) {
    if (v.startsWith("'''")) return null;
    const end = v.indexOf("'", 1);
    if (end < 0) return null;
    out = v.slice(1, end);
    i = end + 1;
  } else if (v.startsWith('"')) {
    if (v.startsWith('"""')) return null;
    const esc = { '"': '"', "\\": "\\", n: "\n", t: "\t", r: "\r", b: "\b", f: "\f" };
    for (i = 1; i < v.length; i++) {
      const c = v[i];
      if (c === '"') break;
      if (c !== "\\") {
        out += c;
        continue;
      }
      const n = v[++i];
      if (n in esc) out += esc[n];
      else if (n === "u" && /^[0-9a-fA-F]{4}$/.test(v.slice(i + 1, i + 5))) {
        out += String.fromCharCode(parseInt(v.slice(i + 1, i + 5), 16));
        i += 4;
      } else return null;
    }
    if (i >= v.length) return null;
    i += 1;
  } else return null;
  const rest = v.slice(i).trim();
  return rest === "" || rest.startsWith("#") ? out : null;
}

/**
 * `[program] name` and `[program] idl` of a project file's text (other keys and tables are
 * ignored). Throws if there is no `[program] idl`.
 */
export function projectIdl(text) {
  let table = null;
  const found = {};
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) continue;
    const header = /^\[\s*([A-Za-z0-9_.-]+)\s*\]\s*(#.*)?$/.exec(line);
    if (header) {
      table = header[1];
      continue;
    }
    if (line.startsWith("[")) {
      table = null;
      continue;
    }
    if (table !== "program") continue;
    const kv = /^(name|idl)\s*=(.*)$/.exec(line);
    if (!kv) continue;
    const value = tomlString(kv[2]);
    if (value === null) throw new Error(`[program] ${kv[1]} is not a plain TOML string`);
    if (kv[1] in found) throw new Error(`[program] ${kv[1]} is given twice`);
    found[kv[1]] = value;
  }
  if (!found.idl) throw new Error("no [program] idl");
  return { name: found.name ?? "", idl: found.idl };
}

/** The bytes the chain names from a repository's copy: as is, else canonicalized; else null. */
export async function matchingIdl(raw, ref) {
  if (raw.length === ref.size && hex(await sha256(raw)) === ref.sha256) return raw;
  let canon;
  try {
    canon = new TextEncoder().encode(canonicalJson(parseStrictJson(raw, { maxBytes: MAX_IDL })));
  } catch {
    return null;
  }
  return canon.length === ref.size && hex(await sha256(canon)) === ref.sha256 ? canon : null;
}

async function getFile(get, url, cap) {
  const res = await get(url, { redirect: "error", credentials: "omit" });
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return readCapped(res, cap);
}

/**
 * Reads an entry's IDL from its source repository: at the recorded commit, then at `HEAD`; at
 * each, `<docker_root>/lezreg/<name>.toml`, else `<docker_root>/lezreg.toml` if its
 * `[program] name` is the entry's; then the IDL its `idl` names (relative to that file).
 * Returns `{bytes, repo, ref, path}` for bytes that hash to `entry.idl`, else `{error}`.
 * Never throws.
 */
export async function fetchIdlFromGit(entry, { fetch: f } = {}) {
  const get = f ?? globalThis.fetch.bind(globalThis);
  const ref = entry.idl;
  const src = entry.source ?? {};
  if (ref.size > MAX_IDL) return { error: "the IDL is too large" };
  if (!src.repo) return { error: "the entry records no repository" };
  const forge = gitForge(src.repo);
  if (!forge) return { error: `'${src.repo}' is not an https repository URL this client reads` };
  if (!/^[a-z0-9][a-z0-9._-]{0,31}$/.test(entry.name ?? "")) return { error: "the entry name is not a registry name" };
  let root;
  try {
    const dr = String(src.dockerRoot ?? ".");
    root = dr === "" || dr === "." || dr === "./" ? [] : resolveRepoPath([], dr);
  } catch (e) {
    return { error: `docker root ${e.message}` };
  }
  const refs = [];
  const commit = String(src.commit ?? "").toLowerCase();
  if (/^([0-9a-f]{40}|[0-9a-f]{64})$/.test(commit)) refs.push(commit);
  refs.push("HEAD");
  const notes = [];
  for (const at of refs) {
    const why = [];
    for (const [rel, mustMatch] of [[`lezreg/${entry.name}.toml`, false], ["lezreg.toml", true]]) {
      const segs = resolveRepoPath(root, rel);
      const path = segs.join("/");
      try {
        const text = await getFile(get, gitRawUrl(forge, at, path), MAX_PROJECT_FILE);
        if (!text) {
          why.push(`no ${path}`);
          continue;
        }
        const project = projectIdl(new TextDecoder("utf-8", { fatal: true }).decode(text));
        if (mustMatch && project.name !== entry.name) {
          why.push(`${path} is for '${project.name}'`);
          continue;
        }
        let idlPath;
        try {
          idlPath = resolveRepoPath(segs.slice(0, -1), project.idl).join("/");
        } catch (e) {
          why.push(`${path}: idl ${e.message}`);
          continue;
        }
        const raw = await getFile(get, gitRawUrl(forge, at, idlPath), MAX_IDL);
        if (!raw) {
          why.push(`${path} names ${idlPath}, which is not there`);
          continue;
        }
        const bytes = await matchingIdl(raw, ref);
        if (bytes) return { bytes, repo: src.repo, ref: at, path: idlPath };
        why.push(`${idlPath} is not the IDL the chain names (sha256/size differ)`);
      } catch (e) {
        why.push(`${path}: ${e.message}`);
      }
    }
    notes.push(`at ${at.slice(0, 12)}: ${why.join(", ")}`);
  }
  return { error: notes.join("; ") };
}

/**
 * `[program] name` and `[deploy] author` / `[deploy] program` of a project file's text (other
 * keys and tables ignored). Values must be plain one-line TOML strings; a key given twice
 * throws. Missing keys are "".
 */
export function projectDeploy(text) {
  let table = null;
  const found = {};
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) continue;
    const header = /^\[\s*([A-Za-z0-9_.-]+)\s*\]\s*(#.*)?$/.exec(line);
    if (header) {
      table = header[1];
      continue;
    }
    if (line.startsWith("[")) {
      table = null;
      continue;
    }
    const kv = table === "program" ? /^(name)\s*=(.*)$/.exec(line) : table === "deploy" ? /^(author|program)\s*=(.*)$/.exec(line) : null;
    if (!kv) continue;
    const key = `${table}.${kv[1]}`;
    const value = tomlString(kv[2]);
    if (value === null) throw new Error(`[${table}] ${kv[1]} is not a plain TOML string`);
    if (key in found) throw new Error(`[${table}] ${kv[1]} is given twice`);
    found[key] = value;
  }
  return { name: found["program.name"] ?? "", author: found["deploy.author"] ?? "", program: found["deploy.program"] ?? "" };
}

/**
 * Reads `[program]` (`name`, `version`, `description`, `idl`) and `[deploy]` (`author`, `program`)
 * from a project file's text (`lezreg.toml` or `lezreg/<name>.toml`). Other keys and tables are
 * ignored. Values must be plain one-line TOML strings; a key given twice throws. Missing keys are "".
 */
export function parseProjectFile(text) {
  let table = null;
  const found = {};
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (line === "" || line.startsWith("#")) continue;
    const header = /^\[\s*([A-Za-z0-9_.-]+)\s*\]\s*(#.*)?$/.exec(line);
    if (header) {
      table = header[1];
      continue;
    }
    if (line.startsWith("[")) {
      table = null;
      continue;
    }
    const kv = table === "program"
      ? /^(name|version|description|idl)\s*=(.*)$/.exec(line)
      : table === "deploy"
        ? /^(author|program)\s*=(.*)$/.exec(line)
        : null;
    if (!kv) continue;
    const key = `${table}.${kv[1]}`;
    const value = tomlString(kv[2]);
    if (value === null) throw new Error(`[${table}] ${kv[1]} is not a plain TOML string`);
    if (key in found) throw new Error(`[${table}] ${kv[1]} is given twice`);
    found[key] = value;
  }
  return {
    name: found["program.name"] ?? "",
    version: found["program.version"] ?? "",
    description: found["program.description"] ?? "",
    idl: found["program.idl"] ?? "",
    author: found["deploy.author"] ?? "",
    program: found["deploy.program"] ?? "",
  };
}

/** An account as `lezreg.toml` may write it (`Public/<base58>` or bare base58), as base58; else null. */
export function projectAccount(s) {
  const bare = String(s ?? "").trim().replace(/^Public\//, "");
  try {
    return toBase58(accountId(bare));
  } catch {
    return null;
  }
}

/**
 * Is the entry's repository linked to its author? The repository's project file (the same one
 * `fetchIdlFromGit` reads: `<docker_root>/lezreg/<name>.toml`, else `<docker_root>/lezreg.toml`
 * for this name; at the recorded commit, then at `HEAD`) must name the entry's proven author
 * under `[deploy] author`. Only someone who can push to that repository can write that file,
 * and only the author's key can sign the entry, so the two together link them. No login, no
 * server: the file is read straight from the forge (a third party; `git: false` turns it off).
 *
 * Returns `{status, ...}`, never throws:
 * - `linked`: `{repo, ref, path}`; the file names this author (and this program, if it names one).
 * - `other-program`: `{repo, ref, path, named}`; the file names this author but another program.
 * - `other-author`: `{repo, ref, path, named}`; the file names someone else (e.g. a community entry).
 * - `no-author`: `{repo, ref, path}`; the file has no `[deploy] author`.
 * - `no-file`: no project file for this name at either ref.
 * - `unchecked`: `{reason}`; no readable repository URL, or the forge could not be read.
 * - `app`: an app entry (program = sha256("lns-app:" || name)); its own three checks apply.
 * - `off`: git reads are turned off.
 */
export async function repoLink(entry, { fetch: f, git = true } = {}) {
  if (!git) return { status: "off" };
  const get = f ?? globalThis.fetch.bind(globalThis);
  const src = entry.source ?? {};
  if (!/^[a-z0-9][a-z0-9._-]{0,31}$/.test(entry.name ?? "")) return { status: "unchecked", reason: "the entry name is not a registry name" };
  const author = projectAccount(entry.author ?? "");
  const program = projectAccount(entry.program ?? "");
  if (!author || !program) return { status: "unchecked", reason: "the entry has no readable author or program" };
  const appId = toBase58(await sha256(new TextEncoder().encode(`lns-app:${entry.name}`)));
  if (program === appId) return { status: "app" };
  if (!src.repo) return { status: "unchecked", reason: "the entry records no repository" };
  const forge = gitForge(src.repo);
  if (!forge) return { status: "unchecked", reason: `'${src.repo}' is not an https repository URL this client reads` };
  let root;
  try {
    const dr = String(src.dockerRoot ?? ".");
    root = dr === "" || dr === "." || dr === "./" ? [] : resolveRepoPath([], dr);
  } catch (e) {
    return { status: "unchecked", reason: `docker root ${e.message}` };
  }
  const refs = [];
  const commit = String(src.commit ?? "").toLowerCase();
  if (/^([0-9a-f]{40}|[0-9a-f]{64})$/.test(commit)) refs.push(commit);
  refs.push("HEAD");
  let other = null;
  let noAuthor = null;
  const errors = [];
  for (const at of refs) {
    for (const [rel, mustMatch] of [[`lezreg/${entry.name}.toml`, false], ["lezreg.toml", true]]) {
      const path = resolveRepoPath(root, rel).join("/");
      let project;
      try {
        const text = await getFile(get, gitRawUrl(forge, at, path), MAX_PROJECT_FILE);
        if (!text) continue;
        project = projectDeploy(new TextDecoder("utf-8", { fatal: true }).decode(text));
      } catch (e) {
        errors.push(`${path} at ${at.slice(0, 12)}: ${e.message}`);
        continue;
      }
      if (mustMatch && project.name !== entry.name) continue;
      const where = { repo: src.repo, ref: at, path };
      if (!project.author) {
        noAuthor ??= where;
        break;
      }
      const named = projectAccount(project.author);
      if (named !== author) {
        other ??= { ...where, named: named ?? project.author };
        break;
      }
      if (project.program) {
        const p = projectAccount(project.program);
        if (p !== program) return { status: "other-program", ...where, named: p ?? project.program };
      }
      return { status: "linked", ...where };
    }
  }
  if (other) return { status: "other-author", ...other };
  if (noAuthor) return { status: "no-author", ...noAuthor };
  if (errors.length) return { status: "unchecked", reason: errors.join("; ") };
  return { status: "no-file" };
}

/** Largest sequencer answer read (as the Rust SDK's `MAX_RPC_RESPONSE_BYTES`). */
export const MAX_RPC_RESPONSE_BYTES = 16 * 1024 * 1024;

/**
 * A response body, read through a cap: a hostile Storage node or sequencer cannot make the
 * reader buffer more than `max` bytes (M3). Throws once the body is larger.
 */
export async function readCapped(res, max) {
  const len = Number(res.headers?.get?.("content-length") ?? NaN);
  if (Number.isFinite(len) && len > max) throw new Error(`answer larger than ${max} bytes`);
  if (!res.body || typeof res.body.getReader !== "function") {
    const b = typeof res.arrayBuffer === "function"
      ? new Uint8Array(await res.arrayBuffer())
      : new TextEncoder().encode(typeof res.text === "function" ? await res.text() : JSON.stringify(await res.json()));
    if (b.length > max) throw new Error(`answer larger than ${max} bytes`);
    return b;
  }
  const reader = res.body.getReader();
  const chunks = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > max) {
      await reader.cancel().catch(() => {});
      throw new Error(`answer larger than ${max} bytes`);
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let o = 0;
  for (const c of chunks) {
    out.set(c, o);
    o += c.length;
  }
  return out;
}

import { canonicalJson, parseStrictJson } from "./app_registry.js";
export * from "./app_registry.js";
