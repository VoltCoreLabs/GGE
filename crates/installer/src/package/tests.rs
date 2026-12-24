use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::io::Cursor;

fn manifest_with(paths: &[&str]) -> WireManifest {
    WireManifest {
        schema_version: SCHEMA_VERSION,
        kind: MANIFEST_KIND.into(),
        key_id: fixture::key_id(),
        release_version: "1.2.3".into(),
        assets: paths
            .iter()
            .map(|path| WireAsset {
                path: (*path).into(),
                bytes: 3,
                sha256: fixture::hex(&sha256(b"abc")),
            })
            .collect(),
    }
}

fn encode(wire: &WireManifest) -> Vec<u8> {
    serde_json::to_vec(wire).unwrap()
}

fn signed_error(wire: &WireManifest, error: PackageError) {
    let raw = encode(wire);
    assert_eq!(
        fixture::verify_manifest(&raw, &fixture::sign(&raw)).err(),
        Some(error)
    );
}

fn inventory(files: &[(&str, &[u8])]) -> Vec<(String, Cursor<Vec<u8>>)> {
    let (raw, signature) = fixture::signed_manifest(files);
    let mut result = vec![
        (MANIFEST_FILE.into(), Cursor::new(raw)),
        (SIGNATURE_FILE.into(), Cursor::new(signature.to_vec())),
    ];
    result.extend(
        files
            .iter()
            .map(|(name, bytes)| ((*name).into(), Cursor::new(bytes.to_vec()))),
    );
    result
}

fn verify(files: &mut [(String, Cursor<Vec<u8>>)]) -> Result<VerifiedPackage, PackageError> {
    verify_inventory(files, &[fixture::public_key()])
}

#[test]
fn actual_strict_ed25519_verifies_exact_canonical_manifest_only_test_trust() {
    let files: [(&str, &[u8]); 2] = [("gge/Shaders/a.dxbc", b"abc"), ("gge/bin/readme.txt", b"")];
    let (raw, signature) = fixture::signed_manifest(&files);
    let manifest = fixture::verify_manifest(&raw, &signature).unwrap();
    assert_eq!(manifest.release_version(), "1.2.3");
    assert_eq!(manifest.key_id(), fixture::key_id());
    assert_eq!(manifest.manifest_digest(), sha256(&raw));
    assert_eq!(manifest.total_bytes(), 3);
    assert_eq!(manifest.assets().len(), 2);
    // Canonical folded ordering rather than order supplied by filesystem or caller.
    assert_eq!(manifest.assets()[0].path(), "gge/bin/readme.txt");
    assert_eq!(manifest.assets()[0].size(), 0);
    assert_eq!(manifest.assets()[1].path(), "gge/Shaders/a.dxbc");
    assert_eq!(manifest.assets()[1].size(), 3);
    assert_eq!(
        fixture::hex(&manifest.assets()[1].digest()),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        verify_release_manifest(&raw, &signature).err(),
        Some(PackageError::NoTrustedKey),
        "production must not trust the development fixture key"
    );

    let tampered = String::from_utf8(raw.clone())
        .unwrap()
        .replace("1.2.3", "1.2.4")
        .into_bytes();
    assert_eq!(
        fixture::verify_manifest(&tampered, &signature).err(),
        Some(PackageError::InvalidSignature)
    );
    let mut changed = signature;
    changed[63] ^= 0x80;
    assert_eq!(
        fixture::verify_manifest(&raw, &changed).err(),
        Some(PackageError::InvalidSignature)
    );
    assert_eq!(
        fixture::verify_manifest(&raw, &[0; 64]).err(),
        Some(PackageError::InvalidSignature)
    );
    for length in [0, 63, 65, 128] {
        assert_eq!(
            fixture::verify_manifest(&raw, &vec![0; length]).err(),
            Some(PackageError::InvalidSignature)
        );
    }
}

#[test]
fn replaced_untrusted_embedded_or_weak_key_cannot_supply_trust() {
    let mut wire = manifest_with(&["gge/mod.dll"]);
    let raw = encode(&wire);
    let other = SigningKey::from_bytes(&[0x59; 32]);
    let other_public = other.verifying_key().to_bytes();
    let wrong_signature: Signature = other.sign(&raw);
    assert_eq!(
        fixture::verify_manifest(&raw, &wrong_signature.to_bytes()).err(),
        Some(PackageError::InvalidSignature)
    );

    wire.key_id = fixture::hex(&sha256(&other_public));
    let raw = encode(&wire);
    let attacker_signature: Signature = other.sign(&raw);
    assert_eq!(
        fixture::verify_manifest(&raw, &attacker_signature.to_bytes()).err(),
        Some(PackageError::UntrustedKey)
    );
    assert_eq!(
        verify_release_manifest(&raw, &attacker_signature.to_bytes()).err(),
        Some(PackageError::NoTrustedKey)
    );

    let raw = encode(&manifest_with(&["gge/mod.dll"]));
    let signature = fixture::sign(&raw);
    assert_eq!(
        verify_manifest_with(&raw, &signature, &[other_public]).err(),
        Some(PackageError::UntrustedKey)
    );
    let fixture_public = fixture::public_key();
    assert_eq!(
        verify_manifest_with(&raw, &signature, &[fixture_public, fixture_public]).err(),
        Some(PackageError::UntrustedKey)
    );

    let embedded_key = String::from_utf8(raw).unwrap().replacen(
        "\"assets\":",
        &format!(
            "\"public_key\":\"{}\",\"assets\":",
            fixture::hex(&other_public)
        ),
        1,
    );
    let signature = fixture::sign(embedded_key.as_bytes());
    assert_eq!(
        fixture::verify_manifest(embedded_key.as_bytes(), &signature).err(),
        Some(PackageError::InvalidManifest)
    );

    // The compressed Ed25519 identity (low-order public key) must be rejected even
    // if a mistaken test trust catalog included it. No weak-key signature bypass.
    let mut weak = [0; 32];
    weak[0] = 1;
    let mut wire = manifest_with(&["gge/mod.dll"]);
    wire.key_id = fixture::hex(&sha256(&weak));
    assert_eq!(
        verify_manifest_with(&encode(&wire), &[0; 64], &[weak]).err(),
        Some(PackageError::UntrustedKey)
    );
}

#[test]
fn schema_requires_exact_canonical_bytes_and_closed_objects() {
    let raw = encode(&manifest_with(&["gge/mod.dll"]));
    let original = String::from_utf8(raw.clone()).unwrap();
    let verify_bad = |s: &str, err| {
        assert_eq!(
            fixture::verify_manifest(s.as_bytes(), &fixture::sign(s.as_bytes())).err(),
            Some(err),
            "{s}"
        );
    };
    verify_bad(&format!("{original}\n"), PackageError::NonCanonicalManifest);
    verify_bad(&format!(" {original}"), PackageError::InvalidManifest);
    verify_bad(
        &original.replace("\"bytes\":3", "\"bytes\": 3"),
        PackageError::NonCanonicalManifest,
    );
    verify_bad(
        &original.replace("gge/mod.dll", "gge\\u002fmod.dll"),
        PackageError::NonCanonicalManifest,
    );

    // Construct known noncanonical field permutations explicitly. A serde_json
    // Value roundtrip can preserve the original order when another workspace
    // crate enables preserve_order (e.g. the native desktop dependency graph).
    for reordered in [
        original.replacen(
            r#""schema_version":1,"kind":"gge.legacy.release""#,
            r#""kind":"gge.legacy.release","schema_version":1"#,
            1,
        ),
        original.replacen(
            r#""path":"gge/mod.dll","bytes":3"#,
            r#""bytes":3,"path":"gge/mod.dll""#,
            1,
        ),
    ] {
        assert_ne!(original, reordered);
        let same_manifest: WireManifest = serde_json::from_str(&reordered).unwrap();
        assert_eq!(encode(&same_manifest), raw);
        verify_bad(&reordered, PackageError::NonCanonicalManifest);
    }

    for bad in [
        original.replace(
            "\"schema_version\":1",
            "\"schema_version\":1,\"schema_version\":1",
        ),
        original.replace("\"kind\":", "\"unknown\":false,\"kind\":"),
        original.replace(
            "\"path\":\"gge/mod.dll\"",
            "\"path\":\"gge/mod.dll\",\"path\":\"gge/mod.dll\"",
        ),
        original.replace("\"bytes\":3", "\"bytes\":3,\"extra\":true"),
        original.replace("\"bytes\":3,", ""),
        original.replace("\"bytes\":3", "\"bytes\":\"3\""),
        original.replace("\"bytes\":3", "\"bytes\":-1"),
        original.replace("\"bytes\":3", "\"bytes\":3.5"),
        original.replace("\"bytes\":3", "\"bytes\":18446744073709551616"),
        original.replace("\"schema_version\":1", "\"schema_version\":\"1\""),
        original.replace("\"assets\":[", "\"assets\":{"),
        format!("{original}{{}}"),
        "[]".into(),
        "null".into(),
    ] {
        verify_bad(&bad, PackageError::InvalidManifest);
    }
    let positional = original.replace(
        &format!(
            "{{\"path\":\"gge/mod.dll\",\"bytes\":3,\"sha256\":\"{}\"}}",
            fixture::hex(&sha256(b"abc"))
        ),
        &format!("[\"gge/mod.dll\",3,\"{}\"]", fixture::hex(&sha256(b"abc"))),
    );
    assert_ne!(positional, original);
    // Serde may decode positional structs; the exact canonical form still refuses them.
    let err =
        fixture::verify_manifest(positional.as_bytes(), &fixture::sign(positional.as_bytes()))
            .err();
    assert!(matches!(
        err,
        Some(PackageError::InvalidManifest | PackageError::NonCanonicalManifest)
    ));
    let mut wire = manifest_with(&["gge/mod.dll"]);
    wire.schema_version = 2;
    signed_error(&wire, PackageError::UnsupportedVersion);
    wire.schema_version = SCHEMA_VERSION;
    wire.kind = "gge.enhanced.release".into();
    signed_error(&wire, PackageError::InvalidManifest);
    wire.kind = MANIFEST_KIND.into();
    for version in [
        "",
        "v1.2.3",
        "1.2",
        "1.2.3.4",
        "1.02.3",
        "1.2.3-dev",
        "1.2.3+r",
        "-1.2.3",
        "4294967296.1.1",
        "1.2.٣",
    ] {
        wire.release_version = version.into();
        signed_error(&wire, PackageError::InvalidReleaseVersion);
    }
}

// Independently authored malicious path spellings; no reliance on a filesystem's
// case-folding or normalization behavior for this pure signed-manifest gate.
#[test]
fn path_traversal_devices_aliases_case_and_prefix_collisions_fail() {
    for path in [
        "",
        "gge",
        "gge/",
        "GGＥ/a",
        "GGE/a",
        "/gge/a",
        "C:/gge/a",
        "C:gga",
        "\\\\server\\share\\gge\\a",
        "\\\\?\\C:\\gge\\a",
        "gge\\a.dll",
        "gge/../a",
        "gge/a/../../x",
        "gge/./a",
        "gge/.hidden",
        "gge//a",
        "gge/a/",
        "gge/a.",
        "gge/a ",
        "gge/a:b",
        "gge/a::$DATA",
        "gge/a~1.dll",
        "gge/con",
        "gge/PRN.dll",
        "gge/aux.x",
        "gge/NUL",
        "gge/COM0",
        "gge/com1.txt",
        "gge/LPT9.any",
        "gge/COM¹.txt",
        "gge/CONIN$",
        "gge/ñ",
        "gge/a\0b",
        "gge/a\nb",
        "gge/a?b",
        "gge/a*b",
        "gge/a|b",
    ] {
        signed_error(&manifest_with(&[path]), PackageError::InvalidPath);
    }
    for files in [
        ["gge/a", "gge/a"],
        ["gge/A", "gge/a"],
        ["gge/a", "gge/a/x"],
        ["gge/A", "gge/a/x"],
        ["gge/Dir/a", "gge/dir/b"],
    ] {
        signed_error(&manifest_with(&files), PackageError::NamespaceCollision);
    }
    signed_error(
        &manifest_with(&["gge/z", "gge/a"]),
        PackageError::NonCanonicalManifest,
    );
    let max_path = format!(
        "gge/{}/{}/{}",
        "a".repeat(80),
        "b".repeat(80),
        "c".repeat(74)
    );
    assert_eq!(max_path.len(), MAX_PATH_BYTES);
    let wire = manifest_with(&[&max_path]);
    let raw = encode(&wire);
    assert!(fixture::verify_manifest(&raw, &fixture::sign(&raw)).is_ok());
    signed_error(
        &manifest_with(&[&format!("{max_path}d")]),
        PackageError::InvalidPath,
    );
    signed_error(
        &manifest_with(&[&format!("gge/{}", "a".repeat(81))]),
        PackageError::InvalidPath,
    );
    let depth = format!("gge/{}", vec!["a"; 15].join("/"));
    let raw = encode(&manifest_with(&[&depth]));
    assert!(fixture::verify_manifest(&raw, &fixture::sign(&raw)).is_ok());
    signed_error(
        &manifest_with(&[&format!("{depth}/a")]),
        PackageError::InvalidPath,
    );
}

#[test]
fn manifest_asset_limits_lengths_sha256_and_overflow_are_bounded() {
    let mut wire = manifest_with(&["gge/a"]);
    for bad in [
        "",
        "aa",
        "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
        "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
    ] {
        wire.assets[0].sha256 = bad.into();
        signed_error(&wire, PackageError::InvalidDigest);
    }
    wire.assets[0].sha256 = fixture::hex(&sha256(b"abc"));
    for length in [MAX_ASSET_BYTES + 1, u64::MAX] {
        wire.assets[0].bytes = length;
        signed_error(&wire, PackageError::SizeLimit);
    }
    let mut wire = manifest_with(&["gge/a", "gge/b", "gge/c", "gge/d"]);
    for row in &mut wire.assets {
        row.bytes = MAX_ASSET_BYTES;
    }
    let raw = encode(&wire);
    let p = fixture::verify_manifest(&raw, &fixture::sign(&raw)).unwrap();
    assert_eq!(p.total_bytes(), MAX_PACKAGE_BYTES);
    wire.assets.push(WireAsset {
        path: "gge/e".into(),
        bytes: 1,
        sha256: fixture::hex(&sha256(b"x")),
    });
    signed_error(&wire, PackageError::SizeLimit);
    signed_error(&manifest_with(&[]), PackageError::InvalidManifest);
    let paths: Vec<_> = (0..=MAX_ASSETS)
        .map(|i| format!("gge/{i:03}.bin"))
        .collect();
    let refs: Vec<_> = paths.iter().map(String::as_str).collect();
    let raw = encode(&manifest_with(&refs[..MAX_ASSETS]));
    assert!(fixture::verify_manifest(&raw, &fixture::sign(&raw)).is_ok());
    signed_error(&manifest_with(&refs), PackageError::SizeLimit);
    assert_eq!(
        fixture::verify_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1], &[0; 64]).err(),
        Some(PackageError::SizeLimit)
    );
}

#[test]
fn actual_payload_streams_require_complete_exact_case_inventory_length_and_hash() {
    let large: Vec<_> = (0..HASH_BUFFER_BYTES + 17)
        .map(|i| (i % 251) as u8)
        .collect();
    let files: [(&str, &[u8]); 3] = [
        ("gge/nested/Large.bin", &large),
        ("gge/a", b"abc"),
        ("gge/empty", b""),
    ];
    let mut rows = inventory(&files);
    let package = verify(&mut rows).unwrap();
    assert_eq!(package.total_bytes(), large.len() as u64 + 3);
    assert_eq!(package.release_version(), "1.2.3");
    assert_eq!(package.assets()[0].path(), "gge/a");
    assert_eq!(package.assets()[1].path(), "gge/empty");
    assert_eq!(package.assets()[2].path(), "gge/nested/Large.bin");
    assert_eq!(package.assets()[2].digest(), sha256(&large));
    // The same exact physical streams under production's empty trust are refused.
    assert_eq!(
        verify_inventory(&mut inventory(&files), TRUSTED_RELEASE_KEYS).err(),
        Some(PackageError::NoTrustedKey)
    );

    let replace_payload = |path: &str, bytes: &[u8]| {
        let mut rows = inventory(&files);
        rows.iter_mut().find(|row| row.0 == path).unwrap().1 = Cursor::new(bytes.to_vec());
        rows
    };
    for bytes in [b"ab".as_slice(), b"abcd"] {
        assert_eq!(
            verify(&mut replace_payload("gge/a", bytes)).err(),
            Some(PackageError::PayloadLengthMismatch)
        );
    }
    assert_eq!(
        verify(&mut replace_payload("gge/a", b"axc")).err(),
        Some(PackageError::PayloadDigestMismatch)
    );
    assert_eq!(
        verify(&mut replace_payload("gge/empty", b"x")).err(),
        Some(PackageError::PayloadLengthMismatch)
    );

    let mut rows = inventory(&files);
    rows.retain(|row| row.0 != "gge/a");
    assert_eq!(
        verify(&mut rows).err(),
        Some(PackageError::PayloadInventoryMismatch)
    );
    let mut rows = inventory(&files);
    rows.push(("outside.bin".into(), Cursor::new(vec![1])));
    assert_eq!(
        verify(&mut rows).err(),
        Some(PackageError::PayloadInventoryMismatch)
    );
    let mut rows = inventory(&files);
    rows.iter_mut().find(|row| row.0 == "gge/a").unwrap().0 = "gge/A".into();
    assert_eq!(
        verify(&mut rows).err(),
        Some(PackageError::PayloadInventoryMismatch)
    );
    let mut rows = inventory(&files);
    rows.push(("gge/A".into(), Cursor::new(b"abc".to_vec())));
    assert_eq!(
        verify(&mut rows).err(),
        Some(PackageError::NamespaceCollision)
    );
    let mut rows = inventory(&files);
    rows.iter_mut()
        .find(|row| row.0 == SIGNATURE_FILE)
        .unwrap()
        .1 = Cursor::new(vec![0; 65]);
    assert_eq!(
        verify(&mut rows).err(),
        Some(PackageError::InvalidSignature)
    );
    let mut rows = inventory(&files);
    rows.retain(|row| row.0 != MANIFEST_FILE);
    assert_eq!(verify(&mut rows).err(), Some(PackageError::MissingMetadata));
}

#[test]
fn bounded_stream_read_stops_one_byte_after_declared_length() {
    struct Infinite {
        read: usize,
    }
    impl Read for Infinite {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            out.fill(0x55);
            self.read += out.len();
            Ok(out.len())
        }
    }
    let asset = Asset {
        path: "gge/a".into(),
        size: 17,
        digest: [0; 32],
    };
    let mut source = Infinite { read: 0 };
    assert_eq!(
        verify_asset(&mut source, &asset),
        Err(PackageError::PayloadLengthMismatch)
    );
    assert_eq!(source.read, 18);
    let mut source = Infinite { read: 0 };
    assert_eq!(
        read_bounded(&mut source, 64).err(),
        Some(PackageError::SizeLimit)
    );
    assert_eq!(source.read, 65);

    struct InterruptedOnce {
        failed: bool,
        inner: Cursor<Vec<u8>>,
    }
    impl Read for InterruptedOnce {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if !self.failed {
                self.failed = true;
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            self.inner.read(out)
        }
    }
    let mut reader = InterruptedOnce {
        failed: false,
        inner: Cursor::new(b"abc".to_vec()),
    };
    let asset = Asset {
        path: "gge/a".into(),
        size: 3,
        digest: sha256(b"abc"),
    };
    assert!(verify_asset(&mut reader, &asset).is_ok());
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    }
    assert_eq!(
        verify_asset(&mut Broken, &asset),
        Err(PackageError::SourceUnavailable)
    );
}

#[cfg(windows)]
#[test]
fn anchored_windows_package_checks_real_metadata_hashes_extra_empty_and_aliases() {
    use crate::native::{NativeRoot, tests::fixture_tempdir};
    use std::fs;
    // Core provides the actual long TEMP path for owned Windows fixtures only.
    let temp = fixture_tempdir();
    let path = temp.path();
    let files: [(&str, &[u8]); 2] = [("gge/bin/a.dll", b"abc"), ("gge/shaders/a.dxbc", b"shader")];
    let (manifest, signature) = fixture::signed_manifest(&files);
    fs::write(path.join(MANIFEST_FILE), &manifest).unwrap();
    fs::write(path.join(SIGNATURE_FILE), signature).unwrap();
    for (name, bytes) in files {
        let file = path.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }
    {
        let root = NativeRoot::open(path).unwrap();
        let package = fixture::verify_release(&root).unwrap();
        assert_eq!(package.total_bytes(), 9);
        assert_eq!(package.assets()[0].path(), "gge/bin/a.dll");
        assert_eq!(
            verify_release(&root).err(),
            Some(PackageError::NoTrustedKey)
        );
    }

    // Modify only this test-owned package, between independent read-only snapshots.
    fs::write(path.join("gge/bin/a.dll"), b"abd").unwrap();
    {
        let root = NativeRoot::open(path).unwrap();
        assert_eq!(
            fixture::verify_release(&root).err(),
            Some(PackageError::PayloadDigestMismatch)
        );
    }
    fs::write(path.join("gge/bin/a.dll"), b"abc").unwrap();
    fs::write(path.join("extra.bin"), b"unused").unwrap();
    {
        let root = NativeRoot::open(path).unwrap();
        assert_eq!(
            fixture::verify_release(&root).err(),
            Some(PackageError::PayloadInventoryMismatch)
        );
    }
    fs::remove_file(path.join("extra.bin")).unwrap();
    fs::create_dir(path.join("empty")).unwrap();
    {
        let root = NativeRoot::open(path).unwrap();
        assert_eq!(
            fixture::verify_release(&root).err(),
            Some(PackageError::SourceUnavailable)
        );
    }
    fs::remove_dir(path.join("empty")).unwrap();
    fs::hard_link(path.join("gge/bin/a.dll"), path.join("alias.bin")).unwrap();
    {
        let root = NativeRoot::open(path).unwrap();
        assert_eq!(
            fixture::verify_release(&root).err(),
            Some(PackageError::SourceUnavailable)
        );
    }
    fs::remove_file(path.join("alias.bin")).unwrap();

    let mut tampered = signature;
    tampered[0] ^= 1;
    fs::write(path.join(SIGNATURE_FILE), tampered).unwrap();
    {
        let root = NativeRoot::open(path).unwrap();
        assert_eq!(
            fixture::verify_release(&root).err(),
            Some(PackageError::InvalidSignature)
        );
    }
}

#[cfg(windows)]
#[test]
fn signed_windows_package_refuses_unmanifested_ntfs_named_data_streams() {
    use crate::native::{NativeRoot, tests::fixture_tempdir};
    use std::{ffi::OsString, fs, path::Path};

    let temp = fixture_tempdir();
    let path = temp.path();
    let asset = "gge/bin/signed.dll";
    let default_bytes = b"signed default stream";
    let (manifest, signature) = fixture::signed_manifest(&[(asset, default_bytes)]);
    fs::create_dir_all(path.join("gge/bin")).unwrap();
    fs::write(path.join(asset), default_bytes).unwrap();
    fs::write(path.join(MANIFEST_FILE), &manifest).unwrap();
    fs::write(path.join(SIGNATURE_FILE), signature).unwrap();

    let assert_default_bytes = || {
        assert_eq!(fs::read(path.join(asset)).unwrap(), default_bytes);
        assert_eq!(fs::read(path.join(MANIFEST_FILE)).unwrap(), manifest);
        assert_eq!(fs::read(path.join(SIGNATURE_FILE)).unwrap(), signature);
    };
    let assert_verified = || {
        let root = NativeRoot::open(path).unwrap();
        let package = fixture::verify_release(&root).unwrap();
        assert_eq!(package.assets().len(), 1);
        assert_eq!(package.assets()[0].path(), asset);
        assert_eq!(package.total_bytes(), default_bytes.len() as u64);
        assert_eq!(package.assets()[0].digest(), sha256(default_bytes));
    };
    let names = |dir: &Path| -> Vec<OsString> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let root_names = names(path);
    let asset_names = names(&path.join("gge/bin"));
    assert_verified();

    // Real NTFS ADS are not entries in a normal directory enumeration. Creating
    // them must not invalidate the *signed default bytes*: the package refusal
    // must come from the bounded native stream verification, not a bad signature
    // or a changed main-stream hash. Fixture mutations only, no CopyFile claims.
    // https://learn.microsoft.com/en-us/windows/win32/fileio/file-streams
    for target in [asset, MANIFEST_FILE, SIGNATURE_FILE] {
        let stream = path.join(format!("{target}:gge_fixture_hidden:$DATA"));
        let hidden = b"unsigned alternate data stream fixture";
        fs::write(&stream, hidden).unwrap();
        assert_default_bytes();
        assert_eq!(fs::read(&stream).unwrap(), hidden);
        assert_eq!(names(path), root_names);
        assert_eq!(names(&path.join("gge/bin")), asset_names);
        assert!(fixture::verify_manifest(&manifest, &signature).is_ok());

        {
            let root = NativeRoot::open(path).unwrap();
            assert_eq!(
                fixture::verify_release(&root).err(),
                Some(PackageError::SourceUnavailable),
                "package must refuse a real named stream on {target}"
            );
        }

        // Refusal must not repair, truncate, strip or otherwise change the file.
        assert_default_bytes();
        assert_eq!(fs::read(&stream).unwrap(), hidden);
        fs::remove_file(&stream).unwrap(); // only our test-owned named stream
        assert!(fs::read(&stream).is_err());
        assert_default_bytes();
        assert_verified();
    }
}

#[test]
fn staged_stream_hashes_actual_bytes_and_refuses_a_failed_writer() {
    let source = b"actual signed bytes";
    let asset = Asset {
        path: "gge/a".into(),
        size: source.len() as u64,
        digest: sha256(source),
    };
    let mut output = Vec::new();
    stream_asset(&mut Cursor::new(source), &asset, &mut output).unwrap();
    assert_eq!(output, source);
    let mut output = Vec::new();
    assert_eq!(
        stream_asset(&mut Cursor::new(b"short"), &asset, &mut output),
        Err(PackageError::PayloadLengthMismatch)
    );
    let mut output = Vec::new();
    let mut changed = source.to_vec();
    changed[0] ^= 1;
    assert_eq!(
        stream_asset(&mut Cursor::new(changed), &asset, &mut output),
        Err(PackageError::PayloadDigestMismatch)
    );
    struct BrokenWriter;
    impl Write for BrokenWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(
        stream_asset(&mut Cursor::new(source), &asset, &mut BrokenWriter),
        Err(PackageError::StageWrite)
    );
    let (raw, signature) = fixture::signed_manifest(&[("gge/a", source)]);
    let verified = fixture::verify_manifest(&raw, &signature).unwrap();
    assert_eq!(verified.raw_manifest(), raw);
    assert_eq!(verified.signature(), &signature);
    assert_eq!(verified.signature_digest(), sha256(&signature));
}

#[cfg(windows)]
#[test]
fn pinned_release_consumes_original_signed_files_once_and_finishes_only_complete() {
    use crate::native::{NativeRoot, tests::fixture_tempdir};
    use std::fs;
    let temp = fixture_tempdir();
    let root_path = temp.path();
    let files: [(&str, &[u8]); 2] = [("gge/a", b"asset one"), ("gge/bin/b", b"asset two")];
    let (raw, signature) = fixture::signed_manifest(&files);
    fs::write(root_path.join(MANIFEST_FILE), &raw).unwrap();
    fs::write(root_path.join(SIGNATURE_FILE), signature).unwrap();
    for (name, bytes) in files {
        let path = root_path.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let root = NativeRoot::open(root_path).unwrap();
    assert_eq!(
        open_pinned_release(&root).err(),
        Some(PackageError::NoTrustedKey)
    );
    let mut package = fixture::open_pinned_release(&root).unwrap();
    assert_eq!(package.manifest().raw_manifest(), raw);
    assert_eq!(package.manifest().signature(), &signature);
    let mut bytes = Vec::new();
    package.stage_asset("gge/a", &mut bytes).unwrap();
    assert_eq!(bytes, files[0].1);
    // Holding the original pinned handle means an ordinary source rewrite cannot
    // race staging. The transaction adapter separately owns/flushes private stage.
    assert!(fs::write(root_path.join("gge/a"), b"mutated").is_err());
    package.stage_asset("gge/bin/b", &mut io::sink()).unwrap();
    let verified = package.finish().unwrap();
    assert_eq!(verified.total_bytes(), 18);
    assert_eq!(verified.manifest().signature_digest(), sha256(&signature));

    let mut incomplete = fixture::open_pinned_release(&root).unwrap();
    incomplete.stage_asset("gge/a", &mut io::sink()).unwrap();
    assert_eq!(
        incomplete.finish().err(),
        Some(PackageError::PayloadInventoryMismatch)
    );

    let mut duplicate = fixture::open_pinned_release(&root).unwrap();
    duplicate.stage_asset("gge/a", &mut io::sink()).unwrap();
    assert_eq!(
        duplicate.stage_asset("gge/a", &mut io::sink()),
        Err(PackageError::PayloadInventoryMismatch)
    );
    assert_eq!(
        duplicate.stage_asset("gge/bin/b", &mut io::sink()),
        Err(PackageError::SourceChanged)
    );
    assert_eq!(
        duplicate.finish().err(),
        Some(PackageError::PayloadInventoryMismatch)
    );

    // The existing signed manifest is valid but the actual replacement payload
    // (after dropping original pins) differs. No stale VerifiedPackage grants a
    // second transfer: the fresh pinned source detects the actual byte mismatch.
    drop(root);
    fs::write(root_path.join("gge/a"), b"asset ONE").unwrap();
    let root = NativeRoot::open(root_path).unwrap();
    let mut fresh = fixture::open_pinned_release(&root).unwrap();
    assert_eq!(
        fresh.stage_asset("gge/a", &mut io::sink()),
        Err(PackageError::PayloadDigestMismatch)
    );
    assert_eq!(
        fresh.finish().err(),
        Some(PackageError::PayloadInventoryMismatch)
    );
}
