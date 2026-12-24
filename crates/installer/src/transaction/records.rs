//! Bounded, canonical transaction metadata for the immutable generation layout.
//! These are integrity records, NOT authentication against a party with access
//! to the same user's private data. Actual root/control/lock/file identities,
//! absence, ADS and contents must be re-observed through the native anchor before
//! mutation. Only a pinned, strictly verified release can describe a generation.
use crate::package::{self, PackageError, VerifiedManifest};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;

pub(crate) const MAX_REVISION: u16 = 32;
pub(crate) const MAX_GENERATIONS: usize = 8;
pub(crate) const MAX_RECORD_BYTES: usize = 1024 * 1024;
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecordError {
    SizeLimit,
    InvalidRecord,
    UnsupportedVersion,
    NonCanonical,
    InvalidIdentity,
    ForeignRoot,
    Manifest(PackageError),
    InvalidGeneration,
    InvalidReceipt,
    InvalidIntent,
    InvalidPrepared,
    InvalidPhase,
    Conflict,
    Capacity,
}
impl fmt::Display for RecordError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::SizeLimit => "transaction record size limit",
            Self::InvalidRecord => "invalid transaction record",
            Self::UnsupportedVersion => "unsupported transaction record version",
            Self::NonCanonical => "transaction record not canonical",
            Self::InvalidIdentity => "invalid transaction identity",
            Self::ForeignRoot => "transaction owner/root mismatch",
            Self::Manifest(_) => "transaction manifest not authenticated",
            Self::InvalidGeneration => "invalid generation record",
            Self::InvalidReceipt => "invalid install receipt",
            Self::InvalidIntent => "invalid operation intent",
            Self::InvalidPrepared => "invalid prepared operation",
            Self::InvalidPhase => "invalid journal phase",
            Self::Conflict => "transaction record link conflict",
            Self::Capacity => "transaction history capacity exhausted",
        })
    }
}
impl std::error::Error for RecordError {}
impl From<PackageError> for RecordError {
    fn from(value: PackageError) -> Self {
        Self::Manifest(value)
    }
}

pub(crate) fn record_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|b| {
            [
                HEX[(b >> 4) as usize] as char,
                HEX[(b & 15) as usize] as char,
            ]
        })
        .collect()
}
fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    fn digit(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        }
    }
    if text.len() != 2 * N {
        return None;
    }
    let mut bytes = [0; N];
    for (out, pair) in bytes.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *out = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(bytes)
}
fn serialize_hex<S: Serializer, const N: usize>(bytes: &[u8; N], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&hex(bytes))
}
fn deserialize_hex<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<[u8; N], D::Error> {
    let value = String::deserialize(d)?;
    from_hex(&value)
        .ok_or_else(|| serde::de::Error::custom("invalid lowercase hexadecimal record field"))
}
mod hex32 {
    use super::*;
    pub(super) fn serialize<S: Serializer>(bytes: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        serialize_hex(bytes, s)
    }
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        deserialize_hex(d)
    }
}
mod hex64 {
    use super::*;
    pub(super) fn serialize<S: Serializer>(bytes: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        serialize_hex(bytes, s)
    }
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        deserialize_hex(d)
    }
}
mod optional_hex32 {
    use super::*;
    pub(super) fn serialize<S: Serializer>(
        bytes: &Option<[u8; 32]>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        bytes.as_ref().map(|v| hex(v)).serialize(s)
    }
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<[u8; 32]>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|v| from_hex(&v).ok_or_else(|| serde::de::Error::custom("invalid record digest")))
            .transpose()
    }
}

/// Opaque handle-derived native identity token (or generated v4 owner/operation UUID).
/// Tokens are not filesystem authority. Native operations independently check full IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub(crate) struct Id([u8; 16]);
impl Id {
    pub(crate) fn from_bytes(bytes: [u8; 16]) -> Result<Self, RecordError> {
        if bytes == [0; 16] {
            Err(RecordError::InvalidIdentity)
        } else {
            Ok(Self(bytes))
        }
    }
    pub(crate) const fn as_bytes(self) -> [u8; 16] {
        self.0
    }
    fn is_v4(self) -> bool {
        self.0[6] >> 4 == 4 && self.0[8] & 0xc0 == 0x80
    }
}
impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serialize_hex(&self.0, s)
    }
}
impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bytes = deserialize_hex(d)?;
        Self::from_bytes(bytes).map_err(|_| serde::de::Error::custom("zero transaction identity"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecordPolicy {
    Production,
    #[cfg(test)]
    Fixture,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BuildScope {
    Production,
    #[cfg(test)]
    Fixture,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GameIdentity {
    pub scope: BuildScope,
    pub build: [u16; 4],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Seal {
    pub identity: Id,
    pub bytes: u64,
    #[serde(with = "hex32")]
    pub digest: [u8; 32],
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Owner {
    pub root: Id,
    pub control: Id,
    pub lock: Seal,
    pub install_id: Id,
    pub game: GameIdentity,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileRecord {
    pub path: String,
    pub seal: Seal,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DirRecord {
    pub path: String,
    pub identity: Id,
}
/// A pre-created, empty, independently pinned directory. Only its exact native
/// identity may move from the flat staging container to its recorded destination.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DirMove {
    pub source: DirRecord,
    pub destination: DirRecord,
}

/// Keep exact canonical signed bytes and signature for independent authentication
/// on reopen, not merely a caller-supplied digest or revision number.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestRecord {
    pub release_version: String,
    pub key_id: String,
    #[serde(with = "hex32")]
    pub manifest_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub signature_digest: [u8; 32],
    pub raw_manifest: String,
    #[serde(with = "hex64")]
    pub signature: [u8; 64],
}
impl ManifestRecord {
    pub(crate) fn from_manifest(manifest: &VerifiedManifest) -> Self {
        Self {
            release_version: manifest.release_version().to_owned(),
            key_id: manifest.key_id().to_owned(),
            manifest_digest: manifest.manifest_digest(),
            signature_digest: manifest.signature_digest(),
            // The verified canonical JSON source was already strict UTF-8.
            raw_manifest: String::from_utf8_lossy(manifest.raw_manifest()).into_owned(),
            signature: *manifest.signature(),
        }
    }
    pub(crate) fn release_version(&self) -> &str {
        &self.release_version
    }
    pub(crate) fn manifest_digest(&self) -> [u8; 32] {
        self.manifest_digest
    }
    pub(crate) fn signature_digest(&self) -> [u8; 32] {
        self.signature_digest
    }
    pub(crate) fn verify(&self, policy: RecordPolicy) -> Result<VerifiedManifest, RecordError> {
        let verified = match policy {
            RecordPolicy::Production => {
                package::verify_release_manifest(self.raw_manifest.as_bytes(), &self.signature)
            }
            #[cfg(test)]
            RecordPolicy::Fixture => {
                package::fixture::verify_manifest(self.raw_manifest.as_bytes(), &self.signature)
            }
        }?;
        if verified.release_version() != self.release_version()
            || verified.key_id() != self.key_id
            || verified.manifest_digest() != self.manifest_digest()
            || verified.signature_digest() != self.signature_digest()
            || verified.raw_manifest() != self.raw_manifest.as_bytes()
            || verified.signature() != &self.signature
        {
            return Err(RecordError::Manifest(PackageError::InvalidManifest));
        }
        Ok(verified)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Generation {
    pub generation: u16,
    pub manifest: ManifestRecord,
    /// Logical signed gge/ names, not arbitrary disk paths.
    pub assets: Vec<FileRecord>,
    /// Exact final generation directory paths and original observed identities.
    pub dirs: Vec<DirRecord>,
    /// Explicit absent assets/dirs retained from a checked repair; identity is
    /// NEVER replaced with newly observed bytes at an old owned path.
    pub missing: Vec<String>,
    pub missing_dirs: Vec<String>,
}
impl Generation {
    pub(crate) fn complete(&self) -> bool {
        self.missing.is_empty() && self.missing_dirs.is_empty()
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receipt {
    pub owner: Owner,
    pub revision: u16,
    pub active: Option<u16>,
    pub previous: Option<u16>,
    pub parents: Vec<DirRecord>,
    pub generations: Vec<Generation>,
    #[serde(with = "optional_hex32")]
    pub prior_digest: Option<[u8; 32]>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Install,
    Update,
    Repair,
    Rollback,
    Uninstall,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Intent {
    pub owner: Owner,
    pub revision: u16,
    pub operation: Operation,
    pub operation_dir: Id,
    #[serde(with = "hex32")]
    pub base_receipt_digest: [u8; 32],
    pub desired_manifest: Option<ManifestRecord>,
    pub target_generation: Option<u16>,
    /// All private staging directory identities are observed before intent
    /// publication. Recovery must not adopt a substitute at the same path.
    pub stage_dirs: Vec<DirRecord>,
    pub dir_stage_root: Option<DirRecord>,
    pub directory_moves: Vec<DirMove>,
    pub attempts_root: Option<DirRecord>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Prepared {
    pub owner: Owner,
    pub revision: u16,
    #[serde(with = "hex32")]
    pub intent_digest: [u8; 32],
    pub receipt: Receipt,
    /// Empty directories are created and observed under the operation before
    /// Prepared. The move list binds each identity before any live mkdir/move.
    pub dir_stage_root: Option<DirRecord>,
    pub directory_moves: Vec<DirMove>,
    /// Original stage directories; file IDs in the proposed generation are the
    /// staged leaf IDs preserved by no-replace handle-bound publication.
    pub stage_dirs: Vec<DirRecord>,
    /// Uninstall only: exact prior generations, including recorded absences.
    pub cleanup: Vec<Generation>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Published,
    Verified,
    Cleaned,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PhaseRecord {
    pub owner: Owner,
    pub revision: u16,
    #[serde(with = "hex32")]
    pub intent_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub prepared_digest: [u8; 32],
    #[serde(with = "hex32")]
    pub receipt_digest: [u8; 32],
    pub phase: Phase,
}

fn positive_revision(revision: u16) -> Result<(), RecordError> {
    if revision == 0 {
        return Err(RecordError::InvalidReceipt);
    }
    if revision > MAX_REVISION {
        return Err(RecordError::Capacity);
    }
    Ok(())
}
fn unique_id(ids: &mut BTreeSet<Id>, id: Id) -> Result<(), RecordError> {
    if ids.insert(id) {
        Ok(())
    } else {
        Err(RecordError::InvalidIdentity)
    }
}
fn owner_ids(owner: &Owner) -> [Id; 3] {
    [owner.root, owner.control, owner.lock.identity]
}
fn validate_owner(owner: &Owner, policy: RecordPolicy) -> Result<(), RecordError> {
    if !owner.install_id.is_v4()
        || owner.game.build == [0; 4]
        || owner.lock.bytes > MAX_RECORD_BYTES as u64
    {
        return Err(RecordError::InvalidIdentity);
    }
    match (policy, owner.game.scope) {
        (RecordPolicy::Production, BuildScope::Production) => (),
        #[cfg(test)]
        (RecordPolicy::Fixture, BuildScope::Fixture) if owner.game.build == [1, 2, 3, 4] => (),
        #[cfg(test)]
        _ => return Err(RecordError::ForeignRoot),
    }
    let mut ids = BTreeSet::new();
    for id in owner_ids(owner) {
        unique_id(&mut ids, id)?;
    }
    Ok(())
}

pub(crate) fn generation_root(generation: u16) -> String {
    format!("gge/generations/g{generation:04}")
}
pub(crate) fn physical_asset_path(generation: u16, logical: &str) -> Result<String, RecordError> {
    positive_revision(generation)?;
    package::path_key(logical).map_err(RecordError::Manifest)?;
    let tail = logical
        .strip_prefix("gge/")
        .ok_or(RecordError::InvalidGeneration)?;
    Ok(format!("{}/{tail}", generation_root(generation)))
}
fn sorted_paths(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut paths: Vec<_> = paths.into_iter().collect();
    paths.sort_unstable_by_key(|p| p.to_ascii_lowercase());
    paths.dedup();
    paths
}
fn directory_paths(root: &str, files: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut paths = vec![root.to_owned()];
    for file in files {
        for (i, _) in file.match_indices('/') {
            if i >= root.len() {
                paths.push(file[..i].to_owned());
            }
        }
    }
    sorted_paths(paths)
}
fn expected_generation_dirs(generation: &Generation) -> Result<Vec<String>, RecordError> {
    let root = generation_root(generation.generation);
    let paths = generation
        .assets
        .iter()
        .map(|asset| physical_asset_path(generation.generation, &asset.path))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(directory_paths(&root, paths))
}
fn expected_stage_dirs(revision: u16, generation: &Generation) -> Vec<String> {
    let base = format!("gge-install-state/t{revision:04}/stage");
    let mut paths = directory_paths(
        &format!("{base}/gge"),
        generation
            .assets
            .iter()
            .map(|asset| format!("{base}/{}", asset.path)),
    );
    paths.push(base);
    sorted_paths(paths)
}
fn directory_move_destinations(receipt: &Receipt, new: &Generation) -> Vec<DirRecord> {
    let mut dirs = Vec::new();
    // Only the genesis receipt lacks the two owned live parents. Reinstall
    // after uninstall preserves those parent identities, never re-adopts them.
    if receipt.revision == 1 {
        dirs.extend(receipt.parents.iter().cloned());
    }
    dirs.extend(new.dirs.iter().cloned());
    dirs.sort_unstable_by_key(|dir| (dir.path.matches('/').count(), dir.path.to_ascii_lowercase()));
    dirs
}
fn directory_stage_path(revision: u16) -> String {
    format!("gge-install-state/t{revision:04}/dirs")
}
fn exact_dirs(dirs: &[DirRecord], expected: &[String]) -> bool {
    dirs.iter()
        .map(|d| d.path.as_str())
        .eq(expected.iter().map(String::as_str))
}
fn ordered_subset(values: &[String], universe: &[String]) -> bool {
    let mut iter = universe.iter();
    values.iter().all(|value| iter.any(|path| path == value))
}
fn beneath(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|tail| tail.starts_with('/'))
}
fn validate_generation(generation: &Generation, policy: RecordPolicy) -> Result<(), RecordError> {
    positive_revision(generation.generation)?;
    let verified = generation.manifest.verify(policy)?;
    if generation.assets.len() != verified.assets().len() {
        return Err(RecordError::InvalidGeneration);
    }
    let mut ids = BTreeSet::new();
    for (record, asset) in generation.assets.iter().zip(verified.assets()) {
        if record.path != asset.path()
            || record.seal.bytes != asset.size()
            || record.seal.digest != asset.digest()
        {
            return Err(RecordError::InvalidGeneration);
        }
        unique_id(&mut ids, record.seal.identity)?;
    }
    let dirs = expected_generation_dirs(generation)?;
    if !exact_dirs(&generation.dirs, &dirs) {
        return Err(RecordError::InvalidGeneration);
    }
    for dir in &generation.dirs {
        unique_id(&mut ids, dir.identity)?;
    }
    let logical: Vec<_> = generation
        .assets
        .iter()
        .map(|file| file.path.clone())
        .collect();
    if !ordered_subset(&generation.missing, &logical)
        || !ordered_subset(&generation.missing_dirs, &dirs)
    {
        return Err(RecordError::InvalidGeneration);
    }
    for absent_dir in &generation.missing_dirs {
        if dirs
            .iter()
            .any(|d| beneath(d, absent_dir) && !generation.missing_dirs.contains(d))
        {
            return Err(RecordError::InvalidGeneration);
        }
        for file in &generation.assets {
            let physical = physical_asset_path(generation.generation, &file.path)?;
            if beneath(&physical, absent_dir) && !generation.missing.contains(&file.path) {
                return Err(RecordError::InvalidGeneration);
            }
        }
    }
    Ok(())
}
fn generation_ids(generation: &Generation) -> impl Iterator<Item = Id> + '_ {
    generation
        .assets
        .iter()
        .map(|a| a.seal.identity)
        .chain(generation.dirs.iter().map(|d| d.identity))
}
fn receipt_ids(receipt: &Receipt) -> impl Iterator<Item = Id> + '_ {
    owner_ids(&receipt.owner)
        .into_iter()
        .chain(receipt.parents.iter().map(|d| d.identity))
        .chain(receipt.generations.iter().flat_map(generation_ids))
}
fn selected_generation(receipt: &Receipt, id: u16) -> Option<&Generation> {
    receipt.generations.iter().find(|g| g.generation == id)
}
fn validate_receipt(receipt: &Receipt, policy: RecordPolicy) -> Result<(), RecordError> {
    validate_owner(&receipt.owner, policy)?;
    if receipt.revision > MAX_REVISION || receipt.generations.len() > MAX_GENERATIONS {
        return Err(RecordError::Capacity);
    }
    if receipt.revision == 0 {
        if receipt.active.is_some()
            || receipt.previous.is_some()
            || !receipt.parents.is_empty()
            || !receipt.generations.is_empty()
            || receipt.prior_digest.is_some()
        {
            return Err(RecordError::InvalidReceipt);
        }
        return Ok(());
    }
    if receipt.prior_digest.is_none()
        || receipt.prior_digest == Some([0; 32])
        || !receipt
            .parents
            .iter()
            .map(|d| d.path.as_str())
            .eq(["gge", "gge/generations"])
    {
        return Err(RecordError::InvalidReceipt);
    }
    if receipt.active.is_none() {
        if receipt.previous.is_some() || !receipt.generations.is_empty() {
            return Err(RecordError::InvalidReceipt);
        }
    } else {
        for selected in [receipt.active, receipt.previous].into_iter().flatten() {
            if !selected_generation(receipt, selected).is_some_and(Generation::complete) {
                return Err(RecordError::InvalidReceipt);
            }
        }
        if receipt.active == receipt.previous {
            return Err(RecordError::InvalidReceipt);
        }
    }
    let mut last = 0;
    for generation in &receipt.generations {
        if generation.generation <= last || generation.generation > receipt.revision {
            return Err(RecordError::InvalidReceipt);
        }
        last = generation.generation;
        validate_generation(generation, policy)?;
    }
    let mut ids = BTreeSet::new();
    for id in receipt_ids(receipt) {
        unique_id(&mut ids, id)?;
    }
    Ok(())
}
fn validate_intent(intenta: &Intent, policy: RecordPolicy) -> Result<(), RecordError> {
    validate_owner(&intenta.owner, policy)?;
    positive_revision(intenta.revision)?;
    if intenta.base_receipt_digest == [0; 32]
        || owner_ids(&intenta.owner).contains(&intenta.operation_dir)
    {
        return Err(RecordError::InvalidIntent);
    }
    match intenta.operation {
        Operation::Install | Operation::Update | Operation::Repair => {
            if intenta.target_generation != Some(intenta.revision) {
                return Err(RecordError::InvalidIntent);
            }
            let manifest = intenta
                .desired_manifest
                .as_ref()
                .ok_or(RecordError::InvalidIntent)?
                .verify(policy)?;
            let revision = intenta.revision;
            let stage_base = format!("gge-install-state/t{revision:04}/stage");
            let mut stage_paths = directory_paths(
                &format!("{stage_base}/gge"),
                manifest
                    .assets()
                    .iter()
                    .map(|asset| format!("{stage_base}/{}", asset.path())),
            );
            stage_paths.push(stage_base);
            if !exact_dirs(&intenta.stage_dirs, &sorted_paths(stage_paths)) {
                return Err(RecordError::InvalidIntent);
            }
            let directory_stage = intenta
                .dir_stage_root
                .as_ref()
                .ok_or(RecordError::InvalidIntent)?;
            let attempts = intenta
                .attempts_root
                .as_ref()
                .ok_or(RecordError::InvalidIntent)?;
            if directory_stage.path != directory_stage_path(revision)
                || attempts.path != format!("gge-install-state/t{revision:04}/attempts")
            {
                return Err(RecordError::InvalidIntent);
            }
            let generation_paths = manifest
                .assets()
                .iter()
                .map(|asset| physical_asset_path(revision, asset.path()))
                .collect::<Result<Vec<_>, _>>()?;
            let mut destinations = directory_paths(&generation_root(revision), generation_paths);
            if revision == 1 {
                destinations.extend(["gge".to_owned(), "gge/generations".to_owned()]);
            }
            destinations.sort_unstable_by_key(|path| {
                (path.matches('/').count(), path.to_ascii_lowercase())
            });
            if intenta.directory_moves.len() != destinations.len() {
                return Err(RecordError::InvalidIntent);
            }
            let mut ids: BTreeSet<_> = owner_ids(&intenta.owner).into_iter().collect();
            unique_id(&mut ids, intenta.operation_dir)?;
            unique_id(&mut ids, directory_stage.identity)?;
            unique_id(&mut ids, attempts.identity)?;
            for dir in &intenta.stage_dirs {
                unique_id(&mut ids, dir.identity)?;
            }
            for (index, (movement, destination)) in
                intenta.directory_moves.iter().zip(destinations).enumerate()
            {
                if movement.destination.path != destination
                    || movement.source.path != format!("{}/d{index:04}", directory_stage.path)
                    || movement.source.identity != movement.destination.identity
                {
                    return Err(RecordError::InvalidIntent);
                }
                unique_id(&mut ids, movement.source.identity)?;
            }
        }
        Operation::Rollback => {
            if !intenta
                .target_generation
                .is_some_and(|n| n > 0 && n < intenta.revision)
                || intenta.desired_manifest.is_some()
            {
                return Err(RecordError::InvalidIntent);
            }
        }
        Operation::Uninstall => {
            if intenta.target_generation.is_some() || intenta.desired_manifest.is_some() {
                return Err(RecordError::InvalidIntent);
            }
        }
    }
    if matches!(
        intenta.operation,
        Operation::Rollback | Operation::Uninstall
    ) && (!intenta.stage_dirs.is_empty()
        || intenta.dir_stage_root.is_some()
        || !intenta.directory_moves.is_empty()
        || intenta.attempts_root.is_some())
    {
        return Err(RecordError::InvalidIntent);
    }
    Ok(())
}
fn validate_prepared_shape(prepared: &Prepared, policy: RecordPolicy) -> Result<(), RecordError> {
    validate_owner(&prepared.owner, policy)?;
    positive_revision(prepared.revision)?;
    validate_receipt(&prepared.receipt, policy)?;
    if prepared.owner != prepared.receipt.owner
        || prepared.revision != prepared.receipt.revision
        || prepared.intent_digest == [0; 32]
    {
        return Err(RecordError::InvalidPrepared);
    }
    if prepared.receipt.active == Some(prepared.revision) {
        let new = selected_generation(&prepared.receipt, prepared.revision)
            .ok_or(RecordError::InvalidPrepared)?;
        if !exact_dirs(
            &prepared.stage_dirs,
            &expected_stage_dirs(prepared.revision, new),
        ) {
            return Err(RecordError::InvalidPrepared);
        }
        let directory_stage = prepared
            .dir_stage_root
            .as_ref()
            .ok_or(RecordError::InvalidPrepared)?;
        if directory_stage.path != directory_stage_path(prepared.revision) {
            return Err(RecordError::InvalidPrepared);
        }
        let expected = directory_move_destinations(&prepared.receipt, new);
        if prepared.directory_moves.len() != expected.len() {
            return Err(RecordError::InvalidPrepared);
        }
        for (index, (movement, destination)) in
            prepared.directory_moves.iter().zip(expected).enumerate()
        {
            if movement.destination != destination
                || movement.source.path != format!("{}/d{index:04}", directory_stage.path)
                || movement.source.identity != destination.identity
            {
                return Err(RecordError::InvalidPrepared);
            }
        }
    } else if !prepared.stage_dirs.is_empty()
        || prepared.dir_stage_root.is_some()
        || !prepared.directory_moves.is_empty()
    {
        return Err(RecordError::InvalidPrepared);
    }
    if !prepared.cleanup.is_empty() {
        if prepared.receipt.active.is_some()
            || !prepared.stage_dirs.is_empty()
            || prepared.cleanup.len() > MAX_GENERATIONS
        {
            return Err(RecordError::InvalidPrepared);
        }
        let mut last = 0;
        for generation in &prepared.cleanup {
            if generation.generation <= last || generation.generation >= prepared.revision {
                return Err(RecordError::InvalidPrepared);
            }
            last = generation.generation;
            validate_generation(generation, policy)?;
        }
    }
    let mut ids: BTreeSet<_> = receipt_ids(&prepared.receipt).collect();
    for dir in &prepared.stage_dirs {
        unique_id(&mut ids, dir.identity)?;
    }
    if let Some(dir) = &prepared.dir_stage_root {
        unique_id(&mut ids, dir.identity)?;
    }
    // Move source IDs intentionally equal the checked, already unique receipt
    // destination IDs. The source paths are exact, distinct flat children.
    for generation in &prepared.cleanup {
        for id in generation_ids(generation) {
            unique_id(&mut ids, id)?;
        }
    }
    Ok(())
}
fn validate_phase(phase: &PhaseRecord, policy: RecordPolicy) -> Result<(), RecordError> {
    validate_owner(&phase.owner, policy)?;
    positive_revision(phase.revision)?;
    if [
        phase.intent_digest,
        phase.prepared_digest,
        phase.receipt_digest,
    ]
    .contains(&[0; 32])
    {
        return Err(RecordError::InvalidPhase);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Owner,
    Receipt,
    Intent,
    Prepared,
    Phase,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    schema_version: u32,
    kind: Kind,
    record: T,
}
#[derive(Deserialize)]
struct Header {
    schema_version: u32,
}
fn encode<T: Serialize>(record: &T, kind: Kind) -> Result<Vec<u8>, RecordError> {
    let bytes = serde_json::to_vec(&Envelope {
        schema_version: VERSION,
        kind,
        record,
    })
    .map_err(|_| RecordError::InvalidRecord)?;
    if bytes.len() > MAX_RECORD_BYTES {
        return Err(RecordError::SizeLimit);
    }
    Ok(bytes)
}
fn decode<T: Serialize + DeserializeOwned>(bytes: &[u8], kind: Kind) -> Result<T, RecordError> {
    if bytes.len() > MAX_RECORD_BYTES {
        return Err(RecordError::SizeLimit);
    }
    if bytes.first() != Some(&b'{') {
        return Err(RecordError::InvalidRecord);
    }
    let header: Header = serde_json::from_slice(bytes).map_err(|_| RecordError::InvalidRecord)?;
    if header.schema_version != VERSION {
        return Err(RecordError::UnsupportedVersion);
    }
    let wire: Envelope<T> =
        serde_json::from_slice(bytes).map_err(|_| RecordError::InvalidRecord)?;
    if wire.kind != kind {
        return Err(RecordError::InvalidRecord);
    }
    if encode(&wire.record, kind)? != bytes {
        return Err(RecordError::NonCanonical);
    }
    Ok(wire.record)
}
macro_rules! codec {
    ($enc:ident,$dec:ident,$ty:ty,$kind:ident,$validate:ident) => {
        pub(crate) fn $enc(record: &$ty, policy: RecordPolicy) -> Result<Vec<u8>, RecordError> {
            $validate(record, policy)?;
            encode(record, Kind::$kind)
        }
        pub(crate) fn $dec(bytes: &[u8], policy: RecordPolicy) -> Result<$ty, RecordError> {
            let record = decode(bytes, Kind::$kind)?;
            $validate(&record, policy)?;
            Ok(record)
        }
    };
}
codec!(encode_owner, decode_owner, Owner, Owner, validate_owner);
codec!(
    encode_receipt,
    decode_receipt,
    Receipt,
    Receipt,
    validate_receipt
);
codec!(
    encode_intent,
    decode_intent,
    Intent,
    Intent,
    validate_intent
);
codec!(
    encode_prepared,
    decode_prepared,
    Prepared,
    Prepared,
    validate_prepared_shape
);
codec!(
    encode_phase,
    decode_phase,
    PhaseRecord,
    Phase,
    validate_phase
);

fn release_components(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let result = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(result)
}
fn newer_release(old: &ManifestRecord, new: &ManifestRecord) -> bool {
    match (
        release_components(old.release_version()),
        release_components(new.release_version()),
    ) {
        (Some(old), Some(new)) => new > old,
        _ => false,
    }
}

fn immutable_generation(old: &Generation, new: &Generation) -> bool {
    old.generation == new.generation
        && old.manifest == new.manifest
        && old.assets == new.assets
        && old.dirs == new.dirs
}
fn retained_missing(old: &Generation, new: &Generation) -> bool {
    immutable_generation(old, new)
        && ordered_subset(&old.missing, &new.missing)
        && ordered_subset(&old.missing_dirs, &new.missing_dirs)
}

/// Link adjacent immutable receipts. This verifies canonical bytes/owner/revision and
/// does not authorize file changes. validate_prepared additionally checks operation policy.
pub(crate) fn validate_history_link(
    prior: &Receipt,
    next: &Receipt,
    policy: RecordPolicy,
) -> Result<(), RecordError> {
    validate_receipt(prior, policy)?;
    validate_receipt(next, policy)?;
    if prior.owner != next.owner {
        return Err(RecordError::ForeignRoot);
    }
    if prior.revision.checked_add(1) != Some(next.revision)
        || next.prior_digest != Some(record_digest(&encode_receipt(prior, policy)?))
    {
        return Err(RecordError::Conflict);
    }
    if prior.revision != 0 && prior.parents != next.parents {
        return Err(RecordError::Conflict);
    }
    if next.active.is_some() {
        if next.generations.len() < prior.generations.len()
            || next.generations.len() > prior.generations.len() + 1
        {
            return Err(RecordError::Conflict);
        }
        if !prior
            .generations
            .iter()
            .zip(&next.generations)
            .all(|(old, new)| retained_missing(old, new))
        {
            return Err(RecordError::Conflict);
        }
        if next.generations.len() > prior.generations.len()
            && next.generations.last().map(|g| g.generation) != Some(next.revision)
        {
            return Err(RecordError::Conflict);
        }
    }
    Ok(())
}

/// Bind prepared staging provenance to the exact earlier intent, including
/// the attempts container (which is not a live receipt-owned directory).
fn validate_stage_binding(intent: &Intent, prepared: &Prepared) -> Result<(), RecordError> {
    if intent.stage_dirs != prepared.stage_dirs
        || intent.dir_stage_root != prepared.dir_stage_root
        || intent.directory_moves != prepared.directory_moves
        || intent.attempts_root.as_ref().is_some_and(|attempts| {
            receipt_ids(&prepared.receipt)
                .chain(prepared.cleanup.iter().flat_map(generation_ids))
                .any(|id| id == attempts.identity)
        })
    {
        return Err(RecordError::InvalidPrepared);
    }
    Ok(())
}

/// Check exact prior/new snapshots and allowed immutable-generation transition.
/// Physical staging, no-replace publication, missing evidence and cleanup remain
/// separately checked by the anchored state machine.
pub(crate) fn validate_prepared(
    intent: &Intent,
    prepared: &Prepared,
    prior: &Receipt,
    policy: RecordPolicy,
) -> Result<(), RecordError> {
    validate_intent(intent, policy)?;
    validate_prepared_shape(prepared, policy)?;
    validate_history_link(prior, &prepared.receipt, policy)?;
    if intent.owner != prepared.owner || intent.owner != prior.owner {
        return Err(RecordError::ForeignRoot);
    }
    if intent.revision != prepared.revision
        || intent.base_receipt_digest != record_digest(&encode_receipt(prior, policy)?)
        || prepared.intent_digest != record_digest(&encode_intent(intent, policy)?)
        || prepared.receipt.prior_digest != Some(intent.base_receipt_digest)
    {
        return Err(RecordError::Conflict);
    }
    validate_stage_binding(intent, prepared)?;
    if receipt_ids(prior)
        .chain(receipt_ids(&prepared.receipt))
        .chain(prepared.stage_dirs.iter().map(|d| d.identity))
        .chain(prepared.dir_stage_root.iter().map(|d| d.identity))
        .any(|id| id == intent.operation_dir)
    {
        return Err(RecordError::InvalidPrepared);
    }
    let prior_ids: BTreeSet<_> = receipt_ids(prior).collect();
    if intent
        .stage_dirs
        .iter()
        .chain(intent.dir_stage_root.iter())
        .chain(intent.attempts_root.iter())
        .chain(
            intent
                .directory_moves
                .iter()
                .map(|movement| &movement.source),
        )
        .any(|dir| prior_ids.contains(&dir.identity))
    {
        return Err(RecordError::InvalidPrepared);
    }
    let next = &prepared.receipt;
    match intent.operation {
        Operation::Install | Operation::Update | Operation::Repair => {
            if next.active != Some(intent.revision)
                || next.generations.len() != prior.generations.len() + 1
                || prepared.stage_dirs.is_empty()
                || prepared.dir_stage_root.is_none()
                || prepared.directory_moves.is_empty()
                || !prepared.cleanup.is_empty()
            {
                return Err(RecordError::InvalidPrepared);
            }
            let new =
                selected_generation(next, intent.revision).ok_or(RecordError::InvalidPrepared)?;
            if Some(&new.manifest) != intent.desired_manifest.as_ref() || !new.complete() {
                return Err(RecordError::InvalidPrepared);
            }
            // Bind the new directory set specifically to prior/new ownership:
            // parent moves are legal iff the prior has no recorded live parents.
            let expected_count = new.dirs.len()
                + if prior.parents.is_empty() {
                    next.parents.len()
                } else {
                    0
                };
            if prepared.directory_moves.len() != expected_count {
                return Err(RecordError::InvalidPrepared);
            }
            match intent.operation {
                Operation::Install => {
                    if prior.active.is_some()
                        || !prior.generations.is_empty()
                        || next.previous.is_some()
                    {
                        return Err(RecordError::InvalidPrepared);
                    }
                }
                Operation::Update => {
                    let old = prior
                        .active
                        .and_then(|id| selected_generation(prior, id))
                        .ok_or(RecordError::InvalidPrepared)?;
                    if !newer_release(&old.manifest, &new.manifest)
                        || next.previous != prior.active
                        || prior
                            .generations
                            .iter()
                            .zip(&next.generations)
                            .any(|(a, b)| a != b)
                    {
                        return Err(RecordError::InvalidPrepared);
                    }
                }
                Operation::Repair => {
                    let old = prior
                        .active
                        .and_then(|id| selected_generation(prior, id))
                        .ok_or(RecordError::InvalidPrepared)?;
                    if new.manifest != old.manifest {
                        return Err(RecordError::InvalidPrepared);
                    }
                    for (a, b) in prior.generations.iter().zip(&next.generations) {
                        if a.generation == old.generation {
                            if !retained_missing(a, b) {
                                return Err(RecordError::InvalidPrepared);
                            }
                        } else if a != b {
                            return Err(RecordError::InvalidPrepared);
                        }
                    }
                    if next.previous.is_some()
                        && next.previous != prior.active
                        && next.previous != prior.previous
                    {
                        return Err(RecordError::InvalidPrepared);
                    }
                }
                _ => unreachable!("closed new-generation operations"),
            }
        }
        Operation::Rollback => {
            if prior.active.is_none()
                || intent.target_generation != prior.previous
                || next.active != intent.target_generation
                || next.previous != prior.active
                || next.generations != prior.generations
                || !prepared.stage_dirs.is_empty()
                || !prepared.cleanup.is_empty()
            {
                return Err(RecordError::InvalidPrepared);
            }
        }
        Operation::Uninstall => {
            if prior.active.is_none()
                || next.active.is_some()
                || !next.generations.is_empty()
                || !prepared.stage_dirs.is_empty()
                || prepared.cleanup != prior.generations
            {
                return Err(RecordError::InvalidPrepared);
            }
        }
    }
    Ok(())
}

/// A valid prefix is a recoverable journal description, NOT a completed operation.
/// Even all three markers do not prove a receipt was durably appended: the
/// caller must observe the exact receipt and independently check actual disk state.
pub(crate) fn validate_phases(
    intent: &Intent,
    prepared: &Prepared,
    phases: &[PhaseRecord],
    policy: RecordPolicy,
) -> Result<(), RecordError> {
    validate_intent(intent, policy)?;
    validate_prepared_shape(prepared, policy)?;
    validate_stage_binding(intent, prepared)?;
    let intent_digest = record_digest(&encode_intent(intent, policy)?);
    let prepared_digest = record_digest(&encode_prepared(prepared, policy)?);
    let receipt_digest = record_digest(&encode_receipt(&prepared.receipt, policy)?);
    if intent.owner != prepared.owner {
        return Err(RecordError::ForeignRoot);
    }
    if intent.revision != prepared.revision
        || prepared.intent_digest != intent_digest
        || prepared.receipt.prior_digest != Some(intent.base_receipt_digest)
        || phases.len() > 3
    {
        return Err(RecordError::InvalidPhase);
    }
    for (phase, expected) in phases
        .iter()
        .zip([Phase::Published, Phase::Verified, Phase::Cleaned])
    {
        validate_phase(phase, policy)?;
        if phase.owner != intent.owner {
            return Err(RecordError::ForeignRoot);
        }
        if phase.revision != intent.revision
            || phase.phase != expected
            || phase.intent_digest != intent_digest
            || phase.prepared_digest != prepared_digest
            || phase.receipt_digest != receipt_digest
        {
            return Err(RecordError::InvalidPhase);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
