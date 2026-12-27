//! Bounded Windows filesystem observations. Paths must be explicitly supplied by a trusted
//! caller (not converted from package authority). A NativeRoot pins each ancestor; all reads
//! are snapshots, not transaction tokens, trusted game identity or permission to write.
pub mod authenticode;
mod pe;
mod win;

use crate::preflight::{Observation, RootId, Sha256};
pub use pe::PeMetadata;
use sha2::{Digest, Sha256 as Hasher};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub const MAX_READ_BYTES: usize = 1024 * 1024;
pub const MAX_HASH_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_ENUM_ENTRIES: usize = 8192;
const MAX_PATH_BYTES: usize = 1024;
const MAX_COMPONENTS: usize = 64;
const MAX_TREE_DIRS: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeError {
    InvalidPath,
    NotLocal,
    LinkOrAlias,
    NonRegular,
    Locked,
    Unusable,
    Limit,
    MalformedPe,
    Unavailable,
}
impl NativeError {
    fn from_io(error: &io::Error) -> Self {
        match error.raw_os_error() {
            Some(32 | 33) => Self::Locked,
            _ => Self::Unavailable,
        }
    }
}
fn read_error(error: io::Error) -> NativeError {
    match NativeError::from_io(&error) {
        NativeError::Locked => NativeError::Locked,
        _ => NativeError::Unusable,
    }
}
fn io_error(error: NativeError) -> io::Error {
    io::Error::other(format!("native observation refused: {error:?}"))
}

/// Filesystem identity, not authentication, ownership or installation authority. Native volume
/// serial and full 128-bit file identity are queried from the open handle, not a path string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileIdentity {
    volume: u64,
    id: [u8; 16],
}
impl FileIdentity {
    /// Compare a separately pinned native handle without exposing identity as authority.
    pub fn matches_native_parts(self, volume: u64, id: [u8; 16]) -> bool {
        self.volume == volume && self.id == id
    }
    pub fn scope_id(self) -> RootId {
        let mut digest = Hasher::new();
        digest.update(b"GGE observed Windows filesystem scope 1\0");
        digest.update(self.volume.to_le_bytes());
        digest.update(self.id);
        let digest = digest.finalize();
        let mut id = [0; 16];
        id.copy_from_slice(&digest[..16]);
        RootId(id)
    }
}
pub struct ObservedBytes {
    pub identity: FileIdentity,
    pub bytes: Vec<u8>,
    pub digest: Sha256,
}
pub struct FileEvidence {
    pub identity: FileIdentity,
    pub bytes: u64,
    pub digest: Sha256,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessState {
    /// A complete bounded snapshot had no recognized process name. Not proof that no game
    /// is running (renamed/unknown processes, later launches and races are outside this evidence).
    ClearSnapshot,
    Running,
    Unknown,
}
/// Name-only check; no process opens, memory reads, suspension, termination or session claim.
pub fn game_process_state() -> ProcessState {
    win::process_state(&[
        "GTA5.exe",
        "GTA5_Enhanced.exe",
        "GTA5_BE.exe",
        "GTA5_Enhanced_BE.exe",
        "GTAVLauncher.exe",
        "PlayGTAV.exe",
        "RockstarGamesLauncher.exe",
    ])
}

fn component(part: &str) -> Result<(), NativeError> {
    if part.is_empty()
        || part.encode_utf16().count() > 255
        || part.ends_with(['.', ' '])
        || part.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '<' | '>' | ':' | '"' | '|' | '?' | '*' | '~' | '/' | '\\'
                )
        })
    {
        return Err(NativeError::InvalidPath);
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].into_iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    }) {
        return Err(NativeError::InvalidPath);
    }
    Ok(())
}
fn relative_parts(relative: &str, allow_empty: bool) -> Result<Vec<&str>, NativeError> {
    if relative.is_empty() && allow_empty {
        return Ok(Vec::new());
    }
    if relative.len() > MAX_PATH_BYTES {
        return Err(NativeError::Limit);
    }
    let parts: Vec<_> = relative.split('/').collect();
    if parts.len() > MAX_COMPONENTS {
        return Err(NativeError::Limit);
    }
    for part in &parts {
        component(part)?;
    }
    Ok(parts)
}
fn absolute_parts(path: &Path) -> Result<(String, Vec<&str>), NativeError> {
    let path = path.to_str().ok_or(NativeError::InvalidPath)?;
    if path.len() > MAX_PATH_BYTES {
        return Err(NativeError::Limit);
    }
    let bytes = path.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return Err(NativeError::InvalidPath);
    }
    let drive = format!("{}:\\", char::from(bytes[0].to_ascii_uppercase()));
    let rest = &path[3..];
    let rest = rest.strip_suffix(['\\', '/']).unwrap_or(rest);
    if rest.is_empty() && path.len() != 3 {
        return Err(NativeError::InvalidPath);
    }
    if rest.is_empty() {
        return Ok((drive, Vec::new()));
    }
    let parts: Vec<_> = rest.split(['\\', '/']).collect();
    if parts.len() > MAX_COMPONENTS {
        return Err(NativeError::Limit);
    }
    for part in &parts {
        component(part)?;
    }
    Ok((drive, parts))
}
fn extended(path: &Path) -> Result<String, NativeError> {
    let value = path.to_str().ok_or(NativeError::InvalidPath)?;
    if value.len() > MAX_PATH_BYTES {
        return Err(NativeError::Limit);
    }
    Ok(format!("\\\\?\\{value}"))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Directory,
    File,
}
struct Pin {
    path: PathBuf,
    file: File,
    info: win::Info,
    kind: Kind,
}
fn check_kind(info: win::Info, kind: Kind) -> Result<(), NativeError> {
    if info.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(NativeError::LinkOrAlias);
    }
    if info.attributes & FILE_ATTRIBUTE_DEVICE != 0
        || (info.attributes & FILE_ATTRIBUTE_DIRECTORY != 0) != (kind == Kind::Directory)
    {
        return Err(NativeError::NonRegular);
    }
    if kind == Kind::File && info.links != 1 {
        return Err(NativeError::LinkOrAlias);
    }
    Ok(())
}
/// Query an exact caller-held ordinary directory's physical native identity.
/// No pathname is opened, no authority is conferred, and unsupported or
/// inconsistent handle information is refused.
pub fn held_directory_identity(file: &File) -> Result<FileIdentity, NativeError> {
    let before = win::info(file)?;
    check_kind(before, Kind::Directory)?;
    if before.identity.volume == 0
        || !file
            .metadata()
            .map_err(|error| NativeError::from_io(&error))?
            .is_dir()
    {
        return Err(NativeError::Unusable);
    }
    let after = win::info(file)?;
    check_kind(after, Kind::Directory)?;
    if after.identity != before.identity || after.attributes != before.attributes {
        return Err(NativeError::Unusable);
    }
    Ok(before.identity)
}
/// Read-only check of the exact caller-held ordinary file, including the
/// bounded stream inventory. It neither opens a pathname nor grants mutation
/// authority. The before/after observation is not an atomic stream lock.
pub fn verify_held_regular_file_no_named_streams(
    file: &File,
    expected_len: u64,
) -> Result<(), NativeError> {
    let before = win::info(file)?;
    check_kind(before, Kind::File)?;
    if before.len != expected_len
        || !file
            .metadata()
            .map_err(|error| NativeError::from_io(&error))?
            .is_file()
    {
        return Err(NativeError::Unusable);
    }
    win::verify_package_stream(file, Some(expected_len))?;
    let after = win::info(file)?;
    check_kind(after, Kind::File)?;
    if after != before {
        return Err(NativeError::Unusable);
    }
    Ok(())
}
impl Pin {
    fn new(path: PathBuf, file: File, kind: Kind) -> Result<Self, NativeError> {
        let info = win::info(&file)?;
        // Reparse points always refuse before using a child path or the resolved target name.
        check_kind(info, kind)?;
        if win::final_path(&file)? != extended(&path)? {
            return Err(NativeError::LinkOrAlias);
        }
        if kind == Kind::File
            && !file
                .metadata()
                .map_err(|e| NativeError::from_io(&e))?
                .is_file()
        {
            return Err(NativeError::NonRegular);
        }
        Ok(Self {
            path,
            file,
            info,
            kind,
        })
    }
    fn verify(&self) -> Result<(), NativeError> {
        let info = win::info(&self.file)?;
        check_kind(info, self.kind)?;
        if info.identity != self.info.identity
            || win::final_path(&self.file)? != extended(&self.path)?
        {
            return Err(NativeError::LinkOrAlias);
        }
        if self.kind == Kind::File && info != self.info {
            return Err(NativeError::Unusable);
        }
        Ok(())
    }
    fn verify_package_stream(&self) -> Result<(), NativeError> {
        self.verify()?;
        win::verify_package_stream(
            &self.file,
            (self.kind == Kind::File).then_some(self.info.len),
        )?;
        self.verify()
    }
    fn clone_pin(&self) -> Result<Self, NativeError> {
        self.verify()?;
        Ok(Self {
            path: self.path.clone(),
            file: self
                .file
                .try_clone()
                .map_err(|e| NativeError::from_io(&e))?,
            info: self.info,
            kind: self.kind,
        })
    }
}
fn open_options(path: &Path, kind: Kind) -> io::Result<File> {
    // Never request write/delete access or delete sharing. A file read also denies write
    // sharing and reports conflicts with an existing incompatible open as Locked.
    OpenOptions::new()
        .read(true)
        .share_mode(
            FILE_SHARE_READ
                | if kind == Kind::Directory {
                    FILE_SHARE_WRITE
                } else {
                    0
                },
        )
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Enumerate only one pinned parent, comparing actual preserved names. An exact opening is
/// insufficient by itself: case-insensitive lookup and explicit short names can resolve aliases.
fn exact_name(parent: &Pin, wanted: &str) -> Result<bool, NativeError> {
    parent.verify()?;
    let mut matched = false;
    for (index, row) in std::fs::read_dir(&parent.path)
        .map_err(|e| NativeError::from_io(&e))?
        .enumerate()
    {
        if index >= MAX_ENUM_ENTRIES {
            return Err(NativeError::Limit);
        }
        let name = row.map_err(|e| NativeError::from_io(&e))?.file_name();
        // Invalid UTF-16 cannot be equal to a valid requested Unicode name. Full inventory
        // enumerations below refuse such entries rather than silently filtering them.
        let Some(name) = name.to_str() else {
            continue;
        };
        if win::same_case_insensitive(name, wanted)? {
            if name != wanted || matched {
                return Err(NativeError::LinkOrAlias);
            }
            matched = true;
        }
    }
    parent.verify()?;
    Ok(matched)
}
fn open_child(parent: &Pin, name: &str, kind: Kind) -> Result<Option<Pin>, NativeError> {
    let exact = exact_name(parent, name)?;
    let path = parent.path.join(name);
    extended(&path)?;
    match open_options(&path, kind) {
        Ok(file) => {
            if !exact {
                return Err(NativeError::LinkOrAlias);
            }
            let pin = Pin::new(path, file, kind)?;
            if pin.info.identity.volume != parent.info.identity.volume {
                return Err(NativeError::LinkOrAlias);
            }
            if !exact_name(parent, name)? {
                return Err(NativeError::Unusable);
            }
            pin.verify()?;
            Ok(Some(pin))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && !exact => {
            // A missing component is evidence of absence only if the pinned parent's actual
            // names and the open attempt agree (no aliases, reparse ancestors or inaccessible file).
            if exact_name(parent, name)? {
                return Err(NativeError::Unusable);
            }
            Ok(None)
        }
        Err(error) => Err(NativeError::from_io(&error)),
    }
}

fn consider_hint_name(
    found: &mut Option<String>,
    actual: &str,
    wanted: &str,
) -> Result<(), NativeError> {
    if win::same_case_insensitive(actual, wanted)? {
        if found.is_some() {
            return Err(NativeError::LinkOrAlias);
        }
        component(actual)?;
        *found = Some(actual.to_owned());
    }
    Ok(())
}
fn unique_hint_name(parent: &Pin, wanted: &str) -> Result<Option<String>, NativeError> {
    parent.verify()?;
    let mut found = None;
    for (index, row) in std::fs::read_dir(&parent.path)
        .map_err(|error| NativeError::from_io(&error))?
        .enumerate()
    {
        if index >= MAX_ENUM_ENTRIES {
            return Err(NativeError::Limit);
        }
        let name = row
            .map_err(|error| NativeError::from_io(&error))?
            .file_name();
        if let Some(name) = name.to_str() {
            consider_hint_name(&mut found, name, wanted)?;
        }
    }
    parent.verify()?;
    Ok(found)
}
/// Discovery-only root resolution. A distinct spelling is accepted only when the parent is
/// explicitly case-insensitive, both spellings open the same ordinary directory identity,
/// and its exact preserved name/identity remain pinned. This is not a generic canonicalizer.
fn open_hint_child(parent: &Pin, wanted: &str, kind: Kind) -> Result<Option<Pin>, NativeError> {
    let Some(actual) = unique_hint_name(parent, wanted)? else {
        // Strict open detects a DOS/other alias resolving without a matching preserved name.
        return open_child(parent, wanted, kind);
    };
    if actual == wanted {
        return open_child(parent, wanted, kind);
    }
    if kind != Kind::Directory || !win::case_insensitive_directory(&parent.file)? {
        return Err(NativeError::LinkOrAlias);
    }
    let canonical = open_child(parent, &actual, Kind::Directory)?.ok_or(NativeError::Unusable)?;
    let original = parent.path.join(wanted);
    extended(&original)?;
    let original_file = open_options(&original, Kind::Directory).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            NativeError::LinkOrAlias
        } else {
            NativeError::from_io(&error)
        }
    })?;
    // Some Windows path-name queries retain opened spelling; only allow case differences
    // in the original handle's normalized final path. The canonical handle independently
    // proved exact preserved spelling. Identity, not that string comparison, binds the two.
    let original_info = win::info(&original_file)?;
    check_kind(original_info, Kind::Directory)?;
    let canonical_name = extended(&canonical.path)?;
    if original_info.identity != canonical.info.identity
        || !win::same_case_insensitive(&win::final_path(&original_file)?, &canonical_name)?
        || !win::case_insensitive_directory(&parent.file)?
        || unique_hint_name(parent, wanted)?.as_deref() != Some(actual.as_str())
    {
        return Err(NativeError::LinkOrAlias);
    }
    let current = win::info(&original_file)?;
    check_kind(current, Kind::Directory)?;
    if current.identity != canonical.info.identity
        || !win::same_case_insensitive(&win::final_path(&original_file)?, &canonical_name)?
    {
        return Err(NativeError::LinkOrAlias);
    }
    canonical.verify()?;
    parent.verify()?;
    Ok(Some(canonical))
}

pub struct NativeRoot {
    pins: Vec<Pin>,
}
impl NativeRoot {
    /// Open an exact existing local fixed-disk root (including a drive root for a narrowly
    /// selected library). No UNC/device/ADS, traversal, DOS aliases, reparses or case aliases.
    pub fn open(path: &Path) -> Result<Self, NativeError> {
        Self::open_using(path, open_child)
    }
    /// Resolve a fixed metadata-derived discovery root/launcher library hint with ordinary
    /// case-insensitive spellings. Returns only the pinned preserved path after dual-handle
    /// identity proof. Manual selection, package/target roots and relative paths must use the
    /// exact `open`/`open_subdir`/`open_file` interfaces instead. Not an install authorization.
    pub(crate) fn open_discovery_hint(path: &Path) -> Result<Self, NativeError> {
        Self::open_using(path, open_hint_child)
    }
    fn open_using(
        path: &Path,
        resolve: fn(&Pin, &str, Kind) -> Result<Option<Pin>, NativeError>,
    ) -> Result<Self, NativeError> {
        let (drive, parts) = absolute_parts(path)?;
        if !win::fixed_drive(&drive) {
            return Err(NativeError::NotLocal);
        }
        let drive = PathBuf::from(drive);
        let file = open_options(&drive, Kind::Directory).map_err(|e| NativeError::from_io(&e))?;
        let mut pins = vec![Pin::new(drive, file, Kind::Directory)?];
        for part in parts {
            let pin = resolve(pins.last().expect("drive pin"), part, Kind::Directory)?
                .ok_or(NativeError::Unavailable)?;
            // Ancestor identity cannot cycle or cross mount/reparse volumes.
            if pins.iter().any(|p| p.info.identity == pin.info.identity) {
                return Err(NativeError::LinkOrAlias);
            }
            pins.push(pin);
        }
        let root = Self { pins };
        root.verify()?;
        Ok(root)
    }
    fn leaf(&self) -> &Pin {
        self.pins.last().expect("root pin")
    }
    fn verify(&self) -> Result<(), NativeError> {
        for pin in &self.pins {
            pin.verify()?;
        }
        Ok(())
    }
    pub fn path(&self) -> &Path {
        &self.leaf().path
    }
    pub fn identity(&self) -> FileIdentity {
        self.leaf().info.identity
    }
    /// Read-only observation of the exact held root directory's data streams.
    /// A named stream or unavailable query is refusal, not write authority.
    pub fn verify_no_named_streams(&self) -> Result<(), NativeError> {
        self.verify()?;
        self.leaf().verify_package_stream()?;
        self.verify()
    }
    pub fn open_subdir(&self, relative: &str) -> Result<Option<Self>, NativeError> {
        let parts = relative_parts(relative, true)?;
        self.verify()?;
        if self.pins.len() + parts.len() > MAX_COMPONENTS + 1 {
            return Err(NativeError::Limit);
        }
        let mut pins = self
            .pins
            .iter()
            .map(Pin::clone_pin)
            .collect::<Result<Vec<_>, _>>()?;
        for part in parts {
            let Some(pin) = open_child(pins.last().expect("root pin"), part, Kind::Directory)?
            else {
                return Ok(None);
            };
            if pins.iter().any(|p| p.info.identity == pin.info.identity) {
                return Err(NativeError::LinkOrAlias);
            }
            pins.push(pin);
        }
        let root = Self { pins };
        root.verify()?;
        Ok(Some(root))
    }
    pub fn open_file(&self, relative: &str) -> Result<Option<PinnedFile<'_>>, NativeError> {
        let parts = relative_parts(relative, false)?;
        self.verify()?;
        if self.pins.len() + parts.len() > MAX_COMPONENTS + 1 {
            return Err(NativeError::Limit);
        }
        let (name, parents) = parts.split_last().ok_or(NativeError::InvalidPath)?;
        let mut pins: Vec<Pin> = Vec::new();
        for part in parents {
            let Some(pin) = open_child(
                pins.last().unwrap_or_else(|| self.leaf()),
                part,
                Kind::Directory,
            )?
            else {
                return Ok(None);
            };
            if self
                .pins
                .iter()
                .chain(&pins)
                .any(|p| p.info.identity == pin.info.identity)
            {
                return Err(NativeError::LinkOrAlias);
            }
            pins.push(pin);
        }
        let Some(file) = open_child(pins.last().unwrap_or_else(|| self.leaf()), name, Kind::File)?
        else {
            return Ok(None);
        };
        let file = PinnedFile {
            root: self,
            parents: pins,
            file,
            consumed: 0,
        };
        file.verify_stable()?;
        Ok(Some(file))
    }
    pub fn read_relative(
        &self,
        relative: &str,
        limit: usize,
    ) -> Result<Option<ObservedBytes>, NativeError> {
        if limit > MAX_READ_BYTES {
            return Err(NativeError::Limit);
        }
        let Some(mut file) = self.open_file(relative)? else {
            return Ok(None);
        };
        if file.len() > limit as u64 {
            return Err(NativeError::Limit);
        }
        let mut bytes = Vec::with_capacity(file.len() as usize);
        (&mut file)
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        file.verify_stable()?;
        if bytes.len() as u64 != file.len() || bytes.len() > limit {
            return Err(NativeError::Unusable);
        }
        let digest = Sha256(Hasher::digest(&bytes).into());
        Ok(Some(ObservedBytes {
            identity: file.identity(),
            bytes,
            digest,
        }))
    }
    pub fn hash_relative(
        &self,
        relative: &str,
        limit: u64,
    ) -> Result<Option<FileEvidence>, NativeError> {
        if limit > MAX_HASH_BYTES {
            return Err(NativeError::Limit);
        }
        let Some(mut file) = self.open_file(relative)? else {
            return Ok(None);
        };
        if file.len() > limit {
            return Err(NativeError::Limit);
        }
        let mut hash = Hasher::new();
        let mut bytes = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer).map_err(read_error)?;
            if read == 0 {
                break;
            }
            bytes = bytes
                .checked_add(read as u64)
                .filter(|n| *n <= limit)
                .ok_or(NativeError::Limit)?;
            hash.update(&buffer[..read]);
        }
        file.verify_stable()?;
        if bytes != file.len() {
            return Err(NativeError::Unusable);
        }
        Ok(Some(FileEvidence {
            identity: file.identity(),
            bytes,
            digest: Sha256(hash.finalize().into()),
        }))
    }
    pub fn observe(&self, relative: &str) -> Observation {
        match self.hash_relative(relative, MAX_HASH_BYTES) {
            Ok(Some(file)) => Observation::VerifiedRegular(file.digest),
            Ok(None) => Observation::VerifiedAbsent,
            Err(NativeError::LinkOrAlias | NativeError::InvalidPath) => Observation::LinkOrAlias,
            Err(NativeError::NonRegular) => Observation::NonRegular,
            Err(_) => Observation::Unreadable,
        }
    }
    /// List actual preserved direct child names only; each later read revalidates the path.
    pub fn enumerate(
        &self,
        relative: &str,
        limit: usize,
    ) -> Result<Option<Vec<String>>, NativeError> {
        if limit > MAX_ENUM_ENTRIES {
            return Err(NativeError::Limit);
        }
        let Some(directory) = self.open_subdir(relative)? else {
            return Ok(None);
        };
        directory.verify()?;
        let mut names = Vec::new();
        for row in std::fs::read_dir(directory.path()).map_err(|e| NativeError::from_io(&e))? {
            if names.len() >= limit {
                return Err(NativeError::Limit);
            }
            let name = row
                .map_err(|e| NativeError::from_io(&e))?
                .file_name()
                .into_string()
                .map_err(|_| NativeError::LinkOrAlias)?;
            component(&name)?;
            names.push(name);
        }
        // Ordinal case folding uses Windows semantics, not an ASCII-only key. Valid strings
        // always produce a comparison; any native failure is an explicit refusal.
        let mut failed = false;
        names.sort_by(|a, b| {
            win::ordinal_case_cmp(a, b).unwrap_or_else(|_| {
                failed = true;
                a.cmp(b)
            })
        });
        if failed {
            return Err(NativeError::Unavailable);
        }
        for pair in names.windows(2) {
            if win::same_case_insensitive(&pair[0], &pair[1])? {
                return Err(NativeError::LinkOrAlias);
            }
        }
        directory.verify()?;
        Ok(Some(names))
    }
    /// Whole bounded **package** tree, no filtering. Empty descendant directories, aliases,
    /// nonregular entries, unreadability and attached named data streams refuse. Thus every
    /// accepted directory is a prefix of an observed file; neither empty directories nor ADS
    /// can evade exact package inventory. Ordinary discovery/target reads do not impose this
    /// package-only stream rule.
    pub fn walk_regular(
        &self,
        relative: &str,
        limit: usize,
    ) -> Result<Option<Vec<String>>, NativeError> {
        relative_parts(relative, true)?;
        if limit > MAX_ENUM_ENTRIES {
            return Err(NativeError::Limit);
        }
        if self.open_subdir(relative)?.is_none() {
            return Ok(None);
        }
        let mut state = Walk {
            files: Vec::new(),
            directories: 0,
            entries: 0,
            limit,
        };
        self.walk(relative, true, &mut state)?;
        state.files.sort();
        self.verify()?;
        Ok(Some(state.files))
    }
    fn walk(&self, relative: &str, top: bool, state: &mut Walk) -> Result<(), NativeError> {
        state.directories += 1;
        if state.directories > MAX_TREE_DIRS {
            return Err(NativeError::Limit);
        }
        // Keep the observed directory pinned throughout this traversal. Check the package
        // root and package-relative ancestors, never unrelated volume/path ancestors.
        let directory = self.open_subdir(relative)?.ok_or(NativeError::Unusable)?;
        for pin in &directory.pins[self.pins.len() - 1..] {
            pin.verify_package_stream()?;
        }
        let names = directory
            .enumerate("", MAX_ENUM_ENTRIES)?
            .ok_or(NativeError::Unusable)?;
        if names.is_empty() && !top {
            return Err(NativeError::Unusable);
        }
        for name in names {
            state.entries += 1;
            if state.entries > MAX_ENUM_ENTRIES {
                return Err(NativeError::Limit);
            }
            let child = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            match self.open_subdir(&child) {
                Ok(Some(_)) => self.walk(&child, false, state)?,
                Err(NativeError::NonRegular) => {
                    if state.files.len() >= state.limit {
                        return Err(NativeError::Limit);
                    }
                    let file = self.open_file(&child)?.ok_or(NativeError::Unusable)?;
                    file.verify_package_streams()?;
                    state.files.push(child);
                }
                Ok(None) => return Err(NativeError::Unusable),
                Err(error) => return Err(error),
            }
        }
        for pin in &directory.pins[self.pins.len() - 1..] {
            pin.verify_package_stream()?;
        }
        Ok(())
    }
    /// Hold all opened regular file handles and their ancestor pins while a caller verifies
    /// package bytes. Reject attached streams before returning the original pinned handles;
    /// re-scan exact names/streams while handles remain open to detect ordinary changes.
    pub fn open_inventory(
        &self,
        relative: &str,
        limit: usize,
    ) -> Result<Option<Vec<(String, PinnedFile<'_>)>>, NativeError> {
        let Some(names) = self.walk_regular(relative, limit)? else {
            return Ok(None);
        };
        let mut files = Vec::with_capacity(names.len());
        for name in &names {
            let file = self.open_file(name)?.ok_or(NativeError::Unusable)?;
            file.verify_package_streams()?;
            if files
                .iter()
                .any(|(_, existing): &(String, PinnedFile<'_>)| {
                    existing.identity() == file.identity()
                })
            {
                return Err(NativeError::LinkOrAlias);
            }
            files.push((name.clone(), file));
        }
        if self.walk_regular(relative, limit)?.as_ref() != Some(&names) {
            return Err(NativeError::Unusable);
        }
        for (_, file) in &files {
            file.verify_package_streams()?;
        }
        Ok(Some(files))
    }
    pub fn free_space(&self) -> Result<u64, NativeError> {
        self.verify()?;
        let bytes = win::free_space(&extended(self.path())?)?;
        self.verify()?;
        Ok(bytes)
    }
    pub fn pe_relative(&self, relative: &str) -> Result<Option<PeMetadata>, NativeError> {
        let Some(mut file) = self.open_file(relative)? else {
            return Ok(None);
        };
        pe::inspect(&mut file).map(Some)
    }
}
struct Walk {
    files: Vec<String>,
    directories: usize,
    entries: usize,
    limit: usize,
}

/// Read-only regular file handle and ancestor pins. The file is never publicly exposed as
/// a writable or native raw handle. EOF/explicit checks revalidate identity and metadata.
pub struct PinnedFile<'a> {
    root: &'a NativeRoot,
    parents: Vec<Pin>,
    file: Pin,
    consumed: u64,
}
impl PinnedFile<'_> {
    pub fn identity(&self) -> FileIdentity {
        self.file.info.identity
    }
    pub fn len(&self) -> u64 {
        self.file.info.len
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn verify_stable(&self) -> Result<(), NativeError> {
        self.root.verify()?;
        for pin in &self.parents {
            pin.verify()?;
        }
        self.file.verify()
    }
    /// Check only this exact held ordinary file for unexpected named streams.
    pub fn verify_no_named_streams(&self) -> Result<(), NativeError> {
        self.verify_stable()?;
        self.file.verify_package_stream()?;
        self.verify_stable()
    }
    /// Package-only final gate on the exact held file, every package-relative directory and
    /// package root. The ordinary discovery/game file observations remain unchanged.
    pub(crate) fn verify_package_streams(&self) -> Result<(), NativeError> {
        self.verify_stable()?;
        self.root.leaf().verify_package_stream()?;
        for pin in &self.parents {
            pin.verify_package_stream()?;
        }
        self.file.verify_package_stream()?;
        self.verify_stable()
    }
}
impl Read for PinnedFile<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.len() > MAX_HASH_BYTES {
            return Err(io_error(NativeError::Limit));
        }
        let remaining = self
            .len()
            .checked_sub(self.consumed)
            .ok_or_else(|| io_error(NativeError::Unusable))?;
        if remaining == 0 {
            // Probe exactly one extra byte and revalidate without returning out-of-bound data.
            let mut probe = [0];
            if self.file.file.read(&mut probe)? != 0 {
                return Err(io_error(NativeError::Unusable));
            }
            self.verify_stable().map_err(io_error)?;
            return Ok(0);
        }
        let max = buffer.len().min(remaining as usize);
        let read = self.file.file.read(&mut buffer[..max])?;
        if read == 0 {
            return Err(io_error(NativeError::Unusable));
        }
        self.consumed += read as u64;
        Ok(read)
    }
}

#[cfg(test)]
pub(crate) mod tests;
