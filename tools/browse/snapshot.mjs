#!/usr/bin/env node
// tools/browse/snapshot.mjs: reads the whole LEZ Program Registry from a sequencer and writes one
// JSON snapshot, which build.mjs turns into a static site anyone can browse.
//
// The snapshot is a convenience copy, never an authority: every page it becomes says when it was
// taken and how to check the entry live (`lezreg show`). Anyone can run it (self-hostable):
//
//   node tools/browse/snapshot.mjs --rpc https://testnet.lez.logos.co \
//     --registry 6yM4pBfzJfKFXGzrnUF4GPurGfCnVDYRJfdnCqDLGiCP --out snapshot.json
//
// Options: --storage <Logos Storage API> (IDLs; default http://127.0.0.1:8080/api/storage/v1),
// --idl-mirror <https URL ending in /> (IDL copies named <sha256>.json; hash-checked),
// --idl-cache <dir> (keeps IDL bytes by sha256, hash-checked on every read),
// --no-git (read nothing from GitHub/GitLab/Codeberg: no IDL fallback, no repository link).
import { writeFileSync, readFileSync, mkdirSync, existsSync } from "node:fs";
import { join } from "node:path";
import { Registry, fetchIdlFromGit, parseIdl, idlCalls, repoLink, hex, sha256, toBase58, readCapped, MAX_IDL } from "../../sdk/js/lezreg.js";
import { extractDescriptorFromIdl, isAppId } from "../../sdk/js/app_registry.js";

const args = process.argv.slice(2);
const opt = (k, d = null) => {
  const i = args.indexOf(k);
  return i >= 0 ? args[i + 1] : d;
};
const RPC = opt("--rpc");
const REGISTRY = opt("--registry");
const OUT = opt("--out", "snapshot.json");
const STORAGE = opt("--storage", "http://127.0.0.1:8080/api/storage/v1");
const MIRROR = opt("--idl-mirror");
const CACHE = opt("--idl-cache");
if (CACHE) mkdirSync(CACHE, { recursive: true });
const GIT = !args.includes("--no-git") && process.env.LEZREG_NO_GIT !== "1";
// --activity-cache <file>: when each entry's GitHub repository last changed, read at most once a day per
// repository from GitHub's public API (no token). Other hosts are not checked.
const ACT = opt("--activity-cache");
const QUIET_DAYS = 90;
if (!RPC || !REGISTRY) {
  console.error("usage: snapshot.mjs --rpc <url> --registry <id> [--out f] [--storage api] [--idl-mirror url/] [--no-git]");
  process.exit(2);
}
if (MIRROR && !/^https:\/\/[a-z0-9.-]+\/[A-Za-z0-9._/-]*\/$/.test(MIRROR)) throw new Error("--idl-mirror must be an https URL ending in /");

const reg = new Registry({ rpc: RPC, registry: REGISTRY });

let actCache = {};
if (GIT && ACT && existsSync(ACT)) {
  try {
    actCache = JSON.parse(readFileSync(ACT, "utf8"));
  } catch {
    actCache = {};
  }
}
/**
 * The repository's activity: { pushedAt: "YYYY-MM-DD" | null, state }, where state is "active",
 * "quiet" (no change in QUIET_DAYS days), "archived" or "gone"; null when it can't be told (not
 * GitHub, --no-git, or never read). A failed read keeps the last answer.
 */
async function activity(repo) {
  if (!GIT) return null;
  const m = /^https:\/\/github\.com\/([A-Za-z0-9-]{1,39})\/([A-Za-z0-9._-]{1,100}?)(?:\.git)?\/?$/.exec(repo ?? "");
  if (!m) return null;
  const key = `${m[1]}/${m[2]}`.toLowerCase();
  const c = actCache[key];
  if (!c || Date.now() - c.checkedAt > 24 * 3600 * 1000) {
    try {
      await pause(200);
      const res = await fetch(`https://api.github.com/repos/${m[1]}/${m[2]}`, { credentials: "omit", headers: { accept: "application/vnd.github+json", "user-agent": "lezreg-browse" } });
      if (res.status === 404) actCache[key] = { checkedAt: Date.now(), gone: true };
      else if (res.ok) {
        const j = await res.json();
        const d = String(j.pushed_at ?? "").slice(0, 10);
        actCache[key] = { checkedAt: Date.now(), pushedAt: /^\d{4}-\d{2}-\d{2}$/.test(d) ? d : null, archived: j.archived === true };
      }
    } catch {
      // keep the last answer
    }
  }
  const a = actCache[key];
  if (!a) return null;
  const state = a.gone ? "gone" : a.archived ? "archived" : a.pushedAt && Date.now() - Date.parse(a.pushedAt) > QUIET_DAYS * 86400000 ? "quiet" : "active";
  return { pushedAt: a.pushedAt ?? null, state };
}
// One request at a time, a little apart: a public sequencer is shared.
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const big = (v) => (typeof v === "bigint" ? Number(v) : v);

/** Bytes that hash to the entry's IDL reference, or null. */
async function matches(bytes, ref) {
  return bytes && bytes.length === ref.size && hex(await sha256(bytes)) === ref.sha256 ? bytes : null;
}

async function getBytes(url) {
  try {
    const res = await fetch(url, { redirect: "error", credentials: "omit" });
    return res.ok ? await readCapped(res, MAX_IDL) : null;
  } catch {
    return null;
  }
}

/**
 * The entry's IDL: from the cache, then the Storage node, then the mirror, then the entry's own
 * repository. Bytes are kept only if they hash to the on-chain reference. Returns parseIdl's
 * answer plus `from`, or `{kind: "unavailable"}`.
 */
async function idlOf(e) {
  const ref = e.idl;
  const cached = CACHE ? join(CACHE, ref.sha256) : null;
  const tries = [
    ["cache", async () => (cached && existsSync(cached) ? new Uint8Array(readFileSync(cached)) : null)],
    ["storage", async () => getBytes(`${STORAGE}/data/z${toBase58(ref.cid)}/network/stream?advertise=false`)],
    ["mirror", async () => (MIRROR ? getBytes(`${MIRROR}${ref.sha256}.json`) : null)],
    ["git", async () => (GIT ? (await fetchIdlFromGit(e)).bytes ?? null : null)],
  ];
  for (const [from, get] of tries) {
    const bytes = await matches(await get(), ref);
    if (!bytes) continue;
    if (cached && from !== "cache") writeFileSync(cached, bytes);
    return { ...parseIdl(bytes), from };
  }
  return { kind: "unavailable", status: "unavailable: no Storage node, mirror or repository served bytes matching the chain", from: null };
}

const started = Date.now();
const lastBlock = await reg.call("getLastBlockId", []);
const items = [];
let after = null;
let total = 0;
do {
  const page = await reg.list({ after, limit: 50 });
  items.push(...page.items);
  after = page.next;
  total = big(page.total);
} while (after);

const entries = [];
for (const it of items) {
  const e = it.entry;
  if (!e) continue;
  await pause(100);
  const isApp = await isAppId(e.program, e.name);
  let header = null;
  let freshness = "app";
  if (!isApp) {
    const r = await reg.resolve(e.program);
    header = r.header ? { immutable: !!r.header.immutable, imageId: r.header.imageId } : null;
    freshness = !header ? "no-program" : header.imageId === e.imageId ? "fresh" : "stale";
  }
  const idl = await idlOf(e);
  let descriptor = null;
  try {
    descriptor = idl.idl ? extractDescriptorFromIdl(idl.idl) : null;
  } catch {
    descriptor = null;
  }
  if (descriptor && descriptor.module !== e.name) descriptor = null;
  const calls = idl.kind === "ok" && !descriptor ? idlCalls(idl.idl).map((c) => ({ name: c.name, args: (c.args ?? []).map((a) => ({ name: a.name, label: a.label })) })) : [];
  const link = await repoLink(e, { git: GIT });
  const act = await activity(descriptor?.repo || e.source.repo);
  const lns = /^lns:([a-z0-9-]{1,64})$/.exec(e.authorLabel ?? "")?.[1] ?? null;
  entries.push({
    address: it.address,
    seq: big(it.link?.seq ?? 0),
    kind: e.kind === 0 ? "deployer" : "community",
    program: e.program,
    author: e.author,
    registrant: e.registrant,
    name: e.name,
    version: e.version,
    description: e.description,
    authorLabel: e.authorLabel,
    lns,
    tags: e.tags,
    inTrust: e.tags.includes("in-trust"),
    frozen: e.frozen,
    revision: big(e.revision),
    registeredAt: big(e.registeredAt),
    updatedAt: big(e.updatedAt),
    imageId: e.imageId,
    source: { repo: e.source.repo, commit: e.source.commit, dockerRoot: e.source.dockerRoot },
    build: e.build,
    idlRef: { sha256: e.idl.sha256, size: big(e.idl.size) },
    isApp,
    header,
    freshness,
    idl: { kind: idl.kind, status: idl.status, format: idl.format ?? null, from: idl.from ?? null, calls },
    app: descriptor
      ? {
          title: descriptor.title,
          developer: descriptor.developer,
          repo: descriptor.repo,
          catalog: descriptor.catalog,
          platforms: descriptor.platforms ?? null,
          needs: descriptor.needs ?? [],
          release: descriptor.release ? { version: descriptor.release.version, page: descriptor.release.page, files: descriptor.release.files.map((f) => ({ file: f.file, module: f.module, sha256: f.sha256 })) } : null,
          note: descriptor.note,
          listed: descriptor.listed,
          trust: descriptor.trust ? { holder: descriptor.trust.holder, claimRepo: descriptor.trust.claim_repo } : null,
        }
      : null,
    repoLink: link,
    activity: act,
  });
}

if (GIT && ACT) writeFileSync(ACT, JSON.stringify(actCache, null, 1) + "\n");

const snapshot = {
  format: "lezreg-browse/1",
  takenAt: new Date().toISOString(),
  rpc: RPC,
  registry: REGISTRY,
  lastBlock: big(lastBlock),
  total,
  git: GIT,
  entries,
};
writeFileSync(OUT, JSON.stringify(snapshot, (_, v) => (typeof v === "bigint" ? Number(v) : v), 1) + "\n");
console.log(`${entries.length} of ${total} entries, block ${snapshot.lastBlock}, ${Math.round((Date.now() - started) / 1000)} s -> ${OUT}`);
