//! Setup's separate fixed per-user filesystem capability. No path-based write/delete,
//! no generic game mutation and no adoption based on matching bytes alone.
//! The caller retains anchored Known Folder roots and exact private directory identities.
mod win;

use crate::bundle::MAX_EXE_BYTES;
use gge_installer::native::NativeRoot;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use win::{Access, Identity};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
};
pub(crate) type DiskId = [u8; 16];
pub(crate) type Result<T> = std::result::Result<T, NativeError>;
pub(crate) const MAX_RECORD: usize = 256 * 1024;
pub(crate) const MAX_SHORTCUT: usize = 1024 * 1024;
const MAX_PATH: usize = 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeError {
    InvalidPath,
    NotLocal,
    LinkOrAlias,
    NonRegular,
    Locked,
    Conflict,
    Unavailable,
    Limit,
    Integrity,
    Source,
    Interrupted,
    Legacy,
    Modified,
    Incomplete,
    Bundle,
    WrongAction,
    Launch,
}
impl NativeError {
    pub(crate) fn from_code(code: u32) -> Self {
        match code {
            32 | 33 => Self::Locked,
            80 | 145 | 183 => Self::Conflict,
            122 | 234 => Self::Limit,
            267 => Self::NonRegular,
            4390..=4395 => Self::LinkOrAlias,
            _ => Self::Unavailable,
        }
    }
    pub(crate) fn io(error: io::Error) -> Self {
        error
            .raw_os_error()
            .map_or(Self::Unavailable, |code| Self::from_code(code as u32))
    }
}
impl From<gge_installer::native::NativeError> for NativeError {
    fn from(error: gge_installer::native::NativeError) -> Self {
        use gge_installer::native::NativeError as E;
        match error {
            E::InvalidPath => Self::InvalidPath,
            E::NotLocal => Self::NotLocal,
            E::LinkOrAlias => Self::LinkOrAlias,
            E::NonRegular => Self::NonRegular,
            E::Locked => Self::Locked,
            E::Limit => Self::Limit,
            _ => Self::Unavailable,
        }
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Seal {
    pub identity: DiskId,
    pub bytes: u64,
    pub digest: [u8; 32],
}
fn component(name: &str) -> Result<()> {
    // All write names are fixed literals or bounded internally formatted ASCII revision names.
    if name.is_empty()
        || name.len() > 120
        || !name.is_ascii()
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || name
            .bytes()
            .any(|b| !(b.is_ascii_alphanumeric() || matches!(b, b' ' | b'.' | b'-' | b'_')))
    {
        return Err(NativeError::InvalidPath);
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN" | "CONOUT"
    ) || ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
    }) {
        return Err(NativeError::InvalidPath);
    }
    Ok(())
}
pub(crate) struct Pin {
    file: File,
    path: PathBuf,
    identity: Identity,
    directory: bool,
}
impl Pin {
    fn new(file: File, path: PathBuf, directory: bool, volume: Option<u64>) -> Result<Self> {
        let info = win::info(&file)?;
        if info.directory != directory {
            return Err(NativeError::NonRegular);
        }
        if volume.is_some_and(|n| n != info.identity.volume) {
            return Err(NativeError::LinkOrAlias);
        }
        let pin = Self {
            file,
            path,
            identity: info.identity,
            directory,
        };
        pin.verify()?;
        Ok(pin)
    }
    fn verify(&self) -> Result<win::Info> {
        let info = win::info(&self.file)?;
        let path = self.path.to_str().ok_or(NativeError::InvalidPath)?;
        if path.len() > MAX_PATH
            || win::final_path(&self.file)? != format!(r"\\?\{path}")
            || info.identity != self.identity
            || info.directory != self.directory
        {
            return Err(NativeError::LinkOrAlias);
        }
        if self.directory {
            win::case_insensitive(&self.file)?;
        }
        win::streams(&self.file, (!self.directory).then_some(info.len))?;
        Ok(info)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn id(&self) -> DiskId {
        self.identity.token()
    }
    pub fn verify_identity(&self) -> Result<()> {
        self.verify().map(|_| ())
    }
    pub fn seal(&self, limit: u64) -> Result<Seal> {
        let initial = self.verify()?;
        if self.directory {
            return Err(NativeError::NonRegular);
        }
        if initial.len > limit {
            return Err(NativeError::Limit);
        }
        let mut file = &self.file;
        file.seek(SeekFrom::Start(0)).map_err(NativeError::io)?;
        let mut hash = Sha256::new();
        let mut total = 0u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf).map_err(NativeError::io)?;
            if n == 0 {
                break;
            }
            total = total
                .checked_add(n as u64)
                .filter(|n| *n <= limit)
                .ok_or(NativeError::Limit)?;
            hash.update(&buf[..n]);
        }
        if total != initial.len || initial != self.verify()? {
            return Err(NativeError::Integrity);
        }
        Ok(Seal {
            identity: self.id(),
            bytes: total,
            digest: hash.finalize().into(),
        })
    }
    pub fn bytes(&self, limit: usize) -> Result<(Seal, Vec<u8>)> {
        let seal = self.seal(limit as u64)?;
        let n = seal.bytes as usize;
        let mut vec = Vec::new();
        vec.try_reserve_exact(n).map_err(|_| NativeError::Limit)?;
        vec.resize(n, 0);
        let mut file = &self.file;
        file.seek(SeekFrom::Start(0)).map_err(NativeError::io)?;
        file.read_exact(&mut vec).map_err(NativeError::io)?;
        if <[u8; 32]>::from(Sha256::digest(&vec)) != seal.digest || self.seal(limit as u64)? != seal
        {
            return Err(NativeError::Integrity);
        }
        Ok((seal, vec))
    }
}
pub(crate) struct Directory {
    pin: Pin,
}
impl Directory {
    fn entries(&self) -> Result<Vec<win::Entry>> {
        self.pin.verify()?;
        let result = win::entries(&self.pin.file)?;
        self.pin.verify()?;
        Ok(result)
    }
    pub fn names(&self) -> Result<BTreeSet<String>> {
        let rows = self.entries()?;
        let mut folded = BTreeSet::new();
        let mut exact = BTreeSet::new();
        for row in rows {
            component(&row.name)?;
            if !folded.insert(row.name.to_ascii_lowercase()) || !exact.insert(row.name) {
                return Err(NativeError::LinkOrAlias);
            }
        }
        Ok(exact)
    }
    pub fn exact(&self, wanted: &str) -> Result<bool> {
        component(wanted)?;
        let mut found = false;
        for row in self.entries()? {
            if win::same_case(&row.name, wanted)? {
                if found || row.name != wanted {
                    return Err(NativeError::LinkOrAlias);
                }
                found = true;
            } else if let Some(short) = row.short
                && win::same_case(&short, wanted)?
            {
                return Err(NativeError::LinkOrAlias);
            }
        }
        Ok(found)
    }
    fn existing(&self, name: &str, directory: bool, mode: Access) -> Result<Option<Pin>> {
        let found = self.exact(name)?;
        match (found, win::child(&self.pin.file, name, mode)?) {
            (false, None) if !self.exact(name)? => Ok(None),
            (true, Some(file)) => {
                let pin = Pin::new(
                    file,
                    self.path().join(name),
                    directory,
                    Some(self.pin.identity.volume),
                )?;
                if !self.exact(name)? {
                    return Err(NativeError::Integrity);
                }
                Ok(Some(pin))
            }
            _ => Err(NativeError::LinkOrAlias),
        }
    }
    fn new_child(&self, name: &str, directory: bool, mode: Access) -> Result<Pin> {
        if self.exact(name)? {
            return Err(NativeError::Conflict);
        }
        let path = self.path().join(name);
        if path.to_str().is_none_or(|p| p.len() > MAX_PATH) {
            return Err(NativeError::Limit);
        }
        let file = win::child(&self.pin.file, name, mode)?.ok_or(NativeError::Unavailable)?;
        let pin = Pin::new(file, path, directory, Some(self.pin.identity.volume))
            .map_err(|_| NativeError::Interrupted)?;
        if !self.exact(name).map_err(|_| NativeError::Interrupted)? {
            return Err(NativeError::Interrupted);
        }
        Ok(pin)
    }
    pub fn path(&self) -> &Path {
        self.pin.path()
    }
    pub fn id(&self) -> DiskId {
        self.pin.id()
    }
    pub fn verify(&self) -> Result<()> {
        self.pin.verify_identity()
    }
    pub fn open_dir(&self, name: &str) -> Result<Option<Self>> {
        self.existing(name, true, Access::Directory)
            .map(|p| p.map(|pin| Self { pin }))
    }
    pub fn create_dir(&self, name: &str) -> Result<Self> {
        self.new_child(name, true, Access::NewDirectory)
            .map(|pin| Self { pin })
    }
    pub fn open_file(&self, name: &str) -> Result<Option<Pin>> {
        self.existing(name, false, Access::ReadFile)
    }
    pub fn lock_file(&self, name: &str) -> Result<Option<Pin>> {
        self.existing(name, false, Access::ExclusiveFile)
    }
    pub fn exclusive_delete(&self, name: &str, seal: Seal) -> Result<Pin> {
        let pin = self
            .existing(name, false, Access::MoveFile)?
            .ok_or(NativeError::Conflict)?;
        if pin.seal(seal.bytes)? != seal {
            return Err(NativeError::Modified);
        }
        Ok(pin)
    }
    pub fn observe(&self, name: &str, limit: u64) -> Result<Option<Seal>> {
        self.open_file(name)?.map(|p| p.seal(limit)).transpose()
    }
    pub fn create_file(
        &self,
        name: &str,
        bytes: u64,
        digest: [u8; 32],
        mut reader: impl Read,
    ) -> Result<(Pin, Seal)> {
        if bytes > MAX_EXE_BYTES {
            return Err(NativeError::Limit);
        }
        let pin = self.new_child(name, false, Access::NewFile)?;
        let mut writer = &pin.file;
        let mut remaining = bytes;
        let mut buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let n = reader
                .read(&mut buffer[..remaining.min(64 * 1024) as usize])
                .map_err(NativeError::io)?;
            if n == 0 {
                return Err(NativeError::Source);
            }
            writer.write_all(&buffer[..n]).map_err(NativeError::io)?;
            remaining -= n as u64;
        }
        if reader.read(&mut buffer[..1]).map_err(NativeError::io)? != 0 {
            return Err(NativeError::Source);
        }
        pin.file.sync_all().map_err(NativeError::io)?;
        let seal = pin.seal(bytes)?;
        if seal.bytes != bytes || seal.digest != digest {
            return Err(NativeError::Integrity);
        }
        self.verify()?;
        Ok((pin, seal))
    }
    pub fn create_bytes(&self, name: &str, bytes: &[u8]) -> Result<(Pin, Seal)> {
        self.create_file(
            name,
            bytes.len() as u64,
            Sha256::digest(bytes).into(),
            bytes,
        )
    }
    pub fn publish(
        &self,
        source_parent: &Self,
        mut pin: Pin,
        dest: &str,
        expected: Seal,
    ) -> Result<Seal> {
        component(dest)?;
        let old = pin
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(NativeError::InvalidPath)?
            .to_owned();
        if pin.path.parent() != Some(source_parent.path())
            || pin.identity.volume != self.pin.identity.volume
            || pin.seal(expected.bytes)? != expected
        {
            return Err(NativeError::Conflict);
        }
        source_parent.verify()?;
        self.verify()?;
        if !source_parent.exact(&old)? || self.exact(dest)? {
            return Err(NativeError::Conflict);
        }
        let target = self.path().join(dest);
        if target.to_str().is_none_or(|p| p.len() > MAX_PATH) {
            return Err(NativeError::Limit);
        }
        win::rename(
            &pin.file,
            &self.pin.file,
            dest,
            source_parent.id() == self.id(),
        )?;
        pin.path = target;
        if pin
            .seal(expected.bytes)
            .map_err(|_| NativeError::Interrupted)?
            != expected
            || !self.exact(dest).map_err(|_| NativeError::Interrupted)?
            || source_parent
                .exact(&old)
                .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        source_parent
            .verify()
            .map_err(|_| NativeError::Interrupted)?;
        self.verify().map_err(|_| NativeError::Interrupted)?;
        Ok(expected)
    }
    pub fn move_owned(
        &self,
        source: &str,
        dest: &Self,
        dest_name: &str,
        seal: Seal,
    ) -> Result<Seal> {
        let pin = self.exclusive_delete(source, seal)?;
        dest.publish(self, pin, dest_name, seal)
    }
    pub fn remove(&self, pin: Pin, seal: Seal) -> Result<()> {
        let name = pin
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(NativeError::InvalidPath)?
            .to_owned();
        if pin.path.parent() != Some(self.path()) || pin.seal(seal.bytes)? != seal {
            return Err(NativeError::Modified);
        }
        self.verify()?;
        win::disposition(&pin.file)?;
        drop(pin);
        if self.exact(&name).map_err(|_| NativeError::Interrupted)? {
            return Err(NativeError::Interrupted);
        }
        Ok(())
    }
    pub fn remove_owned(&self, name: &str, seal: Seal) -> Result<()> {
        let pin = self.exclusive_delete(name, seal)?;
        self.remove(pin, seal)
    }
    pub fn append_record(&self, name: &str, bytes: &[u8]) -> Result<Seal> {
        if bytes.is_empty() || bytes.len() > MAX_RECORD {
            return Err(NativeError::Limit);
        }
        if self.exact(name)? {
            return Err(NativeError::Conflict);
        }
        let pending = format!("{name}.pending");
        let (pin, seal) = self.create_bytes(&pending, bytes)?;
        self.publish(self, pin, name, seal)
    }
    pub fn read_record(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.open_file(name)?
            .map(|p| p.bytes(MAX_RECORD).map(|(_, b)| b))
            .transpose()
    }
}
/// NativeRoot already supplies strict absolute canonical filesystem paths. Check
/// prefix overlap by Windows ordinal case-insensitive components, without scanning
/// either sibling subtree. Root selection may never redirect shortcuts into managed
/// payload/preset data (or an ancestor of those protected namespaces).
pub(super) fn paths_overlap(a: &Path, b: &Path) -> Result<bool> {
    for (a, b) in a.components().zip(b.components()) {
        let a = a.as_os_str().to_str().ok_or(NativeError::InvalidPath)?;
        let b = b.as_os_str().to_str().ok_or(NativeError::InvalidPath)?;
        if !win::same_case(a, b)? {
            return Ok(false);
        }
    }
    Ok(true)
}
pub(crate) struct Root {
    anchor: NativeRoot,
    pub dir: Directory,
}
impl Root {
    pub fn open(path: &Path) -> Result<Self> {
        let anchor = NativeRoot::open(path)?;
        win::reject_system_root(anchor.path())?;
        // Directory listing/traverse/attributes only. Retain the namespace without
        // DELETE sharing, but allow the kernel's native destination-parent write
        // reopen. Directory child/attribute/stream changes must be re-observed.
        let file = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(anchor.path())
            .map_err(NativeError::io)?;
        let pin = Pin::new(file, anchor.path().to_owned(), true, None)?;
        if pin.id() != anchor.identity().scope_id().0 {
            return Err(NativeError::Conflict);
        }
        win::require_ntfs(&pin.file)?;
        Ok(Self {
            anchor,
            dir: Directory { pin },
        })
    }
    pub fn free_space(&self) -> Result<u64> {
        self.dir.verify()?;
        let available = self.anchor.free_space()?;
        self.dir.verify()?;
        Ok(available)
    }
}
/// An actual currently running executable's default stream, observed by a read-only exact
/// NativeRoot pin. Download-origin streams, if present, remain on the external source;
/// create_file writes only verified default bytes to our maintenance copy.
#[derive(Clone, Debug)]
pub(crate) struct SelfSource {
    path: PathBuf,
    pub seal: Seal,
}
impl SelfSource {
    pub fn current() -> Result<Self> {
        Self::observe(std::env::current_exe().map_err(NativeError::io)?)
    }
    fn observe(path: PathBuf) -> Result<Self> {
        let parent = path.parent().ok_or(NativeError::InvalidPath)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(NativeError::InvalidPath)?;
        let root = NativeRoot::open(parent)?;
        let mut pinned = root.open_file(name)?.ok_or(NativeError::Source)?;
        if pinned.is_empty() || pinned.len() > MAX_EXE_BYTES {
            return Err(NativeError::Limit);
        }
        let mut hash = Sha256::new();
        let n = io::copy(&mut pinned, &mut HashWriter(&mut hash)).map_err(NativeError::io)?;
        pinned.verify_stable()?;
        if n != pinned.len() {
            return Err(NativeError::Integrity);
        }
        Ok(Self {
            path,
            seal: Seal {
                identity: pinned.identity().scope_id().0,
                bytes: n,
                digest: hash.finalize().into(),
            },
        })
    }
    /// Requalify the exact previously observed Setup source without writing.
    pub(super) fn verify_current(&self) -> Result<()> {
        if Self::observe(self.path.clone())?.seal != self.seal {
            return Err(NativeError::Source);
        }
        Ok(())
    }
    pub fn copy_to(&self, dir: &Directory, name: &str) -> Result<Seal> {
        let root = NativeRoot::open(self.path.parent().ok_or(NativeError::InvalidPath)?)?;
        let mut pin = root
            .open_file(
                self.path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(NativeError::InvalidPath)?,
            )?
            .ok_or(NativeError::Source)?;
        if pin.identity().scope_id().0 != self.seal.identity || pin.len() != self.seal.bytes {
            return Err(NativeError::Source);
        }
        let (_, seal) = dir.create_file(name, self.seal.bytes, self.seal.digest, &mut pin)?;
        pin.verify_stable()?;
        Ok(seal)
    }
    #[cfg(test)]
    pub(crate) fn fixture(path: PathBuf) -> Result<Self> {
        Self::observe(path)
    }
}
struct HashWriter<'a>(&'a mut Sha256);
impl Write for HashWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
