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

    const fIn = goodInput();
    fIn.lns = { kind: "record", name: "merklegroot", forwardedFrom: "bosphorus", record: goodRecord };
    const fr = verifyAppEntry(fIn);
    assert.equal(fr.verdict, "verified");
    assert.equal(fr.publisher, "merklegroot");
    assert.equal(fr.forwardedFrom, "bosphorus");

    const sIn = goodInput();
    sIn.release.files.push({
      module: "bosphorus",
      file: "bosphorus-0.2.0.lgx",
      downloadUrl: SIB_URL,
      sha256: "40".repeat(32),
      evidence: { kind: "digest_only", version: "0.2.0" },
    });
    const sr = verifyAppEntry(sIn);
    assert.equal(sr.verdict, "verified");
    assert.deepEqual(sr.uncheckedSiblings, ["bosphorus"]);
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

describe("unified read model and §2.4 dedup", () => {
  it("hides delisted, supersedes unverified with verified, collapses same repo, and keeps forks & two verified repos", async () => {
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
      imageId: "00".repeat(32),
      registeredAt: BigInt(regAt),
    });

    const delisted = await buildUnifiedEntry({
      address: toBase58(new Uint8Array(32).fill(10)),
      seq: 1,
      entry: mkEntry(trustee, "0.1.0", "https://github.com/merkle-groot/bosphorus", ["app", "delisted"], 10),
      kind: "third-party",
    });
    assert.equal(resolveUnifiedList([delisted]).length, 0);
    assert.equal(resolveUnifiedList([delisted], { includeDelisted: true }).length, 1);

    // Same repo unverified collapse: newest version wins, tie broken by oldest registeredAt
    const u1 = await buildUnifiedEntry({
      address: toBase58(new Uint8Array(32).fill(11)),
      seq: 1,
      entry: mkEntry(trustee, "0.2.0", "https://github.com/merkle-groot/bosphorus", ["app", "in-trust"], 50),
      kind: "third-party",
      verification: { verdict: "held_in_trust" },
    });
    const u2 = await buildUnifiedEntry({
      address: toBase58(new Uint8Array(32).fill(12)),
      seq: 2,
      entry: mkEntry(other, "0.2.0", "https://GitHub.com/merkle-groot/Bosphorus.git", ["app"], 20),
      kind: "third-party",
      verification: { verdict: "listed" },
    });
    const collapsed = resolveUnifiedList([u1, u2]);
    assert.equal(collapsed.length, 1);
    assert.equal(collapsed[0].entry.author, other);
    assert.equal(collapsed[0].alternatives.length, 1);

    // Verified supersedes unverified
    const vDev = await buildUnifiedEntry({
      address: toBase58(new Uint8Array(32).fill(13)),
      seq: 3,
      entry: mkEntry(dev, "0.2.0", "https://github.com/merkle-groot/bosphorus", ["app"], 100),
      kind: "third-party",
      verification: { verdict: "verified" },
    });
    const taken = resolveUnifiedList([u1, vDev]);
    assert.equal(taken.length, 1);
    assert.equal(taken[0].entry.author, dev);
    assert.equal(taken[0].alternatives.length, 1);

    // Two distinct verified repos stay separate
    const vOtherRepo = await buildUnifiedEntry({
      address: toBase58(new Uint8Array(32).fill(14)),
      seq: 4,
      entry: mkEntry(other, "0.2.0", "https://github.com/other/bosphorus", ["app"], 120),
      kind: "third-party",
      verification: { verdict: "verified" },
    });
    const both = resolveUnifiedList([vDev, vOtherRepo]);
    assert.equal(both.length, 2);

    // Filter pills & SemVer compare
    assert.equal(filterUnifiedList(both, "verified").length, 2);
    assert.equal(filterUnifiedList(both, "has-program").length, 0);
    assert.equal(filterUnifiedList(both, { kind: "mine", author: dev }).length, 1);
    assert.ok(compareVersions("0.2.0", "0.2.0-rc.1") > 0);
    assert.ok(compareVersions("0.1.0", "unreleased") > 0);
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
