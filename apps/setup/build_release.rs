//! Shared Windows-host build binding; no file output or installation authority.
use gge_installer::embedded::{self, EmbeddedError, ExpectedRelease};
use gge_installer::native::NativeRoot;
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const MAX_LEGACY_BYTES: usize = 256 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Error {
    InvalidBinding,
    InvalidSource,
    Rejected(EmbeddedError),
    SizeLimit,
}

/// Returns verified immutable bytes and their SHA-256. The expected identity is
/// supplied explicitly, not derived from untrusted source metadata.
pub(crate) fn prepare(
    path: &Path,
    version: &str,
    manifest_sha256: &str,
) -> Result<(Vec<u8>, [u8; 32]), Error> {
    let expected = ExpectedRelease::parse(version, manifest_sha256).ok_or(Error::InvalidBinding)?;
    if !path.is_absolute() {
        return Err(Error::InvalidSource);
    }
    let root = NativeRoot::open(path).map_err(|_| Error::InvalidSource)?;
    let bytes = embedded::build_bound_embedded_release_limited(&root, expected, MAX_LEGACY_BYTES)
        .map_err(|error| match error {
        EmbeddedError::SizeLimit => Error::SizeLimit,
        other => Error::Rejected(other),
    })?;
    if bytes.is_empty() || bytes.len() > MAX_LEGACY_BYTES {
        return Err(Error::SizeLimit);
    }
    let digest = Sha256::digest(&bytes).into();
    Ok((bytes, digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_installer::package::{MANIFEST_FILE, PackageError, SIGNATURE_FILE};
    use std::fs;

    #[test]
    fn actual_windows_build_source_refuses_unknown_key_and_never_writes() {
        let temp = tempfile::tempdir().unwrap();
        // NativeRoot deliberately refuses noncanonical aliases; resolve the
        // actual temp location and strip only the local Win32 extended prefix.
        let physical = fs::canonicalize(temp.path()).unwrap();
        let text = physical.to_str().unwrap();
        let root = std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text));
        let raw = br#"{"schema_version":1,"kind":"gge.legacy.release","key_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","release_version":"1.2.3","assets":[{"path":"gge/a.bin","bytes":0,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}]}"#;
        fs::create_dir(root.join("gge")).unwrap();
        fs::write(root.join(MANIFEST_FILE), raw).unwrap();
        fs::write(root.join(SIGNATURE_FILE), [0u8; 64]).unwrap();
        fs::write(root.join("gge/a.bin"), b"").unwrap();
        let digest = crate::bundle::hex(&Sha256::digest(raw));
        assert_eq!(
            prepare(&root, "1.2.3", &digest).err(),
            Some(Error::Rejected(EmbeddedError::Package(
                PackageError::NoTrustedKey
            )))
        );
        assert_eq!(
            prepare(&root, "1.2.3", "bad").err(),
            Some(Error::InvalidBinding)
        );
        assert_eq!(
            prepare(Path::new("relative"), "1.2.3", &digest).err(),
            Some(Error::InvalidSource)
        );
        assert_eq!(fs::read(root.join(MANIFEST_FILE)).unwrap(), raw);
        assert_eq!(fs::read(root.join(SIGNATURE_FILE)).unwrap(), [0u8; 64]);
        assert!(fs::read(root.join("gge/a.bin")).unwrap().is_empty());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    }
}
