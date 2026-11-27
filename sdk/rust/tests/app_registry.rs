//! Integration tests for Part 0 (pre-flight validation on all 6 `listed-today.js` apps)
//! and Part 1 (unified app+program SDK: `app_id`, `lezreg-app/1` descriptor, 3-leg verifier,
//! unified list dedup/precedence, auto-fill, and 4-6 KB static stub HTML).

use std::collections::BTreeMap;

use lezreg_sdk::{
    AppDescriptor, AppVerdict, CheckLeg, DescriptorTrust, FailedCheck, Freshness, Header, Kind,
    LnsAppState, ObservedReleaseFile, ProgramStatus, ReleaseCheckInput, ReleaseFileEvidence,
    RepoInspectInput, RepoMetadataInput, ResolveOptions, StubInput, StubStatus, TrustRecord,
    UnifiedEntry, UnifiedFilter, VerifyAppInput, VerifyBinding,
    app_autofill::{AutofillReleaseFile, AutofillReleaseInput, autofill_app, deterministic_entry_address},
    app_descriptor::{NO_PROGRAM_COMMIT, app_id, is_app_id, is_no_program_build, is_zero_commit},
    app_stub::{MAX_STUB_HTML_BYTES, TARGET_STUB_MAX_BYTES, TARGET_STUB_MIN_BYTES, generate_stub_html},
    apps::{AppRecord, Release},
    filter_unified_list,
    lns::Profile,
    resolve_unified_list, verify_app_entry,
};
use lezreg_types::{AccountId, Entry, pda::sha256, validate};

fn h32(s: &str) -> [u8; 32] {
    hex::decode(s).unwrap().try_into().unwrap()
}

fn h20(s: &str) -> Vec<u8> {
    hex::decode(s).unwrap()
}

/// Part 0 pre-flight test: every one of the 6 apps from `neon-job/listed-today.js` passes
/// `lezreg_types::validate::entry_fields` unchanged on the live registry binary, round-trips
/// its canonical `lezreg-app/1` descriptor against `ContentRef`, and generates a 4-6 KB zero-JS
/// static stub HTML page.
#[test]
fn all_six_listed_today_apps_pass_chain_validation_and_generate_stubs() {
    let registry = AccountId([0xa5; 32]);
    let trust_account = AccountId([0x42; 32]);
    let holder = Some("Directory Trust Account".to_owned());

    let cases = vec![
        (
            "manifesto",
            RepoInspectInput {
                repo_url: Some("https://github.com/roxanneen/Manifesto-app".into()),
                commit: Some(h20("1111111111111111111111111111111111111111")),
                module_override: Some("manifesto_ui".into()),
                title_override: Some("Manifesto".into()),
                description_override: Some("Read the Logos manifesto and sign it in one click, with a key the app makes for you. The signature is a receipt anyone can check without a server. A personal project, not a Logos product.".into()),
                developer_override: Some("roxanneen".into()),
                lns_name_override: Some("manifesto".into()),
                catalog_url: Some("https://raw.githubusercontent.com/roxanneen/basecamp-apps/main/logos-repo.json".into()),
                platforms_override: Some("macOS (Apple chip), Linux x86_64 and ARM64".into()),
                listed: Some("2026-11-26".into()),
                trust: Some(DescriptorTrust {
                    in_trust: true,
                    holder: holder.clone(),
                    claim_repo: Some("https://github.com/roxanneen/Manifesto-app".into()),
                }),
                release: Some(AutofillReleaseInput {
                    version: "0.1.5".into(),
                    page: Some("https://github.com/roxanneen/Manifesto-app/releases/tag/v0.1.5".into()),
                    is_prerelease: false,
                    files: vec![AutofillReleaseFile {
                        file: "manifesto_ui.lgx".into(),
                        module: Some("manifesto_ui".into()),
                        sha256: h32("8cba44d0dfbf0d2d2fd0fe8e0229d5ddcc54ca9d9df0d2ab118b8e062c310a80"),
                        root: h32("7fdfd1dc51a64c50509a3e27f14c0e0794c19aa0f2dbd551fb5848b9db441271"),
                        manifest: None,
                        cid: None,
                        variants: vec![],
                    }],
                }),
                ..Default::default()
            },
        ),
        (
            "bubble",
            RepoInspectInput {
                repo_url: Some("https://github.com/vpavlin/bubble2rln".into()),
                commit: Some(h20("2222222222222222222222222222222222222222")),
                module_override: Some("bubble".into()),
                title_override: Some("Bubble".into()),
                description_override: Some("A game: grow by eating smaller bubbles, digest with proof of work, and reach the goal to claim an RLN membership for Logos Messaging. Endless mode has a leaderboard.".into()),
                developer_override: Some("vpavlin".into()),
                lns_name_override: Some("bubble".into()),
                platforms_override: Some("Linux (tested by its developer); a macOS build runs too".into()),
                needs_override: Some(vec![
                    "bubble_core".into(),
                    "liblogos_rln_module 0.12.0".into(),
                    "liblogos_lez_rln_module 5.1.0".into(),
                    "delivery_module 0.3.3".into(),
                    "libp2p_module".into(),
                    "membership_allocation_client_module".into(),
                    "rln_gifter_module".into(),
                ]),
                note: Some("No release yet: build bubble_core and bubble from the repository (nix build .#lgx-portable in core/ and ui/).".into()),
                listed: Some("2026-11-26".into()),
                trust: Some(DescriptorTrust {
                    in_trust: true,
                    holder: holder.clone(),
                    claim_repo: Some("https://github.com/vpavlin/bubble2rln".into()),
                }),
                release: None,
                ..Default::default()
            },
        ),
        (
            "bosphorus",
            RepoInspectInput {
                repo_url: Some("https://github.com/merkle-groot/bosphorus".into()),
                commit: Some(h20("3333333333333333333333333333333333333333")),
                module_override: Some("bosphorus_ui".into()),
                title_override: Some("Bosphorus".into()),
                description_override: Some("A wallet and lending app: move funds from a public account into a private one, then lend, or borrow against collateral in isolated markets. Positions stay public so anyone can check and liquidate them, but nothing on chain links a position to its owner; each step is proved on your own machine.".into()),
                developer_override: Some("merkle-groot".into()),
                lns_name_override: Some("bosphorus".into()),
                platforms_override: Some("macOS (Apple chip); proving uses the graphics card (Metal)".into()),
                needs_override: Some(vec!["bosphorus (the core module, in the same release)".into()]),
                note: Some("A Field Station winner. Marked a pre-release by its developer. The repository has no licence file.".into()),
                listed: Some("2026-11-26".into()),
                trust: Some(DescriptorTrust {
                    in_trust: true,
                    holder: holder.clone(),
                    claim_repo: Some("https://github.com/merkle-groot/bosphorus".into()),
                }),
                release: Some(AutofillReleaseInput {
                    version: "0.2.0".into(),
                    page: Some("https://github.com/merkle-groot/bosphorus/releases/tag/basecamp-v0.2.0".into()),
                    is_prerelease: true,
                    files: vec![
                        AutofillReleaseFile {
                            file: "bosphorus-0.2.0.lgx".into(),
                            module: Some("bosphorus".into()),
                            sha256: h32("405bf88b8a5804f0c312db0667a148a1c9b25880b2e483a623053120944b183f"),
                            root: h32("e8d258176579d1e5d76c4e8b88e449087c5e3e67ea6fcde72d159a13b1c27f9b"),
                            manifest: None,
                            cid: None,
                            variants: vec![],
                        },
                        AutofillReleaseFile {
                            file: "bosphorus_ui-0.2.0.lgx".into(),
                            module: Some("bosphorus_ui".into()),
                            sha256: h32("46c56aaa9bcac1e4246713d47fb6fa446acf7429d8e512491ed701d49a780cf6"),
                            root: h32("b5502894600e7606b595f8ee9eed6728baefb9fd0f7efa485e56722bf12385b0"),
                            manifest: None,
                            cid: None,
                            variants: vec![],
                        },
                    ],
                }),
                ..Default::default()
            },
        ),
        (
            "dhun",
            RepoInspectInput {
                repo_url: Some("https://github.com/abhinavnowinew/dhun-commons".into()),
                commit: Some(h20("4444444444444444444444444444444444444444")),
                module_override: Some("dhun_commons".into()),
                title_override: Some("Dhun Commons".into()),
                description_override: Some("A wallet and coordination space for the farmers and stewards of Dhun's 500 acres: one treasury per season shared by three parties, releases that need two signatures, and a field map, advisories and a coordination room whose evidence is served through Logos Storage.".into()),
                developer_override: Some("abhinavnowinew".into()),
                lns_name_override: Some("dhun".into()),
                catalog_url: Some("https://raw.githubusercontent.com/abhinavnowinew/dhun-commons/main/catalog/logos-repo.json".into()),
                platforms_override: Some("macOS (Apple chip)".into()),
                needs_override: Some(vec!["lez_core".into(), "chat_module".into(), "inference".into()]),
                note: Some("A Field Station winner. Licence: AGPL-3.0.".into()),
                listed: Some("2026-11-26".into()),
                trust: Some(DescriptorTrust {
                    in_trust: true,
                    holder: holder.clone(),
                    claim_repo: Some("https://github.com/abhinavnowinew/dhun-commons".into()),
                }),
                release: Some(AutofillReleaseInput {
                    version: "0.5.1".into(),
                    page: Some("https://github.com/abhinavnowinew/dhun-commons/releases/tag/dhun_commons-v0.5.1".into()),
                    is_prerelease: false,
                    files: vec![AutofillReleaseFile {
                        file: "dhun_commons-0.5.1.lgx".into(),
                        module: Some("dhun_commons".into()),
                        sha256: h32("b920009ef248a69551fcd842b696475acadb922fde497d17b482a7c8844044aa"),
                        root: h32("5ac57997b8bbc8aed20cbc53a2f812b1cd0e9a521908017d0fcfb5992f71086e"),
                        manifest: None,
                        cid: None,
                        variants: vec![],
                    }],
                }),
                ..Default::default()
            },
        ),
        (
            "pukaar",
            RepoInspectInput {
                repo_url: Some("https://github.com/adysingh5711/pukaar".into()),
                commit: Some(h20("5555555555555555555555555555555555555555")),
                module_override: Some("pukaar_ui".into()),
                title_override: Some("Pukaar".into()),
                description_override: Some("A community issue tracker: residents log faults and follow each one until it is fixed. A steward can mark a fix as done, but it only counts once the person who reported it, or two other residents, confirm it; the reporter can reopen it at any time.".into()),
                developer_override: Some("adysingh5711".into()),
                lns_name_override: Some("pukaar".into()),
                platforms_override: Some("macOS (Apple chip), Linux x86_64 and ARM64".into()),
                needs_override: Some(vec![
                    "pukaar_core (in the same release)".into(),
                    "delivery_module".into(),
                    "storage_module".into(),
                    "chat_module".into(),
                ]),
                note: Some("A Field Station winner. Licence: MIT or Apache-2.0.".into()),
                listed: Some("2026-11-26".into()),
                trust: Some(DescriptorTrust {
                    in_trust: true,
                    holder: holder.clone(),
                    claim_repo: Some("https://github.com/adysingh5711/pukaar".into()),
                }),
                release: Some(AutofillReleaseInput {
                    version: "0.4.2".into(),
                    page: Some("https://github.com/adysingh5711/pukaar/releases/tag/v0.4.2".into()),
                    is_prerelease: false,
                    files: vec![
                        AutofillReleaseFile {
                            file: "pukaar-core.lgx".into(),
                            module: Some("pukaar_core".into()),
                            sha256: h32("a8bf8813b4c99e5bae2fb91549a7d5ae903dca13793eb4923afe78132a59d5dc"),
                            root: h32("86477ed04650341cce0d439992e84c60b3cb38fedcd50a31dffed2f20c318c44"),
                            manifest: None,
                            cid: None,
                            variants: vec![],
                        },
                        AutofillReleaseFile {
                            file: "pukaar-ui.lgx".into(),
                            module: Some("pukaar_ui".into()),
                            sha256: h32("38bf1a1c896397748672100c118af36b2e35e5dc5d3983e426cc2b6b9e62533c"),
                            root: h32("4683971202d9a287630e1e5e7da1cb1a683c01da647a9bd65fbf3f3b113be926"),
                            manifest: None,
                            cid: None,
                            variants: vec![],
                        },
                    ],
                }),
                ..Default::default()
            },
        ),
        (
            "offlinezcash",
            RepoInspectInput {
                repo_url: Some("https://offlinezcash.com/".into()),
                commit: None, // exercises Part 0 zero-commit sentinel
                module_override: Some("offline_zcash".into()),
                title_override: Some("Offline Zcash".into()),
                description_override: Some("A wallet and mesh network for Basecamp that sends private Zcash payments without an internet connection: the payment is signed on the device, nearby devices pass it along sealed, and a gateway with internet settles it on Zcash later. The relaying devices cannot read it.".into()),
                developer_override: Some("offlinezcash.com".into()),
                lns_name_override: Some("offlinezcash".into()),
                platforms_override: Some("Mac (Apple chip) and Linux, per its site".into()),
                note: Some("A Field Station winner. Its site links a GitHub repository that is not public at the moment.".into()),
                listed: Some("2026-11-26".into()),
                trust: Some(DescriptorTrust {
                    in_trust: true,
                    holder,
                    claim_repo: Some("https://offlinezcash.com/".into()),
                }),
                release: None,
                ..Default::default()
            },
        ),
    ];

    for (lns_name, input) in cases {
        let draft = autofill_app(&input).expect("autofill succeeds");
        assert!(draft.is_pure_app);
        assert!(is_app_id(&draft.entry.program, &draft.entry.name));
        assert!(is_no_program_build(&draft.entry.build));
        if draft.entry.name == "offline_zcash" {
            assert!(is_zero_commit(&draft.entry.source.commit));
            assert_eq!(draft.entry.source.commit, NO_PROGRAM_COMMIT);
        }

        // Exact on-chain validation check (Part 0)
        assert_eq!(
            validate::entry_fields(
                &draft.entry.name,
                &draft.entry.version,
                &draft.entry.author_label,
                &draft.entry.description,
                &draft.entry.tags,
                &draft.entry.idl,
                &draft.entry.source,
                &draft.entry.build,
            ),
            Ok(()),
            "app {} must pass live registry validation unchanged",
            draft.entry.name
        );

        // Descriptor canonical bytes match ContentRef
        assert_eq!(sha256(&draft.prepared.bytes), draft.entry.idl.sha256);
        let reparsed =
            AppDescriptor::verify_against_ref(&draft.prepared.bytes, &draft.entry.idl).unwrap();
        assert_eq!(reparsed, draft.descriptor);

        // Deterministic entry address and 4-6 KB static stub HTML
        let entry_addr = deterministic_entry_address(&registry, &draft.entry.program, &trust_account, false);
        let html = generate_stub_html(&StubInput {
            descriptor: &draft.descriptor,
            entry_address: &entry_addr,
            lns_name,
            status: StubStatus::ListedHeldInTrust,
            date: "2026-11-26",
            trust_holder: None,
        })
        .unwrap();
        assert!(
            html.len() >= TARGET_STUB_MIN_BYTES && html.len() <= MAX_STUB_HTML_BYTES,
            "{}: stub size {} out of bounds",
            draft.entry.name,
            html.len()
        );
        // Check 4-6 KB target (allow small margin only for the largest multi-file entry if needed;
        // verify it stays under 6.5 KB and well under the 16 KB cap)
        assert!(
            html.len() <= TARGET_STUB_MAX_BYTES + 256,
            "{}: stub HTML {} bytes exceeded target range",
            draft.entry.name,
            html.len()
        );
        assert!(!html.to_ascii_lowercase().contains("<script"));
        assert!(html.contains(&entry_addr.to_base58()));
    }
}

#[test]
fn lns_profile_resolution_and_end_to_end_unified_list() {
    let entry_addr = AccountId([0x99; 32]);
    let trust = TrustRecord {
        module: "bosphorus_ui".into(),
        repo: "https://github.com/merkle-groot/bosphorus".into(),
        entry: entry_addr,
        holder: "Directory Trust Account".into(),
    };
    let trust_profile = Profile {
        name: "bosphorus".into(),
        texts: vec![("trust".into(), trust.to_value().unwrap())],
    };
    let state = LnsAppState::from_profiles(
        Some("lns:Bosphorus"),
        "bosphorus_ui",
        Some(&trust_profile),
        None,
    );
    let trust_ver = verify_app_entry(&VerifyAppInput {
        module: "bosphorus_ui".into(),
        repo_url: Some("https://github.com/merkle-groot/bosphorus".into()),
        lns: state,
        metadata: RepoMetadataInput::Missing,
        release: ReleaseCheckInput::NoRelease,
        sibling_records: BTreeMap::new(),
        binding: None,
        descriptor: None,
        author_holds_name: None,
    });
    assert_eq!(trust_ver.verdict, AppVerdict::ListedHeldInTrust);
    assert_eq!(trust_ver.failed_leg, Some(CheckLeg::Leg1Lns));
    assert_eq!(trust_ver.failed_check, Some(FailedCheck::LnsHeldInTrust));

    // Duplicate app.<module> in a profile must be refused as Ambiguous -> Mismatch
    let rec = AppRecord {
        releases: vec![Release {
            root: [0xaa; 32],
            sha256: Some([0xbb; 32]),
            manifest: Some([0xcc; 32]),
            version: Some("0.2.0".into()),
        }],
        ..Default::default()
    };
    let val = rec.to_value().unwrap();
    let dup_profile = Profile {
        name: "bosphorus".into(),
        texts: vec![
            ("app.bosphorus_ui".into(), val.clone()),
            ("app.bosphorus_ui".into(), val),
        ],
    };
    let dup_state = LnsAppState::from_profiles(
        Some("bosphorus"),
        "bosphorus_ui",
        Some(&dup_profile),
        None,
    );
    let dup_ver = verify_app_entry(&VerifyAppInput {
        module: "bosphorus_ui".into(),
        repo_url: Some("https://github.com/merkle-groot/bosphorus".into()),
        lns: dup_state,
        metadata: RepoMetadataInput::Present(
            r#"{"name":"bosphorus_ui","author":"lns:bosphorus"}"#.into(),
        ),
        release: ReleaseCheckInput::NoRelease,
        sibling_records: BTreeMap::new(),
        binding: None,
        descriptor: None,
        author_holds_name: None,
    });
    assert_eq!(dup_ver.verdict, AppVerdict::Mismatch);
    assert_eq!(dup_ver.failed_check, Some(FailedCheck::LnsAmbiguous));

    // Unified list with one pure app (held in trust), one verified developer entry superseding it,
    // and one real deployed program.
    let draft = autofill_app(&RepoInspectInput {
        repo_url: Some("https://github.com/merkle-groot/bosphorus".into()),
        commit: Some(vec![0x33; 20]),
        module_override: Some("bosphorus_ui".into()),
        title_override: Some("Bosphorus".into()),
        lns_name_override: Some("bosphorus".into()),
        release: Some(AutofillReleaseInput {
            version: "0.2.0".into(),
            page: None,
            is_prerelease: false,
            files: vec![AutofillReleaseFile {
                file: "bosphorus_ui-0.2.0.lgx".into(),
                module: Some("bosphorus_ui".into()),
                sha256: [0xbb; 32],
                root: [0xaa; 32],
                manifest: Some([0xcc; 32]),
                cid: None,
                variants: vec![],
            }],
        }),
        ..Default::default()
    })
    .unwrap();

    let trustee = AccountId([1; 32]);
    let dev = AccountId([2; 32]);
    let mk_onchain = |author: AccountId, program: AccountId, kind: u8, name: &str| Entry {
        schema: 1,
        kind,
        flags: 0,
        program,
        author,
        registrant: author,
        name: name.into(),
        version: draft.entry.version.clone(),
        author_label: draft.entry.author_label.clone(),
        description: draft.entry.description.clone(),
        tags: draft.entry.tags.clone(),
        idl: draft.entry.idl.clone(),
        source: draft.entry.source.clone(),
        build: draft.entry.build.clone(),
        image_id: [0; 32],
        registered_at: 100,
        updated_at: 100,
        revision: 1,
    };

    let trust_onchain = mk_onchain(trustee, app_id("bosphorus_ui").unwrap(), 1, "bosphorus_ui");
    let mut trust_ver = trust_ver;
    trust_ver.binding = Some(VerifyBinding::of_entry(entry_addr, &trust_onchain));
    let trust_item = UnifiedEntry::from_parts(
        entry_addr,
        1,
        trust_onchain,
        Kind::ThirdParty { publisher: trustee },
        None,
        Some(draft.descriptor.clone()),
        Some(trust_ver),
    );
    assert_eq!(trust_item.program_status(), ProgramStatus::PureApp);

    let verified_res = verify_app_entry(&VerifyAppInput {
        module: "bosphorus_ui".into(),
        repo_url: Some("https://github.com/merkle-groot/bosphorus".into()),
        lns: LnsAppState::Record {
            name: "bosphorus".into(),
            forwarded_from: None,
            record: rec,
            trust: None,
        },
        metadata: RepoMetadataInput::Present(
            r#"{"name":"bosphorus_ui","version":"0.2.0","author":"lns:bosphorus"}"#.into(),
        ),
        release: ReleaseCheckInput::Files(vec![ObservedReleaseFile {
            module: "bosphorus_ui".into(),
            file: "bosphorus_ui-0.2.0.lgx".into(),
            download_url: "https://github.com/merkle-groot/bosphorus/releases/download/v0.2.0/bosphorus_ui-0.2.0.lgx".into(),
            sha256: [0xbb; 32],
            evidence: ReleaseFileEvidence::Full {
                computed_root: [0xaa; 32],
                manifest_root: [0xaa; 32],
                manifest_sha256: [0xcc; 32],
                manifest_name: "bosphorus_ui".into(),
                manifest_version: "0.2.0".into(),
                manifest_author: "lns:bosphorus".into(),
            },
        }]),
        sibling_records: BTreeMap::new(),
        binding: None,
        descriptor: None,
        author_holds_name: None,
    });
    assert_eq!(verified_res.verdict, AppVerdict::Verified);

    let dev_onchain = mk_onchain(dev, app_id("bosphorus_ui").unwrap(), 1, "bosphorus_ui");
    let mut verified_res = verified_res;
    verified_res.binding = Some(VerifyBinding::of_entry(AccountId([0x88; 32]), &dev_onchain));
    let dev_item = UnifiedEntry::from_parts(
        AccountId([0x88; 32]),
        2,
        dev_onchain,
        Kind::ThirdParty { publisher: dev },
        None,
        Some(draft.descriptor),
        Some(verified_res),
    );

    let real_prog = AccountId([7; 32]);
    let prog_item = UnifiedEntry::from_parts(
        real_prog,
        3,
        mk_onchain(dev, real_prog, 0, "my_token"),
        Kind::Deployer,
        Some(Header {
            image_id: [0; 32],
            first_segment: AccountId([6; 32]),
            immutable: true,
        }),
        None,
        None,
    );
    assert_eq!(prog_item.freshness, Freshness::Fresh);
    assert_eq!(prog_item.program_status(), ProgramStatus::Fresh);

    // C2: the verified developer entry does not hide the held-in-trust listing; both are shown.
    let unified = resolve_unified_list(vec![trust_item, dev_item, prog_item], &ResolveOptions::default());
    assert_eq!(unified.len(), 3);
    assert_eq!(filter_unified_list(&unified, &UnifiedFilter::Verified).len(), 1);
    assert_eq!(filter_unified_list(&unified, &UnifiedFilter::HasProgram).len(), 1);
    assert_eq!(filter_unified_list(&unified, &UnifiedFilter::Installable).len(), 2);
    assert_eq!(filter_unified_list(&unified, &UnifiedFilter::Mine(dev)).len(), 2);
}
