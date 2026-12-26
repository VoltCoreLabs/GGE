use super::*;
use crate::package::fixture;

fn verify_fixture(encoded: &[u8]) -> Result<VerifiedEmbedded<'_>, EmbeddedError> {
    verify_with(encoded, fixture::verify_manifest)
}

fn envelope(raw: &[u8], signature: &[u8], body: &[u8]) -> Vec<u8> {
    let mut encoded = MAGIC.to_vec();
    encoded.extend_from_slice(&ENVELOPE_VERSION.to_le_bytes());
    encoded.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    encoded.extend_from_slice(raw);
    encoded.extend_from_slice(signature);
    encoded.extend_from_slice(body);
    encoded
}

fn fixture_envelope(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (raw, signature) = fixture::signed_manifest(files);
    let manifest = fixture::verify_manifest(&raw, &signature).unwrap();
    let mut encoded = Vec::new();
    append_header(&mut encoded, &manifest).unwrap();
    for asset in manifest.assets() {
        let (_, data) = files
            .iter()
            .find(|(path, _)| *path == asset.path())
            .unwrap();
        encoded.extend_from_slice(data);
    }
    encoded
}

fn sample() -> Vec<u8> {
    fixture_envelope(&[
        ("gge/Z.bin", b"last"),
        ("gge/a.bin", b"first"),
        ("gge/empty.bin", b""),
    ])
}

fn digest_hex(digest: [u8; 32]) -> String {
    use std::fmt::Write;
    let mut output = String::new();
    for byte in digest {
        write!(&mut output, "{byte:02x}").unwrap();
    }
    output
}

fn manifest_with(rows: &[(&str, u64, [u8; 32])]) -> Vec<u8> {
    let assets = rows
        .iter()
        .map(|(path, size, digest)| {
            format!(
                r#"{{"path":"{path}","bytes":{size},"sha256":"{}"}}"#,
                digest_hex(*digest)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"schema_version":1,"kind":"gge.legacy.release","key_id":"{}","release_version":"1.2.3","assets":[{assets}]}}"#,
        fixture::key_id()
    )
    .into_bytes()
}

#[test]
fn exact_envelope_order_zero_length_and_original_signed_metadata() {
    let encoded = sample();
    let verified = verify_fixture(&encoded).unwrap();
    let (raw, signature) = fixture::signed_manifest(&[
        ("gge/Z.bin", b"last"),
        ("gge/a.bin", b"first"),
        ("gge/empty.bin", b""),
    ]);
    assert_eq!(encoded, envelope(&raw, &signature, b"firstlast"));
    assert_eq!(verified.manifest().raw_manifest(), raw);
    assert_eq!(verified.manifest().signature(), &signature);
    assert_eq!(verified.manifest().release_version(), "1.2.3");
    assert_eq!(verified.manifest().total_bytes(), 9);
    assert_eq!(verified.assets().len(), 3);
    let rows: Vec<_> = verified
        .assets()
        .map(|row| (row.asset().path(), row.bytes()))
        .collect();
    assert_eq!(
        rows,
        [
            ("gge/a.bin", b"first".as_slice()),
            ("gge/empty.bin", b"".as_slice()),
            ("gge/Z.bin", b"last".as_slice())
        ]
    );
    let last = verified.asset("gge/Z.bin").unwrap();
    assert!(std::ptr::eq(
        last.bytes().as_ptr(),
        encoded[encoded.len() - 4..].as_ptr()
    ));
    assert!(verified.asset("gge/z.bin").is_none());
    assert!(verified.asset("../Z.bin").is_none());
    assert!(verified.asset("gge/missing.bin").is_none());
    let all_empty = fixture_envelope(&[("gge/empty.bin", b"")]);
    let all_empty = verify_fixture(&all_empty).unwrap();
    assert_eq!(all_empty.manifest().total_bytes(), 0);
    assert!(all_empty.asset("gge/empty.bin").unwrap().bytes().is_empty());
}

#[test]
fn production_gate_refuses_even_exact_test_signed_embedded_package() {
    let valid = sample();
    assert!(verify_fixture(&valid).is_ok());
    assert_eq!(
        verify_embedded_release(&valid).err(),
        Some(EmbeddedError::Package(PackageError::NoTrustedKey))
    );
}

#[test]
fn bounded_header_version_lengths_and_every_truncation_refuse() {
    let valid = sample();
    let mut bad = valid.clone();
    bad[0] ^= 1;
    assert_eq!(
        verify_fixture(&bad).err(),
        Some(EmbeddedError::InvalidEnvelope)
    );
    bad = valid.clone();
    bad[8..10].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(
        verify_fixture(&bad).err(),
        Some(EmbeddedError::UnsupportedVersion)
    );
    bad = valid.clone();
    bad[10..14].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        verify_fixture(&bad).err(),
        Some(EmbeddedError::InvalidEnvelope)
    );
    for size in [package::MAX_MANIFEST_BYTES as u32 + 1, u32::MAX] {
        bad = valid.clone();
        bad[10..14].copy_from_slice(&size.to_le_bytes());
        assert_eq!(verify_fixture(&bad).err(), Some(EmbeddedError::SizeLimit));
    }
    // The exact maximum header/manifest bound reaches the existing manifest
    // verifier; it does not allocate from a malicious claimed body size.
    let max = envelope(&vec![b'x'; package::MAX_MANIFEST_BYTES], &[0; 64], b"");
    assert_eq!(
        verify_fixture(&max).err(),
        Some(EmbeddedError::Package(PackageError::InvalidManifest))
    );
    for length in 0..valid.len() {
        assert!(
            verify_fixture(&valid[..length]).is_err(),
            "prefix {length} accepted"
        );
    }
    bad = valid;
    bad.push(0);
    assert_eq!(
        verify_fixture(&bad).err(),
        Some(EmbeddedError::BodyLengthMismatch)
    );
}

#[test]
fn altered_signature_raw_manifest_and_same_length_payload_refuse() {
    let valid = sample();
    let raw_len = u32::from_le_bytes(valid[10..14].try_into().unwrap()) as usize;
    let signature_offset = HEADER_BYTES + raw_len;
    let mut wrong_signature = valid.clone();
    wrong_signature[signature_offset] ^= 1;
    assert_eq!(
        verify_fixture(&wrong_signature).err(),
        Some(EmbeddedError::Package(PackageError::InvalidSignature))
    );
    let mut wrong_manifest = valid.clone();
    // Change a canonical release version digit, preserving byte length and schema.
    let raw = &mut wrong_manifest[HEADER_BYTES..signature_offset];
    let needle = b"\"release_version\":\"1.2.3\"";
    let begin = raw.windows(needle.len()).position(|w| w == needle).unwrap();
    raw[begin + needle.len() - 2] = b'4';
    assert_eq!(
        verify_fixture(&wrong_manifest).err(),
        Some(EmbeddedError::Package(PackageError::InvalidSignature))
    );
    let mut wrong_body = valid.clone();
    let body = HEADER_BYTES + raw_len + package::SIGNATURE_BYTES;
    wrong_body[body] ^= 1;
    assert_eq!(
        verify_fixture(&wrong_body).err(),
        Some(EmbeddedError::BodyDigestMismatch)
    );
    wrong_body = valid;
    wrong_body[body..].copy_from_slice(b"lastfirst");
    assert_eq!(
        verify_fixture(&wrong_body).err(),
        Some(EmbeddedError::BodyDigestMismatch)
    );
}

#[test]
fn signed_alias_order_and_unbounded_declared_payload_refuse_before_allocation() {
    let digest: [u8; 32] = Sha256::digest(b"").into();
    let reversed = manifest_with(&[("gge/b.bin", 0, digest), ("gge/a.bin", 0, digest)]);
    let sig = fixture::sign(&reversed);
    assert_eq!(
        verify_fixture(&envelope(&reversed, &sig, b"")).err(),
        Some(EmbeddedError::Package(PackageError::NonCanonicalManifest))
    );
    let aliases = manifest_with(&[("gge/a.bin", 0, digest), ("gge/A.bin", 0, digest)]);
    let sig = fixture::sign(&aliases);
    assert_eq!(
        verify_fixture(&envelope(&aliases, &sig, b"")).err(),
        Some(EmbeddedError::Package(PackageError::NamespaceCollision))
    );
    let invalid = manifest_with(&[("gge/../x.bin", 0, digest)]);
    let sig = fixture::sign(&invalid);
    assert_eq!(
        verify_fixture(&envelope(&invalid, &sig, b"")).err(),
        Some(EmbeddedError::Package(PackageError::InvalidPath))
    );
    let exact = manifest_with(&[
        ("gge/a.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/b.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/c.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/d.bin", package::MAX_ASSET_BYTES, digest),
    ]);
    let sig = fixture::sign(&exact);
    let manifest = fixture::verify_manifest(&exact, &sig).unwrap();
    assert_eq!(manifest.total_bytes(), package::MAX_PACKAGE_BYTES);
    assert_eq!(
        total_encoded_bytes(&manifest).unwrap(),
        HEADER_BYTES + exact.len() + package::SIGNATURE_BYTES + package::MAX_PACKAGE_BYTES as usize
    );
    assert_eq!(
        verify_fixture(&envelope(&exact, &sig, b"")).err(),
        Some(EmbeddedError::BodyLengthMismatch)
    );
    let oversized = manifest_with(&[
        ("gge/a.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/b.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/c.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/d.bin", package::MAX_ASSET_BYTES, digest),
        ("gge/e.bin", 1, digest),
    ]);
    let sig = fixture::sign(&oversized);
    assert_eq!(
        verify_fixture(&envelope(&oversized, &sig, b"")).err(),
        Some(EmbeddedError::Package(PackageError::SizeLimit))
    );
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::native::{NativeRoot, tests::fixture_tempdir};
    use std::{collections::BTreeMap, fs, path::Path};

    const FILES: &[(&str, &[u8])] = &[
        ("gge/bin/a.bin", b"first"),
        ("gge/bin/b.bin", b""),
        ("gge/c.bin", b"last"),
    ];

    fn write_package(root: &Path) {
        fs::create_dir_all(root.join("gge/bin")).unwrap();
        let (raw, signature) = fixture::signed_manifest(FILES);
        fs::write(root.join(package::MANIFEST_FILE), raw).unwrap();
        fs::write(root.join(package::SIGNATURE_FILE), signature).unwrap();
        for (path, data) in FILES {
            fs::write(root.join(path), data).unwrap();
        }
    }

    fn snapshot(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
        fn visit(root: &Path, dir: &Path, result: &mut BTreeMap<String, Option<Vec<u8>>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                if entry.file_type().unwrap().is_dir() {
                    result.insert(name, None);
                    visit(root, &path, result);
                } else {
                    assert!(entry.file_type().unwrap().is_file());
                    result.insert(name, Some(fs::read(path).unwrap()));
                }
            }
        }
        let mut result = BTreeMap::new();
        visit(root, root, &mut result);
        result
    }

    #[test]
    fn actual_native_pinned_package_roundtrip_and_production_refusal_are_read_only() {
        let temp = fixture_tempdir();
        write_package(temp.path());
        let before = snapshot(temp.path());
        let source = NativeRoot::open(temp.path()).unwrap();
        assert_eq!(
            build_embedded_release(&source).err(),
            Some(EmbeddedError::Package(PackageError::NoTrustedKey))
        );
        let pinned = fixture::open_pinned_release(&source).unwrap();
        let digest = digest_hex(pinned.manifest().manifest_digest());
        let bound = ExpectedRelease::parse("1.2.3", &digest).unwrap();
        assert_eq!(
            build_bound_embedded_release(&source, bound).err(),
            Some(EmbeddedError::Package(PackageError::NoTrustedKey))
        );
        let wrong = ExpectedRelease::parse("1.2.4", &digest).unwrap();
        assert_eq!(
            assemble_bound_pinned(pinned, wrong, MAX_EMBEDDED_BYTES).err(),
            Some(EmbeddedError::ReleaseBindingMismatch)
        );
        let exact_envelope_len = fixture_envelope(FILES).len();
        let capped = fixture::open_pinned_release(&source).unwrap();
        assert_eq!(
            assemble_bound_pinned(capped, bound, exact_envelope_len - 1).err(),
            Some(EmbeddedError::SizeLimit)
        );
        assert_eq!(snapshot(temp.path()), before);
        let first = assemble_bound_pinned(
            fixture::open_pinned_release(&source).unwrap(),
            bound,
            exact_envelope_len,
        )
        .unwrap();
        assert!(verify_bound_with(&first, bound, fixture::verify_manifest).is_ok());

        let second = assemble_pinned(fixture::open_pinned_release(&source).unwrap()).unwrap();
        assert_eq!(first, second);
        assert_eq!(first, fixture_envelope(FILES));
        let verified = verify_fixture(&first).unwrap();
        for (path, data) in FILES {
            assert_eq!(verified.asset(path).unwrap().bytes(), *data);
        }
        assert_eq!(snapshot(temp.path()), before);
        assert_eq!(
            verify_embedded_release(&first).err(),
            Some(EmbeddedError::Package(PackageError::NoTrustedKey))
        );
    }

    #[test]
    fn actual_native_extra_drift_edited_bytes_and_ads_are_refused_without_writes() {
        let temp = fixture_tempdir();
        write_package(temp.path());
        let source = NativeRoot::open(temp.path()).unwrap();
        let pinned = fixture::open_pinned_release(&source).unwrap();
        let extra = temp.path().join("gge/bin/extra.bin");
        fs::write(&extra, b"unlisted").unwrap();
        let with_extra = snapshot(temp.path());
        assert_eq!(
            assemble_pinned(pinned).err(),
            Some(EmbeddedError::Package(PackageError::SourceChanged))
        );
        assert_eq!(snapshot(temp.path()), with_extra);
        assert!(fixture::open_pinned_release(&source).is_err());
        fs::remove_file(extra).unwrap();
        let asset = temp.path().join("gge/bin/a.bin");
        fs::write(&asset, b"alter").unwrap();
        let edited = snapshot(temp.path());
        assert_eq!(
            assemble_pinned(fixture::open_pinned_release(&source).unwrap()).err(),
            Some(EmbeddedError::Package(PackageError::PayloadDigestMismatch))
        );
        assert_eq!(snapshot(temp.path()), edited);
        fs::write(&asset, b"first").unwrap();
        let original = snapshot(temp.path());
        let mut ads = asset.into_os_string();
        ads.push(":foreign-stream");
        let ads = std::path::PathBuf::from(ads);
        fs::write(&ads, b"unsigned").unwrap();
        assert!(fixture::open_pinned_release(&source).is_err());
        assert_eq!(fs::read(&ads).unwrap(), b"unsigned");
        assert_eq!(snapshot(temp.path()), original);
        drop(source);
        fs::remove_file(ads).unwrap();
        assert_eq!(snapshot(temp.path()), original);
    }

    #[test]
    fn actual_native_named_stream_after_pin_is_rechecked_or_sharing_refuses() {
        use std::io::{ErrorKind, Write};
        let temp = fixture_tempdir();
        write_package(temp.path());
        let original = snapshot(temp.path());
        for (relative, kind) in [("gge/bin/a.bin", "file"), ("gge/bin", "directory")] {
            let source = NativeRoot::open(temp.path()).unwrap();
            // Actual verified native source is open and every inventory handle
            // remains pinned when a new unsigned stream is attempted.
            let pinned = fixture::open_pinned_release(&source).unwrap();
            let mut ads = temp.path().join(relative).into_os_string();
            ads.push(":late-unsigned");
            let ads = std::path::PathBuf::from(ads);
            let unsigned = b"late stream bytes";
            match fs::write(&ads, unsigned) {
                Ok(()) => {
                    assert_eq!(fs::read(&ads).unwrap(), unsigned);
                    // The pinned read/hash/finish path must not issue an envelope
                    // from the formerly complete inventory after stream drift.
                    assert_eq!(
                        assemble_pinned(pinned).err(),
                        Some(EmbeddedError::Package(PackageError::SourceChanged))
                    );
                    let _ = writeln!(
                        std::io::stderr(),
                        "P03.3 late ADS kind={kind}: post-pin mutation refused by builder"
                    );
                }
                Err(error) => {
                    // A native sharing/access refusal is equally safe, but prove
                    // stream creation works once the exact original pins drop;
                    // do not pass merely because named streams are unsupported.
                    assert!(
                        matches!(error.raw_os_error(), Some(5 | 32 | 33)),
                        "unexpected late ADS error: {error}"
                    );
                    drop(pinned);
                    assert_eq!(fs::read(&ads).unwrap_err().kind(), ErrorKind::NotFound);
                    assert_eq!(snapshot(temp.path()), original);
                    fs::write(&ads, unsigned).unwrap();
                    let _ = writeln!(
                        std::io::stderr(),
                        "P03.3 late ADS kind={kind}: native sharing/access refused while pinned (Win32 {:?}), post-pin creation proved",
                        error.raw_os_error()
                    );
                }
            }
            // A fresh verifier refuses the now-present unsigned stream in either
            // witnessed branch. Never remove/overwrite the observed foreign bytes.
            assert!(fixture::open_pinned_release(&source).is_err());
            assert_eq!(fs::read(&ads).unwrap(), unsigned);
            assert_eq!(snapshot(temp.path()), original);
            drop(source);
            // Remove only this test's known sentinel from its isolated fixture,
            // after all protection/preservation assertions and pins are done.
            fs::remove_file(ads).unwrap();
            assert_eq!(snapshot(temp.path()), original);
        }
    }
}

#[test]
fn explicit_setup_identity_binds_signed_version_and_manifest_without_granting_trust() {
    let encoded = sample();
    let verified = verify_fixture(&encoded).unwrap();
    let digest = digest_hex(verified.manifest().manifest_digest());
    let bound = ExpectedRelease::parse("1.2.3", &digest).unwrap();
    assert!(verify_bound_with(&encoded, bound, fixture::verify_manifest).is_ok());
    assert_eq!(
        verify_bound_embedded_release(&encoded, bound).err(),
        Some(EmbeddedError::Package(PackageError::NoTrustedKey))
    );
    let wrong = ExpectedRelease::parse("1.2.4", &digest).unwrap();
    assert_eq!(
        verify_bound_with(&encoded, wrong, fixture::verify_manifest).err(),
        Some(EmbeddedError::ReleaseBindingMismatch)
    );
    let alternate = fixture_envelope(&[("gge/a.bin", b"different signed bytes")]);
    assert!(verify_fixture(&alternate).is_ok());
    assert_eq!(
        verify_bound_with(&alternate, bound, fixture::verify_manifest).err(),
        Some(EmbeddedError::ReleaseBindingMismatch)
    );
    for version in [
        "",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.2.3-beta",
        "1.2.4294967296",
        "1.2.-3",
    ] {
        assert!(ExpectedRelease::parse(version, &digest).is_none());
    }
    for bad in ["", "00", &"G".repeat(64), &"A".repeat(64)] {
        assert!(ExpectedRelease::parse("1.2.3", bad).is_none());
    }
}
