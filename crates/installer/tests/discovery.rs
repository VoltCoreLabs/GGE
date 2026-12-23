use gge_core::compatibility::{Edition, GameBuild, Storefront};
use gge_installer::discovery::*;
use serde_json::{Value, json};
const B: GameBuild = GameBuild([9, 8, 7, 6]);
const DIR: &str = r"X:\Synthetic Games\Fixture";
const ID: EpicProductId<'static> = EpicProductId {
    namespace: "synthetic",
    catalog_id: "item-42",
    app: "FixtureApp",
};
fn folder() -> SelectedFolder<'static> {
    SelectedFolder {
        location: DIR,
        edition: Edition::Legacy,
        build: Some(B),
    }
}
fn item() -> Value {
    json!({"CatalogNamespace":"synthetic","CatalogItemId":"item-42","AppName":"FixtureApp",
"InstallLocation":"x:/Synthetic Games/FIXTURE/","bIsIncompleteInstall":false, "LaunchCommand":"never executed"})
}
fn run(v: &Value, f: &SelectedFolder<'_>) -> EpicMatch {
    epic_item(v.to_string().as_bytes(), &ID, f)
}
fn unknown(r: UnknownReason) -> EpicMatch {
    EpicMatch::Assessment(Discovery::Unknown(r))
}
#[test]
fn manual_has_no_storefront_and_epic_requires_independent_evidence() {
    assert_eq!(
        selected_folder(&folder()),
        Discovery::LegacyCandidate {
            build: B,
            storefront: None
        }
    );
    assert_eq!(
        run(&item(), &folder()),
        EpicMatch::Assessment(Discovery::LegacyCandidate {
            build: B,
            storefront: Some(Storefront::Epic)
        })
    );
    for (ed, b, d) in [
        (Edition::Enhanced, None, Discovery::EnhancedUnsupported),
        (
            Edition::Unknown,
            Some(B),
            Discovery::Unknown(UnknownReason::UnknownEdition),
        ),
        (
            Edition::Legacy,
            None,
            Discovery::Unknown(UnknownReason::MissingBuild),
        ),
        (
            Edition::Legacy,
            Some(GameBuild([0; 4])),
            Discovery::Unknown(UnknownReason::MissingBuild),
        ),
    ] {
        let f = SelectedFolder {
            edition: ed,
            build: b,
            ..folder()
        };
        assert_eq!(selected_folder(&f), d);
        assert_eq!(run(&item(), &f), EpicMatch::Assessment(d));
    }
}
#[test]
fn launcher_identity_is_a_case_sensitive_tuple_not_a_display_name() {
    for k in ["CatalogNamespace", "CatalogItemId", "AppName"] {
        let mut i = item();
        i[k] = json!("Other");
        i["DisplayName"] = json!("Grand Theft Auto V Legacy");
        assert_eq!(run(&i, &folder()), EpicMatch::OtherProduct);
        i[k] = json!("");
        assert_eq!(run(&i, &folder()), unknown(UnknownReason::InvalidManifest));
    }
    let mut i = item();
    i["AppName"] = json!("fixtureapp");
    assert_eq!(run(&i, &folder()), EpicMatch::OtherProduct);
}
#[test]
fn strict_json_and_byte_boundaries() {
    let f = folder();
    let original = item().to_string();
    for s in [
        "{}",
        "[]",
        "null",
        r#"["x:/Synthetic Games/FIXTURE",false,"synthetic","item-42","FixtureApp"]"#,
        &format!("{original} []"),
        &original.replacen('{', r#"{"AppName":"FixtureApp","#, 1),
    ] {
        assert_eq!(
            epic_item(s.as_bytes(), &ID, &f),
            unknown(UnknownReason::InvalidManifest)
        );
    }
    let mut b = original.into_bytes();
    b.resize(MAX_MANIFEST_BYTES, b' ');
    assert!(matches!(
        epic_item(&b, &ID, &f),
        EpicMatch::Assessment(Discovery::LegacyCandidate { .. })
    ));
    b.push(b' ');
    assert_eq!(epic_item(&b, &ID, &f), unknown(UnknownReason::SizeLimit));
    let mut i = item();
    i.as_object_mut().unwrap().remove("bIsIncompleteInstall");
    assert_eq!(run(&i, &f), unknown(UnknownReason::InvalidManifest));
    i["bIsIncompleteInstall"] = json!("false");
    assert_eq!(run(&i, &f), unknown(UnknownReason::InvalidManifest));
    i["bIsIncompleteInstall"] = json!(true);
    assert_eq!(run(&i, &f), unknown(UnknownReason::IncompleteInstall));
}
#[test]
fn folder_must_match_exactly_and_ambiguous_names_fail_closed() {
    let mut i = item();
    i["InstallLocation"] = json!(r"X:\Synthetic Games\Fixture2");
    assert_eq!(run(&i, &folder()), unknown(UnknownReason::FolderMismatch));
    for p in [
        "",
        r"X:\",
        r"X:relative",
        r"\\server\g",
        r"\\?\X:\thing",
        r"X:\g\..",
        r"X:\g\.\bin",
        r"X:\g\\bin",
        r"X:\g\CON.txt",
        r"X:\g\a:stream",
        r"X:\g\file. ",
        r"X:\g\COM¹.txt",
        r"X:\g\SHORT~1",
        r"X:\g//",
        "X:/a\0b",
        &format!("X:/{}", "d/".repeat(65)),
    ] {
        let f = SelectedFolder {
            location: p,
            ..folder()
        };
        i["InstallLocation"] = json!(p);
        assert_eq!(
            selected_folder(&f),
            Discovery::Unknown(UnknownReason::InvalidLocation),
            "{p:?}"
        );
        assert_eq!(run(&i, &f), unknown(UnknownReason::InvalidLocation));
    }
}
#[test]
fn unicode_path_does_not_get_lossy_or_appear_in_results() {
    let path = r"Y:\Синтетика\目录";
    let f = SelectedFolder {
        location: path,
        ..folder()
    };
    let mut i = item();
    i["InstallLocation"] = json!(path);
    let response = run(&i, &f);
    assert!(matches!(
        response,
        EpicMatch::Assessment(Discovery::LegacyCandidate { .. })
    ));
    assert!(!format!("{response:?}").contains(path));
    i["InstallLocation"] = json!(r"Y:\Синтетика\别处");
    assert_eq!(run(&i, &f), unknown(UnknownReason::FolderMismatch));
}
