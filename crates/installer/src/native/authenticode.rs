//! Read-only Windows Authenticode observation for two exact release artifact
//! roles. No signing, certificate installation, trust override, network retrieval,
//! launch or game authority. OS cached trust is not release acceptance.
use super::{FileIdentity, MAX_HASH_BYTES, NativeError, NativeRoot, PinnedFile, pe, read_error};
use crate::preflight::Sha256;
pub use crate::release_manifest::{ManifestError, ManifestObservation};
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
    Manifest(ManifestError),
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
    qualify_observed(root, expected, false).map(|(report, _)| report)
}
/// A stricter read-only consumer preflight. Existing hosted copy observation
/// retains its v1 scope; only this explicit mode also requires the exact raw
/// embedded RT_MANIFEST #1 under the same retained artifact pin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConsumerReport {
    pub artifact: Report,
    pub manifest: ManifestObservation,
    pub embedded_certificate_table_present: bool,
}
pub fn qualify_consumer(
    root: &NativeRoot,
    expected: ExpectedArtifact,
) -> Result<ConsumerReport, Error> {
    let (artifact, manifest) = qualify_observed(root, expected, true)?;
    let (manifest, embedded_certificate_table_present) =
        manifest.ok_or(Error::Manifest(ManifestError::Missing))?;
    Ok(ConsumerReport {
        artifact,
        manifest,
        embedded_certificate_table_present,
    })
}
fn qualify_observed(
    root: &NativeRoot,
    expected: ExpectedArtifact,
    require_manifest: bool,
) -> Result<(Report, Option<(ManifestObservation, bool)>), Error> {
    let mut file = root
        .open_file(expected.role.filename())?
        .ok_or(Error::Missing)?;
    if !matches_artifact(&mut file, expected)? {
        return Err(Error::ArtifactMismatch);
    }
    let identity = file.identity();
    let manifest = if require_manifest {
        Some(pe::inspect_release_manifest(&mut file).map_err(Error::Manifest)?)
    } else {
        None
    };
    let native = wintrust::observe(&mut file)?;
    if !matches!(matches_artifact(&mut file, expected), Ok(true))
        || file.identity() != identity
        || manifest
            .is_some_and(|before| pe::inspect_release_manifest(&mut file).ok() != Some(before))
    {
        return Err(Error::SourceChanged(native));
    }
    Ok((
        Report {
            role: expected.role,
            identity,
            version: expected.version,
            bytes: expected.bytes,
            digest: expected.digest.0,
            native,
            disposition: disposition(native),
        },
        manifest,
    ))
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
    // Reuse the existing data-only version fixture; add one numeric manifest
    // type to its actual resource table. No existing v1 fixture is changed.
    fn release_fixture(role: ArtifactRole, manifest: &[u8]) -> Vec<u8> {
        let mut pe = fixture_pe(role.filename(), role.product(), [1, 2, 3, 4]);
        let version_len =
            u32::from_le_bytes(pe[0x200 + 76..0x200 + 80].try_into().unwrap()) as usize;
        let version = pe[0x200 + 88..0x200 + 88 + version_len].to_vec();
        let put16 = |b: &mut [u8], i: usize, n: u16| b[i..i + 2].copy_from_slice(&n.to_le_bytes());
        let put32 = |b: &mut [u8], i: usize, n: u32| b[i..i + 4].copy_from_slice(&n.to_le_bytes());
        let mut r = vec![0u8; 160];
        put16(&mut r, 14, 2);
        for (i, id, target) in [(16, 16, 32), (24, 24, 96)] {
            put32(&mut r, i, id);
            put32(&mut r, i + 4, 0x80000000 | target);
        }
        for (offset, id, target) in [
            (32, 1, 0x80000038),
            (56, 0x409, 80),
            (96, 1, 0x80000078),
            (120, 0x409, 144),
        ] {
            put16(&mut r, offset + 14, 1);
            put32(&mut r, offset + 16, id);
            put32(&mut r, offset + 20, target);
        }
        put32(&mut r, 80, 0x1000 + 160);
        put32(&mut r, 84, version_len as u32);
        put32(&mut r, 88, 1200);
        r.extend(version);
        r.resize(r.len().next_multiple_of(4), 0);
        let manifest_offset = r.len() as u32;
        put32(&mut r, 144, 0x1000 + manifest_offset);
        put32(&mut r, 148, manifest.len() as u32);
        r.extend(manifest);
        let virtual_len = r.len() as u32;
        r.resize(r.len().next_multiple_of(512), 0);
        let raw_len = r.len() as u32;
        let opt = 0x98;
        let sec = opt + 0xf0;
        pe.truncate(0x200);
        put32(&mut pe, opt + 8, raw_len);
        put32(
            &mut pe,
            opt + 56,
            (0x1000 + virtual_len).next_multiple_of(0x1000),
        );
        put32(&mut pe, opt + 132, virtual_len);
        put32(&mut pe, sec + 8, virtual_len);
        put32(&mut pe, sec + 16, raw_len);
        pe.extend(r);
        pe
    }
    #[test]
    fn exact_sdk_free_consumer_observes_embedded_manifest_and_refuses_unapproved_or_malformed() {
        let dir = fixture_tempdir();
        let root = NativeRoot::open(dir.path()).unwrap();
        let xml=br#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo></assembly>"#;
        for role in [ArtifactRole::Manager, ArtifactRole::Setup] {
            let path = dir.path().join(role.filename());
            let original = fixture_pe(role.filename(), role.product(), [1, 2, 3, 4]);
            fs::write(&path, &original).unwrap();
            assert_eq!(
                qualify_consumer(&root, expectation(role, &original)),
                Err(Error::Manifest(ManifestError::Missing))
            );
            let bytes = release_fixture(role, xml);
            fs::write(&path, &bytes).unwrap();
            let observed = qualify_consumer(&root, expectation(role, &bytes)).unwrap();
            assert_eq!(
                observed.manifest,
                ManifestObservation {
                    language: 0x409,
                    bytes: xml.len() as u32,
                    sha256: Hasher::digest(xml).into()
                }
            );
            assert!(!observed.embedded_certificate_table_present);
            assert_ne!(observed.artifact.native.verify_status, 0);
            assert_eq!(observed.artifact.native.close_status, 0);
            assert_ne!(
                observed.artifact.disposition,
                Disposition::ApprovedPublisherObservedOffline
            );
            assert_eq!(fs::read(&path).unwrap(), bytes);
            // Actual selected same-role/hash but malformed certificate table.
            let mut bad = bytes.clone();
            bad[0x98 + 144..0x98 + 148].copy_from_slice(&0xfffffff0u32.to_le_bytes());
            bad[0x98 + 148..0x98 + 152].copy_from_slice(&8u32.to_le_bytes());
            fs::write(&path, &bad).unwrap();
            assert_eq!(
                qualify_consumer(&root, expectation(role, &bad)),
                Err(Error::Manifest(ManifestError::MalformedCertificate))
            );
            assert_eq!(fs::read(&path).unwrap(), bad);
            if role == ArtifactRole::Manager {
                // Non-signature data-only witness: two individually framed
                // WIN_CERTIFICATE records must refuse before WinVerifyTrust.
                // A single record reaches the raw manifest observer, proving
                // the later refusal is cardinality, not malformed first framing.
                let mut one = bytes.clone();
                let offset = one.len() as u32;
                assert!(offset.is_multiple_of(8));
                let record = [9u8, 0, 0, 0, 0, 2, 2, 0, 1, 0, 0, 0, 0, 0, 0, 0];
                one[0x98 + 144..0x98 + 148].copy_from_slice(&offset.to_le_bytes());
                one[0x98 + 148..0x98 + 152].copy_from_slice(&16u32.to_le_bytes());
                one.extend_from_slice(&record);
                fs::write(&path, &one).unwrap();
                let mut pin = root.open_file(role.filename()).unwrap().unwrap();
                assert_eq!(
                    pe::inspect_release_manifest(&mut pin),
                    Ok((observed.manifest, true))
                );
                drop(pin);
                let mut two = one;
                two[0x98 + 148..0x98 + 152].copy_from_slice(&32u32.to_le_bytes());
                two.extend_from_slice(&record);
                fs::write(&path, &two).unwrap();
                assert_eq!(
                    qualify_consumer(&root, expectation(role, &two)),
                    Err(Error::Manifest(ManifestError::AmbiguousCertificateTable))
                );
                assert_eq!(fs::read(&path).unwrap(), two);
            }
        }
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
