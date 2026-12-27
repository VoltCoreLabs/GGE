//! A bounded append-only local store for legacy single presets and complete profile catalogs.
//! The caller supplies its trusted application-data parent (not an arbitrary user input).
//! The store itself creates a fixed private child and never replaces or removes a file.
mod anchor;
mod managed;

use super::catalog::{Catalog, MAX_CATALOG_BYTES, ProfileId};
use super::{MAX_DOCUMENT_BYTES, Preset};
use anchor::{Dir, DirectoryIdentity};
pub use managed::MANAGER_APP_ID;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

const CHILD: &str = "gge-preset-history-v1";
const ID: &str = "owner";
const MAGIC: &str = "GGE local preset 1";
const LIMIT: usize = MAX_CATALOG_BYTES + 128;
pub const MAX_REVISIONS: u16 = 128;
pub const MAX_STAGE_SLOTS: u16 = 256;

/// Generated store identity, not authentication against a party with access to private app data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Identity(Uuid);
impl Identity {
    pub fn from_bytes(raw: [u8; 16]) -> Self {
        Self(Uuid::from_bytes(raw))
    }
    pub fn as_bytes(self) -> [u8; 16] {
        *self.0.as_bytes()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Version {
    id: Identity,
    seq: u16,
}
impl Version {
    pub fn revision(self) -> u16 {
        self.seq
    }
}
pub struct Snapshot {
    pub version: Version,
    pub preset: Option<Preset>,
}

/// The exact record kind at one revision. Empty is revision zero, not a default preset.
#[derive(Clone, PartialEq)]
pub enum CatalogState {
    Empty,
    Legacy(Preset),
    Catalog(Catalog),
}
pub struct CatalogSnapshot {
    pub version: Version,
    pub state: CatalogState,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Durability {
    /// Synced data plus directory after publication on Linux; subject to local filesystem guarantees.
    FileAndDirectorySynced,
    /// Synced data and no-clobber publication; no power-loss metadata promise on Windows.
    FileSyncedAndVisible,
}
pub struct Receipt {
    pub version: Version,
    pub durability: Durability,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    AlreadyExists,
    WrongStore,
    Corrupt,
    Conflict,
    Capacity,
    /// A legacy operation cannot edit a complete catalogue, or a catalogue operation
    /// was invoked before explicit initialization.
    WrongRecord,
    InvalidRevision,
    Io,
    /// Publication already happened. Reopen and inspect; never retry the write blindly.
    PublicationUncertain,
}

pub struct Store {
    directory: Arc<Dir>,
    id: Identity,
}
struct Payload {
    bytes: Vec<u8>,
    state: CatalogState,
}

/// Opaque, bounded read-only authority for a single earlier record. Exact
/// validated bytes (including owner and revision headers) are retained only
/// in memory; no serializable command or external identifier can mint it.
#[derive(Clone)]
pub struct HistoricalRestoreReceipt {
    expected: Version,
    revision: u16,
    directory: Arc<Dir>,
    directory_identity: DirectoryIdentity,
    current: Arc<[u8]>,
    chosen: Arc<[u8]>,
}
impl std::fmt::Debug for HistoricalRestoreReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoricalRestoreReceipt")
            .finish_non_exhaustive()
    }
}

/// One-use, read-only native proof of the exact current catalogue and one
/// explicitly reviewed inactive custom. No externally constructible or
/// serializable authority; dropping it releases the retained directory pin.
pub struct InactiveRemovalReceipt {
    expected: Version,
    directory: Arc<Dir>,
    directory_identity: DirectoryIdentity,
    current: Vec<u8>,
    profile: ProfileId,
    name: String,
}
impl std::fmt::Debug for InactiveRemovalReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InactiveRemovalReceipt")
            .finish_non_exhaustive()
    }
}

fn leaf(rev: u16) -> String {
    format!("rev-{rev:03}.gge")
}
fn marker(id: Identity) -> String {
    format!("{MAGIC}\n{}\n", id.0.simple())
}
fn header(id: Identity, rev: u16) -> String {
    format!("{}{}\n", marker(id), rev)
}
fn bounded(file: &mut std::fs::File) -> Result<Vec<u8>, Error> {
    bounded_at(file, LIMIT)
}
fn bounded_at(file: &mut std::fs::File, limit: usize) -> Result<Vec<u8>, Error> {
    let len = file.metadata().map_err(|_| Error::Io)?.len();
    if len > limit as u64 {
        return Err(Error::Corrupt);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() > limit {
        return Err(Error::Corrupt);
    }
    Ok(bytes)
}
fn write_stage(mut file: std::fs::File, bytes: &[u8]) -> Result<(), Error> {
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| Error::Io)
    // Take ownership to close the only writable handle before readback/publication.
}
fn parse(bytes: Vec<u8>, id: Identity, seq: u16) -> Result<Payload, Error> {
    let raw = bytes
        .strip_prefix(header(id, seq).as_bytes())
        .ok_or(Error::Corrupt)?;
    let state = if Catalog::is_record(raw) {
        CatalogState::Catalog(Catalog::decode_record(raw).map_err(|_| Error::Corrupt)?)
    } else {
        CatalogState::Legacy(Preset::from_json(raw).map_err(|_| Error::Corrupt)?)
    };
    Ok(Payload { bytes, state })
}

impl Store {
    /// Exclusive creation; refuses any pre-existing child, even if it happens to contain valid data.
    pub fn create(app_parent: &Path) -> Result<Self, Error> {
        let root = Dir::parent(app_parent).map_err(|_| Error::Io)?;
        Self::create_at(&root, Identity(Uuid::new_v4()), |_| {})
    }
    fn create_at(
        root: &Dir,
        id: Identity,
        mut point: impl FnMut(CreatePhase),
    ) -> Result<Self, Error> {
        let directory = root.child(CHILD, true).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                Error::AlreadyExists
            } else {
                Error::Io
            }
        })?;
        point(CreatePhase::ChildCreated);
        let file = directory.create(ID).map_err(|_| Error::Io)?;
        write_stage(file, marker(id).as_bytes())?;
        point(CreatePhase::MarkerFlushed);
        directory.sync().map_err(|_| Error::Io)?;
        Ok(Self {
            directory: Arc::new(directory),
            id,
        })
    }
    /// Reopen only an application-owned directory with the expected previously retained identity.
    pub fn open(app_parent: &Path, id: Identity) -> Result<Self, Error> {
        let root = Dir::parent(app_parent).map_err(|_| Error::Io)?;
        Self::open_at(&root, id)
    }
    fn open_at(root: &Dir, id: Identity) -> Result<Self, Error> {
        let directory = root.child(CHILD, false).map_err(|_| Error::Io)?;
        let mut f = directory.read(ID).map_err(|_| Error::WrongStore)?;
        if bounded_at(&mut f, MAX_DOCUMENT_BYTES + 128)? != marker(id).as_bytes() {
            return Err(Error::WrongStore);
        }
        Ok(Self {
            directory: Arc::new(directory),
            id,
        })
    }
    pub fn identity(&self) -> Identity {
        self.id
    }
    fn version(&self, seq: u16) -> Version {
        Version { id: self.id, seq }
    }
    fn payload(&self, seq: u16) -> Result<Option<Payload>, Error> {
        let mut f = match self.directory.read(&leaf(seq)) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Corrupt),
        };
        parse(bounded(&mut f)?, self.id, seq).map(Some)
    }
    /// Reads only the bounded revision namespace; no unrelated filename is opened or enumerated.
    /// All published records must validate and form a contiguous prefix.
    pub fn catalog_snapshot(&self) -> Result<CatalogSnapshot, Error> {
        let mut current = CatalogSnapshot {
            version: self.version(0),
            state: CatalogState::Empty,
        };
        let mut gap = None;
        for seq in 1..=MAX_REVISIONS {
            let Some(payload) = self.payload(seq)? else {
                gap.get_or_insert(seq);
                continue;
            };
            if let Some(first_missing) = gap {
                // A concurrent writer may have appended a contiguous prefix during this scan.
                // Return the older snapshot observed at the first missing slot.
                if self.payload(first_missing)?.is_some() {
                    return Ok(current);
                }
                return Err(Error::Corrupt);
            }
            current = CatalogSnapshot {
                version: self.version(seq),
                state: payload.state,
            };
        }
        Ok(current)
    }
    /// Compatibility API: refuse a catalogue rather than exposing a lossy single-preset view.
    pub fn current(&self) -> Result<Snapshot, Error> {
        let current = self.catalog_snapshot()?;
        let preset = match current.state {
            CatalogState::Empty => None,
            CatalogState::Legacy(preset) => Some(preset),
            CatalogState::Catalog(_) => return Err(Error::WrongRecord),
        };
        Ok(Snapshot {
            version: current.version,
            preset,
        })
    }
    /// Compatibility: explicit read of one individually valid legacy record. Does not mutate
    /// files or silently fall back. Use RecoveryReader for contiguous catalogue recovery.
    pub fn at_revision(&self, seq: u16) -> Result<Option<Preset>, Error> {
        if seq == 0 || seq > MAX_REVISIONS {
            return Ok(None);
        }
        match self.payload(seq)?.map(|p| p.state) {
            None => Ok(None),
            Some(CatalogState::Legacy(preset)) => Ok(Some(preset)),
            Some(_) => Err(Error::WrongRecord),
        }
    }
    pub fn save(&self, expected: Version, preset: &Preset) -> Result<Receipt, Error> {
        self.save_inner(expected, preset, |_| {})
    }
    fn checked_snapshot(&self, expected: Version) -> Result<CatalogSnapshot, Error> {
        if expected.id != self.id {
            return Err(Error::WrongStore);
        }
        let current = self.catalog_snapshot()?;
        if current.version != expected {
            return Err(Error::Conflict);
        }
        Ok(current)
    }
    fn save_inner(
        &self,
        expected: Version,
        preset: &Preset,
        point: impl FnMut(Phase),
    ) -> Result<Receipt, Error> {
        if matches!(
            self.checked_snapshot(expected)?.state,
            CatalogState::Catalog(_)
        ) {
            return Err(Error::WrongRecord);
        }
        let raw = preset.to_json().map_err(|_| Error::Corrupt)?;
        self.append(expected, &raw, point)
    }
    /// Explicit initialization/migration. Verified defaults are used only at genuine revision
    /// zero; a single-preset record becomes a selected custom profile and its history is retained.
    pub fn initialize_catalog(&self, expected: Version) -> Result<Receipt, Error> {
        let catalog = match self.checked_snapshot(expected)?.state {
            CatalogState::Empty => Catalog::default_verified(),
            CatalogState::Legacy(preset) => Catalog::from_legacy(&preset),
            CatalogState::Catalog(_) => return Err(Error::WrongRecord),
        }
        .map_err(|_| Error::Corrupt)?;
        let raw = catalog.encode_record().map_err(|_| Error::Corrupt)?;
        self.append(expected, &raw, |_| {})
    }
    /// Atomic CAS publication of one complete validated catalogue (selection, current and original
    /// profile intents together). Refuses absent/unmigrated storage; no implicit defaults.
    pub fn save_catalog(&self, expected: Version, catalog: &Catalog) -> Result<Receipt, Error> {
        self.save_catalog_inner(expected, catalog, |_| {})
    }
    fn save_catalog_inner(
        &self,
        expected: Version,
        catalog: &Catalog,
        point: impl FnMut(Phase),
    ) -> Result<Receipt, Error> {
        let CatalogState::Catalog(previous) = self.checked_snapshot(expected)?.state else {
            return Err(Error::WrongRecord);
        };
        if !catalog.preserves_profiles(&previous) {
            return Err(Error::WrongRecord);
        }
        let raw = catalog.encode_record().map_err(|_| Error::Corrupt)?;
        self.append(expected, &raw, point)
    }
    /// Read-only preview of an earlier actual record in the same healthy
    /// bounded history, bound to the exact current CAS version. Both complete
    /// current observations and the raw current/historical payloads must agree.
    /// No recovery prefix, revision publication or adoption of another store.
    pub fn preview_revision(&self, expected: Version, seq: u16) -> Result<CatalogState, Error> {
        self.read_revision(expected, seq)
            .map(|(_, chosen)| chosen.state)
    }
    /// Preview and retain the complete native record for a later explicit confirmation.
    pub fn preview_revision_for_restore(
        &self,
        expected: Version,
        seq: u16,
    ) -> Result<(CatalogState, HistoricalRestoreReceipt), Error> {
        let directory_identity = self.directory.identity().ok_or(Error::WrongStore)?;
        let (current, chosen) = self.read_revision(expected, seq)?;
        if self.directory.identity() != Some(directory_identity) {
            return Err(Error::WrongStore);
        }
        Ok((
            chosen.state,
            HistoricalRestoreReceipt {
                expected,
                revision: seq,
                directory: Arc::clone(&self.directory),
                directory_identity,
                current: current.bytes.into(),
                chosen: chosen.bytes.into(),
            },
        ))
    }
    fn check_owner_record(&self) -> Result<(), Error> {
        let mut file = self.directory.read(ID).map_err(|_| Error::WrongStore)?;
        if bounded_at(&mut file, MAX_DOCUMENT_BYTES + 128)? != marker(self.id).as_bytes() {
            return Err(Error::WrongStore);
        }
        Ok(())
    }
    fn read_revision(&self, expected: Version, seq: u16) -> Result<(Payload, Payload), Error> {
        self.check_owner_record()?;
        let before = self.checked_snapshot(expected)?;
        if seq == 0 || seq >= expected.seq {
            return Err(Error::InvalidRevision);
        }
        let current_before = self.payload(expected.seq)?.ok_or(Error::Corrupt)?;
        let chosen = self.payload(seq)?.ok_or(Error::Corrupt)?;
        let after = self.checked_snapshot(expected)?;
        let current_after = self.payload(expected.seq)?.ok_or(Error::Corrupt)?;
        let chosen_after = self.payload(seq)?.ok_or(Error::Corrupt)?;
        self.check_owner_record()?;
        if before.state != current_before.state
            || before.state != after.state
            || after.state != current_after.state
            || current_before.bytes != current_after.bytes
            || chosen.bytes != chosen_after.bytes
        {
            return Err(Error::Conflict);
        }
        Ok((current_before, chosen))
    }
    /// Confirm only the exact admitted current and historical bytes, then
    /// publish that exact historical payload through the existing no-clobber CAS.
    pub fn rollback_confirmed(&self, receipt: &HistoricalRestoreReceipt) -> Result<Receipt, Error> {
        if !self
            .directory
            .same_identity(&receipt.directory, receipt.directory_identity)
        {
            return Err(Error::WrongStore);
        }
        let (current, chosen) = self.read_revision(receipt.expected, receipt.revision)?;
        if current.bytes.as_slice() != receipt.current.as_ref()
            || chosen.bytes.as_slice() != receipt.chosen.as_ref()
        {
            return Err(Error::Conflict);
        }
        let raw = chosen
            .bytes
            .strip_prefix(header(self.id, receipt.revision).as_bytes())
            .ok_or(Error::Corrupt)?;
        if !self
            .directory
            .same_identity(&receipt.directory, receipt.directory_identity)
        {
            return Err(Error::WrongStore);
        }
        self.append(receipt.expected, raw, |_| {})
    }
    fn read_current_exact(&self, expected: Version) -> Result<Payload, Error> {
        self.check_owner_record()?;
        let before = self.checked_snapshot(expected)?;
        if expected.seq == 0 {
            return Err(Error::WrongRecord);
        }
        let current_before = self.payload(expected.seq)?.ok_or(Error::Corrupt)?;
        let after = self.checked_snapshot(expected)?;
        let current_after = self.payload(expected.seq)?.ok_or(Error::Corrupt)?;
        self.check_owner_record()?;
        if before.state != current_before.state
            || before.state != after.state
            || after.state != current_after.state
            || current_before.bytes != current_after.bytes
        {
            return Err(Error::Conflict);
        }
        Ok(current_before)
    }
    fn removal_catalog(
        state: &CatalogState,
        profile: ProfileId,
        expected_name: &str,
    ) -> Result<Catalog, Error> {
        let CatalogState::Catalog(catalog) = state else {
            return Err(Error::WrongRecord);
        };
        let next = catalog
            .without_inactive_custom(profile)
            .ok_or(Error::WrongRecord)?;
        if catalog
            .profile(profile)
            .is_none_or(|target| target.current.name() != expected_name)
        {
            return Err(Error::Conflict);
        }
        Ok(next)
    }
    /// Read-only review of the exact existing current record and inactive
    /// custom, using the same actual native directory identity as restore.
    pub fn preview_inactive_custom_removal(
        &self,
        expected: Version,
        profile: ProfileId,
        name: &str,
    ) -> Result<(CatalogState, InactiveRemovalReceipt), Error> {
        if expected.seq >= MAX_REVISIONS {
            return Err(Error::Capacity);
        }
        let directory_identity = self.directory.identity().ok_or(Error::WrongStore)?;
        let current = self.read_current_exact(expected)?;
        Self::removal_catalog(&current.state, profile, name)?;
        if self.directory.identity() != Some(directory_identity) {
            return Err(Error::WrongStore);
        }
        Ok((
            current.state,
            InactiveRemovalReceipt {
                expected,
                directory: Arc::clone(&self.directory),
                directory_identity,
                current: current.bytes,
                profile,
                name: name.to_owned(),
            },
        ))
    }
    /// Consume that exact physical-root/current-record proof. Only this
    /// inactive custom is removed from a cloned healthy catalogue; no file is
    /// deleted and ordinary save/rollback preservation semantics are unchanged.
    pub fn remove_inactive_custom_confirmed(
        &self,
        receipt: InactiveRemovalReceipt,
    ) -> Result<Receipt, Error> {
        if !self
            .directory
            .same_identity(&receipt.directory, receipt.directory_identity)
        {
            return Err(Error::WrongStore);
        }
        let current = self.read_current_exact(receipt.expected)?;
        if current.bytes != receipt.current {
            return Err(Error::Conflict);
        }
        let next = Self::removal_catalog(&current.state, receipt.profile, &receipt.name)?;
        let raw = next.encode_record().map_err(|_| Error::Corrupt)?;
        if !self
            .directory
            .same_identity(&receipt.directory, receipt.directory_identity)
        {
            return Err(Error::WrongStore);
        }
        self.append(receipt.expected, &raw, |_| {})
    }

    /// Explicit rollback on a healthy contiguous history is a new revision, not a destructive
    /// pointer change. The earlier record payload (including schema) is copied byte-for-byte.
    /// Rev zero is not a record; damaged stores are read-only through RecoveryReader.
    pub fn rollback(&self, expected: Version, seq: u16) -> Result<Receipt, Error> {
        self.checked_snapshot(expected)?;
        if seq == 0 || seq >= expected.seq {
            return Err(Error::InvalidRevision);
        }
        let payload = self.payload(seq)?.ok_or(Error::Corrupt)?;
        let raw = payload
            .bytes
            .strip_prefix(header(self.id, seq).as_bytes())
            .ok_or(Error::Corrupt)?;
        self.append(expected, raw, |_| {})
    }
    fn append(
        &self,
        expected: Version,
        raw: &[u8],
        mut point: impl FnMut(Phase),
    ) -> Result<Receipt, Error> {
        // Every caller has validated the exact expected snapshot. Concurrent writers can still
        // progress after that read; only the no-clobber filesystem publication arbitrates them.
        let seq = expected
            .seq
            .checked_add(1)
            .filter(|v| *v <= MAX_REVISIONS)
            .ok_or(Error::Capacity)?;
        let mut candidate = header(self.id, seq).into_bytes();
        if raw.len() > LIMIT - candidate.len() {
            return Err(Error::Capacity);
        }
        candidate.extend(raw);
        let mut slot = None;
        for i in 1..=MAX_STAGE_SLOTS {
            let name = format!("stage-{i:03}.gge");
            match self.directory.create(&name) {
                Ok(f) => {
                    slot = Some((name, f));
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(Error::Io),
            }
        }
        let (stage, f) = slot.ok_or(Error::Capacity)?;
        point(Phase::Reserved);
        let mut f = f;
        f.write_all(&candidate).map_err(|_| Error::Io)?;
        point(Phase::Written);
        f.sync_all().map_err(|_| Error::Io)?;
        drop(f);
        point(Phase::Flushed);
        let mut pin = self.directory.read(&stage).map_err(|_| Error::Io)?;
        let check = parse(bounded(&mut pin)?, self.id, seq)?;
        if candidate != check.bytes {
            return Err(Error::Corrupt);
        }
        point(Phase::Verified);
        // File-system no-clobber is the arbitration operation, not the preceding snapshot read.
        match self.directory.publish(&pin, &stage, &leaf(seq)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(Error::Conflict),
            Err(_) => return Err(Error::Io),
        }
        point(Phase::Published);
        self.directory
            .sync()
            .map_err(|_| Error::PublicationUncertain)?;
        #[cfg(windows)]
        let durability = Durability::FileSyncedAndVisible;
        #[cfg(target_os = "linux")]
        let durability = Durability::FileAndDirectorySynced;
        Ok(Receipt {
            version: self.version(seq),
            durability,
        })
    }
}
/// Existing-store, read-only recovery authority. Never creates, adopts, repairs, or writes.
/// Access is restricted to the valid contiguous prefix, never a later isolated record.
pub struct RecoveryReader {
    store: Store,
}
impl RecoveryReader {
    /// Explicit read with previously retained identity, even if current history is damaged.
    pub fn open(app_parent: &Path, id: Identity) -> Result<Self, Error> {
        Ok(Self {
            store: Store::open(app_parent, id)?,
        })
    }
    pub fn last_good(&self) -> Result<CatalogSnapshot, Error> {
        let mut last = CatalogSnapshot {
            version: self.store.version(0),
            state: CatalogState::Empty,
        };
        for seq in 1..=MAX_REVISIONS {
            match self.store.payload(seq) {
                Ok(Some(payload)) => {
                    last = CatalogSnapshot {
                        version: self.store.version(seq),
                        state: payload.state,
                    }
                }
                Ok(None) if seq == 1 => {
                    // A truly empty store has no records. A missing first record with later
                    // payloads (or unreadable paths) has no recoverable history, not defaults.
                    for later in 2..=MAX_REVISIONS {
                        if !matches!(self.store.payload(later), Ok(None)) {
                            return Err(Error::Corrupt);
                        }
                    }
                    return Ok(last);
                }
                Ok(None) => break,
                Err(_) if seq > 1 => break,
                Err(error) => return Err(error),
            }
        }
        Ok(last)
    }
    pub fn at_revision(&self, seq: u16) -> Result<Option<CatalogState>, Error> {
        if seq == 0 || seq > self.last_good()?.version.revision() {
            return Ok(None);
        }
        self.store
            .payload(seq)?
            .map(|payload| payload.state)
            .ok_or(Error::Corrupt)
            .map(Some)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CreatePhase {
    ChildCreated,
    MarkerFlushed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Reserved,
    Written,
    Flushed,
    Verified,
    Published,
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod catalog_tests;
