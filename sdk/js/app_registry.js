// Unified App & Program Registry support for @lezreg/sdk (PLAN-APP-REGISTRY-v2 Part 1).
// Zero dependencies; runs in browsers and Node 19+. Mirrors sdk/rust/src/{app_descriptor,
// app_verify,unified,app_autofill,app_stub}.rs:
// - appId(module) = sha256("lns-app:" || utf8(module))
// - lezreg-app/1 descriptor schema, RFC 8785 canonical JSON, size cap, hostile-input refusal, ContentRef hashing
// - Pure three-check verifier (Leg 1 LNS, Leg 2 repo metadata.json, Leg 3 release files + origin pinning)
// - Unified read model & §2.4 dedup/canonical-resolution rules
// - Pure auto-fill & deterministic 4-6 KB zero-JS static stub HTML generator
// SPDX-License-Identifier: MIT OR Apache-2.0

import { accountId, addr, fromBase58, fromHex, hex, sha256, toBase58 } from "./lezreg.js";

const utf8 = new TextEncoder();
const utf8Dec = new TextDecoder("utf-8", { fatal: true });

export const APP_ID_PREFIX = "lns-app:";
export const DESCRIPTOR_FORMAT = "lezreg-app/1";
export const MAX_DESCRIPTOR_BYTES = 120 * 1024;
export const MAX_METADATA_BYTES = 64 * 1024;
export const MAX_APP_RECORD_BYTES = 512;
export const MAX_STUB_HTML_BYTES = 16 * 1024;
export const TARGET_STUB_MIN_BYTES = 4 * 1024;
export const TARGET_STUB_MAX_BYTES = 6 * 1024;
/** The apps directory page; a stub's "App" link is `<this>#<entry address>` (absolute: stubs are served on `<name>.nameswallet.app`). */
export const DIRECTORY_APPS_URL = "https://nameswallet.app/apps/";
/** Where a developer claims a held-in-trust name or asks for a listing to be removed. */
export const CLAIM_ISSUE_URL = "https://github.com/jefdiesel/lez-program-registry/issues/new?template=claim-app.yml";
export const MAX_DEPTH = 64;
export const MAX_MODULE_LEN = 28;
export const MAX_NEEDS = 32;
export const MAX_PROGRAMS = 8;
export const MAX_RELEASE_FILES = 16;

export const NO_PROGRAM_IMAGE_ID = "00".repeat(32);
export const NO_PROGRAM_COMMIT = "00".repeat(20);
export const NO_PROGRAM_SENTINEL = "none";

export const TAG_APP = "app";
export const TAG_IN_TRUST = "in-trust";
export const TAG_UNRELEASED = "unreleased";
export const TAG_DELISTED = "delisted";

const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
const isObj = (x) => x !== null && typeof x === "object" && !Array.isArray(x);

// ── text & URL safety ─────────────────────────────────────────────────────────────────

/** Control, bidi, zero-width, and invisible characters refused in untrusted text. */
export function isDisallowedTextChar(cp) {
  return (
    cp <= 0x1f ||
    (cp >= 0x7f && cp <= 0x9f) ||
    cp === 0x00ad ||
    cp === 0x061c ||
    cp === 0x180e ||
    (cp >= 0x200b && cp <= 0x200f) ||
    cp === 0x2028 ||
    cp === 0x2029 ||
    (cp >= 0x202a && cp <= 0x202e) ||
    (cp >= 0x2060 && cp <= 0x2064) ||
    (cp >= 0x2066 && cp <= 0x2069) ||
    cp === 0xfeff ||
    (cp >= 0xfff9 && cp <= 0xfffb) ||
    (cp >= 0xe0000 && cp <= 0xe007f)
  );
}

export function hasUnsafeText(s) {
  for (const ch of String(s)) {
    if (isDisallowedTextChar(ch.codePointAt(0))) return true;
  }
  return false;
}

export function cleanInlineText(s) {
  let out = "";
  for (const ch of String(s)) {
    const cp = ch.codePointAt(0);
    if (cp === 0x0a || cp === 0x0d || cp === 0x09 || cp === 0x2028 || cp === 0x2029) {
      out += " ";
    } else if (!isDisallowedTextChar(cp)) {
      out += ch;
    }
  }
  return out.trim();
}

/** A canonical dotted-quad IPv4 address (four decimal octets, no leading zeros), else null. */
function parseIpv4(host) {
  const parts = host.split(".");
  if (parts.length !== 4) return null;
  const out = [];
  for (const p of parts) {
    if (!/^(0|[1-9]\d{0,2})$/.test(p)) return null;
    const n = Number(p);
    if (n > 255) return null;
    out.push(n);
  }
  return out;
}

/** Loopback, private, link-local, shared (CGNAT), benchmarking, documentation, multicast, reserved. */
function isNonPublicIpv4(o) {
  return (
    o[0] === 0 ||
    o[0] === 10 ||
    o[0] === 127 ||
    (o[0] === 100 && o[1] >= 64 && o[1] <= 127) ||
    (o[0] === 169 && o[1] === 254) ||
    (o[0] === 172 && o[1] >= 16 && o[1] <= 31) ||
    (o[0] === 192 && o[1] === 0 && (o[2] === 0 || o[2] === 2)) ||
    (o[0] === 192 && o[1] === 168) ||
    (o[0] === 198 && (o[1] === 18 || o[1] === 19)) ||
    (o[0] === 198 && o[1] === 51 && o[2] === 100) ||
    (o[0] === 203 && o[1] === 0 && o[2] === 113) ||
    o[0] >= 224
  );
}

/** Plain public https:// URL: no credentials, no loopback/private host, no HTML/shell chars. */
export function isSafeHttpsUrl(url) {
  if (typeof url !== "string" || url.length > 256 || !url.startsWith("https://")) return false;
  if (!/^[A-Za-z0-9\-._~:/?#[\]@!&()*+,;=%]+$/.test(url)) return false;
  const rest = url.slice("https://".length);
  const authEnd = rest.search(/[/?#]/);
  const authority = authEnd === -1 ? rest : rest.slice(0, authEnd);
  if (!authority || authority.includes("@") || authority.includes("[") || authority.includes("]")) return false;
  let host = authority;
  const colon = authority.indexOf(":");
  if (colon !== -1) {
    host = authority.slice(0, colon);
    const port = authority.slice(colon + 1);
    if (!/^\d{1,5}$/.test(port) || Number(port) > 65535) return false;
  }
  if (
    !host ||
    !host.includes(".") ||
    /^[.-]|[.-]$|\.\./.test(host) ||
    !/^[A-Za-z0-9.-]+$/.test(host)
  ) {
    return false;
  }
  const lower = host.toLowerCase();
  if (lower === "localhost" || lower.endsWith(".localhost")) return false;
  // A numeric last label (`127.1`, `0177.0.0.1`, `0x7f.0.0.1`, `2130706433`) is an IPv4 literal
  // to resolvers and browsers: only a canonical dotted quad of a public address passes.
  const last = lower.split(".").pop();
  if (/^\d+$/.test(last) || last.startsWith("0x")) {
    const ip = parseIpv4(lower);
    return Boolean(ip) && !isNonPublicIpv4(ip);
  }
  return true;
}

/**
 * `s` as one POSIX shell word: unchanged when it holds only `A-Z a-z 0-9 . _ - / : @ % + = ,`
 * (and does not start with `-`), else in single quotes with each `'` written `'\''`. Every
 * untrusted value in a printed or copyable command goes through it (then through HTML escaping).
 */
export function shellQuote(s) {
  const t = String(s ?? "");
  if (t && !t.startsWith("-") && /^[A-Za-z0-9._\-/:@%+=,]+$/.test(t)) return t;
  return `'${t.replace(/'/g, "'\\''")}'`;
}

export function isIsoDate(s) {
  if (typeof s !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(s)) return false;
  const year = Number(s.slice(0, 4));
  const month = Number(s.slice(5, 7));
  const day = Number(s.slice(8, 10));
  if (year < 1970 || year > 9999 || month < 1 || month > 12) return false;
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1];
  return day >= 1 && day <= days;
}

/** 1–128 of `A-Z a-z 0-9 . _ - +`, not starting with `.` or `-`, no `..`. */
export function isSafeFilename(s) {
  if (typeof s !== "string" || s.length === 0 || s.length > 128) return false;
  if (s.includes("..") || s.startsWith(".") || s.startsWith("-")) return false;
  return /^[A-Za-z0-9._+-]+$/.test(s);
}

export function isCid(s) {
  return typeof s === "string" && s.length >= 10 && s.length <= 100 && /^[A-Za-z0-9]+$/.test(s);
}

export function isLowerHex32(s) {
  return typeof s === "string" && /^[0-9a-f]{64}$/.test(s);
}

function isToken(s) {
  return typeof s === "string" && /^[\x21-\x7e]*$/.test(s);
}

// ── app_id & Part 0 no-program sentinels ──────────────────────────────────────────────

/** Valid as both an on-chain Entry.name ([a-z0-9][a-z0-9._-]*) and an LNS app.<module> key (<= 28 B). */
export function isEntryModuleName(module) {
  return (
    typeof module === "string" &&
    module.length >= 1 &&
    module.length <= MAX_MODULE_LEN &&
    /^[a-z0-9][a-z0-9._-]*$/.test(module)
  );
}

/** sha256("lns-app:" || utf8(module)) as a 32-byte Uint8Array (unchecked). */
export async function appIdUnchecked(module) {
  return sha256(utf8.encode(APP_ID_PREFIX + String(module)));
}

/** Validates module and computes sha256("lns-app:" || utf8(module)) as a 32-byte Uint8Array. */
export async function appId(module) {
  if (!isEntryModuleName(module)) {
    throw new Error(`module name must be 1..=${MAX_MODULE_LEN} bytes of [a-z0-9._-] starting with [a-z0-9]`);
  }
  return appIdUnchecked(module);
}

/** Validates module and computes appId(module) encoded as base58. */
export async function appIdBase58(module) {
  return toBase58(await appId(module));
}

/** Whether programId (base58 string or 32-byte Uint8Array) equals appId(module). */
export async function isAppId(programId, module) {
  if (!isEntryModuleName(module)) return false;
  const target = typeof programId === "string" ? programId : toBase58(programId);
  return target === (await appIdBase58(module));
}

/** Minimal BuildConfig that passes live on-chain validation while signalling "no program". */
export function noProgramBuild(module, manifestPath = "metadata.json") {
  return {
    schema: 1,
    builder: 1,
    imageDigest: NO_PROGRAM_IMAGE_ID,
    imageTag: "",
    risc0Build: "",
    hostRisc0Rust: "",
    manifestPath: manifestPath || NO_PROGRAM_SENTINEL,
    binary: module || NO_PROGRAM_SENTINEL,
    features: [],
    lockSha256: NO_PROGRAM_IMAGE_ID,
    dockerEnv: [],
  };
}

/** Recognises a no-program BuildConfig (camelCase or snake_case). */
export function isNoProgramBuild(b) {
  if (!isObj(b)) return false;
  const img = b.imageDigest ?? b.image_digest;
  const lock = b.lockSha256 ?? b.lock_sha256;
  const tag = b.imageTag ?? b.image_tag ?? "";
  const rb = b.risc0Build ?? b.risc0_build ?? "";
  const hr = b.hostRisc0Rust ?? b.host_risc0_rust ?? "";
  const feats = b.features ?? [];
  const env = b.dockerEnv ?? b.docker_env ?? [];
  return (
    img === NO_PROGRAM_IMAGE_ID &&
    lock === NO_PROGRAM_IMAGE_ID &&
    tag === "" &&
    rb === "" &&
    hr === "" &&
    feats.length === 0 &&
    env.length === 0
  );
}

export function noCommitSource(repo) {
  return { repo: String(repo), commit: NO_PROGRAM_COMMIT, dockerRoot: ".", archive: null };
}

export function isZeroCommit(commit) {
  if (typeof commit === "string") return commit.toLowerCase() === NO_PROGRAM_COMMIT;
  if (commit instanceof Uint8Array) return commit.length === 20 && commit.every((b) => b === 0);
  return false;
}

// ── strict JSON parser (duplicate-key refusal + depth cap) & RFC 8785 JCS ────────────

/**
 * Parses JSON strictly: enforces byte size cap, nesting depth cap, valid UTF-8,
 * and refuses duplicate keys at any object depth (including unicode-escaped duplicates).
 */
export function parseStrictJson(input, { maxBytes = MAX_DESCRIPTOR_BYTES, maxDepth = MAX_DEPTH } = {}) {
  const bytes = typeof input === "string" ? utf8.encode(input) : input;
  if (!(bytes instanceof Uint8Array)) throw new Error("expected string or Uint8Array");
  if (bytes.length > maxBytes) {
    throw new Error(`JSON is ${bytes.length} bytes; limit is ${maxBytes}`);
  }
  const text = utf8Dec.decode(bytes);
  let pos = 0;

  const skipWs = () => {
    while (pos < text.length) {
      const c = text.charCodeAt(pos);
      if (c === 0x20 || c === 0x09 || c === 0x0a || c === 0x0d) pos++;
      else break;
    }
  };

  const parseString = () => {
    const start = pos;
    if (text[pos] !== '"') throw new Error(`expected string at offset ${pos}`);
    pos++;
    while (pos < text.length) {
      const ch = text.charCodeAt(pos);
      if (ch === 0x22) {
        pos++;
        return JSON.parse(text.slice(start, pos));
      }
      if (ch < 0x20) throw new Error(`unescaped control character in string at offset ${pos}`);
      if (ch === 0x5c) {
        pos++;
        if (pos >= text.length) throw new Error("unterminated escape sequence");
        const esc = text[pos];
        if ('"\\/bfnrt'.includes(esc)) {
          pos++;
        } else if (esc === "u") {
          const hex4 = text.slice(pos + 1, pos + 5);
          if (!/^[0-9a-fA-F]{4}$/.test(hex4)) throw new Error(`invalid unicode escape at offset ${pos}`);
          pos += 5;
        } else {
          throw new Error(`invalid escape \\${esc} at offset ${pos}`);
        }
      } else {
        pos++;
      }
    }
    throw new Error("unterminated string");
  };

  const parseValue = (depth) => {
    skipWs();
    if (pos >= text.length) throw new Error("unexpected end of JSON");
    const ch = text[pos];
    if (ch === "{") {
      if (depth + 1 > maxDepth) throw new Error(`JSON nested deeper than ${maxDepth} levels`);
      pos++;
      skipWs();
      const obj = {};
      const seen = new Set();
      if (text[pos] === "}") {
        pos++;
        return obj;
      }
      while (true) {
        skipWs();
        if (text[pos] !== '"') throw new Error(`expected object key at offset ${pos}`);
        const key = parseString();
        if (seen.has(key)) throw new Error(`duplicate key "${key}"`);
        seen.add(key);
        skipWs();
        if (text[pos] !== ":") throw new Error(`expected ':' at offset ${pos}`);
        pos++;
        const val = parseValue(depth + 1);
        Object.defineProperty(obj, key, { value: val, enumerable: true, writable: true, configurable: true });
        skipWs();
        if (text[pos] === ",") {
          pos++;
        } else if (text[pos] === "}") {
          pos++;
          return obj;
        } else {
          throw new Error(`expected ',' or '}' at offset ${pos}`);
        }
      }
    }
    if (ch === "[") {
      if (depth + 1 > maxDepth) throw new Error(`JSON nested deeper than ${maxDepth} levels`);
      pos++;
      skipWs();
      const arr = [];
      if (text[pos] === "]") {
        pos++;
        return arr;
      }
      while (true) {
        arr.push(parseValue(depth + 1));
        skipWs();
        if (text[pos] === ",") {
          pos++;
        } else if (text[pos] === "]") {
          pos++;
          return arr;
        } else {
          throw new Error(`expected ',' or ']' at offset ${pos}`);
        }
      }
    }
    if (ch === '"') return parseString();
    if (text.startsWith("true", pos)) {
      pos += 4;
      return true;
    }
    if (text.startsWith("false", pos)) {
      pos += 5;
      return false;
    }
    if (text.startsWith("null", pos)) {
      pos += 4;
      return null;
    }
    const m = /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/.exec(text.slice(pos));
    if (m) {
      pos += m[0].length;
      const n = Number(m[0]);
      if (!Number.isFinite(n)) throw new Error(`invalid number ${m[0]}`);
      return n;
    }
    throw new Error(`unexpected token '${ch}' at offset ${pos}`);
  };

  const result = parseValue(0);
  skipWs();
  if (pos !== text.length) throw new Error(`trailing data at offset ${pos}`);
  return result;
}

/** RFC 8785 JSON Canonicalization Scheme (matching sdk/rust/src/jcs.rs). */
export function canonicalJson(value) {
  if (value === null) return "null";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") {
    if (!Number.isSafeInteger(value)) {
      throw new Error(`non-integer number ${value} has no canonical form here`);
    }
    return String(value);
  }
  if (typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  if (isObj(value)) {
    const keys = Object.keys(value).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalJson(value[k])}`).join(",")}}`;
  }
  throw new Error(`unsupported value type ${typeof value} for canonical JSON`);
}

// ── LNS name normalisation (SPEC.md §2, matching sdk/rust/src/lns.rs) ────────────────

function isSharedSpace(ch) {
  return ch === " " || ch === "\t" || ch === "\n" || ch === "\v" || ch === "\f" || ch === "\r";
}

function trimSharedSpace(s) {
  let start = 0;
  let end = s.length;
  while (start < end && isSharedSpace(s[start])) start++;
  while (end > start && isSharedSpace(s[end - 1])) end--;
  return s.slice(start, end);
}

export function isValidLnsName(name) {
  return (
    typeof name === "string" &&
    name.length >= 1 &&
    name.length <= 32 &&
    /^[a-z0-9-]+$/.test(name) &&
    !name.startsWith("-") &&
    !name.endsWith("-")
  );
}

export function normalizeLnsName(input) {
  let bare = trimSharedSpace(String(input)).toLowerCase();
  if (bare.startsWith("lns:")) bare = bare.slice(4);
  if (bare.startsWith("@")) bare = bare.slice(1);
  if (bare.endsWith(".lez")) bare = bare.slice(0, -4);
  return bare;
}

/**
 * Normalises and validates an LNS name per SPEC.md §2.
 * Throws with `.code` set to `"invalid" | "account_id" | "ambiguous"`.
 */
export function parseLnsName(input) {
  const trimmed = trimSharedSpace(String(input));
  const isEdgeWs = (ch) => ch !== undefined && (/^\s$/.test(ch) || ch === "\u0085" || ch === "\ufeff");
  if (isEdgeWs(trimmed[0]) || isEdgeWs(trimmed[trimmed.length - 1])) {
    const err = new Error("surrounded by whitespace LNS clients don't agree on");
    err.code = "ambiguous";
    throw err;
  }
  const name = normalizeLnsName(trimmed);
  if (!isValidLnsName(name)) {
    const err = new Error("not an LNS name (1-32 of a-z, 0-9 or '-', not starting or ending with '-')");
    err.code = "invalid";
    throw err;
  }
  try {
    if (fromBase58(name).length === 32) {
      const err = new Error("also an account ID, so it can't be a name");
      err.code = "account_id";
      throw err;
    }
  } catch (e) {
    if (e.code === "account_id") throw e;
  }
  return name;
}

export function parseLnsAuthorClaim(author) {
  if (typeof author !== "string") return { ok: true, name: null };
  const trimmed = trimSharedSpace(author);
  if (!trimmed.toLowerCase().startsWith("lns:")) return { ok: true, name: null };
  try {
    return { ok: true, name: parseLnsName(author) };
  } catch (e) {
    return { ok: false, error: e.message, code: e.code };
  }
}

// ── lezreg-app/1 descriptor ──────────────────────────────────────────────────────────

function checkTextField(val, min, max, field) {
  if (typeof val !== "string") throw new Error(`descriptor \`${field}\` must be a string`);
  const byteLen = utf8.encode(val).length;
  if (byteLen < min || byteLen > max) {
    throw new Error(`descriptor \`${field}\` must be ${min}..=${max} bytes (got ${byteLen})`);
  }
  if (hasUnsafeText(val)) {
    throw new Error(`descriptor \`${field}\` contains disallowed control, bidi, or invisible characters`);
  }
}

function checkVersionToken(v, field) {
  if (typeof v !== "string" || v.length === 0 || v.length > 32 || !isToken(v)) {
    throw new Error(`descriptor \`${field}\` must be 1..=32 printable ASCII bytes without spaces`);
  }
}

/** Validates a descriptor object (either parsed or user-constructed). Returns normalised clone. */
export function validateDescriptor(raw) {
  if (!isObj(raw)) throw new Error("descriptor must be a JSON object");
  if (has(raw, "format") && raw.format !== DESCRIPTOR_FORMAT) {
    throw new Error(`descriptor \`format\` must be "${DESCRIPTOR_FORMAT}"`);
  }
  if (!isEntryModuleName(raw.module)) {
    throw new Error(`descriptor \`module\` must be 1..=${MAX_MODULE_LEN} bytes of [a-z0-9._-] starting with [a-z0-9]`);
  }
  checkTextField(raw.title, 1, 128, "title");

  const description = raw.description ?? "";
  checkTextField(description, 0, 512, "description");

  let developer = null;
  if (raw.developer !== undefined && raw.developer !== null) {
    checkTextField(raw.developer, 1, 128, "developer");
    developer = raw.developer;
  }

  let repo = null;
  if (raw.repo !== undefined && raw.repo !== null) {
    if (!isSafeHttpsUrl(raw.repo)) throw new Error("descriptor `repo` must be a safe public https:// URL");
    repo = raw.repo;
  }

  let lns_name = null;
  if (raw.lns_name !== undefined && raw.lns_name !== null) {
    if (typeof raw.lns_name !== "string") throw new Error("descriptor `lns_name` must be a string");
    const parsed = parseLnsName(raw.lns_name);
    if (parsed !== raw.lns_name) {
      throw new Error(`descriptor \`lns_name\` must be a normalised bare LNS name (expected "${parsed}")`);
    }
    lns_name = parsed;
  }

  let catalog = null;
  if (raw.catalog !== undefined && raw.catalog !== null) {
    if (!isSafeHttpsUrl(raw.catalog)) throw new Error("descriptor `catalog` must be a safe public https:// URL");
    catalog = raw.catalog;
  }

  let platforms = null;
  if (raw.platforms !== undefined && raw.platforms !== null) {
    checkTextField(raw.platforms, 0, 256, "platforms");
    platforms = raw.platforms;
  }

  const needs = [];
  if (raw.needs !== undefined && raw.needs !== null) {
    if (!Array.isArray(raw.needs)) throw new Error("descriptor `needs` must be an array of strings");
    if (raw.needs.length > MAX_NEEDS) throw new Error(`descriptor \`needs\` allows at most ${MAX_NEEDS} items`);
    for (let i = 0; i < raw.needs.length; i++) {
      checkTextField(raw.needs[i], 1, 128, `needs[${i}]`);
      needs.push(raw.needs[i]);
    }
  }

  const programs = [];
  if (raw.programs !== undefined && raw.programs !== null) {
    if (!Array.isArray(raw.programs)) throw new Error("descriptor `programs` must be an array of base58 ids");
    if (raw.programs.length > MAX_PROGRAMS) throw new Error(`descriptor \`programs\` allows at most ${MAX_PROGRAMS} items`);
    for (let i = 0; i < raw.programs.length; i++) {
      if (typeof raw.programs[i] !== "string") throw new Error(`descriptor \`programs[${i}]\` must be a base58 string`);
      accountId(raw.programs[i]);
      programs.push(raw.programs[i]);
    }
  }

  let release = null;
  if (raw.release !== undefined && raw.release !== null) {
    if (!isObj(raw.release)) throw new Error("descriptor `release` must be an object or null");
    checkVersionToken(raw.release.version, "release.version");
    if (raw.release.version === TAG_UNRELEASED) {
      throw new Error('descriptor `release.version` cannot be "unreleased" when release is present');
    }
    let page = null;
    if (raw.release.page !== undefined && raw.release.page !== null) {
      if (!isSafeHttpsUrl(raw.release.page)) throw new Error("descriptor `release.page` must be a safe public https:// URL");
      page = raw.release.page;
    }
    if (!Array.isArray(raw.release.files) || raw.release.files.length === 0 || raw.release.files.length > MAX_RELEASE_FILES) {
      throw new Error(`descriptor \`release.files\` must have 1..=${MAX_RELEASE_FILES} entries`);
    }
    const files = raw.release.files.map((f, i) => {
      if (!isObj(f)) throw new Error(`descriptor \`release.files[${i}]\` must be an object`);
      if (!isSafeFilename(f.file)) throw new Error(`descriptor \`release.files[${i}].file\` is not a safe filename`);
      let fMod = null;
      if (f.module !== undefined && f.module !== null) {
        if (!isEntryModuleName(f.module)) throw new Error(`descriptor \`release.files[${i}].module\` is not a valid module name`);
        fMod = f.module;
      }
      if (!isLowerHex32(f.sha256)) throw new Error(`descriptor \`release.files[${i}].sha256\` must be 64 lowercase hex chars`);
      if (!isLowerHex32(f.root)) throw new Error(`descriptor \`release.files[${i}].root\` must be 64 lowercase hex chars`);
      let manifest = null;
      if (f.manifest !== undefined && f.manifest !== null) {
        if (!isLowerHex32(f.manifest)) throw new Error(`descriptor \`release.files[${i}].manifest\` must be 64 lowercase hex chars`);
        manifest = f.manifest;
      }
      let cid = null;
      if (f.cid !== undefined && f.cid !== null) {
        if (!isCid(f.cid)) throw new Error(`descriptor \`release.files[${i}].cid\` is not a valid CID`);
        cid = f.cid;
      }
      return { file: f.file, module: fMod, sha256: f.sha256, root: f.root, manifest, cid };
    });
    release = { version: raw.release.version, page, files };
  }

  let note = null;
  if (raw.note !== undefined && raw.note !== null) {
    checkTextField(raw.note, 0, 2048, "note");
    note = raw.note;
  }

  let listed = null;
  if (raw.listed !== undefined && raw.listed !== null) {
    if (!isIsoDate(raw.listed)) throw new Error("descriptor `listed` must be YYYY-MM-DD");
    listed = raw.listed;
  }

  let trust = null;
  if (raw.trust !== undefined && raw.trust !== null) {
    if (!isObj(raw.trust)) throw new Error("descriptor `trust` must be an object or null");
    if (typeof raw.trust.in_trust !== "boolean") throw new Error("descriptor `trust.in_trust` must be a boolean");
    let holder = null;
    if (raw.trust.holder !== undefined && raw.trust.holder !== null) {
      checkTextField(raw.trust.holder, 1, 128, "trust.holder");
      holder = raw.trust.holder;
    }
    let claim_repo = null;
    if (raw.trust.claim_repo !== undefined && raw.trust.claim_repo !== null) {
      if (!isSafeHttpsUrl(raw.trust.claim_repo)) throw new Error("descriptor `trust.claim_repo` must be a safe public https:// URL");
      claim_repo = raw.trust.claim_repo;
    }
    trust = { in_trust: raw.trust.in_trust, holder, claim_repo };
  }

  return {
    format: DESCRIPTOR_FORMAT,
    module: raw.module,
    title: raw.title,
    description,
    developer,
    repo,
    lns_name,
    catalog,
    platforms,
    needs,
    programs,
    release,
    note,
    listed,
    trust,
  };
}

/** Parses and validates raw UTF-8 JSON bytes or string as a `lezreg-app/1` descriptor. */
export function parseDescriptor(input) {
  const v = parseStrictJson(input, { maxBytes: MAX_DESCRIPTOR_BYTES, maxDepth: MAX_DEPTH });
  if (!isObj(v)) throw new Error("descriptor must be a JSON object");
  if (v.format !== DESCRIPTOR_FORMAT) {
    throw new Error(`descriptor \`format\` must be "${DESCRIPTOR_FORMAT}"`);
  }
  return validateDescriptor(v);
}

/**
 * Parses fetched IDL / descriptor bytes (or text) with the strict parser (each key once, depth
 * cap, size cap) and extracts its `lezreg-app/1` descriptor, or null. Every fetch path uses this,
 * never a plain `JSON.parse` (H3).
 */
export function descriptorFromIdlBytes(input) {
  const v = parseStrictJson(input, { maxBytes: MAX_DESCRIPTOR_BYTES, maxDepth: MAX_DEPTH });
  return extractDescriptorFromIdl(v);
}

/** Extracts a `lezreg-app/1` descriptor from a standalone descriptor or IDL `metadata.app`. */
export function extractDescriptorFromIdl(idlObj) {
  if (!isObj(idlObj)) return null;
  if (idlObj.format === DESCRIPTOR_FORMAT) return validateDescriptor(idlObj);
  if (isObj(idlObj.metadata) && isObj(idlObj.metadata.app)) {
    if (idlObj.metadata.app.format !== DESCRIPTOR_FORMAT) {
      throw new Error(`metadata.app \`format\` must be "${DESCRIPTOR_FORMAT}"`);
    }
    return validateDescriptor(idlObj.metadata.app);
  }
  return null;
}

/** Converts a validated descriptor to its wire JSON object (omitting empty/null optionals, matching Rust). */
export function descriptorToJsonObject(raw) {
  const d = validateDescriptor(raw);
  const o = { format: DESCRIPTOR_FORMAT, module: d.module, title: d.title };
  if (d.description) o.description = d.description;
  if (d.developer !== null) o.developer = d.developer;
  if (d.repo !== null) o.repo = d.repo;
  if (d.lns_name !== null) o.lns_name = d.lns_name;
  if (d.catalog !== null) o.catalog = d.catalog;
  if (d.platforms) o.platforms = d.platforms;
  if (d.needs.length) o.needs = [...d.needs];
  if (d.programs.length) o.programs = [...d.programs];
  if (d.release !== null) {
    const ro = { version: d.release.version };
    if (d.release.page !== null) ro.page = d.release.page;
    ro.files = d.release.files.map((f) => {
      const fo = { file: f.file, sha256: f.sha256, root: f.root };
      if (f.module !== null) fo.module = f.module;
      if (f.manifest !== null) fo.manifest = f.manifest;
      if (f.cid !== null) fo.cid = f.cid;
      return fo;
    });
    o.release = ro;
  }
  if (d.note) o.note = d.note;
  if (d.listed !== null) o.listed = d.listed;
  if (d.trust !== null) {
    const to = { in_trust: d.trust.in_trust };
    if (d.trust.holder !== null) to.holder = d.trust.holder;
    if (d.trust.claim_repo !== null) to.claim_repo = d.trust.claim_repo;
    o.trust = to;
  }
  return o;
}

/** Encodes a descriptor to RFC 8785 canonical JSON UTF-8 bytes, enforcing MAX_DESCRIPTOR_BYTES. */
export function encodeDescriptor(desc) {
  const bytes = utf8.encode(canonicalJson(descriptorToJsonObject(desc)));
  if (bytes.length > MAX_DESCRIPTOR_BYTES) {
    throw new Error(`canonical descriptor is ${bytes.length} bytes; limit is ${MAX_DESCRIPTOR_BYTES}`);
  }
  return bytes;
}

/** Canonicalizes, hashes, and builds raw CID + ContentRef fields matching Rust `AppDescriptor::prepare`. */
export async function prepareDescriptor(desc) {
  const d = validateDescriptor(desc);
  const bytes = encodeDescriptor(d);
  const digest = await sha256(bytes);
  const sha256Hex = hex(digest);
  const rawCid = new Uint8Array(4 + 32);
  rawCid.set([0x01, 0x55, 0x12, 0x20], 0);
  rawCid.set(digest, 4);
  const ver = d.release ? d.release.version : TAG_UNRELEASED;
  const safeVer = ver.replace(/[^A-Za-z0-9._-]/g, "-");
  return {
    bytes,
    sha256: sha256Hex,
    size: bytes.length,
    rawCid,
    rawCidText: "z" + toBase58(rawCid),
    filename: `${d.module}-${safeVer}.app.json`,
  };
}

/** Hash-checks bytes against an on-chain ContentRef before parsing the descriptor. */
export async function verifyDescriptorBytes(bytes, contentRef) {
  if (!(bytes instanceof Uint8Array)) throw new Error("expected Uint8Array");
  if (bytes.length > MAX_DESCRIPTOR_BYTES || contentRef.size > MAX_DESCRIPTOR_BYTES) {
    throw new Error(`descriptor exceeds ${MAX_DESCRIPTOR_BYTES} bytes`);
  }
  if (bytes.length !== contentRef.size) {
    throw new Error(`descriptor size mismatch: expected ${contentRef.size}, got ${bytes.length}`);
  }
  const got = hex(await sha256(bytes));
  if (got !== contentRef.sha256) {
    throw new Error(`descriptor sha256 mismatch: expected ${contentRef.sha256}, got ${got}`);
  }
  return parseDescriptor(bytes);
}

// ── LNS app/trust records, repo metadata, URL origin pinning ─────────────────────────

export function parseAppRecord(text) {
  const v = parseStrictJson(text, { maxBytes: MAX_APP_RECORD_BYTES, maxDepth: 16 });
  if (!isObj(v) || v.v !== 1) throw new Error('an app record must be a JSON object with "v": 1');
  const readRel = (o, what) => {
    if (!isLowerHex32(o.root)) throw new Error(`an app record's ${what} root must be 64 lowercase hex chars`);
    let sha = null;
    if (has(o, "sha256") && o.sha256 !== null) {
      if (!isLowerHex32(o.sha256)) throw new Error(`an app record's ${what} sha256 must be hex`);
      sha = o.sha256;
    }
    let manifest = null;
    if (has(o, "manifest") && o.manifest !== null) {
      if (!isLowerHex32(o.manifest)) throw new Error(`an app record's ${what} manifest must be hex`);
      manifest = o.manifest;
    }
    let version = null;
    if (has(o, "version") && o.version !== null) {
      if (typeof o.version !== "string" || !o.version) throw new Error(`an app record's ${what} version must be a string`);
      version = o.version;
    }
    return { root: o.root, sha256: sha, manifest, version };
  };
  const releases = [readRel(v, "release")];
  if (has(v, "keep") && v.keep !== null) {
    if (!Array.isArray(v.keep)) throw new Error("an app record's keep must be a list");
    for (const k of v.keep) {
      if (!isObj(k)) throw new Error("an app record's keep holds objects");
      releases.push(readRel(k, "kept release"));
    }
  }
  if (has(v, "roots") && Array.isArray(v.roots)) {
    for (const r of v.roots) {
      if (!isLowerHex32(r)) throw new Error("an app record's roots holds 64-char hex");
      releases.push({ root: r, sha256: null, manifest: null, version: null });
    }
  }
  if (releases.length > 4) throw new Error("an app record names at most 4 releases");
  let catalog = null;
  if (has(v, "catalog") && v.catalog !== null) {
    if (!isSafeHttpsUrl(v.catalog)) throw new Error("an app record's catalog must be a safe https:// URL");
    catalog = v.catalog;
  }
  let cid = null;
  if (has(v, "cid") && v.cid !== null) {
    if (!isCid(v.cid)) throw new Error("an app record's cid is not a valid CID");
    cid = v.cid;
  }
  const programs = [];
  if (has(v, "programs") && Array.isArray(v.programs)) {
    if (v.programs.length > MAX_PROGRAMS) throw new Error(`at most ${MAX_PROGRAMS} programs`);
    for (const p of v.programs) {
      accountId(p);
      programs.push(p);
    }
  }
  return { releases, catalog, cid, programs };
}

export function parseTrustRecord(text) {
  const v = parseStrictJson(text, { maxBytes: MAX_APP_RECORD_BYTES, maxDepth: 8 });
  if (!isObj(v) || v.v !== 1) throw new Error('a trust record must be a JSON object with "v": 1');
  if (!isEntryModuleName(v.module)) throw new Error("invalid trust record module");
  if (!isSafeHttpsUrl(v.repo)) throw new Error("invalid trust record repo");
  accountId(v.entry);
  checkTextField(v.holder, 1, 128, "trust.holder");
  return { module: v.module, repo: v.repo, entry: v.entry, holder: v.holder };
}

export function parseRepoMetadata(text) {
  const v = parseStrictJson(text, { maxBytes: MAX_METADATA_BYTES, maxDepth: 32 });
  if (!isObj(v)) throw new Error("metadata.json must be a JSON object");
  if (typeof v.name !== "string" || !v.name) throw new Error("metadata.json is missing a string `name`");
  const opt = (k) => (typeof v[k] === "string" && v[k].length ? v[k] : null);
  const dependencies = [];
  if (Array.isArray(v.dependencies)) {
    for (const dep of v.dependencies) {
      if (typeof dep === "string" && dep) dependencies.push(dep);
      else if (isObj(dep) && typeof dep.name === "string" && dep.name) {
        dependencies.push(typeof dep.version === "string" && dep.version ? `${dep.name} ${dep.version}` : dep.name);
      }
    }
  }
  return {
    name: v.name,
    version: opt("version"),
    author: opt("author"),
    title: opt("title") ?? opt("display_name"),
    description: opt("description"),
    dependencies,
  };
}

function splitSafeUrl(url) {
  if (!isSafeHttpsUrl(url)) return null;
  const rest = url.slice("https://".length);
  const q = rest.search(/[?#]/);
  const clean = q === -1 ? rest : rest.slice(0, q);
  const slash = clean.indexOf("/");
  const authority = (slash === -1 ? clean : clean.slice(0, slash)).toLowerCase();
  const path = slash === -1 ? "" : clean.slice(slash + 1);
  const lp = path.toLowerCase();
  if (lp.includes("%2f") || lp.includes("%5c") || lp.includes("%2e")) return null;
  const segs = path.split("/").filter(Boolean);
  if (segs.some((s) => s === "." || s === "..")) return null;
  return { authority, segs };
}

export function normalizeRepoUrl(url) {
  const sp = splitSafeUrl(url);
  if (!sp) return null;
  if (sp.segs.length >= 2) {
    const owner = sp.segs[0].toLowerCase();
    const repo = sp.segs[1].replace(/\.git$/i, "").toLowerCase();
    if (!owner || !repo) return null;
    return `https://${sp.authority}/${owner}/${repo}`;
  }
  if (sp.segs.length === 0) return `https://${sp.authority}`;
  return `https://${sp.authority}/${sp.segs[0].replace(/\.git$/i, "")}`;
}

export function sameRepoOrigin(repoUrl, downloadUrl) {
  const r = splitSafeUrl(repoUrl);
  const d = splitSafeUrl(downloadUrl);
  if (!r || !d || r.authority !== d.authority || r.segs.length < 2 || d.segs.length < 3) return false;
  const rOwner = r.segs[0].toLowerCase();
  const rName = r.segs[1].replace(/\.git$/i, "").toLowerCase();
  return Boolean(rOwner && rName && rOwner === d.segs[0].toLowerCase() && rName === d.segs[1].toLowerCase());
}

// ── pure three-check verifier (PLAN-APP-REGISTRY-v2 §4) ──────────────────────────────

function checkOneReleaseFile(expectedModule, acceptedNames, record, file) {
  if (file.evidence?.kind === "full") {
    const ev = file.evidence;
    if (ev.computedRoot !== ev.manifestRoot) {
      return { ok: false, check: "root_mismatch", reason: `${file.file}: recomputed package root does not match manifest root` };
    }
    if (ev.manifestName !== expectedModule) {
      return { ok: false, check: "manifest_module_mismatch", reason: `${file.file}: manifest names "${ev.manifestName}", expected "${expectedModule}"` };
    }
    const claim = parseLnsAuthorClaim(ev.manifestAuthor);
    if (!claim.ok || !claim.name || !acceptedNames.includes(claim.name)) {
      return { ok: false, check: "manifest_author_mismatch", reason: `${file.file}: manifest author does not match lns:${acceptedNames.join(" or lns:")}` };
    }
    const matching = record.releases.filter((r) => r.root === ev.computedRoot);
    if (!matching.length) {
      return { ok: false, check: "release_root_mismatch", reason: `${file.file}: recomputed root is not vouched for by LNS record` };
    }
    let firstErr = null;
    for (const r of matching) {
      if (r.version && r.version !== ev.manifestVersion) {
        firstErr ??= { ok: false, check: "version_mismatch", reason: `${file.file}: manifest version "${ev.manifestVersion}" != LNS version "${r.version}"` };
        continue;
      }
      if (!r.sha256) {
        firstErr ??= { ok: false, check: "release_missing_sha256", reason: `${file.file}: LNS record has no .lgx sha256` };
        continue;
      }
      if (r.sha256 !== file.sha256) {
        firstErr ??= { ok: false, check: "file_hash_mismatch", reason: `${file.file}: .lgx sha256 disagrees with LNS record` };
        continue;
      }
      if (r.manifest && r.manifest !== ev.manifestSha256) {
        firstErr ??= { ok: false, check: "manifest_hash_mismatch", reason: `${file.file}: manifest.json sha256 disagrees with LNS record` };
        continue;
      }
      return { ok: true, full: true, version: r.version ?? ev.manifestVersion };
    }
    return firstErr;
  }

  // digest_only (browser GitHub API check)
  if (record.releases.every((r) => !r.sha256)) {
    return { ok: false, check: "release_missing_sha256", reason: `${file.file}: LNS record lists no .lgx sha256 digests` };
  }
  const matched = record.releases.find((r) => r.sha256 === file.sha256);
  if (!matched) {
    return { ok: false, check: "file_hash_mismatch", reason: `${file.file}: release sha256 does not match LNS record` };
  }
  const obsVer = file.evidence?.version ?? null;
  if (obsVer && matched.version && obsVer !== matched.version) {
    return { ok: false, check: "version_mismatch", reason: `${file.file}: release version "${obsVer}" != LNS version "${matched.version}"` };
  }
  return { ok: true, full: false, version: matched.version ?? obsVer };
}

/** The binding of the entry at `address`: `{ entry, module, descriptorSha256 }` (a verdict is about that entry only). */
export function bindingOf(address, entry) {
  return { entry: String(address ?? ""), module: String(entry?.name ?? ""), descriptorSha256: String(entry?.idl?.sha256 ?? "") };
}

/** Whether `binding` names exactly the entry at `address` (same module, same descriptor hash). */
export function bindingMatches(binding, address, entry) {
  if (!isObj(binding)) return false;
  const b = bindingOf(address, entry);
  return Boolean(b.entry) && binding.entry === b.entry && binding.module === b.module && binding.descriptorSha256 === b.descriptorSha256;
}

/** Verified, and about exactly the entry at `address`; a result with no binding, or another entry's, never is. */
export function isVerifiedFor(result, address, entry) {
  const v = result?.verdict;
  return (v === "verified" || v === "verified_digest") && bindingMatches(result?.binding, address, entry);
}

/** Whether a validated descriptor's installable fields agree with what `lns:<name>` vouches for; the reason when not. */
function descriptorAgrees(d, { module, repoUrl, siblingRecords }, name, record, version) {
  if (d.module !== module) return `the descriptor names module "${d.module}", the entry "${module}"`;
  if (d.lns_name) {
    const n = parseLnsAuthorClaim(`lns:${d.lns_name}`);
    if (!n.ok || n.name !== name) return `the descriptor names lns:${d.lns_name}, not lns:${name}`;
  }
  if (d.trust?.in_trust) return "the descriptor says the name is held in trust";
  const repo = repoUrl ? normalizeRepoUrl(repoUrl) : null;
  if (d.repo && (!normalizeRepoUrl(d.repo) || normalizeRepoUrl(d.repo) !== repo)) return `the descriptor's repository "${d.repo}" is not the entry's`;
  if (d.catalog && record.catalog !== d.catalog) return `the descriptor's catalog is not the one lns:${name} publishes`;
  const want = [...new Set(record.programs ?? [])].sort().join(",");
  const got = [...new Set(d.programs ?? [])].sort().join(",");
  if (want !== got) return `the descriptor's programs are not the ones lns:${name} lists`;
  // A verified card installs what its descriptor lists: it must list this module's release (C1).
  const rel = d.release;
  if (!rel) return `the descriptor lists no release, so nothing on the card is what lns:${name} vouches for`;
  if (!(rel.files ?? []).some((f) => (f.module ?? module) === module)) return `the descriptor lists no release file for module "${module}"`;
  if (version && rel.version !== version) return `the descriptor's release version "${rel.version}" is not the verified ${version}`;
  if (rel.page && !(repoUrl && sameRepoOrigin(repoUrl, rel.page))) return "the descriptor's release page is not on the entry's repository";
  for (const f of rel.files) {
    const m = f.module ?? module;
    const rawRec = m === module ? record : has(siblingRecords, m) ? siblingRecords[m] : null;
    const rec = typeof rawRec === "string" ? parseAppRecord(rawRec) : rawRec;
    if (!rec) return `the descriptor lists ${f.file} for module "${m}", which lns:${name} does not vouch for`;
    // The hashes of a release with the descriptor's version, never an older kept one (N5).
    const idx = rec.releases.findIndex((r) => r.root === f.root && r.sha256 === f.sha256 && (m !== module || r.version == null || r.version === rel.version));
    if (idx === -1) return `the descriptor's ${f.file} is not a release lns:${name} vouches for`;
    const r = rec.releases[idx];
    if (f.manifest && f.manifest !== r.manifest) return `the descriptor's manifest hash for ${f.file} is not the one lns:${name} publishes`;
    if (f.cid && (idx !== 0 || rec.cid !== f.cid)) return `the descriptor's Logos Storage CID for ${f.file} is not the one lns:${name} publishes`;
  }
  return null;
}

/**
 * Pure three-way app verifier (no network, no I/O).
 * Returns `{ verdict, failedCheck, failedLeg, leg1, leg2, leg3, reason, publisher, forwardedFrom, version, uncheckedSiblings, binding }`.
 * `binding` (from `bindingOf(address, entry)`) is copied into the result: the verdict is about
 * that entry only (`isVerifiedFor`). `descriptor` (validated) must agree with the LNS record.
 * A forwarded name is never verified.
 */
export function verifyAppEntry(input) {
  const r = verifyUnbound(input);
  r.binding = isObj(input?.binding) ? { ...input.binding } : null;
  return r;
}

function verifyUnbound({ module, repoUrl = null, lns, metadata, release, siblingRecords = {}, descriptor = null, binding = null, authorHoldsName = null }) {
  const fail1 = (verdict, check, reason) => ({
    verdict,
    failedCheck: check,
    failedLeg: "leg1_lns",
    leg1: { status: "failed", check, reason },
    leg2: { status: "not_checked" },
    leg3: { status: "not_checked" },
    reason,
    publisher: null,
    forwardedFrom: null,
    version: null,
    uncheckedSiblings: [],
  });

  // Leg 1: LNS app.<module>
  if (!lns || lns.kind === "no_name") return fail1("listed", "no_lns_name", "No LNS name claimed by this entry");
  if (lns.kind === "invalid_name") return fail1("listed", "invalid_lns_name", `Claimed LNS name is invalid: ${lns.reason ?? ""}`);
  if (lns.kind === "not_registered") return fail1("listed", "lns_not_registered", `lns://${lns.name} is not registered`);
  if (lns.kind === "ambiguous") return fail1("mismatch", "lns_ambiguous", `lns://${lns.name} has an ambiguous record: ${lns.why ?? ""}`);
  if (lns.kind === "held_in_trust") {
    const b = binding;
    const tEntry = lns.trust?.entry ?? null;
    if ((isObj(b) && (b.entry !== tEntry || b.module !== lns.trust?.module)) || (lns.trust && lns.trust.module !== module)) {
      return fail1("listed", "lns_held_in_trust", `lns://${lns.name} is held in trust for another listing (${tEntry}), not this entry`);
    }
    return fail1("held_in_trust", "lns_held_in_trust", `Community listing; lns://${lns.name} is held in trust for ${lns.trust?.repo ?? ""} to claim`);
  }
  if (lns.kind === "not_published") return fail1("listed", "lns_not_published", `lns://${lns.name} has no app.${module} record`);
  if (lns.kind === "malformed_record") return fail1("listed", "lns_record_malformed", `lns://${lns.name} has a malformed app.${module} record`);

  const name = lns.name;
  const forwardedFrom = lns.forwardedFrom ?? null;
  const record = typeof lns.record === "string" ? parseAppRecord(lns.record) : lns.record;
  // A forward is set by the forwarding name alone: following it would let anyone show another
  // publisher's record as their own. Never verified.
  if (forwardedFrom) {
    const r = fail1("listed", "lns_forwarded", `lns://${forwardedFrom} forwards to lns://${name}; a forward is not followed for verification: list the app under lns://${name}`);
    r.forwardedFrom = forwardedFrom;
    return r;
  }
  // The entry must be the name's own: its author account holds the name (C1). Only a verdict
  // about an entry (with a binding) can be verified, so only those need it.
  if (isObj(binding) && authorHoldsName === false) {
    return fail1("listed", "author_not_holder", `the entry's author account does not hold lns://${name}: anyone can write lns:${name} in a label`);
  }
  if (isObj(binding) && authorHoldsName !== true) {
    // Not read: unchecked, never verified.
    const reason = `whether the entry's author holds lns://${name} is not checked yet`;
    return { ...fail1("unchecked", null, reason), leg1: { status: "unchecked", reason } };
  }
  const accepted = [name];

  const fail2 = (verdict, check, reason, unchecked = false) => ({
    verdict,
    failedCheck: check,
    failedLeg: "leg2_metadata",
    leg1: { status: "passed" },
    leg2: unchecked ? { status: "unchecked", reason } : { status: "failed", check, reason },
    leg3: { status: "not_checked" },
    reason,
    publisher: null,
    forwardedFrom,
    version: null,
    uncheckedSiblings: [],
  });

  // Leg 2: Repository default-branch metadata.json
  if (!metadata || metadata.kind === "missing") {
    return fail2("listed", "metadata_missing", "Repository has no metadata.json");
  }
  if (metadata.kind === "unavailable") {
    return fail2("unchecked", "metadata_unavailable", `Could not fetch repository metadata.json: ${metadata.reason ?? ""}`, true);
  }
  let meta;
  try {
    meta = parseRepoMetadata(metadata.text);
  } catch (e) {
    return fail2("mismatch", "metadata_malformed", `Repository metadata.json is malformed: ${e.message}`);
  }
  const claim = parseLnsAuthorClaim(meta.author);
  if (claim.ok && claim.name === null) {
    return fail2("listed", "metadata_author_missing", `Waiting for metadata.json to declare "author": "lns:${name}"`);
  }
  if (!claim.ok || !accepted.includes(claim.name)) {
    return fail2("listed", "metadata_author_mismatch", `metadata.json author does not match "lns:${accepted.join('" or "lns:')}"`);
  }
  if (meta.name !== module) {
    return fail2("mismatch", "metadata_module_mismatch", `metadata.json names module "${meta.name}", expected "${module}"`);
  }

  const fail3 = (verdict, check, reason, unchecked = false) => ({
    verdict,
    failedCheck: check,
    failedLeg: "leg3_release",
    leg1: { status: "passed" },
    leg2: { status: "passed" },
    leg3: unchecked ? { status: "unchecked", reason } : { status: "failed", check, reason },
    reason,
    publisher: null,
    forwardedFrom,
    version: null,
    uncheckedSiblings: [],
  });

  // Leg 3: Release .lgx files on that exact repository
  if (!release || release.kind === "no_release") {
    return fail3("listed", "no_release", "No release yet — build from source");
  }
  if (release.kind === "unavailable") {
    return fail3("unchecked", "release_unavailable", `Could not fetch release files: ${release.reason ?? ""}`, true);
  }
  const files = release.files ?? [];
  if (!repoUrl) {
    return fail3("mismatch", "release_origin_mismatch", "Entry has no repository URL to pin release downloads against");
  }
  for (const f of files) {
    if (!sameRepoOrigin(repoUrl, f.downloadUrl)) {
      return fail3("mismatch", "release_origin_mismatch", `${f.file}: download URL does not belong to ${repoUrl}`);
    }
  }
  // Every file the release ships for the module is checked, not only the first.
  const targets = files.filter((f) => f.module === module);
  if (!targets.length) {
    return fail3("mismatch", "release_missing_target_file", `Release contains no .lgx file for module "${module}"`);
  }
  let targetRes = null;
  let allFull = true;
  for (const t of targets) {
    const res = checkOneReleaseFile(module, accepted, record, t);
    if (!res.ok) return fail3("mismatch", res.check, res.reason);
    targetRes ??= res;
    if (!res.full) allFull = false;
  }

  const uncheckedSiblings = [];
  for (const sib of files) {
    if (sib.module === module) continue;
    const rawSib = has(siblingRecords, sib.module) ? siblingRecords[sib.module] : null;
    if (rawSib) {
      const sibRec = typeof rawSib === "string" ? parseAppRecord(rawSib) : rawSib;
      const sibRes = checkOneReleaseFile(sib.module, accepted, sibRec, sib);
      if (!sibRes.ok) {
        return fail3("mismatch", "sibling_mismatch", `Sibling module "${sib.module}" failed verification: ${sibRes.reason}`);
      }
      if (!sibRes.full) allFull = false;
    } else {
      uncheckedSiblings.push(sib.module);
    }
  }
  if (uncheckedSiblings.length) {
    // A module the name does not vouch for would be installed with the app: not verified.
    const u = [...new Set(uncheckedSiblings)].sort();
    const r = fail3("listed", "sibling_unvouched", `The release also ships ${u.join(", ")} with no app.<module> record on lns://${name}`);
    r.uncheckedSiblings = u;
    return r;
  }
  if (descriptor) {
    const why = descriptorAgrees(descriptor, { module, repoUrl, siblingRecords }, name, record, targetRes.version);
    if (why) return fail3("mismatch", "descriptor_mismatch", `The entry's descriptor disagrees with lns://${name}: ${why}`);
  }

  const verdict = allFull ? "verified" : "verified_digest";
  return {
    verdict,
    failedCheck: null,
    failedLeg: null,
    leg1: { status: "passed" },
    leg2: { status: "passed" },
    leg3: { status: "passed" },
    reason: allFull
      ? `Published by lns:${name}; matches repo and release files.`
      : `LNS (lns:${name}), repo, and release SHA-256 digest agree. Basecamp re-verifies the full package locally.`,
    publisher: name,
    forwardedFrom,
    version: targetRes.version,
    uncheckedSiblings,
  };
}

// ── unified read model & §2.4 dedup/canonical-resolution ─────────────────────────────

function parseSemverKey(s) {
  const clean = s.startsWith("v") ? s.slice(1) : s;
  const plus = clean.indexOf("+");
  const noBuild = plus === -1 ? clean : clean.slice(0, plus);
  const dash = noBuild.indexOf("-");
  const core = dash === -1 ? noBuild : noBuild.slice(0, dash);
  const pre = dash === -1 ? null : noBuild.slice(dash + 1);
  if (pre === "") return null;
  const parts = core.split(".");
  if (parts.length !== 3 || parts.some((p) => !/^\d+$/.test(p))) return null;
  return { major: BigInt(parts[0]), minor: BigInt(parts[1]), patch: BigInt(parts[2]), pre };
}

function cmpPrerelease(a, b) {
  const pa = a.split(".");
  const pb = b.split(".");
  const n = Math.min(pa.length, pb.length);
  for (let i = 0; i < n; i++) {
    const aNum = /^\d+$/.test(pa[i]);
    const bNum = /^\d+$/.test(pb[i]);
    if (aNum && bNum) {
      const diff = BigInt(pa[i]) - BigInt(pb[i]);
      if (diff !== 0n) return diff < 0n ? -1 : 1;
    } else if (aNum !== bNum) {
      return aNum ? -1 : 1;
    } else if (pa[i] !== pb[i]) {
      return pa[i] < pb[i] ? -1 : 1;
    }
  }
  return pa.length - pb.length;
}

export function compareVersions(a, b) {
  const aUnrel = !a || a === TAG_UNRELEASED;
  const bUnrel = !b || b === TAG_UNRELEASED;
  if (aUnrel && bUnrel) return 0;
  if (aUnrel) return -1;
  if (bUnrel) return 1;
  const ka = parseSemverKey(a);
  const kb = parseSemverKey(b);
  if (ka && kb) {
    for (const f of ["major", "minor", "patch"]) {
      if (ka[f] !== kb[f]) return ka[f] < kb[f] ? -1 : 1;
    }
    if (ka.pre === null && kb.pre === null) return 0;
    if (ka.pre === null) return 1;
    if (kb.pre === null) return -1;
    return cmpPrerelease(ka.pre, kb.pre);
  }
  if (ka) return 1;
  if (kb) return -1;
  return a < b ? -1 : a > b ? 1 : 0;
}

export async function buildUnifiedEntry({
  address,
  seq,
  entry,
  kind,
  header = null,
  descriptor = null,
  verification = null,
  isPureApp = null,
}) {
  const pure = isPureApp !== null ? Boolean(isPureApp) : await isAppId(entry.program, entry.name);
  // A descriptor speaks for the entry's own module only (H3).
  let descriptorRejected = null;
  if (descriptor && descriptor.module !== entry.name) {
    descriptorRejected = `the descriptor names module "${descriptor.module}", not the entry's "${entry.name}"`;
    descriptor = null;
  }
  const freshness = !header ? "no-program" : header.imageId === entry.imageId ? "fresh" : "stale";
  const programStatus = pure ? "pure-app" : freshness;
  const authorLabel = entry.authorLabel ?? entry.author_label ?? "";
  const labelClaim = parseLnsAuthorClaim(authorLabel);
  const lnsName = descriptor?.lns_name ?? (labelClaim.ok ? labelClaim.name : null);
  const tags = entry.tags ?? [];
  // A verified verdict about another entry (or none) reads as "unchecked" here (C1), and so
  // does one on a card whose descriptor was refused, or an app with no descriptor to show (N1).
  const isVerified = isVerifiedFor(verification, address, entry) && !descriptorRejected && (!pure || Boolean(descriptor));
  const rawVerdict = verification?.verdict ?? null;
  const verdict = (rawVerdict === "verified" || rawVerdict === "verified_digest") && !isVerified ? "unchecked" : rawVerdict;
  const isDelisted = tags.includes(TAG_DELISTED);
  // Held in trust only when the name's trust record names this entry (a bound verdict); the
  // entry's own tag or descriptor is its claim (`claimsInTrust`), never the badge.
  const isInTrust = verdict === "held_in_trust" && bindingMatches(verification?.binding, address, entry);
  const claimsInTrust = tags.includes(TAG_IN_TRUST) || Boolean(descriptor?.trust?.in_trust);
  const isInstallable = Boolean(descriptor?.release?.files?.length || descriptor?.catalog);
  const isBacked = kind === "deployer" || Boolean(header) || Boolean(lnsName);
  const normalizedRepo =
    (descriptor?.repo ? normalizeRepoUrl(descriptor.repo) : null) ??
    (entry.source?.repo ? normalizeRepoUrl(entry.source.repo) : null);

  return {
    address,
    seq: BigInt(seq),
    entry,
    kind,
    header,
    freshness,
    programStatus,
    isPureApp: pure,
    hasProgram: !pure,
    descriptor,
    lnsName,
    title: descriptor?.title ?? entry.name,
    verification,
    verdict,
    isVerified,
    isDelisted,
    isInTrust,
    claimsInTrust,
    isInstallable,
    isBacked,
    normalizedRepo,
    effectiveVersion: descriptor?.release?.version ?? entry.version,
    alternatives: [],
    sameModuleListings: 0,
    descriptorRejected,
  };
}

/**
 * Shared resolution (PLAN-APP-REGISTRY-v2 §2.4), with no entry able to hide another: anyone can
 * copy another app's module, title, name, repository and any version, so none of those is a key
 * entries are merged on. Delisted entries are hidden by default (an entry delists only itself);
 * a real program's Deployer entry carries the third-party entries for the same program id as
 * `alternatives`; every other entry is its own card, and `sameModuleListings` counts the other
 * cards that use the same module name.
 */
export function resolveUnifiedList(items, { includeDelisted = false, includeUnbacked = true } = {}) {
  const filtered = items
    .filter((i) => includeDelisted || !i.isDelisted)
    .filter((i) => includeUnbacked || i.isBacked)
    .map((i) => ({ ...i, alternatives: [...(i.alternatives ?? [])] }));

  const out = [];
  const byRealProgram = new Map();
  for (const item of filtered) {
    if (item.isPureApp) {
      out.push(item);
    } else {
      const list = byRealProgram.get(item.entry.program) ?? [];
      list.push(item);
      byRealProgram.set(item.entry.program, list);
    }
  }
  const bySeqDesc = (a, b) => (a.seq === b.seq ? (a.address < b.address ? -1 : a.address > b.address ? 1 : 0) : a.seq > b.seq ? -1 : 1);
  for (const group of byRealProgram.values()) {
    // Only the program's own key writes its Deployer entry.
    const idx = group.findIndex((i) => i.kind === "deployer");
    if (idx === -1) {
      out.push(...group);
    } else {
      const [dep] = group.splice(idx, 1);
      dep.alternatives.push(...group.sort(bySeqDesc));
      out.push(dep);
    }
  }

  const perModule = new Map();
  for (const i of out) perModule.set(i.entry.name, (perModule.get(i.entry.name) ?? 0) + 1);
  for (const i of out) i.sameModuleListings = (perModule.get(i.entry.name) ?? 1) - 1;

  out.sort(bySeqDesc);
  return out;
}

export function filterUnifiedList(items, filter) {
  if (!filter || filter === "all") return [...items];
  if (filter === "verified") return items.filter((i) => i.isVerified);
  if (filter === "has-program") return items.filter((i) => i.hasProgram);
  if (filter === "installable") return items.filter((i) => i.isInstallable);
  if (isObj(filter) && filter.kind === "mine") {
    return items.filter((i) => i.entry.author === filter.author || i.entry.registrant === filter.author);
  }
  return [...items];
}

// ── pure auto-fill builder (PLAN-APP-REGISTRY-v2 §5.1) ───────────────────────────────

export function suggestLnsName(module) {
  const base = String(module).replace(/(?:_ui|-ui)$/, "") || String(module);
  let out = base.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
  if (out.length > 32) out = out.slice(0, 32).replace(/-+$/, "");
  try {
    return parseLnsName(out);
  } catch {
    return "app";
  }
}

export function prettifyTitle(module) {
  const base = String(module).replace(/(?:_ui|-ui)$/, "") || String(module);
  return base
    .split(/[_\-.]+/)
    .filter(Boolean)
    .map((w) => w[0].toUpperCase() + w.slice(1))
    .join(" ");
}

export function formatPlatforms(variants = []) {
  const map = {
    "darwin-arm64": "macOS (Apple Silicon)",
    "darwin-aarch64": "macOS (Apple Silicon)",
    "macos-arm64": "macOS (Apple Silicon)",
    "darwin-amd64": "macOS (Intel)",
    "darwin-x86_64": "macOS (Intel)",
    "macos-x86_64": "macOS (Intel)",
    "linux-amd64": "Linux x86_64",
    "linux-x86_64": "Linux x86_64",
    "linux-arm64": "Linux ARM64",
    "linux-aarch64": "Linux ARM64",
    "windows-amd64": "Windows x86_64",
    "windows-x86_64": "Windows x86_64",
  };
  const out = [];
  for (const v of variants) {
    const label = map[String(v).toLowerCase()] ?? cleanInlineText(v);
    if (label && !out.includes(label)) out.push(label);
  }
  return out.length ? out.join(", ") : null;
}

function developerFromRepoUrl(url) {
  const sp = splitSafeUrl(url);
  if (!sp) return null;
  return sp.segs.length >= 2 ? sp.segs[0] : sp.authority;
}

function cleanVersion(raw) {
  const t = String(raw).trim();
  if (/^v\d/.test(t)) return t.slice(1);
  const idx = t.lastIndexOf("-v");
  if (idx !== -1 && /^\d/.test(t.slice(idx + 2))) return t.slice(idx + 2);
  return t;
}

export async function deterministicEntryAddress(registry, targetProgram, publisher, isDeployer = false) {
  if (isDeployer) return typeof targetProgram === "string" ? targetProgram : toBase58(targetProgram);
  const regBytes = typeof registry === "string" ? accountId(registry) : registry;
  const progBytes = typeof targetProgram === "string" ? accountId(targetProgram) : targetProgram;
  const pubBytes = typeof publisher === "string" ? accountId(publisher) : publisher;
  return toBase58(await addr.thirdParty(regBytes, progBytes, pubBytes));
}

/** Pure auto-fill from repo metadata + release info -> descriptor draft + Entry draft. */
export async function autofillApp(input) {
  const warnings = [];
  const meta = input.metadataJson ? parseRepoMetadata(input.metadataJson) : null;
  const module = input.moduleOverride ?? meta?.name;
  if (!module || !isEntryModuleName(module)) {
    throw new Error("could not determine a valid module name (1..=28 bytes of [a-z0-9._-] starting with [a-z0-9])");
  }
  const title = cleanInlineText(input.titleOverride ?? meta?.title ?? "") || prettifyTitle(module);
  const description = cleanInlineText(input.descriptionOverride ?? meta?.description ?? "");
  const metaClaim = meta ? parseLnsAuthorClaim(meta.author) : { ok: true, name: null };
  const metaLns = metaClaim.ok ? metaClaim.name : null;

  let lnsName;
  if (input.lnsNameOverride !== undefined) {
    lnsName = input.lnsNameOverride && input.lnsNameOverride.trim() ? parseLnsName(input.lnsNameOverride) : null;
  } else {
    lnsName = metaLns ?? suggestLnsName(module);
  }
  const suggestedLnsName = lnsName ?? suggestLnsName(module);
  const metadataAuthorSnippet = `"author": "lns:${suggestedLnsName}"`;
  if (metaLns !== suggestedLnsName) {
    warnings.push(`metadata.json does not yet declare ${metadataAuthorSnippet}; entry will appear as Listed until added`);
  }

  const metaNonLnsAuthor = meta?.author && !meta.author.toLowerCase().startsWith("lns:") ? meta.author : null;
  const developer =
    cleanInlineText(input.developerOverride ?? metaNonLnsAuthor ?? (input.repoUrl ? developerFromRepoUrl(input.repoUrl) : "") ?? "") || null;
  const needs = (input.needsOverride ?? meta?.dependencies ?? []).map(cleanInlineText).filter(Boolean);

  const allVariants = [];
  let release = null;
  if (!input.release) {
    warnings.push('No release yet; entry will be tagged "unreleased"');
  } else {
    if (input.release.isPrerelease) warnings.push("Marked as a pre-release by its repository");
    release = {
      version: cleanVersion(input.release.version),
      page: input.release.page ?? null,
      files: (input.release.files ?? []).map((f) => {
        if (Array.isArray(f.variants)) allVariants.push(...f.variants);
        return {
          file: f.file,
          module: f.module ?? null,
          sha256: f.sha256,
          root: f.root,
          manifest: f.manifest ?? null,
          cid: f.cid ?? null,
        };
      }),
    };
  }

  const platforms = cleanInlineText(input.platformsOverride ?? "") || formatPlatforms(allVariants);
  const note = input.note ? cleanInlineText(input.note) || null : null;

  const descriptor = validateDescriptor({
    format: DESCRIPTOR_FORMAT,
    module,
    title,
    description,
    developer,
    repo: input.repoUrl ?? null,
    lns_name: lnsName,
    catalog: input.catalogUrl ?? null,
    platforms,
    needs,
    programs: input.programs ?? [],
    release,
    note,
    listed: input.listed ?? null,
    trust: input.trust ?? null,
  });

  const prepared = await prepareDescriptor(descriptor);
  const idl = { cid: prepared.rawCidText, sha256: prepared.sha256, size: prepared.size, peer_hint: null };
  const isPureApp = !input.programId;
  const targetProgram = input.programId ? (accountId(input.programId), input.programId) : await appIdBase58(module);
  const entryVersion = release ? release.version : TAG_UNRELEASED;
  const authorLabel = lnsName ? `lns:${lnsName}` : "";

  const tags = [TAG_APP];
  if (input.trust?.in_trust) tags.push(TAG_IN_TRUST);
  if (!release) tags.push(TAG_UNRELEASED);
  for (const extra of input.extraTags ?? []) {
    const t = String(extra).trim().toLowerCase();
    if (tags.length < 8 && t && !tags.includes(t) && /^[a-z0-9-]{1,24}$/.test(t)) tags.push(t);
  }

  let source;
  if (input.repoUrl) {
    let commit = input.commit ?? null;
    if (commit) {
      const b = typeof commit === "string" ? fromHex(commit) : commit;
      if (b.length !== 20 && b.length !== 32) throw new Error(`commit must be 20 or 32 bytes (got ${b.length})`);
      commit = hex(b);
    } else {
      warnings.push("No git commit supplied; using 20-byte zero sentinel commit");
      commit = NO_PROGRAM_COMMIT;
    }
    source = { repo: input.repoUrl, commit, docker_root: ".", archive: null };
  } else {
    source = { repo: "", commit: "", docker_root: ".", archive: idl };
  }

  const build = noProgramBuild(module, input.metadataPath || "metadata.json");
  const entry = {
    program: targetProgram,
    name: module,
    version: entryVersion,
    author_label: authorLabel,
    description,
    tags,
    idl,
    source,
    build,
    image_id: NO_PROGRAM_IMAGE_ID,
  };

  return {
    descriptor,
    prepared,
    entry,
    isPureApp,
    suggestedLnsName,
    metadataAuthorSnippet,
    warnings,
  };
}

// ── deterministic 4-6 KB zero-JS static stub HTML generator (PLAN-APP-REGISTRY-v2 §6) ─

export function escapeHtml(raw) {
  return cleanInlineText(raw)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function safeHttpsLink(url, label) {
  const escLabel = escapeHtml(label);
  if (isSafeHttpsUrl(url)) {
    return `<a href="${escapeHtml(url)}" rel="noopener noreferrer">${escLabel}</a>`;
  }
  return escLabel;
}

const STUB_CSS =
  ":root{color-scheme:light dark;--bg:#f8f9fb;--fg:#151922;--m:#556070;--c:#fff;--b:#d8dee9;--a:#1d4ed8;--ok:#15803d;--okb:#dcfce7;--w:#92400e;--wb:#fef3c7;--cd:#f1f5f9}" +
  "@media(prefers-color-scheme:dark){:root{--bg:#0f131a;--fg:#e6ebf5;--m:#9aa5b8;--c:#171d27;--b:#283141;--a:#60a5fa;--ok:#4ade80;--okb:#132a1c;--w:#fbbf24;--wb:#2d210b;--cd:#1e2633}}" +
  "*{box-sizing:border-box}body{margin:0;padding:18px 14px 32px;font:15px/1.5 system-ui,sans-serif;background:var(--bg);color:var(--fg)}" +
  "main{max-width:760px;margin:0 auto}header,section,aside,footer{background:var(--c);border:1px solid var(--b);border-radius:10px;padding:14px 16px;margin:0 0 12px}" +
  ".trust{background:var(--wb);border-color:var(--w)}.trust strong{color:var(--w)}h1{margin:0 0 6px;font-size:1.45rem}h2{margin:0 0 8px;font-size:1.05rem}" +
  ".meta,.app-link{display:flex;flex-wrap:wrap;gap:8px;align-items:center}.meta{margin:6px 0 10px;font-size:.9rem;color:var(--m)}" +
  ".app-link{padding:9px 11px;border-radius:8px;background:var(--cd);border:1px solid var(--b)}" +
  ".badge{padding:2px 9px;border-radius:999px;font-size:.82rem;font-weight:600;border:1px solid var(--b)}" +
  ".b-ok{background:var(--okb);color:var(--ok);border-color:var(--ok)}.b-trust{background:var(--wb);color:var(--w);border-color:var(--w)}.b-list{background:var(--cd);color:var(--m)}" +
  ".btn{padding:4px 10px;border-radius:6px;background:var(--a);color:#fff;text-decoration:none;font-weight:600;font-size:.88rem}" +
  ".btn-s{background:0 0;color:var(--a);border:1px solid var(--a)}a{color:var(--a);word-break:break-word}" +
  "code,pre{font:13px/1.4 ui-monospace,monospace;background:var(--cd);border-radius:4px}code{padding:1px 4px;word-break:break-all}" +
  "pre{padding:9px 11px;overflow-x:auto;margin:6px 0;border:1px solid var(--b)}dl{display:grid;grid-template-columns:125px 1fr;gap:5px 10px;margin:0}" +
  "dt{color:var(--m);font-weight:600}dd{margin:0;word-break:break-word}table{width:100%;border-collapse:collapse;font-size:.84rem;margin-top:6px}" +
  "th,td{text-align:left;padding:6px;border-top:1px solid var(--b);vertical-align:top;word-break:break-all}th{color:var(--m);border-top:0}" +
  "ol{margin:6px 0 0;padding-left:20px}footer{font-size:.84rem;color:var(--m);text-align:center}";

/** Generates the exact deterministic 4-6 KB static HTML5 stub matching Rust `generate_stub_html`. */
export function generateStubHtml({ descriptor, entryAddress, lnsName, status = "listed", date, trustHolder = null }) {
  const d = validateDescriptor(descriptor);
  const name = parseLnsName(lnsName);
  if (!isIsoDate(date)) throw new Error("stub date must be YYYY-MM-DD");
  const entryB58 = typeof entryAddress === "string" ? (accountId(entryAddress), entryAddress.trim()) : toBase58(entryAddress);

  const escTitle = escapeHtml(d.title);
  const escModule = escapeHtml(d.module);
  const escName = escapeHtml(name);
  const escDate = escapeHtml(date);
  const escEntry = escapeHtml(entryB58);
  // `lezreg show` takes a program id or a registry name, never an entry address: the module is the
  // entry's registry name (H3 binds them), so this lists the entry shown beside it.
  const escShow = escapeHtml(`lezreg show ${shellQuote(d.module)}`);

  const isTrust = status === "held_in_trust" || Boolean(d.trust?.in_trust);
  // A name held in trust vouches for no files: a stub can't say both (M5).
  if (status === "verified" && isTrust) throw new Error("a held-in-trust listing can't be marked verified");
  const [badgeClass, badgeText] =
    status === "verified"
      ? ["b-ok", `Verified on ${escDate}`]
      : status === "held_in_trust"
        ? ["b-trust", `Listed (held in trust) on ${escDate} &mdash; Basecamp re-checks live`]
        : ["b-list", `Listed on ${escDate} &mdash; Basecamp re-checks live`];

  const parts = [];
  parts.push('<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">');
  parts.push('<meta name="viewport" content="width=device-width,initial-scale=1">');
  parts.push('<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; base-uri \'none\'; form-action \'none\'">');
  parts.push('<meta name="referrer" content="no-referrer">');
  parts.push(`<title>${escTitle} &middot; lns://${escName}</title>`);
  parts.push(`<style>${STUB_CSS}</style></head><body><main>`);

  if (isTrust) {
    const holder = trustHolder ?? d.trust?.holder ?? "the Directory Trust Account";
    const escHolder = escapeHtml(holder);
    const claimTarget = escapeHtml(d.trust?.claim_repo ?? d.repo ?? d.module);
    parts.push(`<aside class="trust" role="note"><strong>Held in trust:</strong> `);
    parts.push(`<code>lns://${escName}</code> is registered and held in trust by ${escHolder} for the developer of <code>${claimTarget}</code>. `);
    parts.push(`This is a community listing, <strong>not</strong> a developer vouch (no <code>app.${escModule}</code> record is set). Free transfer or instant release: <a href="#claim">Claim or remove this name</a>.</aside>`);
  }

  parts.push(`<header><h1>${escTitle}</h1><div class="meta">`);
  parts.push(`<span>Module: <code>${escModule}</code></span>`);
  parts.push(`<span>Name: <code>lns://${escName}</code></span>`);
  parts.push(`<span class="badge ${badgeClass}">${badgeText}</span></div>`);
  parts.push('<div class="app-link">');
  parts.push(`<a class="btn" href="${DIRECTORY_APPS_URL}#${escEntry}">App</a>`);
  parts.push(`<a class="btn btn-s" href="basecamp://registry/entry/${escEntry}">Open in Basecamp</a>`);
  parts.push(`<span>Entry: <code>${escEntry}</code> &middot; <code>${escShow}</code></span>`);
  parts.push("</div></header>");

  parts.push('<section id="about"><h2>About</h2>');
  if (d.description) parts.push(`<p>${escapeHtml(d.description)}</p>`);
  parts.push("<dl>");
  if (d.developer !== null) parts.push(`<dt>Developer</dt><dd>${escapeHtml(d.developer)}</dd>`);
  if (d.platforms) parts.push(`<dt>Platforms</dt><dd>${escapeHtml(d.platforms)}</dd>`);
  if (d.needs.length) {
    parts.push(`<dt>Dependencies</dt><dd>${d.needs.map((n) => `<code>${escapeHtml(n)}</code>`).join(", ")}</dd>`);
  }
  if (d.programs.length) {
    parts.push(`<dt>LEZ programs</dt><dd>${d.programs.map((p) => `<code>${escapeHtml(p)}</code>`).join(", ")}</dd>`);
  }
  if (d.note) parts.push(`<dt>Notes</dt><dd>${escapeHtml(d.note)}</dd>`);
  parts.push("</dl></section>");

  parts.push('<section id="source"><h2>Source &amp; Catalog</h2><dl>');
  if (d.repo !== null) parts.push(`<dt>Repository</dt><dd>${safeHttpsLink(d.repo, d.repo)}</dd>`);
  else parts.push("<dt>Repository</dt><dd>Not specified</dd>");
  if (d.catalog !== null) parts.push(`<dt>Basecamp catalog</dt><dd>${safeHttpsLink(d.catalog, d.catalog)}</dd>`);
  parts.push("</dl></section>");

  parts.push('<section id="release"><h2>Release &amp; Verification Hashes</h2>');
  if (d.release !== null) {
    parts.push(`<p>Version <code>${escapeHtml(d.release.version)}</code>`);
    if (d.release.page !== null) parts.push(` &middot; ${safeHttpsLink(d.release.page, "Release page")}`);
    parts.push("</p><table><thead><tr><th>File</th><th>SHA-256 &amp; Merkle Root</th></tr></thead><tbody>");
    for (const f of d.release.files) {
      parts.push(`<tr><td><code>${escapeHtml(f.file)}</code></td><td>sha256: <code>${f.sha256}</code><br>root: <code>${f.root}</code>`);
      if (f.manifest !== null) parts.push(`<br>manifest: <code>${f.manifest}</code>`);
      if (f.cid !== null) parts.push(`<br>cid: <code>${escapeHtml(f.cid)}</code>`);
      parts.push("</td></tr>");
    }
    parts.push("</tbody></table>");
  } else {
    parts.push("<p><strong>No release yet &mdash; build from source.</strong> No packaged <code>.lgx</code> files are published for this listing yet; follow the repository instructions to build locally.</p>");
  }
  parts.push("</section>");

  parts.push('<section id="install"><h2>Install &amp; Verify</h2>');
  if (d.release !== null && status === "verified") {
    parts.push("<p>Open this entry in Logos Basecamp to verify the LNS record, repository <code>metadata.json</code>, and release package hashes locally before installing.</p>");
    parts.push(`<pre>${escShow}\nlezreg app verify &lt;downloaded.lgx&gt;\nlezreg app get ${escName} ${escModule} -o ${escModule}.lgx</pre>`);
  } else if (d.release !== null) {
    // A listing has no app.<module> record, so `lezreg app get` cannot fetch it: files come from the release page, checked by hash.
    // Quoted for the shell, then escaped for HTML (H2).
    const files = d.release.files.map((f) => escapeHtml(shellQuote(f.file))).join(" ");
    parts.push("<p>Download the files only from the developer&rsquo;s release page above. Check each download (its SHA-256 must match the table), then install them in Basecamp in the order listed.</p>");
    parts.push(`<pre>shasum -a 256 ${files}\n${escShow}</pre>`);
  } else {
    parts.push("<p>No release file to install yet: build it from the developer&rsquo;s repository, following its instructions.</p>");
    parts.push(`<pre>${escShow}</pre>`);
  }
  parts.push("</section>");

  if (isTrust) {
    parts.push('<section id="claim"><h2>Claim or Remove This Name</h2><ol>');
    parts.push(`<li>Add <code>"author": "lns:${escName}"</code> to <code>metadata.json</code> on your repository's default branch.</li>`);
    parts.push(`<li>Commit <code>.well-known/lns-claim.txt</code> containing <code>transfer lns:${escName} to &lt;YourAccountId&gt;</code> so transfer binds strictly to repository control.</li>`);
    parts.push(`<li>Open a <a href="${CLAIM_ISSUE_URL}" rel="noopener noreferrer">claim issue</a>. The trustee checks your repository&rsquo;s <code>HEAD</code> and transfers the name to you for free. Want the listing and the name removed instead? Open an issue on the same page and they go at once.</li>`);
    parts.push("</ol></section>");
  }

  parts.push(`<footer>Auto-generated stub for <code>lns://${escName}</code>. The name holder can replace this page with a custom site in one publish.</footer>`);
  parts.push("</main></body></html>");

  const html = parts.join("");
  const byteLen = utf8.encode(html).length;
  if (byteLen > MAX_STUB_HTML_BYTES) {
    throw new Error(`generated stub HTML is ${byteLen} bytes; hard cap is ${MAX_STUB_HTML_BYTES}`);
  }
  return html;
}
