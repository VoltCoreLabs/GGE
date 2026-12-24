fn main() {
    println!("cargo:rerun-if-changed=resources/manager.rc");
    println!("cargo:rerun-if-changed=resources/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").expect("Cargo version");
    let parts: Vec<_> = version
        .split('.')
        .map(|s| s.parse::<u16>().expect("numeric Windows version"))
        .collect();
    assert_eq!(
        parts.len(),
        3,
        "Manager PE version must be numeric major.minor.patch"
    );
    let numeric = format!(
        "GGE_NUMERIC_VERSION={},{},{},0",
        parts[0], parts[1], parts[2]
    );
    let string = format!(r#"GGE_STRING_VERSION="{}.0""#, version);
    embed_resource::compile(
        "resources/manager.rc",
        embed_resource::ParamsMacrosAndIncludeDirs(
            [numeric.as_str(), string.as_str()],
            ["resources"],
        ),
    )
    .manifest_required()
    .expect("Manager version and icon resource compilation");
}
