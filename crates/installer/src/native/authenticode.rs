//! Read-only Windows Authenticode observation for two exact release artifact
//! roles. No signing, certificate installation, trust override, network retrieval,
//! launch or game authority. OS cached trust is not release acceptance.
use super::{FileIdentity, MAX_HASH_BYTES, NativeError, NativeRoot, PinnedFile, pe, read_error};
use crate::preflight::Sha256;
use gge_core::compatibility::GameBuild;
use sha2::{Digest, Sha256 as Hasher};
use std::io::{Read, Seek, SeekFrom};
use windows_sys::Win32::Foundation::{
    CERT_E_CHAINING, CERT_E_REVOCATION_FAILURE, CRYPT_E_NO_REVOCATION_CHECK,
    CRYPT_E_REVOCATION_OFFLINE, TRUST_E_NOSIGNATURE,
};
mod wintrust;

/// Intentionally empty until reviewed production signing identities exist.
/// The public caller cannot supply a publisher list or promote OS trust.
const APPROVED_PUBLISHERS: &[[u8; 32]] = &[];
const MAX_CERT_DER: usize = 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactRole {
    Manager,
    Setup,
}
impl ArtifactRole {
    fn filename(self) -> &'static str {
        match self {
            Self::Manager => "gge-manager.exe",
            Self::Setup => "Setup.exe",
        }
    }
    fn product(self) -> &'static str {
        match self {
            Self::Manager => "GGE Manager",
            Self::Setup => "GGE Manager Setup",
        }
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct ExpectedArtifact {
    role: ArtifactRole,
    version: GameBuild,
    bytes: u64,
    digest: Sha256,
}
impl ExpectedArtifact {
    pub fn new(
        role: ArtifactRole,
        version: [u16; 4],
        bytes: u64,
        digest: Sha256,
    ) -> Result<Self, Error> {
        if version == [0; 4] || bytes == 0 || bytes > MAX_HASH_BYTES || digest.0 == [0; 32] {
            return Err(Error::InvalidExpected);
        }
        Ok(Self {
            role,
            version: GameBuild(version),
            bytes,
            digest,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeObservation {
    /// Exact LONG from the Windows Authenticode provider. Only zero indicates
    /// that this offline/cache-only policy invocation observed OS trust.
    pub verify_status: i32,
    pub close_status: i32,
    pub signer_certificate_sha256: Option<[u8; 32]>,
    pub secondary_signatures: Option<u32>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    NoSignatureObserved,
    OfflineChainOrRevocationUnavailable,
    OsTrustRefused,
    ProviderStateUncertain,
    SignerIdentityUnavailable,
    MultipleSignaturesUnqualified,
    PublisherNotApproved,
    /// Future exact publisher-list match; still only an offline OS observation,
    /// not authorization to release or install. Unreachable with current list.
    ApprovedPublisherObservedOffline,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    pub role: ArtifactRole,
    pub identity: FileIdentity,
    pub version: GameBuild,
    pub bytes: u64,
    pub digest: [u8; 32],
    pub native: NativeObservation,
    pub disposition: Disposition,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidExpected,
    Missing,
    Native(NativeError),
    ArtifactMismatch,
    ProviderUnavailable,
    /// A native status may have been produced but exact bytes/metadata could
    /// not be proved stable afterward. It is not a valid signature observation.
    SourceChanged(NativeObservation),
}
impl From<NativeError> for Error {
    fn from(value: NativeError) -> Self {
        Self::Native(value)
    }
}
fn disposition(o: NativeObservation) -> Disposition {
    if o.close_status != 0 {
        return Disposition::ProviderStateUncertain;
    }
    match o.verify_status {
        TRUST_E_NOSIGNATURE => Disposition::NoSignatureObserved,
        CRYPT_E_NO_REVOCATION_CHECK
        | CRYPT_E_REVOCATION_OFFLINE
        | CERT_E_REVOCATION_FAILURE
        | CERT_E_CHAINING => Disposition::OfflineChainOrRevocationUnavailable,
        0 => match o.secondary_signatures {
            Some(0) => match o.signer_certificate_sha256 {
                Some(id) if APPROVED_PUBLISHERS.contains(&id) => {
                    Disposition::ApprovedPublisherObservedOffline
                }
                Some(_) => Disposition::PublisherNotApproved,
                None => Disposition::SignerIdentityUnavailable,
            },
            Some(_) => Disposition::MultipleSignaturesUnqualified,
            None => Disposition::SignerIdentityUnavailable,
        },
        _ => Disposition::OsTrustRefused,
    }
}
fn full_digest(file: &mut PinnedFile<'_>) -> Result<Sha256, NativeError> {
    file.verify_package_streams()?;
    file.file
        .file
        .seek(SeekFrom::Start(0))
        .map_err(read_error)?;
    let mut hash = Hasher::new();
    let mut count = 0u64;
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = file.file.file.read(&mut buffer).map_err(read_error)?;
        if n == 0 {
            break;
        }
        count = count
            .checked_add(n as u64)
            .filter(|v| *v <= MAX_HASH_BYTES)
            .ok_or(NativeError::Limit)?;
        hash.update(&buffer[..n]);
    }
    file.verify_package_streams()?;
    if count != file.len() {
        return Err(NativeError::Unusable);
    }
    Ok(Sha256(hash.finalize().into()))
}
fn matches_artifact(
    file: &mut PinnedFile<'_>,
    expected: ExpectedArtifact,
) -> Result<bool, NativeError> {
    if file.len() != expected.bytes || full_digest(file)? != expected.digest {
        return Ok(false);
    }
    let metadata = pe::inspect(file)?;
    Ok(metadata.identity == file.identity()
        && metadata.build == expected.version
        && metadata.original_filename.as_deref() == Some(expected.role.filename())
        && metadata.product_name.as_deref() == Some(expected.role.product()))
}
/// Explicit read-only observation of the exact selected artifact under an
/// already pinned local root. Caller-selected expected identity is a comparison
/// input, never a signer trust grant.
pub fn qualify(root: &NativeRoot, expected: ExpectedArtifact) -> Result<Report, Error> {
    let mut file = root
        .open_file(expected.role.filename())?
        .ok_or(Error::Missing)?;
    if !matches_artifact(&mut file, expected)? {
        return Err(Error::ArtifactMismatch);
    }
    let identity = file.identity();
    let native = wintrust::observe(&mut file)?;
    if !matches!(matches_artifact(&mut file, expected), Ok(true)) || file.identity() != identity {
        return Err(Error::SourceChanged(native));
    }
    Ok(Report {
        role: expected.role,
        identity,
        version: expected.version,
        bytes: expected.bytes,
        digest: expected.digest.0,
        native,
        disposition: disposition(native),
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fixture_pe, fixture_tempdir};
    use super::*;
    use std::{fs, io::Write, os::windows::fs::OpenOptionsExt};
    fn expectation(role: ArtifactRole, bytes: &[u8]) -> ExpectedArtifact {
        ExpectedArtifact::new(
            role,
            [1, 2, 3, 4],
            bytes.len() as u64,
            Sha256(Hasher::digest(bytes).into()),
        )
        .unwrap()
    }
    #[test]
    fn exact_native_unsigned_role_artifacts_observe_real_provider_refusal_and_no_mutation() {
        let dir = fixture_tempdir();
        let root = NativeRoot::open(dir.path()).unwrap();
        for role in [ArtifactRole::Manager, ArtifactRole::Setup] {
            let bytes = fixture_pe(role.filename(), role.product(), [1, 2, 3, 4]);
            let path = dir.path().join(role.filename());
            fs::write(&path, &bytes).unwrap();
            let report = qualify(&root, expectation(role, &bytes)).unwrap();
            assert_ne!(
                report.native.verify_status, 0,
                "actual unsigned data-only PE cannot be trusted"
            );
            assert_eq!(
                report.native.close_status, 0,
                "actual provider CLOSE must complete"
            );
            assert!(report.native.signer_certificate_sha256.is_none());
            assert_ne!(
                report.disposition,
                Disposition::ApprovedPublisherObservedOffline
            );
            assert_eq!(
                report.identity,
                root.open_file(role.filename()).unwrap().unwrap().identity()
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
            let mut out = std::io::stdout().lock();
            writeln!(out,"AUTHENTICODE FIXTURE role={role:?} verify={:#010x} close={:#010x} disposition={:?} cache_only=true no_signing=true",report.native.verify_status as u32,report.native.close_status as u32,report.disposition).unwrap();
            out.flush().unwrap();
        }
    }
    #[test]
    fn actual_malformed_certificate_and_mismatched_metadata_or_foreign_alias_refuse() {
        let dir = fixture_tempdir();
        let role = ArtifactRole::Manager;
        let path = dir.path().join(role.filename());
        let bytes = fixture_pe(role.filename(), role.product(), [1, 2, 3, 4]);
        fs::write(&path, &bytes).unwrap();
        let root = NativeRoot::open(dir.path()).unwrap();
        let missing = ExpectedArtifact::new(
            ArtifactRole::Setup,
            [1, 2, 3, 4],
            bytes.len() as u64,
            Sha256(Hasher::digest(&bytes).into()),
        )
        .unwrap();
        assert_eq!(qualify(&root, missing), Err(Error::Missing));
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(matches!(
            qualify(&root, expectation(role, &bytes)),
            Err(Error::Native(NativeError::Locked))
        ));
        drop(lock);
        let wrong = ExpectedArtifact::new(
            role,
            [1, 2, 3, 5],
            bytes.len() as u64,
            Sha256(Hasher::digest(&bytes).into()),
        )
        .unwrap();
        assert_eq!(qualify(&root, wrong), Err(Error::ArtifactMismatch));
        let bad = fixture_pe(role.filename(), "Foreign product", [1, 2, 3, 4]);
        fs::write(&path, &bad).unwrap();
        assert_eq!(
            qualify(&root, expectation(role, &bad)),
            Err(Error::ArtifactMismatch)
        );
        // Real on-disk PE with an invalid out-of-file security directory.
        let mut malformed = bytes.clone();
        let cert_directory = 0x98 + 112 + 4 * 8;
        malformed[cert_directory..cert_directory + 4].copy_from_slice(&0xfffffff0u32.to_le_bytes());
        malformed[cert_directory + 4..cert_directory + 8].copy_from_slice(&128u32.to_le_bytes());
        fs::write(&path, &malformed).unwrap();
        let result = qualify(&root, expectation(role, &malformed));
        match result {
            Ok(report) => {
                assert_ne!(report.native.verify_status, 0);
                assert_ne!(
                    report.disposition,
                    Disposition::ApprovedPublisherObservedOffline
                );
            }
            Err(Error::Native(NativeError::MalformedPe)) => {}
            other => panic!("expected real malformed certificate refusal: {other:?}"),
        }
        assert_eq!(fs::read(&path).unwrap(), malformed);
        fs::write(&path, &bytes).unwrap();
        // Actual hard link and ADS; exact file capability refuses before native trust.
        let alias = dir.path().join("foreign.exe");
        fs::hard_link(&path, &alias).unwrap();
        assert!(matches!(
            qualify(&root, expectation(role, &bytes)),
            Err(Error::Native(NativeError::LinkOrAlias))
        ));
        fs::remove_file(&alias).unwrap();
        let ads = dir.path().join("gge-manager.exe:fixture");
        fs::write(&ads, b"foreign stream").unwrap();
        assert!(qualify(&root, expectation(role, &bytes)).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&ads).unwrap(), b"foreign stream");
    }
    #[test]
    fn raw_trust_zero_never_admits_unapproved_publisher_and_close_failure_retains_uncertainty() {
        let mut o = NativeObservation {
            verify_status: 0,
            close_status: 0,
            signer_certificate_sha256: Some([7; 32]),
            secondary_signatures: Some(0),
        };
        assert_eq!(disposition(o), Disposition::PublisherNotApproved);
        o.secondary_signatures = Some(1);
        assert_eq!(disposition(o), Disposition::MultipleSignaturesUnqualified);
        o.close_status = 1;
        assert_eq!(disposition(o), Disposition::ProviderStateUncertain);
        o.close_status = 0;
        o.verify_status = CRYPT_E_REVOCATION_OFFLINE;
        assert_eq!(
            disposition(o),
            Disposition::OfflineChainOrRevocationUnavailable
        );
        o.verify_status = 1;
        assert_eq!(disposition(o), Disposition::OsTrustRefused);
    }
}
