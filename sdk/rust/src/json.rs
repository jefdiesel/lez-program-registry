//! Stable JSON views of registry records (CLI `--json`, module, tests). Built here rather than
//! with serde derives on the records, because `crates/types/src/records.rs` is read by the
//! released `spel generate-idl` and must stay plain.

use lezreg_types::{BuildConfig, ContentRef, Entry, Link, Release, SourceRef};
use serde_json::{Value, json};

use crate::{
    cid,
    idl::{IdlFetch, IdlSource, IdlStatus},
    idl_format::{IdlCall, IdlInfo},
    read::{Freshness, Header, Kind, Listed, Located, Resolved},
    repo_link::RepoLink,
};

#[must_use]
pub fn content(c: &ContentRef) -> Value {
    json!({
        "cid": cid::to_string(&c.cid),
        "sha256": hex::encode(c.sha256),
        "size": c.size,
        "peer_hint": c.peer_hint.as_ref().map(hex::encode),
    })
}

#[must_use]
pub fn source(s: &SourceRef) -> Value {
    json!({
        "repo": s.repo,
        "commit": hex::encode(&s.commit),
        "docker_root": s.docker_root,
        "archive": s.archive.as_ref().map(content),
    })
}

#[must_use]
pub fn build(b: &BuildConfig) -> Value {
    json!({
        "builder": b.builder,
        "image_digest": hex::encode(b.image_digest),
        "image_tag": b.image_tag,
        "risc0_build": b.risc0_build,
        "host_risc0_rust": b.host_risc0_rust,
        "manifest_path": b.manifest_path,
        "binary": b.binary,
        "features": b.features,
        "lock_sha256": hex::encode(b.lock_sha256),
        "docker_env": b.docker_env.iter().map(|e| json!({"key": e.key, "value": e.value})).collect::<Vec<_>>(),
        "build_hash": hex::encode(lezreg_types::pda::build_hash(b)),
    })
}

#[must_use]
pub fn entry(e: &Entry) -> Value {
    json!({
        "kind": if e.kind == lezreg_types::KIND_DEPLOYER { "deployer" } else { "third-party" },
        "program": e.program.to_base58(),
        "author": e.author.to_base58(),
        "registrant": e.registrant.to_base58(),
        "name": e.name,
        "version": e.version,
        "author_label": e.author_label,
        "author_label_proven": false,
        "description": e.description,
        "tags": e.tags,
        "idl": content(&e.idl),
        "source": source(&e.source),
        "build": build(&e.build),
        "image_id": hex::encode(e.image_id),
        "registered_at": e.registered_at,
        "updated_at": e.updated_at,
        "revision": e.revision,
        "frozen": e.is_frozen(),
        "born_with_deploy": e.born_with_deploy(),
    })
}

#[must_use]
pub fn header(h: Option<&Header>) -> Value {
    h.map_or(Value::Null, |h| {
        json!({"image_id": hex::encode(h.image_id), "first_segment": h.first_segment.to_base58(), "immutable": h.immutable})
    })
}

#[must_use]
pub fn freshness(f: &Freshness) -> Value {
    match f {
        Freshness::Stale { live } => json!({"status": "stale", "live_image_id": hex::encode(live)}),
        other => json!({"status": other.label()}),
    }
}

#[must_use]
pub fn kind(k: Option<&Kind>) -> Value {
    match k {
        Some(Kind::Deployer) => json!("deployer"),
        Some(Kind::ThirdParty { publisher }) => {
            json!({"third_party": {"publisher": publisher.to_base58()}})
        }
        None => json!("unverified"),
    }
}

#[must_use]
pub fn resolved(r: &Resolved) -> Value {
    json!({
        "program": r.program.to_base58(),
        "deployer_entry": r.deployer.as_ref().map(entry),
        "header": header(r.header.as_ref()),
        "freshness": r.freshness().as_ref().map(freshness),
    })
}

#[must_use]
pub fn located(l: &Located) -> Value {
    json!({
        "address": l.address.to_base58(),
        "kind": kind(Some(&l.kind)),
        "entry": entry(&l.entry),
        "header": header(l.header.as_ref()),
        "freshness": freshness(&l.freshness),
    })
}

#[must_use]
pub fn link(l: &Link) -> Value {
    json!({"seq": l.seq, "kind": l.kind, "program": l.program.to_base58(), "name": l.name, "registrant": l.author.to_base58()})
}

#[must_use]
pub fn listed(i: &Listed) -> Value {
    json!({
        "address": i.address.to_base58(),
        "seq": i.link.seq,
        "kind": kind(i.kind.as_ref()),
        "link": link(&i.link),
        "entry": i.entry.as_ref().map(entry),
    })
}

#[must_use]
pub fn release(r: &Release) -> Value {
    json!({
        "entry": r.entry.to_base58(),
        "revision": r.revision,
        "version": r.version,
        "idl": content(&r.idl),
        "source": source(&r.source),
        "build": build(&r.build),
        "image_id": hex::encode(r.image_id),
        "build_hash": hex::encode(r.build_hash),
        "at": r.at,
    })
}

/// An IDL's format: `{"format": "spel-v1" | "spel-v2" | "unknown", "format_version", "name",
/// "program_version"}` (absent values are `null`).
#[must_use]
pub fn idl_info(i: &IdlInfo) -> Value {
    json!({
        "format": i.format.id(),
        "format_version": i.format_version,
        "name": i.name,
        "program_version": i.program_version,
    })
}

/// The common call view: `[{"name", "tag", "args": [{"name", "type", "label"}]}]`, where
/// `type` is the IDL's own type JSON and `label` its display form.
#[must_use]
pub fn idl_calls(calls: &[IdlCall]) -> Value {
    calls
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "tag": c.tag,
                "args": c.args.iter().map(|a| json!({"name": a.name, "type": a.ty, "label": a.label})).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// An IDL status without the IDL itself: `{"status", "reason", "format", "format_version",
/// "calls"}`. `status` is [`IdlStatus::label`]; `reason` is the status text when the IDL is not
/// `ok`; `format` and `format_version` are `null` unless the IDL is available; `calls` is the
/// common call view (empty for an unknown format).
#[must_use]
pub fn idl_status(s: &IdlStatus) -> Value {
    let info = s.info();
    json!({
        "status": s.label(),
        "reason": (!matches!(s, IdlStatus::Ok(_))).then(|| s.to_string()),
        "format": info.as_ref().map(|i| i.format.id()),
        "format_version": info.and_then(|i| i.format_version),
        "calls": idl_calls(&s.calls()),
    })
}

/// Where the IDL came from: `null`, or `{"kind": "cache"|"dir"|"storage"|"git", ...}`, with
/// `repo`, `ref` and `path` for git and `path` for a directory.
#[must_use]
pub fn idl_source(s: Option<&IdlSource>) -> Value {
    match s {
        None => Value::Null,
        Some(IdlSource::Git(g)) => json!({"kind": "git", "repo": g.repo, "ref": g.git_ref, "path": g.path}),
        Some(IdlSource::Dir(d)) => json!({"kind": "dir", "path": d.display().to_string()}),
        Some(other) => json!({"kind": other.label()}),
    }
}

/// [`idl_status`] of an entry fetch, plus two keys: `source` ([`idl_source`]) and `git` (why
/// the git fallback did not serve the IDL, or `null`). The existing keys mean what they meant.
#[must_use]
pub fn idl_fetch(f: &IdlFetch) -> Value {
    let mut v = idl_status(&f.status);
    v["source"] = idl_source(f.source.as_ref());
    v["git"] = json!(f.git_note);
    v
}

/// Repository-link check result: `{"status", "repo", "ref", "path", "named", "reason"}`.
#[must_use]
pub fn repo_link(r: &RepoLink) -> Value {
    let loc = r.location();
    json!({
        "status": r.status(),
        "repo": loc.map(|l| l.repo.as_str()),
        "ref": loc.map(|l| l.git_ref.as_str()),
        "path": loc.map(|l| l.path.as_str()),
        "named": r.named(),
        "reason": r.reason(),
    })
}
