//! Private Windows transaction capability, separate from the public read-only observations.
//! The parent transaction must first establish explicit root authority and verify durable
//! ownership/intent. These primitives never authorize production, game launch, or writes
//! outside the two fixed namespaces. No attempt is made to defend against an administrator
//! or malicious same-user kernel/filter actor; normal alias, lock and substitution failures
//! are explicit refusal. The private approved temporary fixture inherits its local root ACL;
//! real production authority must separately verify protected control/receipt ACL and ownership.
//! Flush + no-clobber namespace publication is not a power-loss claim.
mod guard;
mod stage;
mod win;
pub(super) use guard::LiveInventoryGuard;

use crate::native::NativeRoot;
use crate::package::MAX_ASSET_BYTES;
use crate::preflight::{MAX_PATH_BYTES, RootId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::marker::PhantomData;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use win::{Access, Identity};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
};

const STATE: &str = "gge-install-state";
const LOCK: &str = "gge-install-state/lock.bin";
const LOCK_BYTES: &[u8] = b"GGE transaction lock v1\n";
pub(super) const MAX_RECORD_BYTES: usize = 2 * 1024 * 1024;
pub(super) const MAX_PENDING_SLOTS: u16 = 4;
const MAX_TREE_ENTRIES: usize = 32_768;
const MAX_TREE_BYTES: u64 = 10 * 1024 * 1024 * 1024;
const MAX_PHYSICAL_PATH: usize = 1024;
const MAX_REVISION: u16 = 32;
pub(super) type DiskId = [u8; 16];
pub(super) type Result<T> = std::result::Result<T, NativeError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NativeError {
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
}
impl NativeError {
    fn from_code(code: u32) -> Self {
        match code {
            32 | 33 => Self::Locked,
            80 | 145 | 183 => Self::Conflict,
            122 | 234 => Self::Limit,
            267 => Self::NonRegular,
            4390..=4395 => Self::LinkOrAlias,
            _ => Self::Unavailable,
        }
    }
    fn io(error: io::Error) -> Self {
        match error.raw_os_error() {
            Some(code) => Self::from_code(code as u32),
            None => Self::Unavailable,
        }
    }
}
impl From<crate::native::NativeError> for NativeError {
    fn from(error: crate::native::NativeError) -> Self {
        use crate::native::NativeError as E;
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
pub(super) struct FileSeal {
    pub identity: DiskId,
    pub bytes: u64,
    pub digest: [u8; 32],
}
#[derive(Default, Debug, Eq, PartialEq)]
pub(super) struct Inventory {
    pub files: BTreeMap<String, FileSeal>,
    pub dirs: BTreeMap<String, DiskId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TxPath(String);
fn revision(part: &str, prefix: char, allow_zero: bool) -> Option<u16> {
    let n = part.strip_prefix(prefix)?;
    if n.len() != 4 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse::<u16>()
        .ok()
        .filter(|v| *v <= MAX_REVISION && (allow_zero || *v != 0))
}
fn asset_tail(tail: &[&str]) -> bool {
    if tail.len() > 15
        || 4 + tail.iter().map(|p| p.len()).sum::<usize>() + tail.len().saturating_sub(1)
            > MAX_PATH_BYTES
    {
        return false;
    }
    tail.iter().all(|part| {
        if part.is_empty()
            || part.len() > 80
            || part.starts_with('.')
            || part.ends_with('.')
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return false;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        !matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
            && !["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(prefix)
                    .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
            })
    })
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Role {
    LiveRoot,
    LiveGenerationParent,
    GenerationRoot,
    GenerationAsset,
    StateRoot,
    Lock,
    Record,
    Operation,
    Stage,
    StageRoot,
    StageAsset,
    DirectoryPool,
    StagedDirectory,
    AttemptPool,
    StageAttempt,
    PendingRecord,
}
fn live_role(parts: &[&str]) -> Option<Role> {
    match parts {
        ["gge"] => Some(Role::LiveRoot),
        ["gge", "generations"] => Some(Role::LiveGenerationParent),
        ["gge", "generations", g] if revision(g, 'g', false).is_some() => {
            Some(Role::GenerationRoot)
        }
        ["gge", "generations", g, tail @ ..]
            if revision(g, 'g', false).is_some() && !tail.is_empty() && asset_tail(tail) =>
        {
            Some(Role::GenerationAsset)
        }
        _ => None,
    }
}
fn attempt_name(name: &str) -> Option<Role> {
    let (stem, role) = if let Some(stem) = name.strip_suffix(".bin") {
        (stem, Role::StageAttempt)
    } else {
        let stem = name
            .strip_suffix(".claim.json")
            .or_else(|| name.strip_suffix(".abandoned.json"))?;
        (stem, Role::Record)
    };
    let (index, slot) = stem.split_once("-p")?;
    let index = index.strip_prefix('a')?;
    if index.len() != 4
        || slot.len() != 4
        || !index.bytes().all(|b| b.is_ascii_digit())
        || !slot.bytes().all(|b| b.is_ascii_digit())
        || index.parse::<usize>().ok()? >= crate::preflight::MAX_ASSETS
        || slot.parse::<u16>().ok()? >= MAX_PENDING_SLOTS
    {
        return None;
    }
    Some(role)
}
fn state_role(parts: &[&str]) -> Option<Role> {
    match parts {
        [STATE] => Some(Role::StateRoot),
        [STATE, "lock.bin"] => Some(Role::Lock),
        [STATE, "identity.json"] => Some(Role::Record),
        [STATE, r]
            if r.strip_suffix(".json")
                .and_then(|r| revision(r, 'r', true))
                .is_some() =>
        {
            Some(Role::Record)
        }
        [STATE, t] if revision(t, 't', false).is_some() => Some(Role::Operation),
        [
            STATE,
            t,
            "intent.json" | "prepared.json" | "published.json" | "verified.json" | "cleaned.json",
        ] if revision(t, 't', false).is_some() => Some(Role::Record),
        [STATE, t, "attempts"] if revision(t, 't', false).is_some() => Some(Role::AttemptPool),
        [STATE, t, "attempts", name] if revision(t, 't', false).is_some() => attempt_name(name),
        [STATE, t, "dirs"] if revision(t, 't', false).is_some() => Some(Role::DirectoryPool),
        [STATE, t, "dirs", index]
            if revision(t, 't', false).is_some()
                && index
                    .strip_prefix('d')
                    .is_some_and(|n| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            Some(Role::StagedDirectory)
        }
        [STATE, t, "stage"] if revision(t, 't', false).is_some() => Some(Role::Stage),
        [STATE, t, "stage", "gge"] if revision(t, 't', false).is_some() => Some(Role::StageRoot),
        [STATE, t, "stage", "gge", tail @ ..]
            if revision(t, 't', false).is_some() && !tail.is_empty() && asset_tail(tail) =>
        {
            Some(Role::StageAsset)
        }
        _ => None,
    }
}
impl TxPath {
    pub fn live(relative: &str) -> Result<Self> {
        let path = Self(relative.to_owned());
        if live_role(&path.parts()).is_none() {
            return Err(NativeError::InvalidPath);
        }
        Ok(path)
    }
    /// Relative to the single fixed reserved state root, not a filesystem path.
    pub fn control(relative: &str) -> Result<Self> {
        if relative.is_empty() {
            return Ok(Self::control_root());
        }
        Self::parse_full(&format!("{STATE}/{relative}")).and_then(|path| {
            if path.parts()[0] == STATE {
                Ok(path)
            } else {
                Err(NativeError::InvalidPath)
            }
        })
    }
    pub fn control_root() -> Self {
        Self(STATE.to_owned())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    fn parts(&self) -> Vec<&str> {
        self.0.split('/').collect()
    }
    fn parse_full(relative: &str) -> Result<Self> {
        if relative.len() > 320 {
            return Err(NativeError::Limit);
        }
        let path = Self(relative.to_owned());
        if live_role(&path.parts())
            .or_else(|| state_role(&path.parts()))
            .is_none()
        {
            return Err(NativeError::InvalidPath);
        }
        Ok(path)
    }
    fn role(&self) -> Role {
        let parts = self.parts();
        if let Some(role) = live_role(&parts).or_else(|| state_role(&parts)) {
            return role;
        }
        // Only write_record can manufacture an internal pending record; it cannot escape
        // through a public constructor, journal parse or native inventory admission.
        debug_assert!(Self::pending_origin(&self.0).is_ok_and(|v| v.is_some()));
        Role::PendingRecord
    }
    fn can_dir(&self) -> bool {
        !matches!(
            self.role(),
            Role::Lock | Role::Record | Role::PendingRecord | Role::StageAttempt
        )
    }
    fn can_file(&self) -> bool {
        matches!(
            self.role(),
            Role::Lock
                | Role::Record
                | Role::PendingRecord
                | Role::StageAsset
                | Role::GenerationAsset
                | Role::StageAttempt
        )
    }
    pub fn pending_name(&self, slot: u16) -> Result<String> {
        if self.role() != Role::Record || slot >= MAX_PENDING_SLOTS {
            return Err(NativeError::InvalidPath);
        }
        let base = self
            .0
            .strip_suffix(".json")
            .ok_or(NativeError::InvalidPath)?;
        Ok(if slot == 0 {
            format!("{base}.pending.json")
        } else {
            format!("{base}.pending-{slot:04}.json")
        })
    }
    fn pending_record(&self, slot: u16) -> Result<Self> {
        self.pending_name(slot).map(Self)
    }
    /// Recognize only the fixed pending slots of an actual allowed control record. This
    /// does not accept a package-controlled path or declare its bytes owned: the caller
    /// must validate every reported prefix against its deterministic authenticated record.
    pub fn pending_origin(full: &str) -> Result<Option<(Self, u16)>> {
        if !full.starts_with("gge-install-state/") || full.len() > 320 {
            return Ok(None);
        }
        let (base, slot) = if let Some(base) = full.strip_suffix(".pending.json") {
            (base, 0)
        } else if let Some(prefix) = full.strip_suffix(".json")
            && let Some((base, suffix)) = prefix.rsplit_once(".pending-")
        {
            if suffix.len() != 4 || !suffix.bytes().all(|b| b.is_ascii_digit()) {
                return Ok(None);
            }
            let slot = suffix
                .parse::<u16>()
                .map_err(|_| NativeError::InvalidPath)?;
            (base, slot)
        } else {
            return Ok(None);
        };
        let Ok(path) = Self::parse_full(&format!("{base}.json")) else {
            return Ok(None);
        };
        if state_role(&path.parts()) != Some(Role::Record) {
            return Ok(None);
        }
        if slot >= MAX_PENDING_SLOTS || path.pending_name(slot)? != full {
            return Err(NativeError::InvalidPath);
        }
        Ok(Some((path, slot)))
    }
    fn child(&self, name: &str) -> Result<Self> {
        let path = format!("{}/{name}", self.0);
        // A recognized pending filename is only inventory data, not write authority.
        // Unknown/extra names still refuse. Public path constructors cannot open pending.
        if let Ok(regular) = Self::parse_full(&path) {
            return Ok(regular);
        }
        if Self::pending_origin(&path)?.is_some() {
            return Ok(Self(path));
        }
        Err(NativeError::InvalidPath)
    }
}
fn exact_move(from: &TxPath, to: &TxPath) -> bool {
    let source = from.parts();
    let dest = to.parts();
    match (source.as_slice(), dest.as_slice()) {
        ([STATE, t, "stage", "gge", tail @ ..], ["gge", "generations", g, target @ ..]) => {
            !tail.is_empty() && revision(t, 't', false) == revision(g, 'g', false) && tail == target
        }
        _ => false,
    }
}

fn exact_dir_move(from: &TxPath, to: &TxPath) -> bool {
    let source = from.parts();
    let dest = to.parts();
    let [STATE, t, "dirs", _] = source.as_slice() else {
        return false;
    };
    if from.role() != Role::StagedDirectory {
        return false;
    }
    match (to.role(), dest.as_slice()) {
        (Role::LiveRoot, ["gge"]) | (Role::LiveGenerationParent, ["gge", "generations"]) => true,
        (Role::GenerationRoot | Role::GenerationAsset, ["gge", "generations", g, ..]) => {
            revision(t, 't', false) == revision(g, 'g', false)
        }
        _ => false,
    }
}

struct Pin {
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
        if volume.is_some_and(|volume| info.identity.volume != volume) {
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
        if info.identity != self.identity || info.directory != self.directory {
            return Err(NativeError::LinkOrAlias);
        }
        let path = self.path.to_str().ok_or(NativeError::InvalidPath)?;
        if path.len() > MAX_PHYSICAL_PATH || win::final_path(&self.file)? != format!(r"\\?\{path}")
        {
            return Err(NativeError::LinkOrAlias);
        }
        if self.directory {
            win::case_insensitive(&self.file)?;
        }
        win::streams(&self.file, (!self.directory).then_some(info.len))?;
        Ok(info)
    }
    fn id(&self) -> DiskId {
        self.identity.token()
    }
    fn entries(&self) -> Result<Vec<win::Entry>> {
        self.verify()?;
        if !self.directory {
            return Err(NativeError::NonRegular);
        }
        let entries = win::entries(&self.file)?;
        self.verify()?;
        Ok(entries)
    }
    fn exact(&self, wanted: &str) -> Result<bool> {
        let mut matched = false;
        for entry in self.entries()? {
            if win::same_case(&entry.name, wanted)? {
                if entry.name != wanted || matched {
                    return Err(NativeError::LinkOrAlias);
                }
                matched = true;
            } else if let Some(short) = entry.short
                && win::same_case(&short, wanted)?
            {
                return Err(NativeError::LinkOrAlias);
            }
        }
        Ok(matched)
    }
    fn existing(&self, name: &str, directory: bool, access: Access) -> Result<Option<Self>> {
        let found = self.exact(name)?;
        let file = win::child(&self.file, name, access)?;
        match (found, file) {
            (false, None) if !self.exact(name)? => Ok(None),
            (true, Some(file)) => {
                let pin = Self::new(
                    file,
                    self.path.join(name),
                    directory,
                    Some(self.identity.volume),
                )?;
                if !self.exact(name)? {
                    return Err(NativeError::Integrity);
                }
                Ok(Some(pin))
            }
            _ => Err(NativeError::LinkOrAlias),
        }
    }
    fn new_child(&self, name: &str, directory: bool, access: Access) -> Result<Self> {
        if self.exact(name)? {
            return Err(NativeError::Conflict);
        }
        let path = self.path.join(name);
        if path.to_str().is_none_or(|p| p.len() > MAX_PHYSICAL_PATH) {
            return Err(NativeError::Limit);
        }
        // Atomic create returns the actual new object handle. No create-then-reopen race.
        let file = win::child(&self.file, name, access)?.ok_or(NativeError::Unavailable)?;
        let pin = Self::new(file, path, directory, Some(self.identity.volume))
            .map_err(|_| NativeError::Interrupted)?;
        if !self.exact(name).map_err(|_| NativeError::Interrupted)? {
            return Err(NativeError::Interrupted);
        }
        Ok(pin)
    }
    fn seal(&self, limit: u64) -> Result<FileSeal> {
        let before = self.verify()?;
        if self.directory || before.len > limit {
            return Err(if self.directory {
                NativeError::NonRegular
            } else {
                NativeError::Limit
            });
        }
        let mut file = &self.file;
        file.seek(SeekFrom::Start(0)).map_err(NativeError::io)?;
        let mut hash = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer).map_err(NativeError::io)?;
            if count == 0 {
                break;
            }
            bytes = bytes
                .checked_add(count as u64)
                .filter(|n| *n <= limit)
                .ok_or(NativeError::Limit)?;
            hash.update(&buffer[..count]);
        }
        if before != self.verify()? || bytes != before.len {
            return Err(NativeError::Integrity);
        }
        Ok(FileSeal {
            identity: self.id(),
            bytes,
            digest: hash.finalize().into(),
        })
    }
}
struct Parent<'a> {
    root: &'a Pin,
    pins: Vec<Pin>,
}
impl Parent<'_> {
    fn leaf(&self) -> &Pin {
        self.pins.last().unwrap_or(self.root)
    }
    fn verify(&self) -> Result<()> {
        self.root.verify()?;
        for pin in &self.pins {
            pin.verify()?;
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FaultPoint {
    BeforeCreate,
    AfterCreate,
    BeforeWrite,
    DuringWrite,
    AfterWrite,
    BeforeFlush,
    AfterFlush,
    BeforeVerify,
    AfterVerify,
    BeforeMove,
    AfterMove,
    BeforeDelete,
    AfterDelete,
}

/// Read-only binding to the approved, exact existing root plus a separately restrictive
/// root pin. Ancestor pins from NativeRoot stay alive; all children are accessed by
/// handles, never reconstructed path-based mutation.
#[cfg(test)]
pub(super) type FaultHook = Box<dyn Fn(FaultPoint, &TxPath)>;
pub(super) struct NativeFs {
    anchored: NativeRoot,
    root: Pin,
    _single_thread: PhantomData<Rc<()>>,
    #[cfg(test)]
    fault: Cell<Option<FaultPoint>>,
    #[cfg(test)]
    fault_path: RefCell<Option<String>>,
    #[cfg(test)]
    hook: RefCell<Option<FaultHook>>,
}
impl NativeFs {
    pub fn open(path: &Path, expected_root: RootId) -> Result<Self> {
        let anchored = NativeRoot::open(path)?;
        if anchored.identity().scope_id() != expected_root {
            return Err(NativeError::Conflict);
        }
        win::reject_system_root(anchored.path())?;
        // Read-only directory listing/traverse/attributes. Deny DELETE sharing to
        // keep the root namespace pinned, but allow write sharing for the kernel's
        // internal destination-parent open during cross-directory rename. Directory
        // contents/attributes/streams are rechecked, not frozen. The already pinned
        // NativeRoot retains ancestor identities and refuses reparse traversal.
        let file = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(anchored.path())
            .map_err(NativeError::io)?;
        let root = Pin::new(file, anchored.path().to_owned(), true, None)?;
        if root.id() != expected_root.0 {
            return Err(NativeError::Conflict);
        }
        win::require_ntfs(&root.file)?;
        Ok(Self {
            anchored,
            root,
            _single_thread: PhantomData,
            #[cfg(test)]
            fault: Cell::new(None),
            #[cfg(test)]
            fault_path: RefCell::new(None),
            #[cfg(test)]
            hook: RefCell::new(None),
        })
    }
    pub fn identity(&self) -> DiskId {
        self.root.id()
    }
    pub fn free_space(&self) -> Result<u64> {
        self.root.verify()?;
        let bytes = self.anchored.free_space()?;
        self.root.verify()?;
        Ok(bytes)
    }
    pub fn path(&self) -> &Path {
        &self.root.path
    }
    #[cfg(test)]
    pub fn fail_next(&self, point: FaultPoint) {
        self.fault_path.replace(None);
        self.fault.set(Some(point));
    }
    #[cfg(test)]
    pub fn fail_next_at(&self, point: FaultPoint, path: &TxPath) {
        self.fault_path.replace(Some(path.0.clone()));
        self.fault.set(Some(point));
    }
    #[cfg(test)]
    pub fn set_fault_hook(&self, hook: FaultHook) {
        self.hook.replace(Some(hook));
    }
    fn fault(&self, point: FaultPoint, path: &TxPath) -> Result<()> {
        #[cfg(test)]
        {
            if let Some(hook) = self.hook.borrow().as_ref() {
                hook(point, path);
            }
            if self.fault.get() == Some(point)
                && self
                    .fault_path
                    .borrow()
                    .as_ref()
                    .is_none_or(|p| p == path.as_str())
            {
                self.fault.set(None);
                self.fault_path.replace(None);
                return Err(NativeError::Interrupted);
            }
        }
        let _ = (point, path);
        Ok(())
    }
    fn parent(
        &self,
        path: &TxPath,
        admitted: Option<&BTreeMap<String, DiskId>>,
    ) -> Result<Option<Parent<'_>>> {
        self.root.verify()?;
        let parts = path.parts();
        let mut pins = Vec::new();
        let mut prefix = String::new();
        for part in &parts[..parts.len() - 1] {
            let parent = pins.last().unwrap_or(&self.root);
            let Some(pin) = parent.existing(part, true, Access::Directory)? else {
                return Ok(None);
            };
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if admitted.is_some_and(|ids| ids.get(&prefix) != Some(&pin.id())) {
                return Err(NativeError::Conflict);
            }
            pins.push(pin);
        }
        let parent = Parent {
            root: &self.root,
            pins,
        };
        parent.verify()?;
        Ok(Some(parent))
    }
    fn find(&self, path: &TxPath, directory: bool, access: Access) -> Result<Option<Pin>> {
        if if directory {
            !path.can_dir()
        } else {
            !path.can_file()
        } {
            return Err(NativeError::InvalidPath);
        }
        let Some(parent) = self.parent(path, None)? else {
            return Ok(None);
        };
        let found = parent.leaf().existing(
            path.parts().last().ok_or(NativeError::InvalidPath)?,
            directory,
            access,
        )?;
        parent.verify()?;
        // Observation leaf itself is held here; ancestor pins obtained above may close.
        // Subsequent independent mutation uses fresh, admitted pinned parent identities.
        Ok(found)
    }
    pub fn observe(&self, path: &TxPath) -> Result<Option<FileSeal>> {
        self.find(path, false, Access::ReadFile)?
            .map(|pin| pin.seal(MAX_ASSET_BYTES))
            .transpose()
    }
    pub fn observe_dir(&self, path: &TxPath) -> Result<Option<DiskId>> {
        self.find(path, true, Access::Directory)?
            .map(|pin| pin.verify().map(|_| pin.id()))
            .transpose()
    }
    pub fn read_record(&self, path: &TxPath, limit: usize) -> Result<Option<(FileSeal, Vec<u8>)>> {
        if path.role() != Role::Record {
            return Err(NativeError::InvalidPath);
        }
        self.read_record_inner(path, limit)
    }
    pub fn read_pending(
        &self,
        path: &TxPath,
        slot: u16,
        limit: usize,
    ) -> Result<Option<(FileSeal, Vec<u8>)>> {
        self.read_record_inner(&path.pending_record(slot)?, limit)
    }
    fn read_record_inner(
        &self,
        path: &TxPath,
        limit: usize,
    ) -> Result<Option<(FileSeal, Vec<u8>)>> {
        if limit > MAX_RECORD_BYTES || !matches!(path.role(), Role::Record | Role::PendingRecord) {
            return Err(NativeError::InvalidPath);
        }
        let Some(pin) = self.find(path, false, Access::ReadFile)? else {
            return Ok(None);
        };
        let seal = pin.seal(limit as u64)?;
        let mut file = &pin.file;
        file.seek(SeekFrom::Start(0)).map_err(NativeError::io)?;
        let mut bytes = Vec::with_capacity(seal.bytes as usize);
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(NativeError::io)?;
        if bytes.len() as u64 != seal.bytes
            || <[u8; 32]>::from(Sha256::digest(&bytes)) != seal.digest
            || pin.seal(limit as u64)? != seal
        {
            return Err(NativeError::Integrity);
        }
        Ok(Some((seal, bytes)))
    }
    fn walk(
        &self,
        dir: &Pin,
        path: &TxPath,
        out: &mut Inventory,
        seen: &mut BTreeSet<DiskId>,
        total: &mut u64,
        lock: Option<(&Pin, FileSeal)>,
    ) -> Result<()> {
        if out.files.len() + out.dirs.len() >= MAX_TREE_ENTRIES || !seen.insert(dir.id()) {
            return Err(NativeError::Limit);
        }
        out.dirs.insert(path.0.clone(), dir.id());
        let entries = dir.entries()?;
        let mut case_keys = BTreeSet::new();
        let initial_names: BTreeMap<_, _> = entries
            .iter()
            .map(|e| (e.name.clone(), (e.directory, e.short.clone())))
            .collect();
        for entry in entries {
            if out.files.len() + out.dirs.len() >= MAX_TREE_ENTRIES
                || !case_keys.insert(entry.name.to_ascii_lowercase())
            {
                return Err(NativeError::Limit);
            }
            let child = path.child(&entry.name)?;
            if entry.directory {
                if !child.can_dir() {
                    return Err(NativeError::NonRegular);
                }
                let pin = dir
                    .existing(&entry.name, true, Access::Directory)?
                    .ok_or(NativeError::Integrity)?;
                self.walk(&pin, &child, out, seen, total, lock)?;
            } else {
                if !child.can_file() {
                    return Err(NativeError::NonRegular);
                }
                let seal = if child.as_str() == LOCK {
                    if let Some((pin, expected)) = lock {
                        if pin.path != dir.path.join(&entry.name) || pin.seal(256)? != expected {
                            return Err(NativeError::Integrity);
                        }
                        expected
                    } else {
                        dir.existing(&entry.name, false, Access::ReadFile)?
                            .ok_or(NativeError::Integrity)?
                            .seal(256)?
                    }
                } else {
                    dir.existing(&entry.name, false, Access::ReadFile)?
                        .ok_or(NativeError::Integrity)?
                        .seal(MAX_ASSET_BYTES)?
                };
                if !seen.insert(seal.identity) {
                    return Err(NativeError::LinkOrAlias);
                }
                *total = total
                    .checked_add(seal.bytes)
                    .filter(|v| *v <= MAX_TREE_BYTES)
                    .ok_or(NativeError::Limit)?;
                out.files.insert(child.0, seal);
            }
        }
        // Detect ordinary additions/removals/aliases while the directory remains pinned.
        let after = dir.entries()?;
        let final_names: BTreeMap<_, _> = after
            .iter()
            .map(|e| (e.name.clone(), (e.directory, e.short.clone())))
            .collect();
        if final_names != initial_names || final_names.len() != after.len() {
            return Err(NativeError::Conflict);
        }
        Ok(())
    }
    fn inventory_inner(
        &self,
        path: &TxPath,
        lock: Option<(&Pin, FileSeal)>,
    ) -> Result<Option<Inventory>> {
        let Some(dir) = self.find(path, true, Access::Directory)? else {
            return Ok(None);
        };
        let mut out = Inventory::default();
        self.walk(&dir, path, &mut out, &mut BTreeSet::new(), &mut 0, lock)?;
        self.root.verify()?;
        Ok(Some(out))
    }
    pub fn inventory(&self, path: &TxPath) -> Result<Option<Inventory>> {
        self.inventory_inner(path, None)
    }
    pub fn live_inventory(&self) -> Result<Option<Inventory>> {
        guard::observe_managed(self)
    }
    fn new_state_lock(&self, state: &Pin) -> Result<(Pin, FileSeal)> {
        let path = TxPath(LOCK.to_owned());
        self.fault(FaultPoint::BeforeCreate, &path)?;
        let lock = state.new_child("lock.bin", false, Access::NewFile)?;
        self.fault(FaultPoint::AfterCreate, &path)?;
        self.fault(FaultPoint::BeforeWrite, &path)?;
        (&lock.file)
            .write_all(LOCK_BYTES)
            .map_err(NativeError::io)?;
        self.fault(FaultPoint::AfterWrite, &path)?;
        self.fault(FaultPoint::BeforeFlush, &path)?;
        lock.file.sync_all().map_err(NativeError::io)?;
        self.fault(FaultPoint::AfterFlush, &path)?;
        self.fault(FaultPoint::BeforeVerify, &path)?;
        let seal = lock.seal(256)?;
        if seal.bytes != LOCK_BYTES.len() as u64
            || seal.digest != <[u8; 32]>::from(Sha256::digest(LOCK_BYTES))
        {
            return Err(NativeError::Integrity);
        }
        self.fault(FaultPoint::AfterVerify, &path)?;
        Ok((lock, seal))
    }
    /// Explicit new approved fixture bootstrap. No promotion of an existing unknown
    /// control/lock namespace. An interrupted bootstrap can leave only reserved state
    /// artifacts; without a complete verified ownership marker the parent must refuse.
    pub fn bootstrap_state(&self) -> Result<LockedFs<'_>> {
        if self.root.exact("gge")? || self.root.exact(STATE)? {
            return Err(NativeError::Conflict);
        }
        let path = TxPath::control_root();
        self.fault(FaultPoint::BeforeCreate, &path)?;
        let state = self.root.new_child(STATE, true, Access::NewDirectory)?;
        self.fault(FaultPoint::AfterCreate, &path)?;
        let (lock, seal) = self.new_state_lock(&state)?;
        if self.root.exact("gge")? {
            return Err(NativeError::Conflict);
        }
        Ok(LockedFs::new(self, state, lock, seal))
    }
    pub fn reopen_control(
        &self,
        expected_state: DiskId,
        expected_lock: FileSeal,
    ) -> Result<LockedFs<'_>> {
        let state = self
            .root
            .existing(STATE, true, Access::Directory)?
            .ok_or(NativeError::Conflict)?;
        if state.id() != expected_state {
            return Err(NativeError::Conflict);
        }
        let lock = state
            .existing("lock.bin", false, Access::ExclusiveFile)?
            .ok_or(NativeError::Conflict)?;
        if lock.seal(256)? != expected_lock
            || expected_lock.bytes != LOCK_BYTES.len() as u64
            || expected_lock.digest != <[u8; 32]>::from(Sha256::digest(LOCK_BYTES))
        {
            return Err(NativeError::Conflict);
        }
        Ok(LockedFs::new(self, state, lock, expected_lock))
    }
}

/// A persistent exact lock file is held with exclusive sharing until the operation/guard drops.
/// No stale lock deletion, no lock overwrite, no open-if adoption. Existing directories must
/// be admitted from the parent's verified durable record, or atomically created here.
pub(super) struct LockedFs<'a> {
    fs: &'a NativeFs,
    state: Pin,
    lock: Pin,
    lock_seal: FileSeal,
    admitted: RefCell<BTreeMap<String, DiskId>>,
}
impl<'a> LockedFs<'a> {
    fn new(fs: &'a NativeFs, state: Pin, lock: Pin, lock_seal: FileSeal) -> Self {
        let admitted = RefCell::new(BTreeMap::from([(STATE.to_owned(), state.id())]));
        Self {
            fs,
            state,
            lock,
            lock_seal,
            admitted,
        }
    }
    fn verify(&self) -> Result<()> {
        self.fs.root.verify()?;
        self.state.verify()?;
        if self.lock.seal(256)? != self.lock_seal {
            return Err(NativeError::Conflict);
        }
        Ok(())
    }
    pub fn fs(&self) -> &NativeFs {
        self.fs
    }
    pub fn state_id(&self) -> DiskId {
        self.state.id()
    }
    pub fn lock_seal(&self) -> FileSeal {
        self.lock_seal
    }
    pub fn pin_live_inventory(&self) -> Result<LiveInventoryGuard<'_>> {
        self.verify()?;
        LiveInventoryGuard::open(self.fs)
    }
    pub fn inventory(&self, path: &TxPath) -> Result<Option<Inventory>> {
        self.verify()?;
        let snapshot = self
            .fs
            .inventory_inner(path, Some((&self.lock, self.lock_seal)))?;
        self.verify()?;
        Ok(snapshot)
    }
    /// Admit already-owned directory from a validated receipt/intent. Each later mutation
    /// also checks every concrete parent handle against this map, closing the snapshot→open
    /// substitution window. No implied admission of any child or arbitrary ancestor.
    pub fn admit_dir(&self, path: &TxPath, expected: DiskId) -> Result<()> {
        self.verify()?;
        if !path.can_dir() || self.fs.observe_dir(path)? != Some(expected) {
            return Err(NativeError::Conflict);
        }
        let mut admitted = self.admitted.borrow_mut();
        if admitted
            .get(path.as_str())
            .is_some_and(|previous| *previous != expected)
        {
            return Err(NativeError::Conflict);
        }
        admitted.insert(path.0.clone(), expected);
        Ok(())
    }
    fn mutation_parent(&self, path: &TxPath) -> Result<Parent<'_>> {
        self.verify()?;
        self.fs
            .parent(path, Some(&self.admitted.borrow()))?
            .ok_or(NativeError::Conflict)
    }
    pub fn create_dir(&self, path: &TxPath) -> Result<DiskId> {
        if !matches!(
            path.role(),
            Role::Operation
                | Role::Stage
                | Role::StageRoot
                | Role::StageAsset
                | Role::DirectoryPool
                | Role::StagedDirectory
                | Role::AttemptPool
        ) {
            return Err(NativeError::InvalidPath);
        }
        if self.admitted.borrow().contains_key(path.as_str()) {
            return Err(NativeError::Conflict);
        }
        let parent = self.mutation_parent(path)?;
        self.fs.fault(FaultPoint::BeforeCreate, path)?;
        let pin = parent.leaf().new_child(
            path.parts().last().ok_or(NativeError::InvalidPath)?,
            true,
            Access::NewDirectory,
        )?;
        self.fs.fault(FaultPoint::AfterCreate, path)?;
        parent.verify()?;
        let id = pin.id();
        if self
            .admitted
            .borrow_mut()
            .insert(path.0.clone(), id)
            .is_some()
        {
            return Err(NativeError::Conflict);
        }
        Ok(id)
    }
    fn write_chunks(&self, path: &TxPath, writer: &mut dyn Write, bytes: &[u8]) -> Result<()> {
        // Genuine nonempty strict prefix permits a deterministic child-process cut inside
        // a native write. Remaining chunks are bounded; production has no cut hook.
        if bytes.len() > 1 {
            let first = (bytes.len() / 2).min(64 * 1024);
            writer.write_all(&bytes[..first]).map_err(NativeError::io)?;
            self.fs.fault(FaultPoint::DuringWrite, path)?;
            for chunk in bytes[first..].chunks(64 * 1024) {
                writer.write_all(chunk).map_err(NativeError::io)?;
            }
        } else {
            writer.write_all(bytes).map_err(NativeError::io)?;
        }
        Ok(())
    }
    fn write_private(
        &self,
        path: &TxPath,
        bytes: u64,
        digest: [u8; 32],
        feed: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<(Pin, FileSeal)> {
        if bytes > MAX_ASSET_BYTES {
            return Err(NativeError::Limit);
        }
        let parent = self.mutation_parent(path)?;
        self.fs.fault(FaultPoint::BeforeCreate, path)?;
        let pin = parent.leaf().new_child(
            path.parts().last().ok_or(NativeError::InvalidPath)?,
            false,
            Access::NewFile,
        )?;
        self.fs.fault(FaultPoint::AfterCreate, path)?;
        self.fs.fault(FaultPoint::BeforeWrite, path)?;
        let mut writer = BoundedWriter {
            file: &pin.file,
            remaining: bytes,
        };
        feed(&mut writer)?;
        if writer.remaining != 0 {
            return Err(NativeError::Integrity);
        }
        self.fs.fault(FaultPoint::AfterWrite, path)?;
        self.fs.fault(FaultPoint::BeforeFlush, path)?;
        pin.file.sync_all().map_err(NativeError::io)?;
        self.fs.fault(FaultPoint::AfterFlush, path)?;
        self.fs.fault(FaultPoint::BeforeVerify, path)?;
        let seal = pin.seal(bytes)?;
        if seal.bytes != bytes || seal.digest != digest {
            return Err(NativeError::Integrity);
        }
        self.fs.fault(FaultPoint::AfterVerify, path)?;
        parent.verify()?;
        Ok((pin, seal))
    }
    #[cfg(test)]
    pub fn write_new(
        &self,
        path: &TxPath,
        bytes: u64,
        digest: [u8; 32],
        feed: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<FileSeal> {
        if path.role() != Role::StageAsset {
            return Err(NativeError::InvalidPath);
        }
        self.write_private(path, bytes, digest, feed)
            .map(|(_, seal)| seal)
    }
    /// Initial no-clobber append only. The caller must explicitly use resume_record with
    /// its authenticated deterministic bytes to recover an interrupted publication.
    pub fn write_record(&self, path: &TxPath, bytes: &[u8]) -> Result<FileSeal> {
        self.write_record_slot(path, bytes, 0)
    }
    fn write_record_slot(&self, path: &TxPath, bytes: &[u8], slot: u16) -> Result<FileSeal> {
        if bytes.is_empty() || bytes.len() > MAX_RECORD_BYTES {
            return Err(NativeError::Limit);
        }
        let pending = path.pending_record(slot)?;
        let destination = self.mutation_parent(path)?;
        let name = path
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        if destination.leaf().exact(name)? {
            return Err(NativeError::Conflict);
        }
        let (mut pin, seal) = self.write_private(
            &pending,
            bytes.len() as u64,
            Sha256::digest(bytes).into(),
            |writer| self.write_chunks(&pending, writer, bytes),
        )?;
        destination.verify()?;
        self.publish(&mut pin, &destination, path, name, seal)?;
        let old_name = pending
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        if destination
            .leaf()
            .exact(old_name)
            .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        Ok(seal)
    }
    /// Resume only an exact deterministic owner/intent-derived record. Every retained slot
    /// must contain a prefix of those bytes, never unknown data. Complete exact pending
    /// record is promoted by its revalidated handle. A partial record is preserved byte for
    /// byte; choose the next bounded empty slot, never overwrite/delete or promote a prefix.
    /// The caller validates these same known slots during control inventory/receipt loading.
    pub fn resume_record(&self, path: &TxPath, bytes: &[u8]) -> Result<FileSeal> {
        if bytes.is_empty() || bytes.len() > MAX_RECORD_BYTES || path.role() != Role::Record {
            return Err(NativeError::InvalidPath);
        }
        self.verify()?;
        let mut complete = None;
        let mut next_empty = None;
        for slot in 0..MAX_PENDING_SLOTS {
            match self.fs.read_pending(path, slot, MAX_RECORD_BYTES)? {
                Some((seal, observed)) => {
                    if next_empty.is_some() || !bytes.starts_with(&observed) {
                        return Err(NativeError::Integrity);
                    }
                    if observed == bytes {
                        if complete.replace((slot, seal)).is_some() {
                            return Err(NativeError::Integrity);
                        }
                    } else if complete.is_some() {
                        return Err(NativeError::Integrity);
                    }
                }
                None => {
                    next_empty.get_or_insert(slot);
                }
            }
        }
        if let Some((seal, observed)) = self.fs.read_record(path, MAX_RECORD_BYTES)? {
            if observed != bytes || complete.is_some() {
                return Err(NativeError::Conflict);
            }
            return Ok(seal);
        }
        if let Some((slot, seal)) = complete {
            let pending = path.pending_record(slot)?;
            let source = self.mutation_parent(&pending)?;
            let destination = self.mutation_parent(path)?;
            let old_name = pending
                .parts()
                .last()
                .copied()
                .ok_or(NativeError::InvalidPath)?;
            let name = path
                .parts()
                .last()
                .copied()
                .ok_or(NativeError::InvalidPath)?;
            let mut pin = source
                .leaf()
                .existing(old_name, false, Access::MoveFile)?
                .ok_or(NativeError::Conflict)?;
            if pin.seal(bytes.len() as u64)? != seal
                || seal.bytes != bytes.len() as u64
                || seal.digest != <[u8; 32]>::from(Sha256::digest(bytes))
            {
                return Err(NativeError::Conflict);
            }
            source.verify()?;
            self.publish(&mut pin, &destination, path, name, seal)?;
            if source
                .leaf()
                .exact(old_name)
                .map_err(|_| NativeError::Interrupted)?
            {
                return Err(NativeError::Interrupted);
            }
            return Ok(seal);
        }
        self.write_record_slot(path, bytes, next_empty.ok_or(NativeError::Limit)?)
    }
    fn publish(
        &self,
        pin: &mut Pin,
        destination: &Parent<'_>,
        path: &TxPath,
        name: &str,
        expected: FileSeal,
    ) -> Result<()> {
        destination.verify()?;
        if pin.identity.volume != destination.leaf().identity.volume
            || pin.seal(expected.bytes)? != expected
            || destination.leaf().exact(name)?
        {
            return Err(NativeError::Conflict);
        }
        let target_path = destination.leaf().path.join(name);
        if target_path
            .to_str()
            .is_none_or(|p| p.len() > MAX_PHYSICAL_PATH)
        {
            return Err(NativeError::Limit);
        }
        self.fs.fault(FaultPoint::BeforeMove, path)?;
        win::rename(
            &pin.file,
            &destination.leaf().file,
            name,
            pin.path.parent() == Some(destination.leaf().path.as_path()),
        )?;
        // A crash after the kernel rename is observable by exact source/destination seal.
        self.fs.fault(FaultPoint::AfterMove, path)?;
        pin.path = target_path;
        if pin
            .seal(expected.bytes)
            .map_err(|_| NativeError::Interrupted)?
            != expected
            || !destination
                .leaf()
                .exact(name)
                .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        destination.verify().map_err(|_| NativeError::Interrupted)?;
        Ok(())
    }
    pub fn move_leaf(&self, from: &TxPath, to: &TxPath, expected: &FileSeal) -> Result<FileSeal> {
        if !exact_move(from, to) {
            return Err(NativeError::InvalidPath);
        }
        let source = self.mutation_parent(from)?;
        let destination = self.mutation_parent(to)?;
        let source_name = from
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let target_name = to.parts().last().copied().ok_or(NativeError::InvalidPath)?;
        let mut pin = source
            .leaf()
            .existing(source_name, false, Access::MoveFile)?
            .ok_or(NativeError::Conflict)?;
        source.verify()?;
        self.publish(&mut pin, &destination, to, target_name, *expected)?;
        if source
            .leaf()
            .exact(source_name)
            .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        source.verify().map_err(|_| NativeError::Interrupted)?;
        Ok(*expected)
    }
    /// Only a recorded staged directory proved empty immediately before its native
    /// publication may be moved to a live directory in this revision. Pinned identities
    /// prevent ordinary source substitution, but NTFS offers no atomic test-empty-and-rename
    /// primitive: an external writer into private transaction state can still add a child
    /// between the last check and the kernel rename. The immediate post-check then reports
    /// Interrupted (never success or deletion of foreign data). The parent must preserve
    /// and refuse ambiguous recovery. No intentional nonempty swap, recursive move,
    /// arbitrary rename, or direct live-directory creation.
    pub fn move_empty_dir(&self, from: &TxPath, to: &TxPath, expected: DiskId) -> Result<DiskId> {
        if !exact_dir_move(from, to) {
            return Err(NativeError::InvalidPath);
        }
        if self.admitted.borrow().get(from.as_str()) != Some(&expected)
            || self.admitted.borrow().contains_key(to.as_str())
        {
            return Err(NativeError::Conflict);
        }
        let source = self.mutation_parent(from)?;
        let destination = self.mutation_parent(to)?;
        let source_name = from
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let target_name = to.parts().last().copied().ok_or(NativeError::InvalidPath)?;
        let mut pin = source
            .leaf()
            .existing(source_name, true, Access::RemoveDirectory)?
            .ok_or(NativeError::Conflict)?;
        if pin.id() != expected
            || !pin.entries()?.is_empty()
            || pin.identity.volume != destination.leaf().identity.volume
            || destination.leaf().exact(target_name)?
        {
            return Err(NativeError::Conflict);
        }
        let target = destination.leaf().path.join(target_name);
        if target.to_str().is_none_or(|p| p.len() > MAX_PHYSICAL_PATH) {
            return Err(NativeError::Limit);
        }
        source.verify()?;
        destination.verify()?;
        self.fs.fault(FaultPoint::BeforeMove, to)?;
        // A directory handle's share mask is not an atomic lock on creation of its
        // children. Revalidate *after* the fault seam, with source emptiness last,
        // immediately before the native call. No foreign child observed here is moved.
        source.verify()?;
        destination.verify()?;
        if !source.leaf().exact(source_name)?
            || destination.leaf().exact(target_name)?
            || pin.id() != expected
            || !pin.entries()?.is_empty()
        {
            return Err(NativeError::Conflict);
        }
        win::rename(&pin.file, &destination.leaf().file, target_name, false)?;
        self.fs.fault(FaultPoint::AfterMove, to)?;
        pin.path = target;
        if pin.id() != expected
            || !pin
                .entries()
                .map_err(|_| NativeError::Interrupted)?
                .is_empty()
            || !destination
                .leaf()
                .exact(target_name)
                .map_err(|_| NativeError::Interrupted)?
            || source
                .leaf()
                .exact(source_name)
                .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        source.verify().map_err(|_| NativeError::Interrupted)?;
        destination.verify().map_err(|_| NativeError::Interrupted)?;
        let mut ids = self.admitted.borrow_mut();
        ids.remove(from.as_str());
        ids.insert(to.0.clone(), expected);
        Ok(expected)
    }
    pub fn remove_leaf(&self, path: &TxPath, expected: &FileSeal) -> Result<()> {
        if !matches!(path.role(), Role::GenerationAsset | Role::StageAsset) {
            return Err(NativeError::InvalidPath);
        }
        let parent = self.mutation_parent(path)?;
        let name = path
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let pin = parent
            .leaf()
            .existing(name, false, Access::MoveFile)?
            .ok_or(NativeError::Conflict)?;
        if pin.seal(expected.bytes)? != *expected {
            return Err(NativeError::Conflict);
        }
        parent.verify()?;
        self.fs.fault(FaultPoint::BeforeDelete, path)?;
        win::disposition(&pin.file)?;
        drop(pin);
        self.fs.fault(FaultPoint::AfterDelete, path)?;
        if parent
            .leaf()
            .exact(name)
            .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        Ok(())
    }
    pub fn remove_empty_dir(&self, path: &TxPath, expected: DiskId) -> Result<()> {
        if !matches!(
            path.role(),
            Role::GenerationRoot
                | Role::GenerationAsset
                | Role::StageRoot
                | Role::StageAsset
                | Role::Stage
                | Role::DirectoryPool
                | Role::StagedDirectory
                | Role::AttemptPool
        ) {
            return Err(NativeError::InvalidPath);
        }
        if self.admitted.borrow().get(path.as_str()) != Some(&expected) {
            return Err(NativeError::Conflict);
        }
        let parent = self.mutation_parent(path)?;
        let name = path
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let pin = parent
            .leaf()
            .existing(name, true, Access::RemoveDirectory)?
            .ok_or(NativeError::Conflict)?;
        if pin.id() != expected || !pin.entries()?.is_empty() {
            return Err(NativeError::Conflict);
        }
        parent.verify()?;
        self.fs.fault(FaultPoint::BeforeDelete, path)?;
        // Kernel additionally checks emptiness atomically; an unexpected child refuses.
        win::disposition(&pin.file)?;
        drop(pin);
        self.fs.fault(FaultPoint::AfterDelete, path)?;
        if parent
            .leaf()
            .exact(name)
            .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        self.admitted.borrow_mut().remove(path.as_str());
        Ok(())
    }
}

struct BoundedWriter<'a> {
    file: &'a File,
    remaining: u64,
}
impl Write for BoundedWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() as u64 > self.remaining {
            return Err(io::Error::other("stage payload size limit"));
        }
        let count = self.file.write(data)?;
        self.remaining -= count as u64;
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests;
