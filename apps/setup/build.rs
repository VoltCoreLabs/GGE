//! Release artifact binding, never downloading a dependency or embedding a placeholder.
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

const MAX_EXE: u64 = 512 * 1024 * 1024;
const MAX_COMBINED_PAYLOADS: usize = 384 * 1024 * 1024;
#[cfg(all(windows, feature = "bundle-legacy-release"))]
mod build_release;

struct LegacyPayload {
    bytes: Vec<u8>,
    digest: [u8; 32],
    version: String,
    manifest_sha256: String,
}
#[cfg(all(windows, feature = "bundle-legacy-release"))]
fn legacy_payload() -> LegacyPayload {
    let source = std::env::var_os("GGE_SETUP_RELEASE_ROOT")
        .expect("explicit absolute signed release package root");
    let path = Path::new(&source);
    let version =
        std::env::var("GGE_SETUP_RELEASE_VERSION").expect("explicit signed release version");
    let manifest_sha256 = std::env::var("GGE_SETUP_RELEASE_MANIFEST_SHA256")
        .expect("explicit signed release manifest SHA-256");
    let (bytes, digest) = build_release::prepare(path, &version, &manifest_sha256)
        .expect("production trusted signed Legacy release binding (currently unavailable)");
    // The pinned verifier checked exact native inventory and aliases before any
    // output. A subsequent source change must rerun, not silently reuse the build.
    println!("cargo:rerun-if-changed={}", path.display());
    LegacyPayload {
        bytes,
        digest,
        version,
        manifest_sha256,
    }
}
#[cfg(not(all(windows, feature = "bundle-legacy-release")))]
fn legacy_payload() -> LegacyPayload {
    panic!("a Legacy release package requires the explicit feature and genuine Windows build host");
}
fn pe_x64(bytes: &[u8]) -> bool {
    if bytes.get(..2) != Some(b"MZ") {
        return false;
    }
    let Some(offset) = bytes
        .get(60..64)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
    else {
        return false;
    };
    let i = offset as usize;
    let Some(pe) = bytes.get(i..i.saturating_add(26)) else {
        return false;
    };
    pe.get(..4) == Some(b"PE\0\0")
        && u16::from_le_bytes([pe[4], pe[5]]) == 0x8664
        && u16::from_le_bytes([pe[22], pe[23]]) & 0x2002 == 0x0002
        && u16::from_le_bytes([pe[24], pe[25]]) == 0x020b
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in bytes {
        write!(&mut out, "{b:02x}").expect("hex");
    }
    out
}
fn version_parts(version: &str) -> [u16; 3] {
    let mut parts = version.split('.');
    let result = std::array::from_fn(|_| {
        let component = parts.next().expect("three-part Cargo Windows version");
        assert!(
            !component.is_empty()
                && component.bytes().all(|b| b.is_ascii_digit())
                && (component.len() == 1 || !component.starts_with('0')),
            "canonical numeric Cargo Windows version"
        );
        component
            .parse::<u16>()
            .expect("bounded PE version component")
    });
    assert!(parts.next().is_none(), "three-part Cargo Windows version");
    result
}
#[cfg(windows)]
fn check_version(path: &Path, expected_version: &str) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut unused = 0;
    // SAFETY: retained NUL-terminated exact path of the pinned built artifact.
    let len = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), &mut unused) };
    assert!(
        (1..=256 * 1024).contains(&len),
        "Manager must have a bounded version resource"
    );
    let mut storage = vec![0u32; (len as usize).div_ceil(4)];
    // SAFETY: initialized aligned buffer and exact documented writable size.
    assert_ne!(
        unsafe { GetFileVersionInfoW(path.as_ptr(), 0, len, storage.as_mut_ptr().cast()) },
        0,
        "Manager version resource unreadable"
    );
    let base: Vec<u16> = "\\".encode_utf16().chain([0]).collect();
    let mut raw = std::ptr::null_mut();
    let mut n = 0u32;
    // SAFETY: valid version block and NUL sub-block; output pointer is only used after
    // checking that its fixed-size object lies inside our initialized block.
    assert_ne!(
        unsafe { VerQueryValueW(storage.as_ptr().cast(), base.as_ptr(), &mut raw, &mut n) },
        0
    );
    let offset = (raw as usize)
        .checked_sub(storage.as_ptr() as usize)
        .expect("fixed version pointer");
    assert_eq!(n as usize, size_of::<VS_FIXEDFILEINFO>());
    assert!(
        offset
            .checked_add(n as usize)
            .is_some_and(|end| end <= len as usize)
    );
    // SAFETY: checked complete fixed header in the aligned initialized block.
    let version = unsafe { raw.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let [major, minor, patch] = version_parts(expected_version);
    let expected = (
        u32::from(major) << 16 | u32::from(minor),
        u32::from(patch) << 16,
    );
    assert_eq!(version.dwSignature, 0xfeef04bd);
    assert_eq!((version.dwFileVersionMS, version.dwFileVersionLS), expected);
    assert_eq!(
        (version.dwProductVersionMS, version.dwProductVersionLS),
        expected
    );
    let text_version = format!("{expected_version}.0");
    for (field, expected) in [
        ("ProductName", "GGE Manager"),
        ("OriginalFilename", "gge-manager.exe"),
        ("FileVersion", text_version.as_str()),
        ("ProductVersion", text_version.as_str()),
    ] {
        let query: Vec<u16> = format!(r"\StringFileInfo\040904b0\{field}")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut ptr = std::ptr::null_mut();
        let mut count = 0u32;
        // SAFETY: retained NUL sub-block query into the bounded initialized resource.
        assert_ne!(
            unsafe {
                VerQueryValueW(
                    storage.as_ptr().cast(),
                    query.as_ptr(),
                    &mut ptr,
                    &mut count,
                )
            },
            0,
            "required Manager version text"
        );
        let offset = (ptr as usize)
            .checked_sub(storage.as_ptr() as usize)
            .expect("version string pointer");
        let count = count as usize;
        assert!(
            count > 0
                && count <= 256
                && offset.is_multiple_of(2)
                && offset
                    .checked_add(count * 2)
                    .is_some_and(|end| end <= len as usize)
        );
        // SAFETY: checked UTF-16 resource string lies inside owned initialized allocation.
        let units = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), count) };
        assert_eq!(units.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&units[..count - 1]).expect("version Unicode"),
            expected
        );
    }
}
#[cfg(not(windows))]
fn check_version(_: &Path, _: &str) {
    panic!("a distributable Manager bundle must be built and verified on a genuine Windows host");
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/setup.rc");
    println!("cargo:rerun-if-changed=resources/icon.ico");
    for key in [
        "GGE_SETUP_MANAGER_EXE",
        "GGE_SETUP_MANAGER_SHA256",
        "GGE_SETUP_MANAGER_VERSION",
        "GGE_SETUP_RELEASE_ROOT",
        "GGE_SETUP_RELEASE_VERSION",
        "GGE_SETUP_RELEASE_MANIFEST_SHA256",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let native_ui = std::env::var_os("CARGO_FEATURE_NATIVE_UI").is_some();
    let bundle = std::env::var_os("CARGO_FEATURE_BUNDLE_MANAGER").is_some();
    let legacy = std::env::var_os("CARGO_FEATURE_BUNDLE_LEGACY_RELEASE").is_some();
    let release_keys = [
        "GGE_SETUP_RELEASE_ROOT",
        "GGE_SETUP_RELEASE_VERSION",
        "GGE_SETUP_RELEASE_MANIFEST_SHA256",
    ];
    assert!(
        legacy
            || release_keys
                .iter()
                .all(|key| std::env::var_os(key).is_none()),
        "signed release input requires bundle-legacy-release; no implicit selection"
    );
    // Fail before generating either embedded payload. Production has no trusted
    // release key at present; a requested game flavor is never a Manager-only
    // fallback artifact.
    let release = if legacy {
        assert!(
            bundle,
            "legacy release flavor requires exact Manager bundle"
        );
        assert_eq!(
            std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
            Ok("windows")
        );
        assert_eq!(
            std::env::var("CARGO_CFG_TARGET_ARCH").as_deref(),
            Ok("x86_64")
        );
        Some(legacy_payload())
    } else {
        None
    };
    if native_ui && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let package_version = env!("CARGO_PKG_VERSION");
        let [major, minor, patch] = version_parts(package_version);
        let numeric = format!("GGE_NUMERIC_VERSION={major},{minor},{patch},0");
        let string = format!(r#"GGE_STRING_VERSION="{package_version}.0""#);
        // The exact pinned GPUI windows-manifest feature embeds RT_MANIFEST #1
        // with requestedExecutionLevel asInvoker and uiAccess=false. Do not add a
        // competing manifest resource; hosted packaging verifies the actual PE.
        embed_resource::compile(
            "resources/setup.rc",
            embed_resource::ParamsMacrosAndIncludeDirs(
                [numeric.as_str(), string.as_str()],
                ["resources"],
            ),
        )
        .manifest_required()
        .expect("Setup icon/version resource must compile");
    }
    if !bundle {
        assert!(
            !(native_ui && std::env::var("PROFILE").as_deref() == Ok("release")),
            "Release Setup requires bundle-manager and the real prebuilt Manager artifact"
        );
        return;
    }
    assert_eq!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows")
    );
    assert_eq!(
        std::env::var("CARGO_CFG_TARGET_ARCH").as_deref(),
        Ok("x86_64")
    );
    let source =
        std::env::var_os("GGE_SETUP_MANAGER_EXE").expect("build real gge-manager.exe before Setup");
    let path = Path::new(&source);
    assert!(
        path.is_absolute() && path.file_name().and_then(|n| n.to_str()) == Some("gge-manager.exe"),
        "exact absolute built Manager artifact path"
    );
    println!("cargo:rerun-if-changed={}", path.display());
    let expected =
        std::env::var("GGE_SETUP_MANAGER_SHA256").expect("independent built Manager SHA-256");
    let version = std::env::var("GGE_SETUP_MANAGER_VERSION").expect("built Manager version");
    assert_eq!(
        version,
        env!("CARGO_PKG_VERSION"),
        "Setup/Manager version mismatch"
    );
    assert!(
        expected.len() == 64
            && expected
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "canonical lowercase SHA-256"
    );
    let metadata = std::fs::symlink_metadata(path).expect("artifact metadata");
    assert!(
        metadata.is_file() && metadata.len() > 0 && metadata.len() <= MAX_EXE,
        "bounded ordinary executable required"
    );
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Hold the exact artifact with no write or delete sharing during version/hash validation.
        options.share_mode(1);
    }
    let mut pinned = options.open(path).expect("pin Manager artifact");
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(metadata.len() as usize)
        .expect("bounded embedded PE buffer");
    (&mut pinned)
        .take(MAX_EXE + 1)
        .read_to_end(&mut bytes)
        .expect("read Manager artifact");
    assert_eq!(bytes.len() as u64, metadata.len());
    assert!(pe_x64(&bytes), "Manager is not a Windows x64 executable PE");
    assert_eq!(
        hex(&Sha256::digest(&bytes)),
        expected,
        "Manager artifact hash mismatch"
    );
    check_version(path, &version);
    assert_eq!(
        pinned.metadata().expect("artifact still pinned").len(),
        metadata.len()
    );
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("build output"));
    if let Some(release) = &release {
        assert!(
            bytes
                .len()
                .checked_add(release.bytes.len())
                .is_some_and(|n| n <= MAX_COMBINED_PAYLOADS),
            "combined bounded payloads leave executable size reserve"
        );
    }
    std::fs::write(out.join("gge-manager.payload"), &bytes).expect("embedded Manager artifact");
    if let Some(release) = release {
        std::fs::write(out.join("gge-legacy.payload"), &release.bytes)
            .expect("embed verified exact Legacy release bytes");
        println!(
            "cargo:rustc-env=GGE_EMBEDDED_RELEASE_VERSION={}",
            release.version
        );
        println!(
            "cargo:rustc-env=GGE_EMBEDDED_RELEASE_MANIFEST_SHA256={}",
            release.manifest_sha256
        );
        println!(
            "cargo:rustc-env=GGE_EMBEDDED_RELEASE_ENVELOPE_SHA256={}",
            hex(&release.digest)
        );
    }
    println!("cargo:rustc-env=GGE_EMBEDDED_MANAGER_SHA256={expected}");
    println!("cargo:rustc-env=GGE_EMBEDDED_MANAGER_VERSION={version}");
}
