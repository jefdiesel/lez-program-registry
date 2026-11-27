// node --test sdk/js/app_registry.test.mjs
// Tests for unified app+program registry support in @lezreg/sdk (PLAN-APP-REGISTRY-v2 Part 1).
import { describe, it } from "node:test";
import assert from "node:assert/strict";

import {
  APP_ID_PREFIX,
  DESCRIPTOR_FORMAT,
  MAX_DESCRIPTOR_BYTES,
  NO_PROGRAM_COMMIT,
  TARGET_STUB_MAX_BYTES,
  TARGET_STUB_MIN_BYTES,
  appId,
  appIdBase58,
  autofillApp,
  buildUnifiedEntry,
  canonicalJson,
  compareVersions,
  deterministicEntryAddress,
  encodeDescriptor,
  escapeHtml,
  extractDescriptorFromIdl,
  filterUnifiedList,
  formatPlatforms,
  generateStubHtml,
  hex,
  isAppId,
  isNoProgramBuild,
  isZeroCommit,
  noCommitSource,
  noProgramBuild,
  normalizeRepoUrl,
  parseAppRecord,
  parseDescriptor,
  parseLnsName,
  parseStrictJson,
  parseTrustRecord,
  prepareDescriptor,
  prettifyTitle,
  resolveUnifiedList,
  sameRepoOrigin,
  sha256,
  suggestLnsName,
  toBase58,
  verifyAppEntry,
  verifyDescriptorBytes,
  bindingOf,
  isVerifiedFor,
  shellQuote,
  isSafeFilename,
  isSafeHttpsUrl,
  isIsoDate,
  descriptorFromIdlBytes,
} from "./lezreg.js";

const utf8 = new TextEncoder();

describe("app_id and Part 0 sentinels", () => {
  it("matches NIST SHA-256 vectors and domain-separates lns-app:<module>", async () => {
    assert.equal(hex(await sha256(utf8.encode(""))), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert.equal(hex(await sha256(utf8.encode("abc"))), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

    const modules = ["manifesto_ui", "bubble", "bosphorus_ui", "dhun_commons", "pukaar_ui", "offline_zcash"];
    const seen = new Set();
    for (const m of modules) {
      const id = await appId(m);
      const expected = await sha256(utf8.encode(APP_ID_PREFIX + m));
      assert.equal(hex(id), hex(expected));
      assert.notEqual(hex(id), hex(await sha256(utf8.encode(m))));
      const b58 = await appIdBase58(m);
      assert.equal(b58, toBase58(id));
      assert.equal(await isAppId(b58, m), true);
      assert.equal(await isAppId(b58, "other_mod"), false);
      assert.equal(seen.has(b58), false);
      seen.add(b58);
    }

    for (const bad of ["", "_leading", "-dash", "Upper", "a/b", "a".repeat(29)]) {
      await assert.rejects(() => appId(bad));
    }
  });

  it("recognises no-program BuildConfig and zero-commit SourceRef sentinels", () => {
    const b = noProgramBuild("bosphorus_ui", "metadata.json");
    assert.equal(isNoProgramBuild(b), true);
    assert.equal(b.schema, 1);
    assert.equal(b.builder, 1);
    assert.equal(b.manifestPath, "metadata.json");
    assert.equal(b.binary, "bosphorus_ui");

    const s = noCommitSource("https://offlinezcash.com/");
    assert.equal(isZeroCommit(s.commit), true);
    assert.equal(s.commit, NO_PROGRAM_COMMIT);
  });
});

describe("lezreg-app/1 descriptor", () => {
  const sample = {
    format: DESCRIPTOR_FORMAT,
    module: "bosphorus_ui",
    title: "Bosphorus",
    description: "A wallet and lending app.",
    developer: "merkle-groot",
    repo: "https://github.com/merkle-groot/bosphorus",
    lns_name: "bosphorus",
    platforms: "macOS (Apple chip)",
    needs: ["bosphorus"],
    programs: [toBase58(new Uint8Array(32).fill(7))],
    release: {
      version: "0.2.0",
      page: "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0",
      files: [
        {
          file: "bosphorus_ui-0.2.0.lgx",
          module: "bosphorus_ui",
          sha256: "46".repeat(32),
          root: "b5".repeat(32),
        },
      ],
    },
    note: "Pre-release.",
    listed: "2026-11-26",
    trust: {
      in_trust: true,
      holder: "Directory Trust Account",
      claim_repo: "https://github.com/merkle-groot/bosphorus",
    },
  };

  it("canonicalizes (RFC 8785), hashes, verifies against ContentRef, and extracts from IDL", async () => {
    assert.equal(canonicalJson({ b: [1, { z: null, a: true }], a: "x" }), '{"a":"x","b":[1,{"a":true,"z":null}]}');
    // UTF-16 code unit ordering: "z" < "\u00e9" < "\u{1f600}"
    assert.equal(canonicalJson({ "\u{1f600}": 1, "\u00e9": 2, z: 3 }), '{"z":3,"\u00e9":2,"\u{1f600}":1}');
    assert.throws(() => canonicalJson([1.5]));

    const prep = await prepareDescriptor(sample);
    assert.equal(prep.filename, "bosphorus_ui-0.2.0.app.json");
    assert.equal(prep.size, prep.bytes.length);
    assert.equal(prep.sha256, hex(await sha256(prep.bytes)));

    const ref = { cid: prep.rawCid, sha256: prep.sha256, size: prep.size, peerHint: null };
    const parsed = await verifyDescriptorBytes(prep.bytes, ref);
    assert.equal(parsed.module, "bosphorus_ui");
    assert.deepEqual(encodeDescriptor(parsed), prep.bytes);

    // Tampered bytes fail ContentRef hash check
    const tampered = new Uint8Array(prep.bytes);
    tampered[2] ^= 1;
    await assert.rejects(() => verifyDescriptorBytes(tampered, ref), /sha256 mismatch/);

    // Standalone and embedded IDL metadata.app extraction
    assert.equal(extractDescriptorFromIdl(sample)?.module, "bosphorus_ui");
    assert.equal(extractDescriptorFromIdl({ version: "2", messages: [], metadata: { app: sample } })?.module, "bosphorus_ui");
    assert.equal(extractDescriptorFromIdl({ version: "2", messages: [] }), null);
  });

  it("rejects hostile inputs with clear errors", () => {
    // Duplicate keys (including unicode escape duplicate)
    assert.throws(() => parseDescriptor('{"format":"lezreg-app/1","module":"a","module":"b","title":"T"}'), /duplicate key/);
    assert.throws(() => parseStrictJson('{"a":1,"\\u0061":2}'), /duplicate key/);

    // Size cap and excessive nesting
    assert.throws(() => parseDescriptor(new Uint8Array(MAX_DESCRIPTOR_BYTES + 1).fill(0x20)), /limit/);
    assert.throws(() => parseDescriptor("[".repeat(65) + "]".repeat(65)), /nested/);

    // Wrong format / non-object
    assert.throws(() => parseDescriptor("[]"));
    assert.throws(() => parseDescriptor('{"format":"other/1","module":"a","title":"T"}'));

    // Bidi override & ANSI escape
    assert.throws(() => parseDescriptor(JSON.stringify({ ...sample, title: "App\u202Eevil" })));
    assert.throws(() => parseDescriptor(JSON.stringify({ ...sample, description: "ok\x1b[2Kfake" })));

    // Unsafe URLs
    for (const bad of [
      "javascript:alert(1)",
      "http://github.com/a/b",
      "https://localhost/a/b",
      "https://127.0.0.1/a/b",
      "https://192.168.0.1/a/b",
      "https://user:pass@github.com/a/b",
      "https://github.com@evil.com/a/b",
    ]) {
      assert.throws(() => parseDescriptor(JSON.stringify({ ...sample, repo: bad })), bad);
    }

    // Path traversal filename, non-normalised LNS name, uppercase hex
    assert.throws(() =>
      parseDescriptor(JSON.stringify({ ...sample, release: { ...sample.release, files: [{ ...sample.release.files[0], file: "../x.lgx" }] } }))
    );
    assert.throws(() => parseDescriptor(JSON.stringify({ ...sample, lns_name: "lns:Bosphorus" })));
    assert.throws(() =>
      parseDescriptor(JSON.stringify({ ...sample, release: { ...sample.release, files: [{ ...sample.release.files[0], sha256: "AA".repeat(32) }] } }))
    );
  });
});

describe("pure three-check verifier", () => {
  const REPO = "https://github.com/merkle-groot/bosphorus";
  const DL_URL = "https://github.com/merkle-groot/bosphorus/releases/download/basecamp-v0.2.0/bosphorus_ui-0.2.0.lgx";
  const SIB_URL = "https://github.com/merkle-groot/bosphorus/releases/download/basecamp-v0.2.0/bosphorus-0.2.0.lgx";
  const goodRecord = parseAppRecord(
    JSON.stringify({ v: 1, root: "aa".repeat(32), sha256: "bb".repeat(32), manifest: "cc".repeat(32), version: "0.2.0" })
  );

  const goodInput = () => ({
    module: "bosphorus_ui",
    repoUrl: REPO,
    lns: { kind: "record", name: "bosphorus", forwardedFrom: null, record: goodRecord },
    metadata: { kind: "present", text: '{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}' },
    release: {
      kind: "files",
      files: [
        {
          module: "bosphorus_ui",
          file: "bosphorus_ui-0.2.0.lgx",
          downloadUrl: DL_URL,
          sha256: "bb".repeat(32),
          evidence: {
            kind: "full",
            computedRoot: "aa".repeat(32),
            manifestRoot: "aa".repeat(32),
            manifestSha256: "cc".repeat(32),
            manifestName: "bosphorus_ui",
            manifestVersion: "0.2.0",
            manifestAuthor: "lns:bosphorus",
          },
        },
      ],
    },
    siblingRecords: {},
    authorHoldsName: true,
  });

  it("verifies full and digest-only passes, plus forwarding and unchecked siblings", () => {
    const r = verifyAppEntry(goodInput());
    assert.equal(r.verdict, "verified");
    assert.equal(r.failedCheck, null);
    assert.equal(r.publisher, "bosphorus");
    assert.equal(r.version, "0.2.0");

    const dIn = goodInput();
    dIn.release.files[0].evidence = { kind: "digest_only", version: "0.2.0" };
    assert.equal(verifyAppEntry(dIn).verdict, "verified_digest");

    // C1: a forwarded name is never verified.
    const fIn = goodInput();
    fIn.lns = { kind: "record", name: "merklegroot", forwardedFrom: "bosphorus", record: goodRecord };
    const fr = verifyAppEntry(fIn);
    assert.equal(fr.verdict, "listed");
    assert.equal(fr.failedCheck, "lns_forwarded");
    assert.equal(fr.publisher, null);
    assert.equal(fr.forwardedFrom, "bosphorus");

    const sIn = goodInput();
    sIn.release.files.push({
      module: "bosphorus",
      file: "bosphorus-0.2.0.lgx",
      downloadUrl: SIB_URL,
      sha256: "40".repeat(32),
      evidence: { kind: "digest_only", version: "0.2.0" },
    });
    // M2: a module the name does not vouch for makes it unverified.
    const sr = verifyAppEntry(sIn);
    assert.equal(sr.verdict, "listed");
    assert.equal(sr.failedCheck, "sibling_unvouched");
    assert.deepEqual(sr.uncheckedSiblings, ["bosphorus"]);
  });

  const goodDescriptor = () => ({
    module: "bosphorus_ui",
    title: "Bosphorus",
    description: "A test app",
    developer: null,
    repo: REPO,
    lns_name: "bosphorus",
    catalog: null,
    platforms: null,
    needs: [],
    programs: [],
    release: {
      version: "0.2.0",
      page: "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0",
      files: [{ file: "bosphorus_ui-0.2.0.lgx", module: "bosphorus_ui", sha256: "bb".repeat(32), root: "aa".repeat(32), manifest: "cc".repeat(32), cid: null }],
    },
    note: null,
    listed: null,
    trust: null,
  });

  it("c1: binds the verdict to one entry, module and descriptor hash", () => {
    const real = toBase58(new Uint8Array(32).fill(1));
    const copy = toBase58(new Uint8Array(32).fill(2));
    const entry = { name: "bosphorus_ui", idl: { sha256: "51".repeat(32) } };
    const r = verifyAppEntry({ ...goodInput(), binding: bindingOf(real, entry), descriptor: goodDescriptor() });
    assert.equal(r.verdict, "verified", r.reason);
    assert.equal(isVerifiedFor(r, real, entry), true);
    assert.equal(isVerifiedFor(r, copy, entry), false);
    assert.equal(isVerifiedFor(r, real, { name: "bosphorus_ui", idl: { sha256: "52".repeat(32) } }), false);
    assert.equal(isVerifiedFor(r, real, { name: "other_ui", idl: { sha256: "51".repeat(32) } }), false);
    assert.equal(isVerifiedFor(verifyAppEntry(goodInput()), real, entry), false);
  });

  it("c1: a bound verdict needs the entry author to hold the name", () => {
    const addr = toBase58(new Uint8Array(32).fill(1));
    const entry = { name: "bosphorus_ui", idl: { sha256: "51".repeat(32) } };
    const r = verifyAppEntry({ ...goodInput(), binding: bindingOf(addr, entry), descriptor: goodDescriptor(), authorHoldsName: false });
    assert.equal(r.verdict, "listed");
    assert.equal(r.failedCheck, "author_not_holder");
    assert.equal(isVerifiedFor(r, addr, entry), false);
    for (const holds of [null, undefined]) {
      const u = verifyAppEntry({ ...goodInput(), binding: bindingOf(addr, entry), descriptor: goodDescriptor(), authorHoldsName: holds });
      assert.equal(u.verdict, "unchecked", String(holds));
      assert.equal(isVerifiedFor(u, addr, entry), false);
    }
  });

  it("c1/n5: the descriptor lists this module's release, with that version's hashes", () => {
    const noRelease = { ...goodDescriptor(), release: null };
    assert.equal(verifyAppEntry({ ...goodInput(), descriptor: noRelease }).failedCheck, "descriptor_mismatch");
    // An older kept release's hashes under the newest version: refused.
    const rec = { ...goodRecord, releases: [...goodRecord.releases, { root: "11".repeat(32), sha256: "22".repeat(32), manifest: null, version: "0.1.0" }] };
    const old = goodDescriptor();
    old.release.files[0] = { ...old.release.files[0], root: "11".repeat(32), sha256: "22".repeat(32), manifest: null };
    const inp = { ...goodInput(), lns: { kind: "record", name: "bosphorus", forwardedFrom: null, record: rec } };
    const r = verifyAppEntry({ ...inp, descriptor: old });
    assert.equal(r.failedCheck, "descriptor_mismatch", r.reason);
    assert.equal(verifyAppEntry({ ...inp, descriptor: goodDescriptor() }).verdict, "verified");
  });

  it("c1: every installable descriptor field must match what the name vouches for", () => {
    const tampers = {
      "trojan hash": (d) => { d.release.files[0].sha256 = "66".repeat(32); },
      "extra trojan file": (d) => { d.release.files.push({ ...d.release.files[0], file: "x.lgx", sha256: "67".repeat(32) }); },
      "unvouched sibling": (d) => { d.release.files.push({ ...d.release.files[0], module: "bosphorus" }); },
      "unvouched cid": (d) => { d.release.files[0].cid = "zdj7WAttackerCid0000000000"; },
      catalog: (d) => { d.catalog = "https://evil.example/logos-repo.json"; },
      programs: (d) => { d.programs = [toBase58(new Uint8Array(32).fill(9))]; },
      page: (d) => { d.release.page = "https://evil.example/download"; },
      repo: (d) => { d.repo = "https://github.com/attacker/bosphorus"; },
      version: (d) => { d.release.version = "99.0.0"; },
      module: (d) => { d.module = "other_ui"; },
      "in trust": (d) => { d.trust = { in_trust: true, holder: null, claim_repo: null }; },
    };
    for (const [what, t] of Object.entries(tampers)) {
      const d = goodDescriptor();
      t(d);
      const r = verifyAppEntry({ ...goodInput(), descriptor: d });
      assert.equal(r.verdict, "mismatch", what);
      assert.equal(r.failedCheck, "descriptor_mismatch", what);
    }
  });

  it("c1: held in trust only for the entry the trust record names", () => {
    const listing = toBase58(new Uint8Array(32).fill(1));
    const trust = parseTrustRecord(JSON.stringify({ v: 1, module: "bosphorus_ui", repo: REPO, entry: listing, holder: "Dir" }));
    const lns = { kind: "held_in_trust", name: "bosphorus", trust };
    const e = { name: "bosphorus_ui", idl: { sha256: "00".repeat(32) } };
    assert.equal(verifyAppEntry({ ...goodInput(), lns, binding: bindingOf(listing, e) }).verdict, "held_in_trust");
    assert.equal(verifyAppEntry({ ...goodInput(), lns, binding: bindingOf(toBase58(new Uint8Array(32).fill(2)), e) }).verdict, "listed");
  });

  it("m2: every file for the module is checked", () => {
    const i = goodInput();
    i.release.files.push({ ...i.release.files[0], file: "bosphorus_ui-0.2.0-linux.lgx", downloadUrl: DL_URL.replace("0.2.0.lgx", "0.2.0-linux.lgx"), sha256: "77".repeat(32) });
    assert.equal(verifyAppEntry(i).failedCheck, "file_hash_mismatch");
  });

  it("reports exact failure leg and code for every Leg 1, Leg 2, and Leg 3 failure", () => {
    const cases = [
      [{ lns: { kind: "no_name" } }, "listed", "leg1_lns", "no_lns_name"],
      [{ lns: { kind: "not_registered", name: "bosphorus" } }, "listed", "leg1_lns", "lns_not_registered"],
      [{ lns: { kind: "not_published", name: "bosphorus" } }, "listed", "leg1_lns", "lns_not_published"],
      [{ lns: { kind: "ambiguous", name: "bosphorus", why: "dup" } }, "mismatch", "leg1_lns", "lns_ambiguous"],
      [
        {
          lns: {
            kind: "held_in_trust",
            name: "bosphorus",
            trust: parseTrustRecord(
              JSON.stringify({ v: 1, module: "bosphorus_ui", repo: REPO, entry: toBase58(new Uint8Array(32).fill(1)), holder: "Dir" })
            ),
          },
        },
        "held_in_trust",
        "leg1_lns",
        "lns_held_in_trust",
      ],
      [{ metadata: { kind: "unavailable", reason: "429" } }, "unchecked", "leg2_metadata", "metadata_unavailable"],
      [{ metadata: { kind: "missing" } }, "listed", "leg2_metadata", "metadata_missing"],
      [{ metadata: { kind: "present", text: "not json" } }, "mismatch", "leg2_metadata", "metadata_malformed"],
      [{ metadata: { kind: "present", text: '{"name":"bosphorus_ui","author":"alice"}' } }, "listed", "leg2_metadata", "metadata_author_missing"],
      [{ metadata: { kind: "present", text: '{"name":"bosphorus_ui","author":"lns:other"}' } }, "listed", "leg2_metadata", "metadata_author_mismatch"],
      [{ metadata: { kind: "present", text: '{"name":"wrong","author":"lns:bosphorus"}' } }, "mismatch", "leg2_metadata", "metadata_module_mismatch"],
      [{ release: { kind: "no_release" } }, "listed", "leg3_release", "no_release"],
      [{ release: { kind: "unavailable", reason: "CORS" } }, "unchecked", "leg3_release", "release_unavailable"],
    ];
    for (const [patch, verdict, leg, code] of cases) {
      const r = verifyAppEntry({ ...goodInput(), ...patch });
      assert.equal(r.verdict, verdict, code);
      assert.equal(r.failedLeg, leg, code);
      assert.equal(r.failedCheck, code, code);
    }

    // Leg 3 origin pinning & hash mismatches
    const spoof = goodInput();
    spoof.release.files[0].downloadUrl = "https://github.com/attacker/bosphorus/releases/download/v0.2.0/bosphorus_ui.lgx";
    assert.equal(verifyAppEntry(spoof).failedCheck, "release_origin_mismatch");

    const badRoot = goodInput();
    badRoot.release.files[0].evidence.computedRoot = "11".repeat(32);
    assert.equal(verifyAppEntry(badRoot).failedCheck, "root_mismatch");

    const badSha = goodInput();
    badSha.release.files[0].sha256 = "99".repeat(32);
    assert.equal(verifyAppEntry(badSha).failedCheck, "file_hash_mismatch");

    const badMan = goodInput();
    badMan.release.files[0].evidence.manifestSha256 = "dd".repeat(32);
    assert.equal(verifyAppEntry(badMan).failedCheck, "manifest_hash_mismatch");

    const badVer = goodInput();
    badVer.release.files[0].evidence.manifestVersion = "9.9.9";
    assert.equal(verifyAppEntry(badVer).failedCheck, "version_mismatch");

    assert.equal(normalizeRepoUrl("https://GitHub.com/Roxanneen/Manifesto-app.git/"), "https://github.com/roxanneen/manifesto-app");
    assert.equal(sameRepoOrigin(REPO, DL_URL), true);
    assert.equal(sameRepoOrigin(REPO, "https://github.com.evil.example/merkle-groot/bosphorus/releases/x.lgx"), false);
    assert.equal(parseLnsName("LNS:@Bosphorus.lez"), "bosphorus");
    assert.throws(() => parseLnsName("\ufeffbosphorus"));
  });
});

describe("unified read model: no entry hides another", () => {
  it("hides delisted, keeps every entry its own card, binds verdicts, and counts look-alikes", async () => {
    const p = await appIdBase58("bosphorus_ui");
    const trustee = toBase58(new Uint8Array(32).fill(1));
    const dev = toBase58(new Uint8Array(32).fill(2));
    const other = toBase58(new Uint8Array(32).fill(3));
    const mkEntry = (author, version, repo, tags, regAt, program = p, name = "bosphorus_ui") => ({
      program,
      author,
      registrant: author,
      name,
      version,
      authorLabel: "lns:bosphorus",
      tags,
      source: { repo },
      idl: { sha256: "01".repeat(32) },
      imageId: "00".repeat(32),
      registeredAt: BigInt(regAt),
    });
    const bound = async (fill, seq, entry, verdict, kind = "third-party", descriptor = { module: "bosphorus_ui", title: "Bosphorus" }) => {
      const address = toBase58(new Uint8Array(32).fill(fill));
      return buildUnifiedEntry({ address, seq, entry, kind, descriptor, verification: { verdict, binding: bindingOf(address, entry) } });
    };

    const delisted = await buildUnifiedEntry({
      address: toBase58(new Uint8Array(32).fill(10)),
      seq: 1,
      entry: mkEntry(trustee, "0.1.0", "https://github.com/merkle-groot/bosphorus", ["app", "delisted"], 10),
      kind: "third-party",
    });
    assert.equal(resolveUnifiedList([delisted]).length, 0);
    assert.equal(resolveUnifiedList([delisted], { includeDelisted: true }).length, 1);

    // H1: a higher version on the same repository never replaces another entry.
    const u1 = await bound(11, 1, mkEntry(trustee, "0.2.0", "https://github.com/merkle-groot/bosphorus", ["app", "in-trust"], 50), "held_in_trust");
    const u2 = await bound(12, 2, mkEntry(other, "99.0.0", "https://GitHub.com/merkle-groot/Bosphorus.git", ["app"], 20), "listed");
    const both = resolveUnifiedList([u1, u2]);
    assert.equal(both.length, 2);
    assert.ok(both.every((u) => u.alternatives.length === 0 && u.sameModuleListings === 1));

    // C2: a verified entry (here a look-alike from another repo) never hides another app.
    const vDev = await bound(13, 3, mkEntry(dev, "0.2.0", "https://github.com/merkle-groot/bosphorus", ["app"], 100), "verified");
    const vEvil = await bound(14, 4, mkEntry(other, "9.9.9", "https://github.com/attacker/bosphorus", ["app"], 120), "verified");
    const all = resolveUnifiedList([u1, vDev, vEvil]);
    assert.equal(all.length, 3);
    assert.ok(all.every((u) => u.sameModuleListings === 2));

    // C1: a copied entry carrying another entry's verdict is not verified.
    const copyEntry = mkEntry(other, "0.2.0", "https://github.com/merkle-groot/bosphorus", ["app"], 130);
    const copy = await buildUnifiedEntry({ address: toBase58(new Uint8Array(32).fill(15)), seq: 5, entry: copyEntry, kind: "third-party", verification: vDev.verification });
    assert.equal(copy.isVerified, false);
    assert.equal(copy.isInTrust, false);
    assert.equal(copy.verdict, "unchecked");
    assert.equal(vDev.isVerified, true);
    // N1: an app with no descriptor to show is never shown verified.
    const bare = await bound(18, 9, mkEntry(dev, "0.2.0", "https://github.com/merkle-groot/bosphorus", ["app"], 140), "verified", "third-party", null);
    assert.equal(bare.isVerified, false);
    assert.equal(bare.verdict, "unchecked");

    // H3: a descriptor for another module is not used.
    const wrong = await buildUnifiedEntry({ address: toBase58(new Uint8Array(32).fill(16)), seq: 6, entry: mkEntry(other, "1.0.0", "", ["app"], 1, p, "unrelated_app"), kind: "third-party", descriptor: { module: "bosphorus_ui", title: "Bosphorus" }, isPureApp: true });
    assert.equal(wrong.descriptor, null);
    assert.ok(wrong.descriptorRejected);
    assert.equal(wrong.title, "unrelated_app");

    // Deployer carries third-party entries for its own program only.
    const prog = toBase58(new Uint8Array(32).fill(7));
    const dep = await buildUnifiedEntry({ address: prog, seq: 7, entry: mkEntry(dev, "1.0.0", "https://github.com/acme/token", [], 1, prog, "token"), kind: "deployer", isPureApp: false });
    const tp = await buildUnifiedEntry({ address: toBase58(new Uint8Array(32).fill(17)), seq: 8, entry: mkEntry(other, "2.0.0", "https://github.com/other/token", [], 2, prog, "token"), kind: "third-party", isPureApp: false });
    const progs = resolveUnifiedList([tp, dep]);
    assert.equal(progs.length, 1);
    assert.equal(progs[0].kind, "deployer");
    assert.equal(progs[0].alternatives.length, 1);

    assert.equal(filterUnifiedList(all, "verified").length, 2);
    assert.equal(filterUnifiedList(all, "has-program").length, 0);
    assert.equal(filterUnifiedList(all, { kind: "mine", author: dev }).length, 1);
    assert.ok(compareVersions("0.2.0", "0.2.0-rc.1") > 0);
    assert.ok(compareVersions("0.1.0", "unreleased") > 0);
  });
});

describe("h2/h3/h4/l5: commands, parsing and URL checks", () => {
  it("quotes shell words and refuses unsafe filenames", () => {
    for (const bad of ["a.lgx;id", "a|b.lgx", "$(id).lgx", "a b.lgx", "-rf.lgx", ".hidden", "a/b.lgx", "a&b.lgx", "x*.lgx"]) assert.equal(isSafeFilename(bad), false, bad);
    for (const good of ["bosphorus_ui-0.2.0.lgx", "app-1.0.0+build.1.lgx"]) assert.equal(isSafeFilename(good), true, good);
    assert.equal(shellQuote("bosphorus_ui-0.2.0.lgx"), "bosphorus_ui-0.2.0.lgx");
    assert.equal(shellQuote("https://x.io/a?b=1&c=$(id)"), "'https://x.io/a?b=1&c=$(id)'");
    assert.equal(shellQuote("it's"), "'it'\\''s'");
    assert.equal(shellQuote("-n"), "'-n'");
  });
  it("refuses IP-literal tricks and impossible dates", () => {
    for (const bad of ["https://0177.0.0.1/x", "https://0x7f.0.0.1/x", "https://127.1/x", "https://2130706433/x", "https://100.64.0.1/x", "https://169.254.169.254/", "https://01.2.3.4/"]) assert.equal(isSafeHttpsUrl(bad), false, bad);
    assert.equal(isSafeHttpsUrl("https://8.8.8.8/x"), true);
    assert.equal(isIsoDate("2024-02-29"), true);
    for (const bad of ["2026-02-29", "2026-02-31", "2026-04-31", "1900-02-29"]) assert.equal(isIsoDate(bad), false, bad);
  });
  it("parses fetched descriptors strictly", () => {
    assert.throws(() => descriptorFromIdlBytes('{"format":"lezreg-app/1","module":"a","module":"b","title":"T"}'));
    assert.throws(() => descriptorFromIdlBytes("[".repeat(200) + "]".repeat(200)));
    assert.equal(descriptorFromIdlBytes('{"spec":"x"}'), null);
  });
});

describe("pure auto-fill and 4-6 KB static stub HTML generator", () => {
  it("auto-fills descriptor draft and generates safe, escaped 4-6 KB zero-JS stub HTML", async () => {
    assert.equal(suggestLnsName("bosphorus_ui"), "bosphorus");
    assert.equal(prettifyTitle("dhun_commons"), "Dhun Commons");
    assert.equal(formatPlatforms(["darwin-arm64", "linux-amd64"]), "macOS (Apple Silicon), Linux x86_64");

    const draft = await autofillApp({
      repoUrl: "https://github.com/merkle-groot/bosphorus",
      commit: "33".repeat(20),
      metadataJson: JSON.stringify({
        name: "bosphorus_ui",
        version: "0.2.0",
        description: "A wallet and lending app: move funds from a public account into a private one.",
        dependencies: ["bosphorus"],
      }),
      listed: "2026-11-26",
      trust: { in_trust: true, holder: "Directory Trust Account", claim_repo: "https://github.com/merkle-groot/bosphorus" },
      release: {
        version: "basecamp-v0.2.0",
        page: "https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0",
        isPrerelease: true,
        files: [
          {
            file: "bosphorus_ui-0.2.0.lgx",
            module: "bosphorus_ui",
            sha256: "46".repeat(32),
            root: "b5".repeat(32),
            variants: ["darwin-arm64"],
          },
        ],
      },
    });

    assert.equal(draft.isPureApp, true);
    assert.equal(draft.entry.name, "bosphorus_ui");
    assert.equal(draft.entry.version, "0.2.0");
    assert.equal(draft.entry.author_label, "lns:bosphorus");
    assert.deepEqual(draft.entry.tags, ["app", "in-trust"]);
    assert.equal(draft.descriptor.platforms, "macOS (Apple Silicon)");

    const reg = toBase58(new Uint8Array(32).fill(0xa5));
    const pub = toBase58(new Uint8Array(32).fill(0x42));
    const entryAddr = await deterministicEntryAddress(reg, draft.entry.program, pub, false);
    const html = generateStubHtml({
      descriptor: draft.descriptor,
      entryAddress: entryAddr,
      lnsName: "bosphorus",
      status: "held_in_trust",
      date: "2026-11-26",
    });

    const size = utf8.encode(html).length;
    assert.ok(size >= TARGET_STUB_MIN_BYTES && size <= TARGET_STUB_MAX_BYTES, `expected 4-6 KB, got ${size}`);
    assert.equal(html.toLowerCase().includes("<script"), false);
    assert.equal(html.toLowerCase().includes("javascript:"), false);
    assert.ok(html.includes("default-src 'none'"));
    assert.ok(html.includes(`href="https://nameswallet.app/apps/#${entryAddr}"`));
    assert.ok(html.includes(`href="basecamp://registry/entry/${entryAddr}"`));
    assert.ok(html.includes("lezreg show bosphorus_ui"), "show takes the registry name");
    assert.equal(html.includes(`lezreg show ${entryAddr}`), false, "an entry address is not a show target");
    assert.ok(html.includes("Held in trust:"));

    // Escaping hostile title/description
    const xssHtml = generateStubHtml({
      descriptor: {
        ...draft.descriptor,
        title: `<script>alert("xss")</script> & 'App'`,
        description: `<img src=x onerror=alert(1)>`,
        trust: null,
        release: null,
      },
      entryAddress: entryAddr,
      lnsName: "bosphorus",
      status: "verified",
      date: "2026-11-26",
    });
    assert.equal(xssHtml.includes("<script>"), false);
    assert.equal(xssHtml.includes("<img "), false);
    assert.ok(xssHtml.includes("&lt;script&gt;alert(&quot;xss&quot;)&lt;/script&gt;"));
    assert.equal(xssHtml.includes("Held in trust:"), false);
    assert.ok(xssHtml.includes("No release yet"));
    assert.equal(escapeHtml("a\u202Eb<b>"), "ab&lt;b&gt;");
  });
});

describe("m5: stub status", () => {
  it("never marks a held-in-trust listing verified", () => {
    const descriptor = { module: "bosphorus_ui", title: "Bosphorus", description: "x", developer: null, repo: "https://github.com/merkle-groot/bosphorus",
      lns_name: "bosphorus", catalog: null, platforms: null, needs: [], programs: [], release: null, note: null, listed: null,
      trust: { in_trust: true, holder: "Directory Trust Account", claim_repo: null } };
    assert.throws(() => generateStubHtml({ descriptor, entryAddress: toBase58(new Uint8Array(32).fill(7)), lnsName: "bosphorus", status: "verified", date: "2026-11-26" }));
  });
});
