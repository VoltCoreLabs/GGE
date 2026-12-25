//! Bounded deterministic in-memory transport for an already signed Legacy package.
//! It adds no trust, path or installation authority and performs no filesystem writes.
//!
//! Wire v1: `GGEEMBED` (8 bytes), version u16 LE, manifest length u32 LE, exact
//! signed canonical manifest bytes, raw 64-byte signature, then the concatenated
//! assets in manifest order. No redundant filenames, lengths, compression or
//! unsigned metadata. The existing signed manifest is the only inventory authority.
use crate::package::{self, Asset, PackageError, VerifiedManifest};
use sha2::{Digest, Sha256};
use std::{fmt, ops::Range};

const MAGIC: &[u8; 8] = b"GGEEMBED";
pub const ENVELOPE_VERSION: u16 = 1;
const HEADER_BYTES: usize = MAGIC.len() + 2 + 4;
pub const MAX_EMBEDDED_BYTES: usize = HEADER_BYTES
    + package::MAX_MANIFEST_BYTES
    + package::SIGNATURE_BYTES
    + package::MAX_PACKAGE_BYTES as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmbeddedError {
    InvalidEnvelope,
    UnsupportedVersion,
    SizeLimit,
    BodyLengthMismatch,
    BodyDigestMismatch,
    Allocation,
    ReleaseBindingMismatch,
    Package(PackageError),
}
impl fmt::Display for EmbeddedError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEnvelope => out.write_str("invalid embedded release envelope"),
            Self::UnsupportedVersion => out.write_str("unsupported embedded release version"),
            Self::SizeLimit => out.write_str("embedded release exceeds a format limit"),
            Self::BodyLengthMismatch => {
                out.write_str("embedded payload length does not match signed inventory")
            }
            Self::BodyDigestMismatch => {
                out.write_str("embedded payload digest does not match signed inventory")
            }
            Self::Allocation => out.write_str("unable to reserve bounded embedded release memory"),
            Self::ReleaseBindingMismatch => out
                .write_str("signed release identity differs from the explicit Setup build binding"),
            Self::Package(error) => error.fmt(out),
        }
    }
}
impl std::error::Error for EmbeddedError {}
impl From<PackageError> for EmbeddedError {
    fn from(error: PackageError) -> Self {
        Self::Package(error)
    }
}

/// Checked metadata and zero-copy signed bytes. These values cannot be constructed
/// by a caller from a path or a claimed digest; they borrow the verified input.
pub struct EmbeddedAsset<'a> {
    asset: &'a Asset,
    bytes: &'a [u8],
}
impl<'a> EmbeddedAsset<'a> {
    pub fn asset(&self) -> &'a Asset {
        self.asset
    }
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
}

/// Complete authenticated embedded package snapshot, not an installer token.
/// The borrowed body cannot be mutated while these views live; runtime staging
/// must independently reverify its own exact native inventory and target authority.
pub struct VerifiedEmbedded<'a> {
    manifest: VerifiedManifest,
    body: &'a [u8],
    ranges: Vec<Range<usize>>,
}
impl VerifiedEmbedded<'_> {
    pub fn manifest(&self) -> &VerifiedManifest {
        &self.manifest
    }

    /// Exactly the signed order and complete contents, including empty assets.
    pub fn assets(&self) -> impl ExactSizeIterator<Item = EmbeddedAsset<'_>> + '_ {
        self.manifest
            .assets()
            .iter()
            .zip(self.ranges.iter())
            .map(|(asset, range)| EmbeddedAsset {
                asset,
                // Immutable range table already checked against this exact body.
                bytes: &self.body[range.clone()],
            })
    }

    /// Exact spelling only; no case-folded or caller-normalized alternate names.
    pub fn asset(&self, path: &str) -> Option<EmbeddedAsset<'_>> {
        self.assets().find(|row| row.asset.path() == path)
    }
}

fn total_encoded_bytes(manifest: &VerifiedManifest) -> Result<usize, EmbeddedError> {
    let body = usize::try_from(manifest.total_bytes()).map_err(|_| EmbeddedError::SizeLimit)?;
    HEADER_BYTES
        .checked_add(manifest.raw_manifest().len())
        .and_then(|n| n.checked_add(package::SIGNATURE_BYTES))
        .and_then(|n| n.checked_add(body))
        .filter(|n| *n <= MAX_EMBEDDED_BYTES)
        .ok_or(EmbeddedError::SizeLimit)
}

fn verify_with(
    encoded: &[u8],
    verify_manifest: impl FnOnce(&[u8], &[u8]) -> Result<VerifiedManifest, PackageError>,
) -> Result<VerifiedEmbedded<'_>, EmbeddedError> {
    if encoded.len() > MAX_EMBEDDED_BYTES {
        return Err(EmbeddedError::SizeLimit);
    }
    let header = encoded
        .get(..HEADER_BYTES)
        .ok_or(EmbeddedError::InvalidEnvelope)?;
    if header.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err(EmbeddedError::InvalidEnvelope);
    }
    let version = u16::from_le_bytes([header[8], header[9]]);
    if version != ENVELOPE_VERSION {
        return Err(EmbeddedError::UnsupportedVersion);
    }
    let manifest_length = u32::from_le_bytes([header[10], header[11], header[12], header[13]]);
    let manifest_length = usize::try_from(manifest_length).map_err(|_| EmbeddedError::SizeLimit)?;
    if manifest_length > package::MAX_MANIFEST_BYTES {
        return Err(EmbeddedError::SizeLimit);
    }
    if manifest_length == 0 {
        return Err(EmbeddedError::InvalidEnvelope);
    }
    let manifest_end = HEADER_BYTES
        .checked_add(manifest_length)
        .ok_or(EmbeddedError::SizeLimit)?;
    let signature_end = manifest_end
        .checked_add(package::SIGNATURE_BYTES)
        .ok_or(EmbeddedError::SizeLimit)?;
    let raw = encoded
        .get(HEADER_BYTES..manifest_end)
        .ok_or(EmbeddedError::InvalidEnvelope)?;
    let signature = encoded
        .get(manifest_end..signature_end)
        .ok_or(EmbeddedError::InvalidEnvelope)?;
    let body = encoded
        .get(signature_end..)
        .ok_or(EmbeddedError::InvalidEnvelope)?;

    // Production calls only the existing compiled release-trust catalogue. The
    // alternate fixture verifier is private to this module's cfg(test) tests.
    let manifest = verify_manifest(raw, signature)?;
    if total_encoded_bytes(&manifest)? != encoded.len() {
        return Err(EmbeddedError::BodyLengthMismatch);
    }
    let mut ranges = Vec::new();
    ranges
        .try_reserve_exact(manifest.assets().len())
        .map_err(|_| EmbeddedError::Allocation)?;
    let mut offset = 0usize;
    for asset in manifest.assets() {
        let size = usize::try_from(asset.size()).map_err(|_| EmbeddedError::SizeLimit)?;
        let end = offset.checked_add(size).ok_or(EmbeddedError::SizeLimit)?;
        let range = offset..end;
        let bytes = body
            .get(range.clone())
            .ok_or(EmbeddedError::BodyLengthMismatch)?;
        let observed: [u8; 32] = Sha256::digest(bytes).into();
        if observed != asset.digest() {
            return Err(EmbeddedError::BodyDigestMismatch);
        }
        ranges.push(range);
        offset = end;
    }
    if offset != body.len() {
        return Err(EmbeddedError::BodyLengthMismatch);
    }
    Ok(VerifiedEmbedded {
        manifest,
        body,
        ranges,
    })
}

/// Explicit build/runtime identity expectation, not a signing key or install
/// authority. Only the authenticated manifest can satisfy this binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExpectedRelease<'a> {
    version: &'a str,
    manifest_digest: [u8; 32],
}
impl<'a> ExpectedRelease<'a> {
    /// Canonical numeric release version and lowercase exact SHA-256 from the
    /// caller's explicit build selection (never from the candidate itself).
    pub fn parse(version: &'a str, manifest_sha256: &str) -> Option<Self> {
        let mut parts = version.split('.');
        for _ in 0..3 {
            let part = parts.next()?;
            if part.is_empty()
                || !part.bytes().all(|b| b.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
                || part.parse::<u32>().is_err()
            {
                return None;
            }
        }
        if parts.next().is_some() || manifest_sha256.len() != 64 {
            return None;
        }
        let mut digest = [0; 32];
        fn hex(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            }
        }
        let (pairs, remainder) = manifest_sha256.as_bytes().as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        for (byte, pair) in digest.iter_mut().zip(pairs) {
            *byte = hex(pair[0])? * 16 + hex(pair[1])?;
        }
        Some(Self {
            version,
            manifest_digest: digest,
        })
    }
    fn check(self, manifest: &VerifiedManifest) -> Result<(), EmbeddedError> {
        if manifest.release_version() != self.version
            || manifest.manifest_digest() != self.manifest_digest
        {
            return Err(EmbeddedError::ReleaseBindingMismatch);
        }
        Ok(())
    }
}

fn verify_bound_with<'a>(
    encoded: &'a [u8],
    expected: ExpectedRelease<'_>,
    verify_manifest: impl FnOnce(&[u8], &[u8]) -> Result<VerifiedManifest, PackageError>,
) -> Result<VerifiedEmbedded<'a>, EmbeddedError> {
    let verified = verify_with(encoded, verify_manifest)?;
    expected.check(verified.manifest())?;
    Ok(verified)
}

/// Validate exact immutable bytes AND explicit selected release identity.
/// Only the compiled production trust catalogue is consulted.
pub fn verify_bound_embedded_release<'a>(
    encoded: &'a [u8],
    expected: ExpectedRelease<'_>,
) -> Result<VerifiedEmbedded<'a>, EmbeddedError> {
    verify_bound_with(encoded, expected, package::verify_release_manifest)
}

/// Verify the exact immutable embedded bytes using only the compiled production
/// release-trust catalogue (currently empty). No external key or policy argument.
pub fn verify_embedded_release(encoded: &[u8]) -> Result<VerifiedEmbedded<'_>, EmbeddedError> {
    verify_with(encoded, package::verify_release_manifest)
}

#[cfg(any(windows, test))]
fn append_header(output: &mut Vec<u8>, manifest: &VerifiedManifest) -> Result<(), EmbeddedError> {
    let length =
        u32::try_from(manifest.raw_manifest().len()).map_err(|_| EmbeddedError::SizeLimit)?;
    output.extend_from_slice(MAGIC);
    output.extend_from_slice(&ENVELOPE_VERSION.to_le_bytes());
    output.extend_from_slice(&length.to_le_bytes());
    output.extend_from_slice(manifest.raw_manifest());
    output.extend_from_slice(manifest.signature());
    Ok(())
}

#[cfg(windows)]
fn assemble_pinned(mut source: package::PinnedPackage<'_>) -> Result<Vec<u8>, EmbeddedError> {
    use std::io::{self, Write};

    // Memory-only sink. A future caller may publish the complete bytes in its own
    // authorized build stage, never from this function. Do not allow even a future
    // source implementation to write beyond the authenticated bounded envelope.
    struct BoundedOutput<'a> {
        output: &'a mut Vec<u8>,
        limit: usize,
    }
    impl Write for BoundedOutput<'_> {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > self.limit.saturating_sub(self.output.len()) {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            self.output.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let size = total_encoded_bytes(source.manifest())?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(size)
        .map_err(|_| EmbeddedError::Allocation)?;
    append_header(&mut output, source.manifest())?;
    // Small bounded metadata only; the signed payload remains in the pinned source.
    let paths: Vec<_> = source
        .manifest()
        .assets()
        .iter()
        .map(|asset| asset.path().to_owned())
        .collect();
    for path in paths {
        source.stage_asset(
            &path,
            &mut BoundedOutput {
                output: &mut output,
                limit: size,
            },
        )?;
    }
    // All original held handles, exact inventory, identities and streams must
    // still pass the independent native finish check before returning anything.
    source.finish()?;
    if output.len() != size {
        return Err(EmbeddedError::BodyLengthMismatch);
    }
    Ok(output)
}

/// Read an exact pinned Windows release package into the deterministic bounded
/// envelope. No filesystem writer, target path, trust override or install token.
/// Reverify the completed immutable bytes with the same production codec.
#[cfg(windows)]
pub fn build_embedded_release(
    source: &crate::native::NativeRoot,
) -> Result<Vec<u8>, EmbeddedError> {
    let output = assemble_pinned(package::open_pinned_release(source)?)?;
    verify_embedded_release(&output)?;
    Ok(output)
}

#[cfg(windows)]
fn assemble_bound_pinned(
    source: package::PinnedPackage<'_>,
    expected: ExpectedRelease<'_>,
    max_encoded_bytes: usize,
) -> Result<Vec<u8>, EmbeddedError> {
    expected.check(source.manifest())?;
    // A caller may require a narrower bounded artifact. Check authenticated
    // total including metadata, *before* reserve or any asset stream is read.
    if total_encoded_bytes(source.manifest())? > max_encoded_bytes {
        return Err(EmbeddedError::SizeLimit);
    }
    assemble_pinned(source)
}

/// Production Setup build seam: check the exact signed identity while pinned,
/// stream all authenticated bytes, recheck native inventory, and reverify the
/// complete immutable envelope against the same explicit identity. No output
/// file, trust override, game-root mutation or installation token is issued.
#[cfg(windows)]
pub fn build_bound_embedded_release(
    source: &crate::native::NativeRoot,
    expected: ExpectedRelease<'_>,
) -> Result<Vec<u8>, EmbeddedError> {
    build_bound_embedded_release_limited(source, expected, MAX_EMBEDDED_BYTES)
}

/// Same production binding and verifier, with a narrower caller-provided
/// maximum encoded length. The complete authenticated metadata/asset length
/// must fit before any payload allocation/stream. This never expands trust or
/// the codec's own maximum.
#[cfg(windows)]
pub fn build_bound_embedded_release_limited(
    source: &crate::native::NativeRoot,
    expected: ExpectedRelease<'_>,
    max_encoded_bytes: usize,
) -> Result<Vec<u8>, EmbeddedError> {
    let bytes = assemble_bound_pinned(
        package::open_pinned_release(source)?,
        expected,
        max_encoded_bytes.min(MAX_EMBEDDED_BYTES),
    )?;
    verify_bound_embedded_release(&bytes, expected)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests;
