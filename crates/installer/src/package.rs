//! Closed, bounded Legacy release package evidence. Signature trust and exact payload
//! bytes are checked separately; neither grants installation authority.
//!
//! The intended package root contains only release-manifest.json, release-manifest.sig
//! (the raw 64-byte detached Ed25519 signature) and declared gge/ files/directories.
//! The manifest signs its compact UTF-8 bytes, not a reconstruction or a package key.
//! Production trust is intentionally empty until a release key is independently approved.
use crate::preflight::{MAX_ASSETS, MAX_PATH_BYTES};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
#[cfg(any(windows, test))]
use std::io::{self, Read, Write};

pub const SCHEMA_VERSION: u32 = 1;
pub const MANIFEST_KIND: &str = "gge.legacy.release";
pub const MANIFEST_FILE: &str = "release-manifest.json";
pub const SIGNATURE_FILE: &str = "release-manifest.sig";
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
pub const SIGNATURE_BYTES: usize = 64;
pub const MAX_ASSET_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(any(windows, test))]
const MAX_ROOT_FILES: usize = MAX_ASSETS + 2;
#[cfg(any(windows, test))]
const HASH_BUFFER_BYTES: usize = 64 * 1024;

// Trusted public keys are source-controlled outside the package. key_id is the lowercase
// SHA-256 fingerprint of the exact 32-byte public key, not key bytes provided by a package.
// Never insert a development/test key here. There is no runtime override or fallback.
const TRUSTED_RELEASE_KEYS: &[[u8; 32]] = &[];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackageError {
    SizeLimit,
    InvalidManifest,
    UnsupportedVersion,
    NonCanonicalManifest,
    InvalidReleaseVersion,
    InvalidPath,
    NamespaceCollision,
    InvalidDigest,
    InvalidSignature,
    NoTrustedKey,
    UntrustedKey,
    MissingMetadata,
    PayloadInventoryMismatch,
    PayloadLengthMismatch,
    PayloadDigestMismatch,
    SourceUnavailable,
    SourceChanged,
    StageWrite,
}
impl fmt::Display for PackageError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::SizeLimit => "release package exceeds a format limit",
            Self::InvalidManifest => "invalid release manifest",
            Self::UnsupportedVersion => "unsupported release manifest version",
            Self::NonCanonicalManifest => "release manifest is not canonical",
            Self::InvalidReleaseVersion => "invalid release version",
            Self::InvalidPath => "invalid release asset path",
            Self::NamespaceCollision => "release asset namespace collision",
            Self::InvalidDigest => "invalid release asset digest",
            Self::InvalidSignature => "invalid release signature",
            Self::NoTrustedKey => "no approved release signing key",
            Self::UntrustedKey => "release signing key is not trusted",
            Self::MissingMetadata => "release package metadata is missing",
            Self::PayloadInventoryMismatch => "release payload inventory does not match manifest",
            Self::PayloadLengthMismatch => "release payload length does not match manifest",
            Self::PayloadDigestMismatch => "release payload digest does not match manifest",
            Self::SourceUnavailable => "release package source unavailable",
            Self::SourceChanged => "release package inventory changed during verification",
            Self::StageWrite => "release payload staging write failed",
        })
    }
}
impl std::error::Error for PackageError {}

#[derive(Deserialize)]
struct Header {
    schema_version: u32,
}

/// Private wire records: serialization here defines the project's compact JSON schema,
/// not general JSON canonicalization. The signed input must equal this exact encoding.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WireManifest {
    schema_version: u32,
    kind: String,
    key_id: String,
    release_version: String,
    assets: Vec<WireAsset>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WireAsset {
    path: String,
    bytes: u64,
    sha256: String,
}

/// Immutable checked asset metadata. Callers cannot manufacture it by deserialization.
pub struct Asset {
    path: String,
    size: u64,
    digest: [u8; 32],
}
impl Asset {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }
}

/// Authenticated, schema-checked manifest only. Does not verify payload presence/bytes.
pub struct VerifiedManifest {
    release_version: String,
    key_id: String,
    manifest_digest: [u8; 32],
    raw_manifest: Vec<u8>,
    signature: [u8; SIGNATURE_BYTES],
    signature_digest: [u8; 32],
    assets: Vec<Asset>,
    total_bytes: u64,
}
impl VerifiedManifest {
    pub fn release_version(&self) -> &str {
        &self.release_version
    }
    pub fn key_id(&self) -> &str {
        &self.key_id
    }
    pub fn manifest_digest(&self) -> [u8; 32] {
        self.manifest_digest
    }
    /// Exact authenticated canonical manifest bytes, not regenerated JSON.
    pub fn raw_manifest(&self) -> &[u8] {
        &self.raw_manifest
    }
    /// Exact detached signature as read and strictly verified.
    pub fn signature(&self) -> &[u8; SIGNATURE_BYTES] {
        &self.signature
    }
    pub fn signature_digest(&self) -> [u8; 32] {
        self.signature_digest
    }
    pub fn assets(&self) -> &[Asset] {
        &self.assets
    }
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}

/// All signed assets were present exactly once and their actual bytes passed length/hash
/// verification in a bounded read-only package snapshot. This does not pin the source
/// afterward or prove durable ownership, target compatibility, future bytes, or write
/// authority. A later transaction must revalidate its own source/destination handles.
pub struct VerifiedPackage {
    manifest: VerifiedManifest,
}
impl VerifiedPackage {
    pub fn manifest(&self) -> &VerifiedManifest {
        &self.manifest
    }
    pub fn assets(&self) -> &[Asset] {
        self.manifest.assets()
    }
    pub fn total_bytes(&self) -> u64 {
        self.manifest.total_bytes()
    }
    pub fn release_version(&self) -> &str {
        self.manifest.release_version()
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    fn nibble(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        }
    }
    if text.len() != 64 {
        return None;
    }
    let mut digest = [0; 32];
    for (out, pair) in digest.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *out = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(digest)
}

// Stable release versions are three canonical decimal u32 components. Pre-release,
// build suffix and arbitrary display strings are not accepted as shipping versions.
fn valid_release_version(version: &str) -> bool {
    if version.len() > 32 {
        return false;
    }
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes().all(|c| c.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
                && p.parse::<u32>().is_ok()
        })
}

// Same conservative ASCII gge/ ownership namespace and limits as preflight. Exclude
// short aliases (~), devices (including COM0/LPT0), UNC/drive/ADS, trailing dots/spaces,
// alternate separators and hidden/dot traversal. Exact spellings matter on NTFS too.
pub(crate) fn path_key(path: &str) -> Result<String, PackageError> {
    if path.len() > MAX_PATH_BYTES || !path.starts_with("gge/") {
        return Err(PackageError::InvalidPath);
    }
    for (i, part) in path.split('/').enumerate() {
        if i >= 16
            || part.is_empty()
            || part.len() > 80
            || part.starts_with('.')
            || part.ends_with('.')
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return Err(PackageError::InvalidPath);
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].into_iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|suffix| {
                    suffix.len() == 1 && suffix.bytes().all(|b| b.is_ascii_digit())
                })
            })
        {
            return Err(PackageError::InvalidPath);
        }
    }
    Ok(path.to_ascii_lowercase())
}

fn validate_assets(wire: Vec<WireAsset>) -> Result<(Vec<Asset>, u64), PackageError> {
    if wire.is_empty() {
        return Err(PackageError::InvalidManifest);
    }
    if wire.len() > MAX_ASSETS {
        return Err(PackageError::SizeLimit);
    }
    let mut total = 0u64;
    let mut assets = Vec::with_capacity(wire.len());
    let mut keys = BTreeSet::new();
    let mut ancestors = BTreeMap::<String, String>::new();
    let mut previous: Option<String> = None;
    let mut sorted = true;
    for row in wire {
        let key = path_key(&row.path)?;
        if previous.as_ref().is_some_and(|old| old >= &key) {
            sorted = false;
        }
        previous = Some(key.clone());
        if !keys.insert(key) {
            return Err(PackageError::NamespaceCollision);
        }
        for (i, _) in row.path.match_indices('/') {
            let ancestor = &row.path[..i];
            if ancestors
                .insert(ancestor.to_ascii_lowercase(), ancestor.to_owned())
                .is_some_and(|old| old != ancestor)
            {
                return Err(PackageError::NamespaceCollision);
            }
        }
        if row.bytes > MAX_ASSET_BYTES {
            return Err(PackageError::SizeLimit);
        }
        total = total
            .checked_add(row.bytes)
            .filter(|n| *n <= MAX_PACKAGE_BYTES)
            .ok_or(PackageError::SizeLimit)?;
        let digest = parse_hex32(&row.sha256).ok_or(PackageError::InvalidDigest)?;
        assets.push(Asset {
            path: row.path,
            size: row.bytes,
            digest,
        });
    }
    if keys.iter().any(|key| ancestors.contains_key(key)) {
        return Err(PackageError::NamespaceCollision);
    }
    if !sorted {
        // Canonical manifest ordering is by ASCII case-folded relative path.
        return Err(PackageError::NonCanonicalManifest);
    }
    Ok((assets, total))
}

fn verify_manifest_with(
    raw: &[u8],
    signature: &[u8],
    trusted: &[[u8; 32]],
) -> Result<VerifiedManifest, PackageError> {
    if raw.len() > MAX_MANIFEST_BYTES {
        return Err(PackageError::SizeLimit);
    }
    if raw.first() != Some(&b'{') {
        return Err(PackageError::InvalidManifest);
    }
    let signature = Signature::from_slice(signature).map_err(|_| PackageError::InvalidSignature)?;
    let header: Header = serde_json::from_slice(raw).map_err(|_| PackageError::InvalidManifest)?;
    if header.schema_version != SCHEMA_VERSION {
        return Err(PackageError::UnsupportedVersion);
    }
    let wire: WireManifest =
        serde_json::from_slice(raw).map_err(|_| PackageError::InvalidManifest)?;
    if wire.kind != MANIFEST_KIND {
        return Err(PackageError::InvalidManifest);
    }
    // Reject whitespace, alternate key ordering/encoding, positional structs, escaped
    // path spellings and noncanonical number spellings. Verify the raw bytes below.
    let canonical = serde_json::to_vec(&wire).map_err(|_| PackageError::InvalidManifest)?;
    if canonical != raw {
        return Err(PackageError::NonCanonicalManifest);
    }
    if !valid_release_version(&wire.release_version) {
        return Err(PackageError::InvalidReleaseVersion);
    }
    let fingerprint = parse_hex32(&wire.key_id).ok_or(PackageError::InvalidManifest)?;
    let (assets, total_bytes) = validate_assets(wire.assets)?;
    if trusted.is_empty() {
        return Err(PackageError::NoTrustedKey);
    }
    let mut matching = trusted
        .iter()
        .filter(|key| sha256(key.as_slice()) == fingerprint);
    let public = matching.next().ok_or(PackageError::UntrustedKey)?;
    if matching.next().is_some() {
        return Err(PackageError::UntrustedKey);
    }
    // Maintained pinned ed25519-dalek 3.0.0 verifier, strict scalar/point checks.
    // No embedded/attacker-supplied key and no signature compatibility bypass.
    // https://docs.rs/ed25519-dalek/3.0.0/ed25519_dalek/struct.VerifyingKey.html#method.verify_strict
    let key = VerifyingKey::from_bytes(public).map_err(|_| PackageError::UntrustedKey)?;
    if key.is_weak() {
        return Err(PackageError::UntrustedKey);
    }
    key.verify_strict(raw, &signature)
        .map_err(|_| PackageError::InvalidSignature)?;
    Ok(VerifiedManifest {
        release_version: wire.release_version,
        key_id: wire.key_id,
        manifest_digest: sha256(raw),
        raw_manifest: raw.to_vec(),
        signature: signature.to_bytes(),
        signature_digest: sha256(&signature.to_bytes()),
        assets,
        total_bytes,
    })
}

/// Authenticate exact raw canonical bytes using only the compiled release trust catalog.
/// A valid manifest alone says nothing about the actual payload/target installation.
pub fn verify_release_manifest(
    raw: &[u8],
    signature: &[u8],
) -> Result<VerifiedManifest, PackageError> {
    verify_manifest_with(raw, signature, TRUSTED_RELEASE_KEYS)
}

#[cfg(any(windows, test))]
fn read_bounded(reader: &mut impl Read, cap: usize) -> Result<Vec<u8>, PackageError> {
    let mut bytes = Vec::new();
    reader
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| PackageError::SourceUnavailable)?;
    if bytes.len() > cap {
        return Err(PackageError::SizeLimit);
    }
    Ok(bytes)
}

#[cfg(any(windows, test))]
fn stream_asset(
    reader: &mut impl Read,
    asset: &Asset,
    writer: &mut dyn Write,
) -> Result<(), PackageError> {
    // At most the stated length plus one byte, even if a hostile source is much longer.
    // The full-length hash is calculated from actual bytes, never caller assertions.
    let mut limited = reader.take(asset.size + 1);
    let mut count = 0u64;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; HASH_BUFFER_BYTES];
    loop {
        let n = match limited.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(PackageError::SourceUnavailable),
        };
        count = count.checked_add(n as u64).ok_or(PackageError::SizeLimit)?;
        if count > asset.size {
            return Err(PackageError::PayloadLengthMismatch);
        }
        hash.update(&buffer[..n]);
        // Only declared bytes are written. A failing source or stage poisons the
        // attempt; the caller must never publish an incomplete private stage.
        writer
            .write_all(&buffer[..n])
            .map_err(|_| PackageError::StageWrite)?;
    }
    if count != asset.size {
        return Err(PackageError::PayloadLengthMismatch);
    }
    let observed: [u8; 32] = hash.finalize().into();
    if observed != asset.digest {
        return Err(PackageError::PayloadDigestMismatch);
    }
    Ok(())
}

#[cfg(test)]
fn verify_asset(reader: &mut impl Read, asset: &Asset) -> Result<(), PackageError> {
    stream_asset(reader, asset, &mut io::sink())
}

// The generic stream seam is private and used only through the actual native root or
// test inputs. Callers cannot supply a claimed digest, incomplete path list, or verifier.
// Authenticate metadata and inventory without consuming payload handles.
#[cfg(any(windows, test))]
fn verify_inventory_manifest<R: Read>(
    files: &mut [(String, R)],
    trusted: &[[u8; 32]],
) -> Result<VerifiedManifest, PackageError> {
    if files.len() > MAX_ROOT_FILES {
        return Err(PackageError::SizeLimit);
    }
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut names = BTreeSet::new();
    if files
        .iter()
        .any(|(path, _)| !names.insert(path.to_ascii_lowercase()))
    {
        return Err(PackageError::NamespaceCollision);
    }
    let manifest_index = files
        .iter()
        .position(|(name, _)| name == MANIFEST_FILE)
        .ok_or(PackageError::MissingMetadata)?;
    let signature_index = files
        .iter()
        .position(|(name, _)| name == SIGNATURE_FILE)
        .ok_or(PackageError::MissingMetadata)?;
    let manifest_raw = read_bounded(&mut files[manifest_index].1, MAX_MANIFEST_BYTES)?;
    let signature = read_bounded(&mut files[signature_index].1, SIGNATURE_BYTES).map_err(|e| {
        if e == PackageError::SizeLimit {
            PackageError::InvalidSignature
        } else {
            e
        }
    })?;
    let manifest = verify_manifest_with(&manifest_raw, &signature, trusted)?;
    if files.len() != manifest.assets.len() + 2 {
        return Err(PackageError::PayloadInventoryMismatch);
    }
    let by_path: BTreeMap<_, _> = manifest
        .assets
        .iter()
        .map(|asset| (asset.path.as_str(), asset))
        .collect();
    // Check the whole inventory before reading any asset data. Exact case is essential;
    // two spellings are not interchangeable on a case-sensitive directory.
    if files.iter().any(|(name, _)| {
        name != MANIFEST_FILE && name != SIGNATURE_FILE && !by_path.contains_key(name.as_str())
    }) {
        return Err(PackageError::PayloadInventoryMismatch);
    }
    Ok(manifest)
}

#[cfg(test)]
fn verify_inventory<R: Read>(
    files: &mut [(String, R)],
    trusted: &[[u8; 32]],
) -> Result<VerifiedPackage, PackageError> {
    let manifest = verify_inventory_manifest(files, trusted)?;
    for (name, reader) in files {
        if let Some(asset) = manifest.assets.iter().find(|asset| asset.path == *name) {
            verify_asset(reader, asset)?;
        }
    }
    Ok(VerifiedPackage { manifest })
}

/// Transaction source: authenticated manifest and complete, held original package
/// inventory. Payload bytes are NOT yet verified until each stream is consumed.
/// This is crate-private; the transaction adapter alone supplies a scoped stage
/// writer. It must flush/read back actual stage bytes and must not publish before
/// finish() succeeds. No stale VerifiedPackage snapshot or CopyFile authority.
#[cfg(windows)]
pub(crate) struct PinnedPackage<'a> {
    source: &'a crate::native::NativeRoot,
    files: Vec<(String, crate::native::PinnedFile<'a>)>,
    manifest: VerifiedManifest,
    completed: BTreeSet<String>,
    poisoned: bool,
}

#[cfg(windows)]
fn open_pinned_with<'a>(
    source: &'a crate::native::NativeRoot,
    trusted: &[[u8; 32]],
) -> Result<PinnedPackage<'a>, PackageError> {
    // Core's anchored package inventory refuses nonregular/reparse/alias, duplicate-case,
    // empty descendant directories, named alternate streams and unknown/bounded-out
    // enumeration. Each file keeps its directory ancestors and unique ordinary handle
    // pinned without write/delete sharing.
    let mut files = source
        .open_inventory("", MAX_ROOT_FILES)
        .map_err(|_| PackageError::SourceUnavailable)?
        .ok_or(PackageError::SourceUnavailable)?;
    // These are pinned metadata refusals only; the accepted path still reads and
    // hashes every byte. They prevent oversized physical sources from reaching Read.
    let mut payload_size = 0u64;
    for (name, file) in &files {
        match name.as_str() {
            MANIFEST_FILE if file.len() > MAX_MANIFEST_BYTES as u64 => {
                return Err(PackageError::SizeLimit);
            }
            SIGNATURE_FILE if file.len() != SIGNATURE_BYTES as u64 => {
                return Err(PackageError::InvalidSignature);
            }
            MANIFEST_FILE | SIGNATURE_FILE => (),
            _ => {
                if file.len() > MAX_ASSET_BYTES {
                    return Err(PackageError::SizeLimit);
                }
                payload_size = payload_size
                    .checked_add(file.len())
                    .filter(|n| *n <= MAX_PACKAGE_BYTES)
                    .ok_or(PackageError::SizeLimit)?;
            }
        }
    }
    let manifest = verify_inventory_manifest(&mut files, trusted)?;
    let package = PinnedPackage {
        source,
        files,
        manifest,
        completed: BTreeSet::new(),
        poisoned: false,
    };
    package.verify_source()?;
    Ok(package)
}

#[cfg(windows)]
impl PinnedPackage<'_> {
    pub(crate) fn manifest(&self) -> &VerifiedManifest {
        &self.manifest
    }

    fn verify_source(&self) -> Result<(), PackageError> {
        // Keep every handle alive for the complete independent final walk, then
        // recheck the original pins (including named streams on root/dirs/files).
        let mut after = self
            .source
            .walk_regular("", MAX_ROOT_FILES)
            .map_err(|_| PackageError::SourceChanged)?
            .ok_or(PackageError::SourceChanged)?;
        after.sort_unstable();
        if !self
            .files
            .iter()
            .map(|(path, _)| path.as_str())
            .eq(after.iter().map(String::as_str))
        {
            return Err(PackageError::SourceChanged);
        }
        for (_, file) in &self.files {
            file.verify_package_streams()
                .map_err(|_| PackageError::SourceChanged)?;
        }
        Ok(())
    }

    /// Consume exactly one declared signed asset from its original pinned handle,
    /// checking identity/stream metadata both before and after the actual transfer.
    /// No path traversal or second read/claimed digest is accepted; a failure
    /// permanently poisons this attempt. Unchanged assets may be verified to a sink.
    pub(crate) fn stage_asset(
        &mut self,
        path: &str,
        writer: &mut dyn Write,
    ) -> Result<(), PackageError> {
        if self.poisoned {
            return Err(PackageError::SourceChanged);
        }
        self.poisoned = true;
        if self.completed.contains(path) {
            return Err(PackageError::PayloadInventoryMismatch);
        }
        let asset = self
            .manifest
            .assets
            .iter()
            .find(|a| a.path == path)
            .ok_or(PackageError::PayloadInventoryMismatch)?;
        let (_, file) = self
            .files
            .iter_mut()
            .find(|(name, _)| name == path)
            .ok_or(PackageError::PayloadInventoryMismatch)?;
        file.verify_package_streams()
            .map_err(|_| PackageError::SourceChanged)?;
        stream_asset(file, asset, writer)?;
        file.verify_package_streams()
            .map_err(|_| PackageError::SourceChanged)?;
        self.completed.insert(path.to_owned());
        self.poisoned = false;
        Ok(())
    }

    /// All actual signed bytes passed, the held native source still matches the
    /// complete exact inventory. The returned metadata is NOT a durable receipt
    /// and is not authority for later writes or a different source.
    pub(crate) fn finish(self) -> Result<VerifiedPackage, PackageError> {
        if self.poisoned || self.completed.len() != self.manifest.assets.len() {
            return Err(PackageError::PayloadInventoryMismatch);
        }
        self.verify_source()?;
        Ok(VerifiedPackage {
            manifest: self.manifest,
        })
    }
}

/// Production staging source uses only the compiled, currently empty trust catalog.
#[cfg(windows)]
pub(crate) fn open_pinned_release(
    source: &crate::native::NativeRoot,
) -> Result<PinnedPackage<'_>, PackageError> {
    open_pinned_with(source, TRUSTED_RELEASE_KEYS)
}

#[cfg(all(windows, test))]
fn verify_release_with(
    source: &crate::native::NativeRoot,
    trusted: &[[u8; 32]],
) -> Result<VerifiedPackage, PackageError> {
    let mut package = open_pinned_with(source, trusted)?;
    let paths: Vec<_> = package
        .manifest()
        .assets()
        .iter()
        .map(|asset| asset.path().to_owned())
        .collect();
    for path in paths {
        package.stage_asset(&path, &mut io::sink())?;
    }
    package.finish()
}

/// Windows read-only production entry: fixed metadata and exact declared gge/ payload
/// under one anchored root. There is deliberately no externally supplied trust override.
#[cfg(windows)]
pub fn verify_release(source: &crate::native::NativeRoot) -> Result<VerifiedPackage, PackageError> {
    let mut package = open_pinned_release(source)?;
    let paths: Vec<_> = package
        .manifest()
        .assets()
        .iter()
        .map(|asset| asset.path().to_owned())
        .collect();
    for path in paths {
        package.stage_asset(&path, &mut io::sink())?;
    }
    package.finish()
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    // Public, deterministic TEST ONLY seed. This module is absent in production.
    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0x47; 32])
    }
    pub(super) fn public_key() -> [u8; 32] {
        signing_key().verifying_key().to_bytes()
    }
    pub(super) fn hex(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        bytes
            .iter()
            .flat_map(|b| {
                [
                    DIGITS[(b >> 4) as usize] as char,
                    DIGITS[(b & 15) as usize] as char,
                ]
            })
            .collect()
    }
    pub(crate) fn key_id() -> String {
        hex(&sha256(&public_key()))
    }
    pub(crate) fn sign(raw: &[u8]) -> [u8; SIGNATURE_BYTES] {
        signing_key().sign(raw).to_bytes()
    }
    pub(crate) fn verify_manifest(
        raw: &[u8],
        signature: &[u8],
    ) -> Result<VerifiedManifest, PackageError> {
        verify_manifest_with(raw, signature, &[public_key()])
    }
    pub(crate) fn signed_manifest(files: &[(&str, &[u8])]) -> (Vec<u8>, [u8; SIGNATURE_BYTES]) {
        signed_manifest_version(files, "1.2.3")
    }
    pub(crate) fn signed_manifest_version(
        files: &[(&str, &[u8])],
        release_version: &str,
    ) -> (Vec<u8>, [u8; SIGNATURE_BYTES]) {
        let mut assets: Vec<_> = files
            .iter()
            .map(|(path, bytes)| WireAsset {
                path: (*path).to_owned(),
                bytes: bytes.len() as u64,
                sha256: hex(&sha256(bytes)),
            })
            .collect();
        assets.sort_unstable_by_key(|row| row.path.to_ascii_lowercase());
        let wire = WireManifest {
            schema_version: SCHEMA_VERSION,
            kind: MANIFEST_KIND.to_owned(),
            key_id: key_id(),
            release_version: release_version.to_owned(),
            assets,
        };
        let raw = serde_json::to_vec(&wire).unwrap();
        let signature = sign(&raw);
        (raw, signature)
    }
    #[cfg(windows)]
    pub(crate) fn verify_release(
        source: &crate::native::NativeRoot,
    ) -> Result<VerifiedPackage, PackageError> {
        verify_release_with(source, &[public_key()])
    }
    #[cfg(windows)]
    pub(crate) fn open_pinned_release(
        source: &crate::native::NativeRoot,
    ) -> Result<PinnedPackage<'_>, PackageError> {
        open_pinned_with(source, &[public_key()])
    }
}

#[cfg(test)]
mod tests;
