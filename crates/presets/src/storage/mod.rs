//! A bounded append-only local store for a single active preset and its history.
//! The caller supplies its trusted application-data parent (not an arbitrary user input).
//! The store itself creates a fixed private child and never replaces or removes a file.
mod anchor;
mod managed;

use super::{MAX_DOCUMENT_BYTES, Preset};
use anchor::Dir;
use std::io::{self, Read, Write};
use std::path::Path;
use uuid::Uuid;

const CHILD: &str = "gge-preset-history-v1";
const ID: &str = "owner";
const MAGIC: &str = "GGE local preset 1";
const LIMIT: usize = MAX_DOCUMENT_BYTES + 128;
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
    Io,
    /// Publication already happened. Reopen and inspect; never retry the write blindly.
    PublicationUncertain,
}

pub struct Store {
    directory: Dir,
    id: Identity,
}
struct Payload {
    bytes: Vec<u8>,
    preset: Preset,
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
    let preset = Preset::from_json(raw).map_err(|_| Error::Corrupt)?;
    Ok(Payload { bytes, preset })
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
        Ok(Self { directory, id })
    }
    /// Reopen only an application-owned directory with the expected previously retained identity.
    pub fn open(app_parent: &Path, id: Identity) -> Result<Self, Error> {
        let root = Dir::parent(app_parent).map_err(|_| Error::Io)?;
        Self::open_at(&root, id)
    }
    fn open_at(root: &Dir, id: Identity) -> Result<Self, Error> {
        let directory = root.child(CHILD, false).map_err(|_| Error::Io)?;
        let mut f = directory.read(ID).map_err(|_| Error::WrongStore)?;
        if bounded(&mut f)? != marker(id).as_bytes() {
            return Err(Error::WrongStore);
        }
        Ok(Self { directory, id })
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
    pub fn current(&self) -> Result<Snapshot, Error> {
        let mut current = Snapshot {
            version: self.version(0),
            preset: None,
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
            current = Snapshot {
                version: self.version(seq),
                preset: Some(payload.preset),
            };
        }
        Ok(current)
    }
    /// Explicit recovery/read of an earlier version. Does not mutate files or silently fall back.
    pub fn at_revision(&self, seq: u16) -> Result<Option<Preset>, Error> {
        if seq == 0 || seq > MAX_REVISIONS {
            return Ok(None);
        }
        Ok(self.payload(seq)?.map(|p| p.preset))
    }
    pub fn save(&self, expected: Version, preset: &Preset) -> Result<Receipt, Error> {
        self.save_inner(expected, preset, |_| {})
    }
    fn save_inner(
        &self,
        expected: Version,
        preset: &Preset,
        mut point: impl FnMut(Phase),
    ) -> Result<Receipt, Error> {
        if expected.id != self.id {
            return Err(Error::WrongStore);
        }
        if self.current()?.version != expected {
            return Err(Error::Conflict);
        }
        let seq = expected
            .seq
            .checked_add(1)
            .filter(|v| *v <= MAX_REVISIONS)
            .ok_or(Error::Capacity)?;
        let mut candidate = header(self.id, seq).into_bytes();
        candidate.extend(preset.to_json().map_err(|_| Error::Corrupt)?);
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
