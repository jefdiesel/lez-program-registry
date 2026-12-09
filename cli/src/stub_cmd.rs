//! `lezreg stub <module>`: writes the deterministic zero-JS static stub site folder (`index.html`)
//! ready for `lns publish` (PLAN-APP-REGISTRY-v2 §6, BUILD-2 Part 2).

use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args;
use lezreg_sdk::{
    AppDescriptor, HttpRpc, Registry, StubInput, StubStatus,
    app_autofill::{deterministic_entry_address, suggest_lns_name},
    app_descriptor::{app_id, is_entry_module_name},
    app_stub::generate_stub_html,
    idl, lns,
    text::shown,
};
use lezreg_types::{AccountId, pda::sha256};
use serde_json::json;

use crate::{add_cmd::today_iso_date, out::Out, storage_cmd::StorageOpts};

const DRY_RUN_PLACEHOLDER_REG: [u8; 32] = [0xAA; 32];
const DRY_RUN_PLACEHOLDER_PUB: [u8; 32] = [0xBB; 32];

#[derive(Args, Clone)]
pub struct StubArgs {
    /// Basecamp module name (e.g. `bosphorus_ui`).
    pub module: String,
    /// Output directory for the stub site folder (default: `stub-<module>`).
    #[arg(short, long)]
    pub out: Option<PathBuf>,
    /// Local `lezreg-app/1` descriptor JSON file (offline / testing; skips chain & Storage reads).
    #[arg(long)]
    pub descriptor: Option<PathBuf>,
    /// Deterministic registry entry address (base58). Derived from `--publisher` if omitted.
    #[arg(long)]
    pub entry: Option<String>,
    /// Publisher account (base58) to derive `T(app_id(module), publisher)` when `--entry` is omitted.
    #[arg(long)]
    pub publisher: Option<String>,
    /// LNS name override (`lns://<name>`).
    #[arg(long)]
    pub name: Option<String>,
    /// Badge status: `listed`, `held-in-trust`, or `verified` (only after the three checks pass
    /// for exactly this entry, run now against the chain and GitHub).
    #[arg(long)]
    pub status: Option<String>,
    /// Date stamp (`YYYY-MM-DD`, defaults to descriptor `listed` or today UTC).
    #[arg(long)]
    pub date: Option<String>,
    /// Trust holder label override for the Held-in-Trust banner.
    #[arg(long)]
    pub trust_holder: Option<String>,
    /// Storage options when fetching the descriptor from an on-chain entry.
    #[command(flatten)]
    pub storage: StorageOpts,
}

/// Output produced by [`write_stub_folder`].
#[derive(Debug, Clone)]
pub struct StubWritten {
    pub module: String,
    pub lns_name: String,
    pub entry_address: AccountId,
    pub status: StubStatus,
    pub date: String,
    pub out_dir: PathBuf,
    pub index_path: PathBuf,
    pub bytes: usize,
    pub sha256: [u8; 32],
    pub publish_command: String,
}

fn parse_status(s: &str) -> Result<StubStatus> {
    match s.trim().to_ascii_lowercase().as_str() {
        "verified" => Ok(StubStatus::Verified),
        "held-in-trust" | "held_in_trust" | "in-trust" => Ok(StubStatus::ListedHeldInTrust),
        "listed" => Ok(StubStatus::Listed),
        other => bail!(
            "unknown --status \"{}\": expected listed, held-in-trust, or verified",
            shown(other)
        ),
    }
}

fn status_label(status: StubStatus) -> &'static str {
    match status {
        StubStatus::Verified => "verified",
        StubStatus::ListedHeldInTrust => "held_in_trust",
        StubStatus::Listed => "listed",
    }
}

/// Generates and writes the stub site folder (`<out_dir>/index.html`) ready for `lns publish`,
/// offline (`--status verified` is refused: it needs the live checks of `run`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn write_stub_folder(
    args: &StubArgs,
    registry_id: Option<AccountId>,
    registry: Option<&Registry<HttpRpc>>,
) -> Result<StubWritten> {
    write_stub_folder_checked(args, registry_id, registry, |_, _, _| {
        bail!("--status verified runs the three checks: it needs --rpc and an LNS program (lezreg network set … --lns)")
    })
}

/// The descriptor a stub for `entry` shows, and the one a verified stub may show (`Some` only
/// for the entry's own descriptor as read, N4): a descriptor that could not be read, is invalid
/// or is for another module is never checked; a listed stub then shows the entry's own fields.
fn stub_descriptor(entry: &lezreg_types::Entry, fetched: &lezreg_sdk::IdlStatus) -> (AppDescriptor, Option<AppDescriptor>) {
    if let lezreg_sdk::EntryDescriptor::Descriptor(d) = lezreg_sdk::entry_descriptor(entry, fetched) {
        return (d.clone(), Some(d));
    }
    let shown = AppDescriptor {
        module: entry.name.clone(),
        title: lezreg_sdk::app_autofill::prettify_title(&entry.name),
        description: entry.description.clone(),
        developer: None,
        repo: (!entry.source.repo.is_empty()).then_some(entry.source.repo.clone()),
        lns_name: lezreg_sdk::app_verify::parse_lns_author_claim(&entry.author_label)
            .ok()
            .flatten(),
        catalog: None,
        platforms: None,
        needs: Vec::new(),
        programs: Vec::new(),
        release: None,
        note: None,
        listed: None,
        trust: entry
            .tags
            .iter()
            .any(|t| t == lezreg_sdk::app_descriptor::TAG_IN_TRUST)
            .then(|| lezreg_sdk::DescriptorTrust {
                in_trust: true,
                holder: Some("Directory Trust Account".into()),
                claim_repo: (!entry.source.repo.is_empty())
                    .then_some(entry.source.repo.clone()),
            }),
    };
    (shown, None)
}

/// [`write_stub_folder`], where `verify(entry address, entry, checked descriptor)` runs the three
/// checks for `--status verified`; the stub says verified only if they pass for exactly that
/// entry, with the descriptor read from it, under the name they verified
/// ([`lezreg_sdk::verified_stub_allowed`]).
pub fn write_stub_folder_checked(
    args: &StubArgs,
    registry_id: Option<AccountId>,
    registry: Option<&Registry<HttpRpc>>,
    mut verify: impl FnMut(&AccountId, &lezreg_types::Entry, Option<&AppDescriptor>) -> Result<lezreg_sdk::VerificationResult>,
) -> Result<StubWritten> {
    if !is_entry_module_name(&args.module) {
        bail!("invalid module name \"{}\"", shown(&args.module));
    }

    let (descriptor, chain_entry_addr, chain_entry, checked) = if let Some(desc_path) = &args.descriptor {
        let bytes = std::fs::read(desc_path)
            .with_context(|| format!("cannot read {}", desc_path.display()))?;
        let d = AppDescriptor::parse(&bytes)
            .map_err(|e| anyhow!("{}: {e}", desc_path.display()))?;
        if d.module != args.module {
            bail!(
                "{} describes module \"{}\", not \"{}\"",
                desc_path.display(),
                shown(&d.module),
                shown(&args.module)
            );
        }
        (d, None, None, None)
    } else {
        let reg = registry.ok_or_else(|| {
            anyhow!("no registry configured: pass --descriptor <file.json>, or --rpc and --registry")
        })?;
        // The entry: the one named by --entry, else the only one using this module (anyone can
        // register another entry with the same module name).
        let (address, entry) = if let Some(e) = &args.entry {
            let bare = e.trim().strip_prefix("Public/").unwrap_or(e.trim());
            let a = AccountId::from_base58(bare).ok_or_else(|| anyhow!("--entry '{e}' is not an account id"))?;
            let en = reg.entry(&a)?.ok_or_else(|| anyhow!("{a} holds no registry entry"))?;
            if en.name != args.module {
                bail!("the entry {a} is for module \"{}\", not \"{}\"", shown(&en.name), shown(&args.module));
            }
            (a, en)
        } else {
            let mut items: Vec<_> = reg.by_name(&args.module, 50)?.into_iter().filter(|i| i.entry.is_some()).collect();
            match items.len() {
                0 => bail!("no registry entry found for module \"{}\"", shown(&args.module)),
                1 => {
                    let i = items.remove(0);
                    (i.address, i.entry.expect("checked"))
                }
                n => bail!("{n} entries use module \"{}\": pass --entry <address> for the one to write a stub for", shown(&args.module)),
            }
        };
        let cfg = args.storage.show_fetch_config();
        // Storage, else the entry's git repository (hash-checked; --no-git turns it off).
        let fetched = idl::fetch_entry_idl(&entry, &cfg).status;
        let (desc, checked) = stub_descriptor(&entry, &fetched);
        (desc, Some(address), Some(entry), checked)
    };

    let entry_address = if let Some(addr) = chain_entry_addr {
        addr
    } else if let Some(e) = &args.entry {
        let bare = e.trim().strip_prefix("Public/").unwrap_or(e.trim());
        AccountId::from_base58(bare).ok_or_else(|| anyhow!("--entry '{e}' is not an account id"))?
    } else {
        let reg = registry_id.unwrap_or(AccountId(DRY_RUN_PLACEHOLDER_REG));
        let pub_id = match &args.publisher {
            Some(p) => {
                let bare = p.trim().strip_prefix("Public/").unwrap_or(p.trim());
                AccountId::from_base58(bare)
                    .ok_or_else(|| anyhow!("--publisher '{p}' is not an account id"))?
            }
            None => AccountId(DRY_RUN_PLACEHOLDER_PUB),
        };
        let target_prog = app_id(&args.module)?;
        deterministic_entry_address(&reg, &target_prog, &pub_id, false)
    };

    let raw_name = args
        .name
        .clone()
        .or_else(|| descriptor.lns_name.clone())
        .unwrap_or_else(|| suggest_lns_name(&args.module));
    let lns_name = lns::parse_name(&raw_name)
        .map_err(|e| anyhow!("invalid LNS name \"{}\": {e}", shown(&raw_name)))?;

    let status = match &args.status {
        Some(s) => parse_status(s)?,
        None if descriptor.trust.as_ref().is_some_and(|t| t.in_trust) => {
            StubStatus::ListedHeldInTrust
        }
        None => StubStatus::Listed,
    };
    // "Verified" is a result, not a flag (M5): the checks run now, bound to this entry.
    if status == StubStatus::Verified {
        let Some(entry) = chain_entry.as_ref() else {
            bail!("--status verified checks the entry on chain: run it without --descriptor");
        };
        let Some(checked) = checked.as_ref() else {
            bail!("--status verified refused: the entry's own app descriptor could not be read (or is not one for \"{}\"): nothing to check", shown(&args.module));
        };
        let v = verify(&entry_address, entry, Some(checked))?;
        if let Err(why) = lezreg_sdk::verified_stub_allowed(&v, &entry_address, entry, Some(checked), &descriptor, &lns_name) {
            bail!("--status verified refused: {why} ({})", shown(&v.reason));
        }
    }

    let date = args
        .date
        .clone()
        .or_else(|| descriptor.listed.clone())
        .unwrap_or_else(today_iso_date);

    let html = generate_stub_html(&StubInput {
        descriptor: &descriptor,
        entry_address: &entry_address,
        lns_name: &lns_name,
        status,
        date: &date,
        trust_holder: args.trust_holder.as_deref(),
    })
    .map_err(|e| anyhow!("stub generation failed: {e}"))?;

    let out_dir = args
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("stub-{}", args.module)));
    std::fs::create_dir_all(&out_dir)
        .with_context(|| format!("cannot create {}", out_dir.display()))?;
    let index_path = out_dir.join("index.html");
    std::fs::write(&index_path, html.as_bytes())
        .with_context(|| format!("cannot write {}", index_path.display()))?;

    let digest = sha256(html.as_bytes());
    let publish_command = format!(
        "lns publish {lns_name} {}",
        lezreg_sdk::app_descriptor::shell_quote(&out_dir.display().to_string())
    );

    Ok(StubWritten {
        module: args.module.clone(),
        lns_name,
        entry_address,
        status,
        date,
        out_dir,
        index_path,
        bytes: html.len(),
        sha256: digest,
        publish_command,
    })
}

pub fn run(
    out: &mut Out,
    args: StubArgs,
    registry_id: Option<AccountId>,
    registry: Option<Registry<HttpRpc>>,
    rpc: Option<String>,
    lns_id: Option<&str>,
) -> Result<()> {
    let written = write_stub_folder_checked(&args, registry_id, registry.as_ref(), |addr, entry, desc| {
        let desc = desc.ok_or_else(|| anyhow!("the entry holds no app descriptor"))?;
        let claim = crate::claim_cmd::ClaimArgs {
            module: entry.name.clone(),
            name: desc.lns_name.clone().or_else(|| lezreg_sdk::app_verify::parse_lns_author_claim(&entry.author_label).ok().flatten()),
            repo: desc.repo.clone().or_else(|| (!entry.source.repo.is_empty()).then(|| entry.source.repo.clone())),
            to: None,
            directory_account: None,
            profile_file: None,
            metadata_file: None,
            release_file: None,
            lgx_files: Vec::new(),
            download_url: None,
            claim_file: None,
        };
        let bound = Some((lezreg_sdk::VerifyBinding::of_entry(*addr, entry), Some(desc.clone()), entry.author));
        Ok(crate::claim_cmd::evaluate_claim_bound(&claim, rpc.as_deref(), registry.as_ref(), lns_id, bound)?.verification)
    })?;
    out.text(&format!(
        "wrote stub site for {} (lns://{}) -> {}",
        written.module,
        written.lns_name,
        written.index_path.display()
    ));
    out.text(&format!(
        "  entry    {}  status={}  {} B  sha256 {}",
        written.entry_address,
        status_label(written.status),
        written.bytes,
        hex::encode(written.sha256)
    ));
    out.text(&format!("  publish  {}", written.publish_command));
    out.json(json!({
        "module": written.module,
        "lns_name": written.lns_name,
        "entry": written.entry_address.to_base58(),
        "status": status_label(written.status),
        "date": written.date,
        "out_dir": written.out_dir.display().to_string(),
        "index_path": written.index_path.display().to_string(),
        "bytes": written.bytes,
        "sha256": hex::encode(written.sha256),
        "publish_command": written.publish_command,
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lezreg_sdk::{
        DescriptorRelease, DescriptorReleaseFile, DescriptorTrust,
        app_stub::{TARGET_STUB_MAX_BYTES, TARGET_STUB_MIN_BYTES},
    };

    fn sample_descriptor() -> AppDescriptor {
        AppDescriptor {
            module: "bosphorus_ui".into(),
            title: "Bosphorus".into(),
            description: "A wallet and lending app: move funds from a public account into a private one, then lend, or borrow against collateral in isolated markets.".into(),
            developer: Some("merkle-groot".into()),
            repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            lns_name: Some("bosphorus".into()),
            catalog: None,
            platforms: Some("macOS (Apple chip); proving uses the graphics card (Metal)".into()),
            needs: vec!["bosphorus (the core module, in the same release)".into()],
            programs: Vec::new(),
            release: Some(DescriptorRelease {
                version: "0.2.0".into(),
                page: Some("https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0".into()),
                files: vec![DescriptorReleaseFile {
                    file: "bosphorus_ui-0.2.0.lgx".into(),
                    module: Some("bosphorus_ui".into()),
                    sha256: [0x46; 32],
                    root: [0xb5; 32],
                    manifest: None,
                    cid: None,
                }],
            }),
            note: Some("Marked a pre-release by its developer.".into()),
            listed: Some("2026-11-26".into()),
            trust: Some(DescriptorTrust {
                in_trust: true,
                holder: Some("Directory Trust Account".into()),
                claim_repo: Some("https://github.com/merkle-groot/bosphorus".into()),
            }),
        }
    }

    #[test]
    fn stub_command_writes_index_html_folder_ready_for_lns_publish() {
        let dir = std::env::temp_dir().join(format!("lezreg-stub-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let desc = sample_descriptor();
        let desc_path = dir.join("bosphorus.app.json");
        std::fs::write(&desc_path, desc.to_canonical_bytes().unwrap()).unwrap();
        let out_dir = dir.join("site");
        let reg = AccountId([0x12; 32]);
        let pub_id = AccountId([0x34; 32]);

        let args = StubArgs {
            module: "bosphorus_ui".into(),
            out: Some(out_dir.clone()),
            descriptor: Some(desc_path),
            entry: None,
            publisher: Some(pub_id.to_base58()),
            name: None,
            status: None,
            date: None,
            trust_holder: None,
            storage: StorageOpts {
                storage_api: lezreg_sdk::storage::DEFAULT_API.into(),
                pin_peers: Vec::new(),
                dirs: Vec::new(),
                tries: 1,
                no_git: true,
            },
        };

        let written = write_stub_folder(&args, Some(reg), None).unwrap();
        assert_eq!(written.lns_name, "bosphorus");
        assert_eq!(written.status, StubStatus::ListedHeldInTrust);
        assert_eq!(
            written.entry_address,
            lezreg_types::pda::addr::third_party_entry(&reg, &app_id("bosphorus_ui").unwrap(), &pub_id)
        );
        assert!(
            written.bytes >= TARGET_STUB_MIN_BYTES && written.bytes <= TARGET_STUB_MAX_BYTES,
            "expected 4-6 KB stub, got {} B",
            written.bytes
        );
        assert!(written.publish_command.starts_with("lns publish bosphorus "));
        let html = std::fs::read_to_string(&written.index_path).unwrap();
        assert!(html.contains("Held in trust:"));
        assert!(html.contains(&format!("https://nameswallet.app/apps/#{}", written.entry_address.to_base58())));
        assert!(!html.to_ascii_lowercase().contains("<script"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stub_refuses_mismatched_module_name() {
        let dir = std::env::temp_dir().join(format!("lezreg-stub-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let desc_path = dir.join("bosphorus.app.json");
        std::fs::write(&desc_path, sample_descriptor().to_canonical_bytes().unwrap()).unwrap();

        let args = StubArgs {
            module: "other_app".into(),
            out: Some(dir.join("site")),
            descriptor: Some(desc_path),
            entry: None,
            publisher: None,
            name: None,
            status: None,
            date: None,
            trust_holder: None,
            storage: StorageOpts {
                storage_api: lezreg_sdk::storage::DEFAULT_API.into(),
                pin_peers: Vec::new(),
                dirs: Vec::new(),
                tries: 1,
                no_git: true,
            },
        };
        assert!(write_stub_folder(&args, None, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn n4_only_the_entrys_own_readable_descriptor_is_checked() {
        let mut desc = sample_descriptor();
        desc.trust = None;
        let mut entry = lezreg_types::Entry {
            schema: 1,
            kind: 1,
            flags: 0,
            program: app_id("bosphorus_ui").unwrap(),
            author: AccountId([4; 32]),
            registrant: AccountId([4; 32]),
            name: "bosphorus_ui".into(),
            version: "0.2.0".into(),
            author_label: "lns:bosphorus".into(),
            description: "d".into(),
            tags: Vec::new(),
            idl: lezreg_types::ContentRef { cid: Vec::new(), sha256: [0x51; 32], size: 1, peer_hint: None },
            source: lezreg_types::SourceRef { repo: "https://github.com/merkle-groot/bosphorus".into(), commit: vec![0; 20], docker_root: ".".into(), archive: None },
            build: lezreg_sdk::no_program_build("bosphorus_ui", "metadata.json"),
            image_id: [0; 32],
            registered_at: 1,
            updated_at: 1,
            revision: 1,
        };
        let (shown_d, checked) = stub_descriptor(&entry, &lezreg_sdk::IdlStatus::UnknownFormat(desc.to_json_value()));
        assert_eq!((shown_d, checked), (desc.clone(), Some(desc.clone())));
        // Unreadable, or for another module: a listed stub shows the entry's fields, and nothing
        // is checked (a verified stub is refused before any check runs).
        let gone = lezreg_sdk::IdlStatus::Unavailable(lezreg_sdk::Unavailable::NotFound("x".into()));
        let (shown_d, checked) = stub_descriptor(&entry, &gone);
        assert!(checked.is_none() && shown_d.release.is_none());
        let mut other = desc.clone();
        other.module = "other_ui".into();
        assert!(stub_descriptor(&entry, &lezreg_sdk::IdlStatus::UnknownFormat(other.to_json_value())).1.is_none());
        entry.name = "other_ui".into();
        assert!(stub_descriptor(&entry, &lezreg_sdk::IdlStatus::UnknownFormat(desc.to_json_value())).1.is_none());
    }

    #[test]
    fn m5_status_verified_is_a_check_not_a_flag() {
        let dir = std::env::temp_dir().join(format!("lezreg-stub-m5-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut desc = sample_descriptor();
        desc.trust = None;
        let desc_path = dir.join("bosphorus.app.json");
        std::fs::write(&desc_path, desc.to_canonical_bytes().unwrap()).unwrap();
        let args = StubArgs {
            module: "bosphorus_ui".into(),
            out: Some(dir.join("site")),
            descriptor: Some(desc_path),
            entry: None,
            publisher: Some(AccountId([0x34; 32]).to_base58()),
            name: None,
            status: Some("verified".into()),
            date: None,
            trust_holder: None,
            storage: StorageOpts {
                storage_api: lezreg_sdk::storage::DEFAULT_API.into(),
                pin_peers: Vec::new(),
                dirs: Vec::new(),
                tries: 1,
                no_git: true,
            },
        };
        // From a descriptor file there is no entry to check: refused, nothing written.
        let err = write_stub_folder(&args, Some(AccountId([0x12; 32])), None).unwrap_err();
        assert!(err.to_string().contains("verified"), "{err}");
        assert!(!dir.join("site").join("index.html").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
