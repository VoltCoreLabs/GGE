//! Persistent identity for a caller-owned application-data parent, not an authenticator.
use super::anchor::Dir;
use super::{CHILD, CreatePhase, Error, Identity, RecoveryReader, Store, bounded_at};
use std::io::{self, Write};
use std::path::Path;
use uuid::Uuid;

/// Stable Manager application identity, preserved across desktop backend migration; not user input.
pub const MANAGER_APP_ID: &str = "io.voltcorelabs.gge.manager";
const RECEIPT: &str = "gge-preset-owner-v1";
const MAGIC: &str = "GGE managed preset owner 1\n";
const RECEIPT_LEN: usize = MAGIC.len() + 32 + 1;
const STAGE_SLOTS: u16 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Reserved,
    Written,
    Flushed,
    Verified,
    Published,
    ChildCreated,
    MarkerFlushed,
}

fn owner_record(id: Identity) -> String {
    format!("{MAGIC}{}\n", id.0.simple())
}

fn parse_owner(bytes: &[u8]) -> Result<Identity, Error> {
    if bytes.len() != RECEIPT_LEN {
        return Err(Error::Corrupt);
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| Error::Corrupt)?;
    let hex = raw
        .strip_prefix(MAGIC)
        .and_then(|s| s.strip_suffix('\n'))
        .ok_or(Error::Corrupt)?;
    let id = Identity(Uuid::parse_str(hex).map_err(|_| Error::Corrupt)?);
    let value = id.as_bytes();
    if value[6] >> 4 != 4 || value[8] & 0xc0 != 0x80 || owner_record(id).as_bytes() != bytes {
        return Err(Error::Corrupt);
    }
    Ok(id)
}

fn read_owner(root: &Dir) -> Result<Option<Identity>, Error> {
    let mut file = match root.read(RECEIPT) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Error::WrongStore),
    };
    parse_owner(&bounded_at(&mut file, RECEIPT_LEN)?).map(Some)
}

fn reopen(root: &Dir, id: Identity) -> Result<Store, Error> {
    // Never recreate from a retained identity: the missing child may be lost history,
    // not an interrupted bootstrap. Only the successful publication winner may create.
    let store = Store::open_at(root, id).map_err(|e| match e {
        Error::Io => Error::WrongStore,
        other => other,
    })?;
    // The marker alone does not establish a contiguous, valid revision history.
    store.catalog_snapshot()?;
    Ok(store)
}

impl Store {
    /// Open an active store using the canonical identity receipt in a trusted, existing,
    /// local app-data parent, or initialize a fresh managed store exclusively.
    ///
    /// An existing unmanaged child, a malformed receipt, a missing or mismatched child,
    /// or damaged history is refused, never adopted, replaced or silently recreated.
    /// Only the first successful receipt publisher may create the child. Concurrent
    /// callers can observe an incomplete bootstrap (`WrongStore`) and explicitly reopen
    /// later. `PublicationUncertain` requires inspection, not a blind write retry.
    /// This does not authenticate data against parties with access to the private parent.
    pub fn open_managed(app_parent: &Path) -> Result<Self, Error> {
        Self::open_managed_inner(app_parent, |_| {})
    }

    /// Explicit managed open/init under the fixed application child of a trusted OS-local
    /// data directory. Unlike reopen, this may create a genuinely absent app directory.
    pub fn open_managed_in_app_data(os_local_data_dir: &Path) -> Result<Self, Error> {
        let root = app_root(os_local_data_dir, true)?;
        Self::open_managed_at(&root, |_| {})
    }
    /// Existing-only authority for edits: even if an old UI sends a stale token after the
    /// directory disappeared, never create a new application directory, receipt or history.
    pub fn reopen_managed_in_app_data(os_local_data_dir: &Path) -> Result<Self, Error> {
        let root = app_root(os_local_data_dir, false)?;
        reopen(&root, read_owner(&root)?.ok_or(Error::WrongStore)?)
    }
    fn open_managed_inner(app_parent: &Path, point: impl FnMut(Phase)) -> Result<Self, Error> {
        let root = Dir::parent(app_parent).map_err(|_| Error::Io)?;
        Self::open_managed_at(&root, point)
    }
    fn open_managed_at(root: &Dir, mut point: impl FnMut(Phase)) -> Result<Self, Error> {
        if let Some(id) = read_owner(root)? {
            return reopen(root, id);
        }
        match root.child(CHILD, false) {
            Ok(_) => {
                // A competing managed creator might have published in the meantime.
                return match read_owner(root)? {
                    Some(id) => reopen(root, id),
                    None => Err(Error::AlreadyExists),
                };
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::WrongStore),
        }
        let id = Identity(Uuid::new_v4());
        let candidate = owner_record(id);
        let mut slot = None;
        for i in 1..=STAGE_SLOTS {
            let name = format!("gge-preset-owner-stage-{i:03}.gge");
            match root.create(&name) {
                Ok(f) => {
                    slot = Some((name, f));
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(Error::Io),
            }
        }
        let (stage, mut file) = slot.ok_or(Error::Capacity)?;
        point(Phase::Reserved);
        file.write_all(candidate.as_bytes())
            .map_err(|_| Error::Io)?;
        point(Phase::Written);
        file.sync_all().map_err(|_| Error::Io)?;
        drop(file);
        point(Phase::Flushed);
        let mut pin = root.read(&stage).map_err(|_| Error::Io)?;
        let bytes = bounded_at(&mut pin, RECEIPT_LEN)?;
        if parse_owner(&bytes)? != id || bytes != candidate.as_bytes() {
            return Err(Error::Corrupt);
        }
        point(Phase::Verified);
        match root.publish(&pin, &stage, RECEIPT) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // Never initialize as a loser, regardless of the state of the child.
                return reopen(root, read_owner(root)?.ok_or(Error::WrongStore)?);
            }
            Err(_) => return Err(Error::Io),
        }
        point(Phase::Published);
        root.sync().map_err(|_| Error::PublicationUncertain)?;
        // Both receipt and child use the same anchored parent. Exclusive mkdir and the
        // private marker protect against collisions; failures leave existing data untouched.
        Self::create_at(root, id, |p| {
            point(match p {
                CreatePhase::ChildCreated => Phase::ChildCreated,
                CreatePhase::MarkerFlushed => Phase::MarkerFlushed,
            });
        })
        .map_err(|_| Error::PublicationUncertain)
    }
}

fn app_root(os_local_data_dir: &Path, create: bool) -> Result<Dir, Error> {
    let root = Dir::parent(os_local_data_dir).map_err(|_| Error::Io)?;
    match root.child(MANAGER_APP_ID, false) {
        Ok(app) => Ok(app),
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
            match root.child(MANAGER_APP_ID, true) {
                Ok(app) => Ok(app),
                // A concurrent creator may already have established the fixed directory.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => root
                    .child(MANAGER_APP_ID, false)
                    .map_err(|_| Error::WrongStore),
                Err(_) => Err(Error::WrongStore),
            }
        }
        Err(_) => Err(Error::WrongStore),
    }
}

impl RecoveryReader {
    /// Existing managed identity only. Unlike normal reopen, a corrupt revision does not
    /// prevent read-only prefix inspection. The owner receipt and private marker must validate.
    pub fn open_managed_in_app_data(os_local_data_dir: &Path) -> Result<Self, Error> {
        let root = app_root(os_local_data_dir, false)?;
        let id = read_owner(&root)?.ok_or(Error::WrongStore)?;
        let store = Store::open_at(&root, id).map_err(|error| match error {
            Error::Io => Error::WrongStore,
            other => other,
        })?;
        Ok(Self { store })
    }
}

#[cfg(test)]
mod tests;
