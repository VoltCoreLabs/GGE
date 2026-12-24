use gge_core::compatibility::{Edition, GameBuild, Storefront};
use gge_installer::discovery::{
    Discovery, MAX_MANIFEST_BYTES, SelectedFolder, SteamMatch, UnknownReason, steam_appmanifest,
};

const ID: u32 = 4_242_424_242; // Synthetic caller-provided identity, not a shipped product ID.
const B: GameBuild = GameBuild([9, 8, 7, 6]);
const LIBRARY: &str = r"X:\Selected Library";
const LOCATION: &str = r"x:/selected library/STEAMAPPS/common/fixture/";

fn folder() -> SelectedFolder<'static> {
    SelectedFolder {
        location: LOCATION,
        edition: Edition::Legacy,
        build: Some(B),
    }
}

fn candidate() -> SteamMatch {
    SteamMatch::Assessment(Discovery::LegacyCandidate {
        build: B,
        storefront: Some(Storefront::Steam),
    })
}

fn unknown(why: UnknownReason) -> SteamMatch {
    SteamMatch::Assessment(Discovery::Unknown(why))
}

fn quote(text: &str) -> String {
    let mut escaped = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

fn manifest(id: &str, flags: &str, dir: &str, extra: &str) -> String {
    format!(
        r#""AppState" {{
        "appid" {}
        "StateFlags" {}
        "installdir" {}
        {}
        }}"#,
        quote(id),
        quote(flags),
        quote(dir),
        extra
    )
}

fn fixture(extra: &str) -> String {
    manifest(&ID.to_string(), "4", "Fixture", extra)
}

fn run(text: &str) -> SteamMatch {
    steam_appmanifest(text.as_bytes(), ID, LIBRARY, &folder())
}

#[test]
fn supplied_manifest_attributes_only_the_independently_observed_folder() {
    let normal = fixture(
        r#"
        // comment between tokens, with " and }
        "name" "An unrelated display name: // text"
        "LauncherPath" "X:\\Synthetic\\steam.exe"
        "LaunchOptions" "escaped \"quoted\" text"
        "InstalledDepots" { "123" { "manifest" "999" "appid" "42" } }
        "#,
    );
    assert_eq!(run(&normal), candidate());
    let reordered = format!(
        "\u{feff}// comment\r\n\"appstate\" {{ \"INSTALLDIR\" \"Fixture\" \"STATEFLAGS\" \"4\" \"APPID\" \"{ID}\" }} // end"
    );
    assert_eq!(run(&reordered), candidate());

    for (edition, build, expected) in [
        (Edition::Enhanced, Some(B), Discovery::EnhancedUnsupported),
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
        let selected = SelectedFolder {
            edition,
            build,
            ..folder()
        };
        assert_eq!(
            steam_appmanifest(normal.as_bytes(), ID, LIBRARY, &selected),
            SteamMatch::Assessment(expected)
        );
    }
}

#[test]
fn product_identity_and_install_state_are_not_inferred() {
    let different = manifest("421", "4", "Fixture", r#""name" "GTA V Legacy""#);
    assert_eq!(run(&different), SteamMatch::OtherProduct);
    assert_eq!(
        steam_appmanifest(fixture("").as_bytes(), 0, LIBRARY, &folder()),
        unknown(UnknownReason::InvalidManifest)
    );
    for id in ["0", "", "03", "+4", "-4", "4.0", " 4", "4294967296", "９"] {
        assert_eq!(
            run(&manifest(id, "4", "Fixture", "")),
            unknown(UnknownReason::InvalidManifest),
            "{id:?}"
        );
    }
    for state in ["0", "1", "2", "5", "6", "1026", "4294967295"] {
        assert_eq!(
            run(&manifest(&ID.to_string(), state, "Fixture", "")),
            unknown(UnknownReason::IncompleteInstall),
            "{state:?}"
        );
    }
    for state in ["", "04", "+4", "4.0", "4 ", "4294967296", "４"] {
        assert_eq!(
            run(&manifest(&ID.to_string(), state, "Fixture", "")),
            unknown(UnknownReason::InvalidManifest),
            "{state:?}"
        );
    }
}

#[test]
fn one_root_no_ambiguous_fields_no_external_semantics() {
    let good = fixture("");
    let invalid = [
        String::new(),
        String::from(r#"AppState { "appid" "42" }"#),
        String::from(r#""NotAppState" {}"#),
        String::from(r#""AppState" "value""#),
        String::from(r#""AppState" {}"#),
        format!("{good} \"AppState\" {{}}"),
        format!("{good} trailing"),
        good.trim_end_matches('}').to_owned(),
        format!(r#"#include "arbitrary.acf" {good}"#),
        format!(r#"#base "arbitrary.acf" {good}"#),
        fixture(r##""#include" "arbitrary.acf""##),
        fixture(r##""unknown" { "#base" "arbitrary.acf" }"##),
        fixture(r#""unknown" "value" [$WIN32]"#),
        fixture(r#""unknown" "value" "[$WIN32]" "x""#),
        fixture(r#""unknown" { "x" }"#),
        fixture(r#""unknown" { "x" "y" "#),
        fixture(r#""unknown" "bad\q""#),
        fixture(r#""unknown" "unterminated"#),
        fixture("\"unknown\" \"raw\nnewline\""),
        fixture(r#""AppId" "4""#),
        fixture(r#""stateFLAGS" "4""#),
        fixture(r#""INSTALLDIR" {}"#),
        fixture(r#""appid" {}"#),
        fixture(r#""appid" "4242424242""#),
        format!(
            r#""AppState" {{ "InstalledDepots" {{ "appid" "{ID}" }} "StateFlags" "4" "installdir" "Fixture" }}"#
        ),
        format!(
            r#""AppState" {{ "appid" "{ID}" "unknown" {{ "StateFlags" "4" }} "installdir" "Fixture" }}"#
        ),
        format!(
            r#""AppState" {{ "appid" "{ID}" "StateFlags" "4" "unknown" {{ "installdir" "Fixture" }} }}"#
        ),
        format!(
            r#""AppState" {{ "appid" {{ "appid" "{ID}" }} "StateFlags" "4" "installdir" "Fixture" }}"#
        ),
    ];
    for input in invalid {
        assert_eq!(
            run(&input),
            unknown(UnknownReason::InvalidManifest),
            "{input:?}"
        );
    }
    for bytes in [
        b"\xff".as_slice(),
        b"\xfe\xff",
        b"// comment\0",
        b"\"AppState\"\0 {}",
    ] {
        assert_eq!(
            steam_appmanifest(bytes, ID, LIBRARY, &folder()),
            unknown(UnknownReason::InvalidManifest)
        );
    }
}

#[test]
fn lexical_path_checks_are_conservative_and_no_result_reveals_paths() {
    for name in [
        "",
        ".",
        "..",
        "../Fixture",
        "nested/Fixture",
        r"nested\Fixture",
        r"X:\Fixture",
        r"\\server\Fixture",
        "Fixture:stream",
        "Fixture.",
        "Fixture ",
        "CON.txt",
        "COM¹",
        "SHORT~1",
        "bad<name",
        "bad\"name",
        "bad\nname",
        "bad\tname",
        &"x".repeat(256),
    ] {
        assert_eq!(
            run(&manifest(&ID.to_string(), "4", name, "")),
            unknown(UnknownReason::InvalidLocation),
            "{name:?}"
        );
    }
    assert_eq!(
        run(&manifest(&ID.to_string(), "4", "bad\0name", "")),
        unknown(UnknownReason::InvalidManifest)
    );
    let longest_name = "x".repeat(255);
    let longest_path = format!(r"{LIBRARY}\steamapps\common\{longest_name}");
    assert_eq!(
        steam_appmanifest(
            manifest(&ID.to_string(), "4", &longest_name, "").as_bytes(),
            ID,
            LIBRARY,
            &SelectedFolder {
                location: &longest_path,
                ..folder()
            }
        ),
        candidate()
    );
    let valid = fixture("");
    for library in [
        "",
        "X:",
        "X:relative",
        "/root",
        r"\\server\share",
        r"\\?\X:\library",
        r"X:\g\..",
        r"X:\g\.\nested",
        r"X:\g\\nested",
        r"X:\g\a:stream",
        r"X:\g\LPT9.ext",
        "X:/bad\0name",
        r"X:\g\SHORT~1",
    ] {
        assert_eq!(
            steam_appmanifest(valid.as_bytes(), ID, library, &folder()),
            unknown(UnknownReason::InvalidLocation),
            "{library:?}"
        );
    }
    for location in [
        "X:/Selected Library/steamapps/common/Fixture-other",
        "Y:/Selected Library/steamapps/common/Fixture",
        "X:/Other Library/steamapps/common/Fixture",
    ] {
        assert_eq!(
            steam_appmanifest(
                valid.as_bytes(),
                ID,
                LIBRARY,
                &SelectedFolder {
                    location,
                    ..folder()
                }
            ),
            unknown(UnknownReason::FolderMismatch)
        );
    }
    assert_eq!(
        steam_appmanifest(
            valid.as_bytes(),
            ID,
            LIBRARY,
            &SelectedFolder {
                location: "X:/a/../Fixture",
                ..folder()
            }
        ),
        unknown(UnknownReason::InvalidLocation)
    );
    assert_eq!(
        steam_appmanifest(
            valid.as_bytes(),
            ID,
            r"X:\",
            &SelectedFolder {
                location: r"x:\SteamApps\Common\Fixture",
                ..folder()
            }
        ),
        candidate()
    );
    let unique_library = r"X:\Синтетика";
    let path = r"x:\Синтетика\steamapps\common\目录";
    let selected = SelectedFolder {
        location: path,
        ..folder()
    };
    let result = steam_appmanifest(
        manifest(&ID.to_string(), "4", "目录", "").as_bytes(),
        ID,
        unique_library,
        &selected,
    );
    assert_eq!(result, candidate());
    assert!(!format!("{result:?}").contains("Синтетика"));
    assert!(!format!("{result:?}").contains("目录"));
    assert_eq!(
        steam_appmanifest(
            manifest(&ID.to_string(), "4", "別处", "").as_bytes(),
            ID,
            unique_library,
            &selected,
        ),
        unknown(UnknownReason::FolderMismatch)
    );
}

#[test]
fn byte_token_and_nesting_limits_have_exact_valid_and_rejected_boundaries() {
    let mut bytes = fixture("").into_bytes();
    bytes.resize(MAX_MANIFEST_BYTES, b' ');
    assert_eq!(
        steam_appmanifest(&bytes, ID, LIBRARY, &folder()),
        candidate()
    );
    bytes.push(b' ');
    assert_eq!(
        steam_appmanifest(&bytes, ID, LIBRARY, &folder()),
        unknown(UnknownReason::SizeLimit)
    );
    for (size, expected) in [
        (4096, candidate()),
        (4097, unknown(UnknownReason::SizeLimit)),
    ] {
        let extra = format!("\"ignored\" \"{}\"", "x".repeat(size));
        assert_eq!(run(&fixture(&extra)), expected);
    }
    let extra = format!("\"ignored\" \"{}\"", "é".repeat(2048));
    assert_eq!(run(&fixture(&extra)), candidate());
    let extra = format!("\"ignored\" \"{}\"", "é".repeat(2049));
    assert_eq!(run(&fixture(&extra)), unknown(UnknownReason::SizeLimit));

    // Nine tokens in the minimal document, three for one empty child, and two
    // per ignored scalar: 9 + 3 + 2*2042 = 4096.
    let extra = format!("\"empty\" {{}} {}", r#""ignored" "v" "#.repeat(2042));
    assert_eq!(run(&fixture(&extra)), candidate());
    assert_eq!(
        run(&fixture(&format!("{extra} \"ignored\" \"v\""))),
        unknown(UnknownReason::SizeLimit)
    );

    for (count, expected) in [(15, candidate()), (16, unknown(UnknownReason::SizeLimit))] {
        let extra = format!("{}{}", "\"nested\" { ".repeat(count), "}".repeat(count));
        assert_eq!(run(&fixture(&extra)), expected);
    }
}
