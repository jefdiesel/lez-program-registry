//! CIDs as text. The chain stores the binary CIDv1 (`ContentRef.cid`); people and Logos
//! Storage use multibase text (`zDv…`, base58btc). Accepted on input: `z…` (base58btc),
//! `b…` (base32 lower, RFC 4648, no padding), `f…` or `0x…` (hex). Printed as `z…`.

/// Multibase text to binary CID bytes.
pub fn parse(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    let bytes = if let Some(rest) = s.strip_prefix("0x") {
        hex::decode(rest).map_err(|e| format!("bad hex CID: {e}"))?
    } else if let Some(rest) = s.strip_prefix('z') {
        bs58::decode(rest)
            .into_vec()
            .map_err(|e| format!("bad base58btc CID: {e}"))?
    } else if let Some(rest) = s.strip_prefix('b') {
        if rest.bytes().any(|c| c.is_ascii_uppercase()) {
            return Err("bad base32 CID: multibase 'b' is lower case".to_owned());
        }
        base32_decode(rest).ok_or_else(|| "bad base32 CID".to_owned())?
    } else if let Some(rest) = s.strip_prefix('f') {
        hex::decode(rest).map_err(|e| format!("bad hex CID: {e}"))?
    } else {
        return Err(format!(
            "'{s}' is not a multibase CID (expected z…, b…, f… or 0x…)"
        ));
    };
    if bytes.is_empty() || bytes.len() > lezreg_types::limits::CID {
        return Err(format!(
            "a CID must be 1..={} bytes, this one is {}",
            lezreg_types::limits::CID,
            bytes.len()
        ));
    }
    if bytes[0] != 0x01 {
        return Err("only CIDv1 is accepted (first byte must be 0x01)".to_owned());
    }
    parts(&bytes)?;
    Ok(bytes)
}

/// Codec (`0x55` raw), and the multihash's code (`0x12` sha2-256) and digest.
pub struct Parts<'a> {
    pub codec: u64,
    pub hash_code: u64,
    pub digest: &'a [u8],
}

fn varint(b: &[u8], at: &mut usize) -> Result<u64, String> {
    let mut v = 0u64;
    for shift in (0..63).step_by(7) {
        let byte = *b.get(*at).ok_or("CID ends inside a varint")?;
        *at += 1;
        v |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err("CID varint too long".to_owned())
}

/// Splits a binary CIDv1 (`0x01`, codec, multihash code, digest length, digest) and checks the
/// digest length matches what follows.
pub fn parts(cid: &[u8]) -> Result<Parts<'_>, String> {
    let mut at = 0;
    if varint(cid, &mut at)? != 1 {
        return Err("only CIDv1 is accepted".to_owned());
    }
    let codec = varint(cid, &mut at)?;
    let hash_code = varint(cid, &mut at)?;
    let len = usize::try_from(varint(cid, &mut at)?).map_err(|_| "bad digest length")?;
    let digest = &cid[at..];
    if digest.len() != len {
        return Err(format!(
            "not a CID: its multihash says a {len}-byte digest but {} bytes follow",
            digest.len()
        ));
    }
    if hash_code == 0x12 && len != 32 {
        return Err("a sha2-256 multihash must have a 32-byte digest".to_owned());
    }
    Ok(Parts {
        codec,
        hash_code,
        digest,
    })
}

/// For a raw-codec sha2-256 CID (`0x01 0x55 0x12 0x20 <sha256>`, which anyone can compute from
/// the bytes): the content's sha256 it names.
#[must_use]
pub fn raw_sha256(cid: &[u8]) -> Option<[u8; 32]> {
    let p = parts(cid).ok()?;
    (p.codec == 0x55 && p.hash_code == 0x12)
        .then(|| p.digest.try_into().ok())
        .flatten()
}

/// The raw-codec sha2-256 CID of `bytes`: the interim IDL CID until Storage upload (M3).
#[must_use]
pub fn raw_cid(bytes: &[u8]) -> Vec<u8> {
    let mut c = vec![0x01, 0x55, 0x12, 0x20];
    c.extend_from_slice(&lezreg_types::pda::sha256(bytes));
    c
}

/// Binary CID bytes to multibase base58btc text.
#[must_use]
pub fn to_string(cid: &[u8]) -> String {
    format!("z{}", bs58::encode(cid).into_string())
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = Vec::with_capacity(s.len() * 5 / 8);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = ALPHABET.iter().position(|a| *a == c.to_ascii_lowercase())? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Logos Storage's block size when an upload names none, as every registry upload does.
pub const STORAGE_BLOCK_SIZE: usize = 65_536;

const STORAGE_MANIFEST_CODEC: u64 = 0xCD01;
const STORAGE_BLOCK_CODEC: u64 = 0xCD02;
const STORAGE_ROOT_CODEC: u64 = 0xCD03;
const SHA2_256: u64 = 0x12;

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn cid_v1(codec: u64, digest: &[u8; 32]) -> Vec<u8> {
    let mut c = Vec::with_capacity(40);
    put_varint(&mut c, 1);
    put_varint(&mut c, codec);
    put_varint(&mut c, SHA2_256);
    put_varint(&mut c, 32);
    c.extend_from_slice(digest);
    c
}

fn pb_varint(out: &mut Vec<u8>, field: u64, v: u64) {
    put_varint(out, field << 3);
    put_varint(out, v);
}

fn pb_bytes(out: &mut Vec<u8>, field: u64, b: &[u8]) {
    put_varint(out, field << 3 | 2);
    put_varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

fn sha256_of(parts: &[&[u8]]) -> [u8; 32] {
    let mut buf = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
    for p in parts {
        buf.extend_from_slice(p);
    }
    lezreg_types::pda::sha256(&buf)
}

/// The manifest CID a Logos Storage **v0.5.3** node returns when `bytes` are uploaded with the
/// file name `filename` and the Content-Type `mime` (an empty one: not sent), computed here
/// with no node. This lets an author with no node register a real Logos Storage address: any
/// v0.5.3 node that is later given the same bytes under the same name and type (a pinner that
/// read them from the author's repository, for one) serves them at exactly this CID.
///
/// v0.5.3 (logos-storage-nim 56854f4) splits the bytes into [`STORAGE_BLOCK_SIZE`] blocks, the
/// last one zero-padded; hashes each block (sha2-256); builds its keyed Merkle tree, where two
/// nodes combine as sha256(a ‖ b ‖ key), key 1 for a pair on the bottom layer and 0 above, and
/// a node left without a pair as sha256(a ‖ 32 zero bytes ‖ key), key 3 on the bottom layer and
/// 2 above (a single block still gets one round); then hashes the protobuf manifest (version 0,
/// tree CID, block size, unpadded size, block codec, sha2-256, CIDv1, name, type) inside its
/// envelope. Checked against a v0.5.3 node for 1 B to four blocks and for every name and type
/// case. Other Storage versions may encode manifests differently. `None` for no bytes, which the
/// node refuses.
#[must_use]
pub fn storage_manifest_cid_v053(bytes: &[u8], filename: &str, mime: &str) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return None;
    }
    let zero = [0u8; 32];
    let mut layer: Vec<[u8; 32]> = bytes
        .chunks(STORAGE_BLOCK_SIZE)
        .map(|c| {
            if c.len() == STORAGE_BLOCK_SIZE {
                lezreg_types::pda::sha256(c)
            } else {
                sha256_of(&[c, &vec![0u8; STORAGE_BLOCK_SIZE - c.len()]])
            }
        })
        .collect();
    let mut bottom = true;
    let root = loop {
        if !bottom && layer.len() == 1 {
            break layer[0];
        }
        layer = layer
            .chunks(2)
            .map(|pair| match pair {
                [a, b] => sha256_of(&[a, b, &[u8::from(bottom)]]),
                [a] => sha256_of(&[a, &zero, &[if bottom { 3 } else { 2 }]]),
                _ => unreachable!("chunks(2) yields one or two"),
            })
            .collect();
        bottom = false;
    };
    let mut manifest = Vec::with_capacity(160);
    pb_varint(&mut manifest, 1, 0);
    pb_bytes(&mut manifest, 2, &cid_v1(STORAGE_ROOT_CODEC, &root));
    pb_varint(&mut manifest, 3, STORAGE_BLOCK_SIZE as u64);
    pb_varint(&mut manifest, 4, bytes.len() as u64);
    pb_varint(&mut manifest, 5, STORAGE_BLOCK_CODEC);
    pb_varint(&mut manifest, 6, SHA2_256);
    pb_varint(&mut manifest, 7, 2);
    if !filename.is_empty() {
        pb_bytes(&mut manifest, 8, filename.as_bytes());
    }
    if !mime.is_empty() {
        pb_bytes(&mut manifest, 9, mime.as_bytes());
    }
    let mut envelope = Vec::with_capacity(manifest.len() + 3);
    pb_bytes(&mut envelope, 1, &manifest);
    Some(cid_v1(STORAGE_MANIFEST_CODEC, &lezreg_types::pda::sha256(&envelope)))
}

/// Whether `cid` is a Logos Storage manifest CID (`0x01`, codec 0xCD01, sha2-256).
#[must_use]
pub fn is_storage_manifest(cid: &[u8]) -> bool {
    parts(cid).is_ok_and(|p| p.codec == STORAGE_MANIFEST_CODEC && p.hash_code == SHA2_256)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_forms() {
        let mut cid = vec![0x01, 0xCD, 0x01, 0x12, 0x20];
        cid.extend_from_slice(&[7; 32]);
        let z = to_string(&cid);
        assert!(z.starts_with('z'));
        assert_eq!(parse(&z).unwrap(), cid);
        assert_eq!(parse(&format!("0x{}", hex::encode(&cid))).unwrap(), cid);
        assert_eq!(parse(&format!("f{}", hex::encode(&cid))).unwrap(), cid);
        // "b…" base32 of an identity-hash CIDv1 with an empty digest: 0x01 0x55 0x00 0x00.
        assert_eq!(parse("bafkqaaa").unwrap(), vec![0x01, 0x55, 0x00, 0x00]);
        let raw = raw_cid(b"sample idl");
        assert_eq!(
            raw_sha256(&parse(&format!("0x{}", hex::encode(&raw))).unwrap()),
            Some(lezreg_types::pda::sha256(b"sample idl"))
        );
    }

    /// Review fix (outsider 12): a string that merely starts with "b" or "0x01" is not a CID.
    #[test]
    fn checks_the_multihash() {
        assert!(parse("bafyNOTACID").is_err(), "upper case in base32");
        assert!(
            parse("bafynotacid").is_err(),
            "digest length does not match"
        );
        assert!(parse("0x01551220").is_err(), "sha2-256 with no digest");
        assert!(
            parse(&format!("0x01551210{}", "00".repeat(16))).is_err(),
            "sha2-256 with a 16-byte digest"
        );
        assert!(parse(&format!("0x01551220{}", "00".repeat(32))).is_ok());
    }

    #[test]
    fn refuses_bad_input() {
        assert!(parse("Qm123").is_err());
        assert!(parse("z").is_err());
        assert!(
            parse(&format!("0x{}", "00".repeat(5))).is_err(),
            "CIDv0/garbage first byte"
        );
        assert!(
            parse(&format!("0x01{}", "00".repeat(64))).is_err(),
            "too long"
        );
    }

    /// Bytes `(i * 7 + 3) % 251` for i in 0..n, uploaded to a Logos Storage v0.5.3 node as
    /// `vec-<n>.idl.json`, application/json: the CIDs the node returned (2026-12-27).
    #[test]
    fn storage_v053_manifest_cids_match_the_node() {
        for (n, want) in [
            (1, "zDvZRwzm5KRzK6puACNZexyvkxgiu14iwY3Z3ifYwdKq4cUSJ3AT"),
            (300, "zDvZRwzm8UaFvdj6zLpT3QTCaaFopjrtWu2EBsvv7ED6PQtKU2W1"),
            (65_536, "zDvZRwzkzSbad8eZm9pSBDgRcdrNzC8Nvyk5msTbR32kAGFpGNdW"),
            (65_537, "zDvZRwzkvo5R12YJtpPV8V1L4eZZJkNNbHpV64baceegMfToqHRP"),
            (131_073, "zDvZRwzkvwaAMfKdyL4uVfuQZpNqoqB4powXfsjgPdoJGyMtEwSG"),
            (200_000, "zDvZRwzmDPRsr5pqCEkbj61DJLq1CQrFPeT9JoftrAC842KBfFRa"),
        ] {
            let bytes: Vec<u8> = (0..n).map(|i| ((i * 7 + 3) % 251) as u8).collect();
            let cid = storage_manifest_cid_v053(&bytes, &format!("vec-{n}.idl.json"), "application/json")
                .unwrap();
            assert_eq!(to_string(&cid), want, "{n} bytes");
            assert!(is_storage_manifest(&cid));
            assert_eq!(parse(want).unwrap(), cid);
        }
        assert!(storage_manifest_cid_v053(&[], "x.json", "application/json").is_none());
        assert!(!is_storage_manifest(&raw_cid(b"x")));
    }

    /// The name and the type are part of the CID, and an empty one is left out.
    #[test]
    fn storage_v053_name_and_type_change_the_cid() {
        let b = [9u8; 300];
        let all = [
            storage_manifest_cid_v053(&b, "a.json", "application/json"),
            storage_manifest_cid_v053(&b, "b.json", "application/json"),
            storage_manifest_cid_v053(&b, "a.json", "text/plain"),
            storage_manifest_cid_v053(&b, "", "application/json"),
            storage_manifest_cid_v053(&b, "a.json", ""),
            storage_manifest_cid_v053(&b, "", ""),
        ];
        for (i, x) in all.iter().enumerate() {
            for y in &all[i + 1..] {
                assert_ne!(x, y);
            }
        }
    }
}
