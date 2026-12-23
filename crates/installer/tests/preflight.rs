use gge_installer::preflight::*;
const R: RootId = RootId([9; 16]);
const OLD: Sha256 = Sha256([1; 32]);
const NEW: Sha256 = Sha256([2; 32]);
const A: &str = "gge/textures/water.bin";
fn intent(path: &str) -> AssetIntent<'_> {
    AssetIntent {
        path,
        manifest_digest: NEW,
        payload_digest: Some(NEW),
    }
}
fn file(path: &str, observation: Observation) -> FileEvidence<'_> {
    FileEvidence { path, observation }
}
fn old(path: &str, digest: Sha256) -> PriorAsset<'_> {
    PriorAsset {
        path,
        last_installed: digest,
    }
}
fn check(
    i: &[AssetIntent<'_>],
    f: &[FileEvidence<'_>],
    r: &[PriorAsset<'_>],
) -> Result<Report, Refusal> {
    plan(
        i,
        &Inventory {
            root: RootEvidence::AppPrivateFixture(R),
            files: f,
        },
        &ReceiptEvidence::AcceptedSnapshot { root: R, assets: r },
    )
}

#[test]
fn no_receipt_means_foreign_even_when_bytes_match_the_bundle() {
    for h in [OLD, NEW] {
        let r = check(
            &[intent(A)],
            &[file(A, Observation::VerifiedRegular(h))],
            &[],
        )
        .unwrap();
        assert_eq!(r.decisions(), [Decision::Foreign]);
        assert!(r.has_blockers());
    }
}

#[test]
fn prior_and_desired_digests_have_distinct_meanings() {
    for (prior, now, decision, blocked) in [
        (
            NEW,
            Observation::VerifiedRegular(NEW),
            Decision::OwnedUnchanged,
            false,
        ),
        (
            OLD,
            Observation::VerifiedRegular(OLD),
            Decision::OwnedUpdate,
            false,
        ),
        // User changed the old asset; even matching NEW is not permission to adopt it.
        (
            OLD,
            Observation::VerifiedRegular(NEW),
            Decision::OwnedModified,
            true,
        ),
        (
            OLD,
            Observation::VerifiedAbsent,
            Decision::OwnedMissing,
            true,
        ),
        (OLD, Observation::Unreadable, Decision::Unavailable, true),
        (NEW, Observation::LinkOrAlias, Decision::Collision, true),
        (OLD, Observation::NonRegular, Decision::Collision, true),
    ] {
        let r = check(&[intent(A)], &[file(A, now)], &[old(A, prior)]).unwrap();
        assert_eq!(r.decisions(), [decision]);
        assert_eq!(r.has_blockers(), blocked);
    }
}
#[test]
fn absence_requires_positive_evidence_and_a_valid_observed_package_digest() {
    assert_eq!(
        check(&[intent(A)], &[], &[]).unwrap().decisions(),
        [Decision::Unavailable]
    );
    let absence = [file(A, Observation::VerifiedAbsent)];
    let new = check(&[intent(A)], &absence, &[]).unwrap();
    assert_eq!(new.decisions(), [Decision::New]);
    assert!(!new.has_blockers());
    for payload in [None, Some(OLD)] {
        let mut i = intent(A);
        i.payload_digest = payload;
        let r = check(&[i], &absence, &[]).unwrap();
        assert_eq!(r.decisions(), [Decision::PackageUnverified]);
        assert!(r.has_blockers());
    }
}
#[test]
fn input_order_preserved_and_blocker_stops_whole_report() {
    const B: &str = "gge/models/car.mesh";
    let r = check(
        &[intent(B), intent(A)],
        &[
            file(A, Observation::LinkOrAlias),
            file(B, Observation::VerifiedAbsent),
        ],
        &[],
    )
    .unwrap();
    assert_eq!(r.decisions(), [Decision::New, Decision::Collision]);
    assert!(r.has_blockers());
}
#[test]
fn reject_invalid_scope_missing_snapshot_and_zero_id() {
    let i = [intent(A)];
    let f = [file(A, Observation::VerifiedAbsent)];
    for (root, prior, why) in [
        (
            RootEvidence::Unverified,
            ReceiptEvidence::Unavailable,
            Refusal::ScopeUnverified,
        ),
        (
            RootEvidence::AppPrivateFixture(R),
            ReceiptEvidence::Unavailable,
            Refusal::ReceiptUnavailable,
        ),
        (
            RootEvidence::AppPrivateFixture(R),
            ReceiptEvidence::AcceptedSnapshot {
                root: RootId([7; 16]),
                assets: &[],
            },
            Refusal::SnapshotScopeMismatch,
        ),
        (
            RootEvidence::AppPrivateFixture(RootId([0; 16])),
            ReceiptEvidence::AcceptedSnapshot {
                root: RootId([0; 16]),
                assets: &[],
            },
            Refusal::SnapshotScopeMismatch,
        ),
    ] {
        assert_eq!(plan(&i, &Inventory { root, files: &f }, &prior), Err(why));
    }
}
#[test]
fn reserved_names_traversal_aliases_and_oversize_are_not_destinations() {
    for p in [
        "",
        "other/x",
        "GGE/x",
        "gge",
        "gge/",
        "gge/../x",
        "gge/.hidden",
        "gge/x.",
        "gge/NUL.txt",
        "gge/COM9.a",
        "gge/COM¹",
        "gge/Aux",
        "gge/CONIN$",
        "gge/a:stream",
        "gge/foo~1",
        "gge/x ",
        "gge//x",
        r"gge\x",
        "/gge/x",
        "X:/gge/x",
        "gge/x\\y",
        "gge/é",
        "gge/a\0b",
        &format!("gge/{}", "a".repeat(81)),
        &format!("gge/{}/z", "d/".repeat(16)),
        &format!(
            "gge/{}",
            std::iter::repeat_n("segment", 32)
                .collect::<Vec<_>>()
                .join("/")
        ),
    ] {
        assert_eq!(
            check(&[intent(p)], &[], &[]),
            Err(Refusal::InvalidPath),
            "{p:?}"
        );
    }
}
#[test]
fn reject_duplicate_input_directory_alias_and_file_parent_collisions() {
    assert_eq!(
        check(&[intent(A), intent("gge/textures/WATER.bin")], &[], &[]),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(&[intent(A), intent("gge/Textures/other")], &[], &[]),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(&[intent(A)], &[], &[old("gge/TEXTURES/other", OLD)]),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(&[intent(A), intent("gge/textures")], &[], &[]),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(&[intent(A)], &[], &[old("gge/textures", OLD)]),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(&[intent("gge/textures")], &[], &[old(A, OLD)]),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(
            &[intent(A)],
            &[
                file(A, Observation::VerifiedAbsent),
                file(A, Observation::VerifiedAbsent)
            ],
            &[]
        ),
        Err(Refusal::NamespaceCollision)
    );
    assert_eq!(
        check(&[intent(A)], &[], &[old(A, OLD), old(A, NEW)]),
        Err(Refusal::NamespaceCollision)
    );
    for r in [
        check(
            &[intent(A)],
            &[file("gge/textures/Water.bin", Observation::VerifiedAbsent)],
            &[],
        ),
        check(
            &[intent(A)],
            &[file(A, Observation::VerifiedRegular(NEW))],
            &[old("gge/textures/Water.bin", NEW)],
        ),
    ] {
        let r = r.unwrap();
        assert_eq!(r.decisions(), [Decision::Collision]);
        assert!(r.has_blockers());
    }
}
#[test]
fn bounded_inputs_exact_limit_and_out_of_scope_observations() {
    assert_eq!(check(&[], &[], &[]), Err(Refusal::EmptyPlan));
    let names: Vec<_> = (0..=MAX_ASSETS)
        .map(|i| format!("gge/test-{i}.bin"))
        .collect();
    let i: Vec<_> = names.iter().map(|p| intent(p)).collect();
    let f: Vec<_> = names
        .iter()
        .map(|p| file(p, Observation::VerifiedAbsent))
        .collect();
    let r: Vec<_> = names.iter().map(|p| old(p, NEW)).collect();
    assert_eq!(check(&i, &[], &[]), Err(Refusal::SizeLimit));
    assert_eq!(check(&i[..1], &f, &[]), Err(Refusal::SizeLimit));
    assert_eq!(check(&i[..1], &[], &r), Err(Refusal::SizeLimit));
    assert_eq!(
        check(&i[..1], &f[..2], &[]),
        Err(Refusal::UnexpectedObservation)
    );
    assert!(
        !check(&i[..MAX_ASSETS], &f[..MAX_ASSETS], &[])
            .unwrap()
            .has_blockers()
    );
}

#[test]
fn unrelated_prior_assets_are_neither_planned_nor_removed() {
    let report = check(
        &[intent(A)],
        &[file(A, Observation::VerifiedAbsent)],
        &[old("gge/previous/only.bin", OLD)],
    )
    .unwrap();
    assert_eq!(report.decisions(), [Decision::New]);
    assert!(!report.has_blockers());
}
