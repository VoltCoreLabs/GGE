use super::*;
use serde_json::{Value, json};

const POLICY: RecordPolicy = RecordPolicy::Fixture;
fn id(n: u8) -> Id {
    Id::from_bytes([n; 16]).unwrap()
}
fn owner() -> Owner {
    let mut uuid = [4; 16];
    uuid[6] = 0x44;
    uuid[8] = 0x84;
    Owner {
        root: id(1),
        control: id(2),
        lock: Seal {
            identity: id(3),
            bytes: 0,
            digest: record_digest(b""),
        },
        install_id: Id::from_bytes(uuid).unwrap(),
        game: GameIdentity {
            scope: BuildScope::Fixture,
            build: [1, 2, 3, 4],
        },
    }
}
fn parents() -> Vec<DirRecord> {
    vec![
        DirRecord {
            path: "gge".into(),
            identity: id(5),
        },
        DirRecord {
            path: "gge/generations".into(),
            identity: id(6),
        },
    ]
}
fn genesis() -> Receipt {
    Receipt {
        owner: owner(),
        revision: 0,
        active: None,
        previous: None,
        parents: vec![],
        generations: vec![],
        prior_digest: None,
    }
}
fn generation(number: u16, seed: u8, files: &[(&str, &[u8])]) -> Generation {
    generation_version(number, seed, files, "1.2.3")
}
fn generation_version(number: u16, seed: u8, files: &[(&str, &[u8])], version: &str) -> Generation {
    let (raw, signature) = package::fixture::signed_manifest_version(files, version);
    let verified = package::fixture::verify_manifest(&raw, &signature).unwrap();
    let assets = verified
        .assets()
        .iter()
        .enumerate()
        .map(|(i, a)| FileRecord {
            path: a.path().into(),
            seal: Seal {
                identity: id(seed + i as u8),
                bytes: a.size(),
                digest: a.digest(),
            },
        })
        .collect();
    let mut g = Generation {
        generation: number,
        manifest: ManifestRecord::from_manifest(&verified),
        assets,
        dirs: vec![],
        missing: vec![],
        missing_dirs: vec![],
    };
    g.dirs = expected_generation_dirs(&g)
        .unwrap()
        .into_iter()
        .enumerate()
        .map(|(i, path)| DirRecord {
            path,
            identity: id(seed + 10 + i as u8),
        })
        .collect();
    g
}
fn first() -> Generation {
    generation(1, 20, &[("gge/a", b"old"), ("gge/nested/b", b"nested")])
}
fn newer() -> Generation {
    generation_version(
        2,
        40,
        &[("gge/a", b"new"), ("gge/updated/c", b"content")],
        "1.2.4",
    )
}
fn intent(
    prior: &Receipt,
    operation: Operation,
    desired: Option<&Generation>,
    target: Option<u16>,
) -> Intent {
    let revision = prior.revision + 1;
    let (stage_dirs, dir_stage_root, directory_moves, attempts_root) = if let Some(g) = desired {
        let stage_dirs = expected_stage_dirs(revision, g)
            .into_iter()
            .enumerate()
            .map(|(i, path)| DirRecord {
                path,
                identity: id(210 + i as u8),
            })
            .collect();
        let root = DirRecord {
            path: directory_stage_path(revision),
            identity: id(209),
        };
        let mut destinations = if prior.parents.is_empty() {
            parents()
        } else {
            vec![]
        };
        destinations.extend(g.dirs.iter().cloned());
        destinations.sort_unstable_by_key(|dir| {
            (dir.path.matches('/').count(), dir.path.to_ascii_lowercase())
        });
        let moves = destinations
            .into_iter()
            .enumerate()
            .map(|(index, destination)| DirMove {
                source: DirRecord {
                    path: format!("{}/d{index:04}", root.path),
                    identity: destination.identity,
                },
                destination,
            })
            .collect();
        (
            stage_dirs,
            Some(root),
            moves,
            Some(DirRecord {
                path: format!("gge-install-state/t{revision:04}/attempts"),
                identity: id(208),
            }),
        )
    } else {
        (vec![], None, vec![], None)
    };
    Intent {
        owner: prior.owner.clone(),
        revision,
        operation,
        operation_dir: id(180 + revision as u8),
        base_receipt_digest: record_digest(&encode_receipt(prior, POLICY).unwrap()),
        desired_manifest: desired.map(|g| g.manifest.clone()),
        target_generation: target,
        stage_dirs,
        dir_stage_root,
        directory_moves,
        attempts_root,
    }
}
fn next_receipt(
    prior: &Receipt,
    active: Option<u16>,
    previous: Option<u16>,
    generations: Vec<Generation>,
) -> Receipt {
    Receipt {
        owner: prior.owner.clone(),
        revision: prior.revision + 1,
        active,
        previous,
        parents: if prior.revision == 0 {
            parents()
        } else {
            prior.parents.clone()
        },
        generations,
        prior_digest: Some(record_digest(&encode_receipt(prior, POLICY).unwrap())),
    }
}
fn prepared(intent: &Intent, receipt: Receipt, stage: bool, cleanup: Vec<Generation>) -> Prepared {
    assert_eq!(stage, intent.dir_stage_root.is_some());
    Prepared {
        owner: intent.owner.clone(),
        revision: intent.revision,
        intent_digest: record_digest(&encode_intent(intent, POLICY).unwrap()),
        receipt,
        dir_stage_root: intent.dir_stage_root.clone(),
        directory_moves: intent.directory_moves.clone(),
        stage_dirs: intent.stage_dirs.clone(),
        cleanup,
    }
}
fn phase(intent: &Intent, p: &Prepared, phase: Phase) -> PhaseRecord {
    PhaseRecord {
        owner: intent.owner.clone(),
        revision: intent.revision,
        intent_digest: record_digest(&encode_intent(intent, POLICY).unwrap()),
        prepared_digest: record_digest(&encode_prepared(p, POLICY).unwrap()),
        receipt_digest: record_digest(&encode_receipt(&p.receipt, POLICY).unwrap()),
        phase,
    }
}
fn check_operation(prior: &Receipt, intent: &Intent, p: &Prepared) {
    validate_prepared(intent, p, prior, POLICY).unwrap();
    validate_history_link(prior, &p.receipt, POLICY).unwrap();
    assert_eq!(
        decode_intent(&encode_intent(intent, POLICY).unwrap(), POLICY).unwrap(),
        *intent
    );
    assert_eq!(
        decode_prepared(&encode_prepared(p, POLICY).unwrap(), POLICY).unwrap(),
        *p
    );
    assert_eq!(
        decode_receipt(&encode_receipt(&p.receipt, POLICY).unwrap(), POLICY).unwrap(),
        p.receipt
    );
    let markers = [
        phase(intent, p, Phase::Published),
        phase(intent, p, Phase::Verified),
        phase(intent, p, Phase::Cleaned),
    ];
    for n in 0..=3 {
        validate_phases(intent, p, &markers[..n], POLICY).unwrap();
    }
    for marker in markers {
        assert_eq!(
            decode_phase(&encode_phase(&marker, POLICY).unwrap(), POLICY).unwrap(),
            marker
        );
    }
}
fn installed() -> (Receipt, Intent, Prepared) {
    let prior = genesis();
    let g = first();
    let i = intent(&prior, Operation::Install, Some(&g), Some(1));
    let p = prepared(
        &i,
        next_receipt(&prior, Some(1), None, vec![g]),
        true,
        vec![],
    );
    (prior, i, p)
}

#[test]
fn golden_owner_genesis_and_policy_separation() {
    let own = owner();
    let raw = encode_owner(&own, POLICY).unwrap();
    let expected = format!(
        r#"{{"schema_version":1,"kind":"owner","record":{{"root":"{}","control":"{}","lock":{{"identity":"{}","bytes":0,"digest":"{}"}},"install_id":"{}","game":{{"scope":"fixture","build":[1,2,3,4]}}}}}}"#,
        "01".repeat(16),
        "02".repeat(16),
        "03".repeat(16),
        hex(&record_digest(b"")),
        hex(&own.install_id.as_bytes())
    );
    assert_eq!(raw, expected.as_bytes());
    assert_eq!(decode_owner(&raw, POLICY).unwrap(), own);
    assert_eq!(
        decode_owner(&raw, RecordPolicy::Production).err(),
        Some(RecordError::ForeignRoot)
    );
    let genesis = genesis();
    let raw = encode_receipt(&genesis, POLICY).unwrap();
    assert_eq!(decode_receipt(&raw, POLICY).unwrap(), genesis);
    assert_eq!(
        encode_receipt(&decode_receipt(&raw, POLICY).unwrap(), POLICY).unwrap(),
        raw
    );
    let g = first();
    assert!(matches!(
        g.manifest.verify(RecordPolicy::Production),
        Err(RecordError::Manifest(PackageError::NoTrustedKey))
    ));
    assert_eq!(
        Id::from_bytes([0; 16]).err(),
        Some(RecordError::InvalidIdentity)
    );
    let mut bad = own.clone();
    bad.control = bad.root;
    assert_eq!(
        encode_owner(&bad, POLICY).err(),
        Some(RecordError::InvalidIdentity)
    );
    let mut bad = own.clone();
    bad.install_id = id(7);
    assert_eq!(
        encode_owner(&bad, POLICY).err(),
        Some(RecordError::InvalidIdentity)
    );
    let mut bad = own;
    bad.game.build = [9, 9, 9, 9];
    assert_eq!(
        encode_owner(&bad, POLICY).err(),
        Some(RecordError::ForeignRoot)
    );
}

#[test]
fn full_generation_history_install_update_rollback_repair_uninstall_reinstall() {
    let (genesis, install, first_prepared) = installed();
    check_operation(&genesis, &install, &first_prepared);
    let r1 = first_prepared.receipt;
    let g2 = newer();
    let update = intent(&r1, Operation::Update, Some(&g2), Some(2));
    let p = prepared(
        &update,
        next_receipt(&r1, Some(2), Some(1), vec![r1.generations[0].clone(), g2]),
        true,
        vec![],
    );
    check_operation(&r1, &update, &p);
    let r2 = p.receipt;
    let rollback = intent(&r2, Operation::Rollback, None, Some(1));
    let p = prepared(
        &rollback,
        next_receipt(&r2, Some(1), Some(2), r2.generations.clone()),
        false,
        vec![],
    );
    check_operation(&r2, &rollback, &p);
    let r3 = p.receipt;

    let repaired = generation(4, 60, &[("gge/a", b"old"), ("gge/nested/b", b"nested")]);
    let repair = intent(&r3, Operation::Repair, Some(&repaired), Some(4));
    let mut retained = r3.generations.clone();
    retained[0].missing = vec!["gge/nested/b".into()];
    retained[0].missing_dirs = vec!["gge/generations/g0001/nested".into()];
    retained.push(repaired);
    let p = prepared(
        &repair,
        next_receipt(&r3, Some(4), Some(2), retained),
        true,
        vec![],
    );
    check_operation(&r3, &repair, &p);
    let r4 = p.receipt;
    assert!(!r4.generations[0].complete());
    let uninstall = intent(&r4, Operation::Uninstall, None, None);
    let p = prepared(
        &uninstall,
        next_receipt(&r4, None, None, vec![]),
        false,
        r4.generations.clone(),
    );
    check_operation(&r4, &uninstall, &p);
    let r5 = p.receipt;
    assert_eq!(r5.parents, r4.parents);
    let g6 = generation(6, 80, &[("gge/a", b"reinstall")]);
    let reinstall = intent(&r5, Operation::Install, Some(&g6), Some(6));
    let p = prepared(
        &reinstall,
        next_receipt(&r5, Some(6), None, vec![g6]),
        true,
        vec![],
    );
    check_operation(&r5, &reinstall, &p);
    assert_eq!(p.receipt.parents, r5.parents);
}

#[test]
fn manifest_authentication_and_exact_asset_namespace_identities_are_not_claimed_metadata() {
    let g = first();
    let verified = g.manifest.verify(POLICY).unwrap();
    assert_eq!(verified.raw_manifest(), g.manifest.raw_manifest.as_bytes());
    assert_eq!(verified.signature(), &g.manifest.signature);
    for mode in 0..5 {
        let mut bad = g.clone();
        match mode {
            0 => {
                bad.manifest.signature[0] ^= 1;
                bad.manifest.signature_digest = record_digest(&bad.manifest.signature);
            }
            1 => bad.manifest.manifest_digest[0] ^= 1,
            2 => bad.manifest.signature_digest[0] ^= 1,
            3 => bad.manifest.release_version = "9.9.9".into(),
            _ => bad.manifest.key_id = "f".repeat(64),
        }
        assert!(matches!(
            validate_generation(&bad, POLICY),
            Err(RecordError::Manifest(_))
        ));
    }
    for path in [
        "gge/../outside",
        "gge/A",
        "gge/a:ads",
        "gge/a.",
        "gge/CON",
        "gge/a/nested",
        "C:/gge/a",
        "gge\\a",
    ] {
        let mut bad = g.clone();
        bad.assets[0].path = path.into();
        assert_eq!(
            validate_generation(&bad, POLICY),
            Err(RecordError::InvalidGeneration)
        );
        assert!(physical_asset_path(1, path).is_err() || path == "gge/A" || path == "gge/a/nested");
    }
    let mut bad = g.clone();
    bad.assets[0].seal.digest[0] ^= 1;
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    let mut bad = g.clone();
    bad.assets[0].seal.bytes += 1;
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    let mut bad = g.clone();
    bad.assets[1].seal.identity = bad.assets[0].seal.identity;
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidIdentity)
    );
    let mut bad = g.clone();
    bad.dirs[0].identity = bad.assets[0].seal.identity;
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidIdentity)
    );
    let mut bad = g.clone();
    bad.dirs.push(DirRecord {
        path: "gge/generations/g0001/extra".into(),
        identity: id(99),
    });
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    let mut bad = g.clone();
    bad.assets.reverse();
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
}

#[test]
fn missing_subtrees_are_explicit_and_never_selected_or_re_adopted() {
    let (_, _, p) = installed();
    let mut receipt = p.receipt;
    let mut old = receipt.generations[0].clone();
    old.missing_dirs = vec!["gge/generations/g0001/nested".into()];
    assert_eq!(
        validate_generation(&old, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    old.missing = vec!["gge/nested/b".into()];
    validate_generation(&old, POLICY).unwrap();
    let mut bad = old.clone();
    bad.missing.push("gge/nested/b".into());
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    let mut bad = old.clone();
    bad.missing[0] = "gge/NESTED/b".into();
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    let mut bad = old.clone();
    bad.missing_dirs = vec!["gge/generations/g0001".into()];
    assert_eq!(
        validate_generation(&bad, POLICY),
        Err(RecordError::InvalidGeneration)
    );
    receipt.generations[0] = old.clone();
    assert_eq!(
        validate_receipt(&receipt, POLICY),
        Err(RecordError::InvalidReceipt)
    );
    let good = newer();
    receipt.revision = 2;
    receipt.active = Some(2);
    receipt.previous = Some(1);
    receipt.generations.push(good);
    assert_eq!(
        validate_receipt(&receipt, POLICY),
        Err(RecordError::InvalidReceipt)
    );
    receipt.previous = None;
    validate_receipt(&receipt, POLICY).unwrap();
    let mut reappeared = receipt.generations.clone();
    reappeared[0].missing.clear();
    reappeared[0].missing_dirs.clear();
    let next = next_receipt(&receipt, Some(2), None, reappeared);
    assert_eq!(
        validate_history_link(&receipt, &next, POLICY),
        Err(RecordError::Conflict)
    );
}

#[test]
fn directory_moves_bind_exact_empty_source_identity_and_parent_first_destinations() {
    let (prior, i, p) = installed();
    let moves = p.directory_moves.clone();
    assert_eq!(
        moves
            .iter()
            .map(|m| m.destination.path.as_str())
            .collect::<Vec<_>>(),
        [
            "gge",
            "gge/generations",
            "gge/generations/g0001",
            "gge/generations/g0001/nested"
        ]
    );
    assert_eq!(
        p.dir_stage_root.as_ref().unwrap().path,
        "gge-install-state/t0001/dirs"
    );
    for (index, movement) in moves.iter().enumerate() {
        assert_eq!(
            movement.source.path,
            format!("gge-install-state/t0001/dirs/d{index:04}")
        );
        assert_eq!(movement.source.identity, movement.destination.identity);
    }
    check_operation(&prior, &i, &p);
    for mode in 0..10 {
        let mut bad = p.clone();
        match mode {
            0 => bad.dir_stage_root = None,
            1 => bad.directory_moves.clear(),
            2 => {
                bad.directory_moves.pop();
            }
            3 => bad.directory_moves.push(moves[0].clone()),
            4 => bad.directory_moves.swap(0, 1),
            5 => bad.directory_moves[0].source.path = "gge-install-state/t0001/dirs/d0001".into(),
            6 => bad.directory_moves[0].source.path = "gge-install-state/t0001/dirs/D0000".into(),
            7 => bad.directory_moves[0].source.identity = id(99),
            8 => bad.directory_moves[0].destination.path = "gge:alt".into(),
            9 => bad.dir_stage_root.as_mut().unwrap().path = "gge-install-state/t0002/dirs".into(),
            _ => unreachable!(),
        }
        assert_eq!(
            encode_prepared(&bad, POLICY).err(),
            Some(RecordError::InvalidPrepared),
            "mode {mode}"
        );
        // The wire decoder independently refuses mutated canonical objects.
        let raw = encode(&bad, Kind::Prepared).unwrap();
        assert_eq!(
            decode_prepared(&raw, POLICY).err(),
            Some(RecordError::InvalidPrepared),
            "wire mode {mode}"
        );
    }
    for alias in [
        p.owner.control,
        p.owner.lock.identity,
        p.stage_dirs[0].identity,
        moves[0].destination.identity,
        p.receipt.generations[0].assets[0].seal.identity,
    ] {
        let mut bad = p.clone();
        bad.dir_stage_root.as_mut().unwrap().identity = alias;
        assert_eq!(
            encode_prepared(&bad, POLICY).err(),
            Some(RecordError::InvalidIdentity)
        );
    }
    let mut bad = p.clone();
    bad.dir_stage_root.as_mut().unwrap().identity = i.operation_dir;
    assert_eq!(
        validate_prepared(&i, &bad, &prior, POLICY),
        Err(RecordError::InvalidPrepared)
    );

    let raw = encode_prepared(&p, POLICY).unwrap();
    let value: Value = serde_json::from_slice(&raw).unwrap();
    malformed_object(
        &value,
        "/record/directory_moves/0",
        &["source", "destination"],
        |b| assert!(decode_prepared(b, POLICY).is_err()),
    );
    malformed_object(
        &value,
        "/record/directory_moves/0/source",
        &["path", "identity"],
        |b| assert!(decode_prepared(b, POLICY).is_err()),
    );

    // Depth-first publication is not lexical DFS: all sibling parents at a
    // shallower depth must precede even a lexically earlier child.
    let g = generation(1, 20, &[("gge/A/deep/leaf", b"x"), ("gge/z/leaf", b"y")]);
    let branching_i = intent(&prior, Operation::Install, Some(&g), Some(1));
    let branching = prepared(
        &branching_i,
        next_receipt(&prior, Some(1), None, vec![g]),
        true,
        vec![],
    );
    let destinations = branching
        .directory_moves
        .iter()
        .map(|m| m.destination.path.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        destinations,
        [
            "gge",
            "gge/generations",
            "gge/generations/g0001",
            "gge/generations/g0001/A",
            "gge/generations/g0001/z",
            "gge/generations/g0001/A/deep"
        ]
    );
    check_operation(&prior, &branching_i, &branching);

    let r1 = p.receipt;
    let g2 = newer();
    let update = intent(&r1, Operation::Update, Some(&g2), Some(2));
    let p2 = prepared(
        &update,
        next_receipt(&r1, Some(2), Some(1), vec![r1.generations[0].clone(), g2]),
        true,
        vec![],
    );
    assert_eq!(
        p2.directory_moves[0].destination.path,
        "gge/generations/g0002"
    );
    check_operation(&r1, &update, &p2);
    let mut bad = p2.clone();
    bad.directory_moves.insert(0, moves[0].clone());
    assert_eq!(
        encode_prepared(&bad, POLICY).err(),
        Some(RecordError::InvalidPrepared)
    );

    let r2 = p2.receipt;
    let rollback = intent(&r2, Operation::Rollback, None, Some(1));
    let no_moves = prepared(
        &rollback,
        next_receipt(&r2, Some(1), Some(2), r2.generations.clone()),
        false,
        vec![],
    );
    assert!(no_moves.dir_stage_root.is_none() && no_moves.directory_moves.is_empty());
    check_operation(&r2, &rollback, &no_moves);
    let mut bad = no_moves.clone();
    bad.dir_stage_root = Some(DirRecord {
        path: directory_stage_path(3),
        identity: id(209),
    });
    assert_eq!(
        encode_prepared(&bad, POLICY).err(),
        Some(RecordError::InvalidPrepared)
    );
    let mut bad = no_moves;
    bad.directory_moves = moves.clone();
    assert_eq!(
        encode_prepared(&bad, POLICY).err(),
        Some(RecordError::InvalidPrepared)
    );
}

#[test]
fn intent_pins_all_private_stage_directories_before_prepared() {
    let (prior, i, p) = installed();
    check_operation(&prior, &i, &p);
    for mode in 0..10 {
        let mut bad = i.clone();
        match mode {
            0 => bad.stage_dirs.clear(),
            1 => bad.dir_stage_root = None,
            2 => bad.directory_moves.swap(0, 1),
            3 => bad.attempts_root = None,
            4 => {
                bad.attempts_root.as_mut().unwrap().path = "gge-install-state/t0002/attempts".into()
            }
            5 => bad.directory_moves[0].source.path = "gge-install-state/t0001/dirs/d9999".into(),
            6 => bad.directory_moves[0].source.identity = id(99),
            7 => bad.stage_dirs[0].path.push_str(":ads"),
            8 => bad.attempts_root.as_mut().unwrap().identity = i.operation_dir,
            9 => {
                bad.dir_stage_root.as_mut().unwrap().identity =
                    i.attempts_root.as_ref().unwrap().identity
            }
            _ => unreachable!(),
        }
        assert!(encode_intent(&bad, POLICY).is_err(), "mode {mode}");
        let bytes = encode(&bad, Kind::Intent).unwrap();
        assert!(decode_intent(&bytes, POLICY).is_err(), "wire mode {mode}");
    }
    // Both records remain structurally valid but a replacement empty private
    // directory has a different native identity from the durable Intent.
    for mode in 0..3 {
        let mut replacement = p.clone();
        match mode {
            0 => replacement.stage_dirs[0].identity = id(99),
            1 => replacement.dir_stage_root.as_mut().unwrap().identity = id(99),
            2 => {
                let movement = replacement.directory_moves.last_mut().unwrap();
                let final_dir = replacement.receipt.generations[0]
                    .dirs
                    .iter_mut()
                    .find(|dir| dir.path == movement.destination.path)
                    .unwrap();
                final_dir.identity = id(99);
                movement.destination.identity = id(99);
                movement.source.identity = id(99);
            }
            _ => unreachable!(),
        }
        encode_prepared(&replacement, POLICY).unwrap();
        assert_eq!(
            validate_prepared(&i, &replacement, &prior, POLICY),
            Err(RecordError::InvalidPrepared)
        );
        assert_eq!(
            validate_phases(&i, &replacement, &[], POLICY),
            Err(RecordError::InvalidPrepared)
        );
    }
    // Attempts container belongs to the original intent only; it cannot alias
    // a staged asset even when both manifests and bytes match.
    let mut alias = i.clone();
    alias.attempts_root.as_mut().unwrap().identity =
        p.receipt.generations[0].assets[0].seal.identity;
    let mut prepared = p.clone();
    prepared.intent_digest = record_digest(&encode_intent(&alias, POLICY).unwrap());
    assert_eq!(
        validate_prepared(&alias, &prepared, &prior, POLICY),
        Err(RecordError::InvalidPrepared)
    );
}
#[test]
fn foreign_root_history_conflicts_stage_aliases_and_invalid_transition_refuse() {
    let (prior, i, p) = installed();
    let mut wrong = p.clone();
    wrong.owner.root = id(99);
    wrong.receipt.owner = wrong.owner.clone();
    assert_eq!(
        validate_prepared(&i, &wrong, &prior, POLICY),
        Err(RecordError::ForeignRoot)
    );
    let mut wrong = p.clone();
    wrong.intent_digest[0] ^= 1;
    assert_eq!(
        validate_prepared(&i, &wrong, &prior, POLICY),
        Err(RecordError::Conflict)
    );
    let mut wrong = p.clone();
    wrong.receipt.prior_digest = Some([1; 32]);
    assert_eq!(
        validate_prepared(&i, &wrong, &prior, POLICY),
        Err(RecordError::Conflict)
    );
    let mut wrong = p.clone();
    wrong.stage_dirs.pop();
    assert_eq!(
        validate_prepared(&i, &wrong, &prior, POLICY),
        Err(RecordError::InvalidPrepared)
    );
    let mut wrong = p.clone();
    wrong.stage_dirs[0].identity = wrong.receipt.generations[0].dirs[0].identity;
    assert_eq!(
        validate_prepared(&i, &wrong, &prior, POLICY),
        Err(RecordError::InvalidIdentity)
    );
    let mut alias = i.clone();
    alias.operation_dir = p.stage_dirs[0].identity;
    assert_eq!(
        encode_intent(&alias, POLICY).err(),
        Some(RecordError::InvalidIdentity)
    );

    let r1 = p.receipt;
    let g2 = newer();
    let update = intent(&r1, Operation::Update, Some(&g2), Some(2));
    let valid = prepared(
        &update,
        next_receipt(&r1, Some(2), Some(1), vec![r1.generations[0].clone(), g2]),
        true,
        vec![],
    );
    let mut wrong = valid.clone();
    wrong.receipt.parents[0].identity = id(99);
    assert_eq!(
        validate_prepared(&update, &wrong, &r1, POLICY),
        Err(RecordError::Conflict)
    );
    let mut wrong = valid.clone();
    wrong.receipt.generations[0].assets[0].seal.identity = id(99);
    assert_eq!(
        validate_prepared(&update, &wrong, &r1, POLICY),
        Err(RecordError::Conflict)
    );
    let mut wrong = valid.clone();
    wrong.receipt.previous = None;
    assert_eq!(
        validate_prepared(&update, &wrong, &r1, POLICY),
        Err(RecordError::InvalidPrepared)
    );
    let duplicate = generation(2, 40, &[("gge/a", b"old"), ("gge/nested/b", b"nested")]);
    let update_same = intent(&r1, Operation::Update, Some(&duplicate), Some(2));
    let wrong = prepared(
        &update_same,
        next_receipt(
            &r1,
            Some(2),
            Some(1),
            vec![r1.generations[0].clone(), duplicate],
        ),
        true,
        vec![],
    );
    assert_eq!(
        validate_prepared(&update_same, &wrong, &r1, POLICY),
        Err(RecordError::InvalidPrepared)
    );
    for (version, bytes) in [
        ("1.2.3", b"same version different signed bytes".as_slice()),
        ("1.2.2", b"older release"),
    ] {
        let other = generation_version(2, 40, &[("gge/a", bytes)], version);
        let update_other = intent(&r1, Operation::Update, Some(&other), Some(2));
        let wrong = prepared(
            &update_other,
            next_receipt(
                &r1,
                Some(2),
                Some(1),
                vec![r1.generations[0].clone(), other],
            ),
            true,
            vec![],
        );
        assert_eq!(
            validate_prepared(&update_other, &wrong, &r1, POLICY),
            Err(RecordError::InvalidPrepared)
        );
    }
    let repair_different = intent(
        &r1,
        Operation::Repair,
        Some(&valid.receipt.generations[1]),
        Some(2),
    );
    let mut wrong = valid.clone();
    wrong.intent_digest = record_digest(&encode_intent(&repair_different, POLICY).unwrap());
    assert_eq!(
        validate_prepared(&repair_different, &wrong, &r1, POLICY),
        Err(RecordError::InvalidPrepared)
    );

    let r2 = valid.receipt;
    let rollback = intent(&r2, Operation::Rollback, None, Some(2));
    let wrong = prepared(
        &rollback,
        next_receipt(&r2, Some(2), Some(1), r2.generations.clone()),
        false,
        vec![],
    );
    assert_eq!(
        validate_prepared(&rollback, &wrong, &r2, POLICY),
        Err(RecordError::InvalidPrepared)
    );
    let uninstall = intent(&r2, Operation::Uninstall, None, None);
    let wrong = prepared(
        &uninstall,
        next_receipt(&r2, None, None, vec![]),
        false,
        vec![r2.generations[0].clone()],
    );
    assert_eq!(
        validate_prepared(&uninstall, &wrong, &r2, POLICY),
        Err(RecordError::InvalidPrepared)
    );
}

#[test]
fn journal_phase_prefix_is_not_completion_and_wrong_order_digest_owner_replay_fail() {
    let (prior, i, p) = installed();
    validate_prepared(&i, &p, &prior, POLICY).unwrap();
    let published = phase(&i, &p, Phase::Published);
    let verified = phase(&i, &p, Phase::Verified);
    let cleaned = phase(&i, &p, Phase::Cleaned);
    validate_phases(&i, &p, &[], POLICY).unwrap();
    validate_phases(&i, &p, std::slice::from_ref(&published), POLICY).unwrap();
    assert_eq!(
        validate_phases(&i, &p, std::slice::from_ref(&cleaned), POLICY),
        Err(RecordError::InvalidPhase)
    );
    assert_eq!(
        validate_phases(&i, &p, &[published.clone(), published.clone()], POLICY),
        Err(RecordError::InvalidPhase)
    );
    assert_eq!(
        validate_phases(&i, &p, &[published.clone(), cleaned.clone()], POLICY),
        Err(RecordError::InvalidPhase)
    );
    let mut bad = verified.clone();
    bad.receipt_digest[0] ^= 1;
    assert_eq!(
        validate_phases(&i, &p, &[published.clone(), bad], POLICY),
        Err(RecordError::InvalidPhase)
    );
    let mut bad = verified.clone();
    bad.owner.control = id(77);
    assert_eq!(
        validate_phases(&i, &p, &[published.clone(), bad], POLICY),
        Err(RecordError::ForeignRoot)
    );
    let mut bad = verified.clone();
    bad.revision += 1;
    assert_eq!(
        validate_phases(&i, &p, &[published.clone(), bad], POLICY),
        Err(RecordError::InvalidPhase)
    );
    assert_eq!(
        validate_phases(
            &i,
            &p,
            &[
                published.clone(),
                verified.clone(),
                cleaned.clone(),
                cleaned
            ],
            POLICY
        ),
        Err(RecordError::InvalidPhase)
    );
    validate_phases(
        &i,
        &p,
        &[published, verified, phase(&i, &p, Phase::Cleaned)],
        POLICY,
    )
    .unwrap();
}

fn duplicate_at(value: &Value, path: &str, key: &str) -> String {
    let mut value = value.clone();
    let target = value.pointer_mut(path).unwrap().as_object_mut().unwrap();
    let prior = target[key].clone();
    let marker = "__gge_duplicate_fixture__";
    target.insert(marker.into(), prior);
    serde_json::to_string(&value).unwrap().replace(
        &format!("\"{marker}\":"),
        &format!("{}:", serde_json::to_string(key).unwrap()),
    )
}
fn malformed_object(value: &Value, path: &str, fields: &[&str], reject: impl Fn(&[u8])) {
    let object = value.pointer(path).unwrap();
    let array = Value::Array(fields.iter().map(|k| object[*k].clone()).collect());
    for bad in [array, json!(false), json!(null), json!("object")] {
        let mut v = value.clone();
        *v.pointer_mut(path).unwrap() = bad;
        reject(&serde_json::to_vec(&v).unwrap());
    }
    let mut v = value.clone();
    v.pointer_mut(path)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert("extra".into(), json!(0));
    reject(&serde_json::to_vec(&v).unwrap());
    for key in fields {
        let mut v = value.clone();
        v.pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(*key);
        reject(&serde_json::to_vec(&v).unwrap());
        reject(duplicate_at(value, path, key).as_bytes());
    }
}

#[test]
fn closed_canonical_records_refuse_duplicate_unknown_positional_future_and_oversize() {
    let (prior, i, p) = installed();
    let marker = phase(&i, &p, Phase::Published);
    let bytes = encode_receipt(&p.receipt, POLICY).unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    let reject = |raw: &[u8]| assert!(decode_receipt(raw, POLICY).is_err());
    malformed_object(&value, "", &["schema_version", "kind", "record"], reject);
    malformed_object(
        &value,
        "/record",
        &[
            "owner",
            "revision",
            "active",
            "previous",
            "parents",
            "generations",
            "prior_digest",
        ],
        reject,
    );
    malformed_object(
        &value,
        "/record/owner",
        &["root", "control", "lock", "install_id", "game"],
        reject,
    );
    malformed_object(&value, "/record/owner/game", &["scope", "build"], reject);
    malformed_object(
        &value,
        "/record/owner/lock",
        &["identity", "bytes", "digest"],
        reject,
    );
    malformed_object(
        &value,
        "/record/generations/0",
        &[
            "generation",
            "manifest",
            "assets",
            "dirs",
            "missing",
            "missing_dirs",
        ],
        reject,
    );
    malformed_object(
        &value,
        "/record/generations/0/manifest",
        &[
            "release_version",
            "key_id",
            "manifest_digest",
            "signature_digest",
            "raw_manifest",
            "signature",
        ],
        reject,
    );
    malformed_object(
        &value,
        "/record/generations/0/assets/0",
        &["path", "seal"],
        reject,
    );
    malformed_object(
        &value,
        "/record/generations/0/assets/0/seal",
        &["identity", "bytes", "digest"],
        reject,
    );
    malformed_object(
        &value,
        "/record/generations/0/dirs/0",
        &["path", "identity"],
        reject,
    );
    let mut whitespace = bytes.clone();
    whitespace.push(b' ');
    assert_eq!(
        decode_receipt(&whitespace, POLICY).err(),
        Some(RecordError::NonCanonical)
    );
    let future = std::str::from_utf8(&bytes).unwrap().replacen(
        "\"schema_version\":1",
        "\"schema_version\":2",
        1,
    );
    assert_eq!(
        decode_receipt(future.as_bytes(), POLICY).err(),
        Some(RecordError::UnsupportedVersion)
    );
    assert_eq!(
        decode_receipt(&vec![0; MAX_RECORD_BYTES + 1], POLICY).err(),
        Some(RecordError::SizeLimit)
    );
    assert!(decode_receipt(&bytes[..bytes.len() - 1], POLICY).is_err());
    let mut trailing = bytes;
    trailing.extend_from_slice(b"{}");
    assert!(decode_receipt(&trailing, POLICY).is_err());

    let value: Value =
        serde_json::from_slice(&encode_owner(&prior.owner, POLICY).unwrap()).unwrap();
    malformed_object(
        &value,
        "/record",
        &["root", "control", "lock", "install_id", "game"],
        |b| assert!(decode_owner(b, POLICY).is_err()),
    );
    let value: Value = serde_json::from_slice(&encode_intent(&i, POLICY).unwrap()).unwrap();
    malformed_object(
        &value,
        "/record",
        &[
            "owner",
            "revision",
            "operation",
            "operation_dir",
            "base_receipt_digest",
            "desired_manifest",
            "target_generation",
            "stage_dirs",
            "dir_stage_root",
            "directory_moves",
            "attempts_root",
        ],
        |b| assert!(decode_intent(b, POLICY).is_err()),
    );
    let value: Value = serde_json::from_slice(&encode_prepared(&p, POLICY).unwrap()).unwrap();
    malformed_object(
        &value,
        "/record",
        &[
            "owner",
            "revision",
            "intent_digest",
            "receipt",
            "dir_stage_root",
            "directory_moves",
            "stage_dirs",
            "cleanup",
        ],
        |b| assert!(decode_prepared(b, POLICY).is_err()),
    );
    let value: Value = serde_json::from_slice(&encode_phase(&marker, POLICY).unwrap()).unwrap();
    malformed_object(
        &value,
        "/record",
        &[
            "owner",
            "revision",
            "intent_digest",
            "prepared_digest",
            "receipt_digest",
            "phase",
        ],
        |b| assert!(decode_phase(b, POLICY).is_err()),
    );

    let mut over = p.receipt.clone();
    over.revision = MAX_REVISION + 1;
    assert_eq!(
        encode_receipt(&over, POLICY).err(),
        Some(RecordError::Capacity)
    );
}
