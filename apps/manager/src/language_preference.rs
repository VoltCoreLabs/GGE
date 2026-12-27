//! Explicit local language preference, separate from the profile catalogue.
//! Startup is read-only. Only a fixed dedicated LocalAppData sibling and its
//! bounded immutable revision leaves may be created after Remember. No
//! replacement, adoption, cleanup, generic writer or game/runtime authority.
use crate::diagnostic_export::{case_insensitive, identity, open_parent, preset_destination_clear};
use gge_installer::{
    discovery::Candidate,
    native::{FileIdentity, NativeRoot, PinnedFile, verify_held_regular_file_no_named_streams},
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    mem::{offset_of, size_of},
    os::windows::io::{AsRawHandle, FromRawHandle},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT,
            FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, FileRenameInformation,
            NtCreateFile, NtSetInformationFile,
        },
    },
    Win32::{
        Foundation::{
            GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE,
            OBJ_DONT_REPARSE, UNICODE_STRING,
        },
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_NORMAL, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, SYNCHRONIZE,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

const SCOPE: &str = "io.voltcorelabs.gge.manager.settings-v1";
const MAX_REVISION: u16 = 128;
const MAX_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Language {
    Russian,
    English,
}
impl Language {
    pub(crate) fn from_english(english: bool) -> Self {
        if english {
            Self::English
        } else {
            Self::Russian
        }
    }
    pub(crate) fn english(self) -> bool {
        self == Self::English
    }
    fn code(self) -> &'static str {
        match self {
            Self::Russian => "ru",
            Self::English => "en",
        }
    }
    pub(crate) fn name(self, en: bool) -> &'static str {
        match (self, en) {
            (Self::Russian, false) => "Русский",
            (Self::English, false) => "Английский",
            (Self::Russian, true) => "Russian",
            (Self::English, true) => "English",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Error {
    Refused,
    Stale,
    Capacity,
    Uncertain,
}
impl Error {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Refused => (
                "Настройки недоступны или неоднозначны. Файлы не изменяются.",
                "Settings unavailable or ambiguous. Files are not changed.",
            ),
            Self::Stale => (
                "Настройки изменились. Откройте Manager заново; ничего не подтверждено.",
                "Settings changed. Reopen Manager; nothing confirmed.",
            ),
            Self::Capacity => (
                "История настроек заполнена. Старые записи сохранены.",
                "Settings history is full. Older records are preserved.",
            ),
            Self::Uncertain => (
                "Запись не подтверждена. Возможный файл оставлен; повтор не выполняется.",
                "Write unconfirmed. Any possible file is preserved; no retry.",
            ),
        };
        if en { english } else { ru }
    }
}
type Result<T> = std::result::Result<T, Error>;

fn record(owner: Uuid, revision: u16, language: Language) -> Vec<u8> {
    format!(
        r#"{{"schemaVersion":1,"owner":"{}","revision":{},"language":"{}"}}"#,
        owner.simple(),
        revision,
        language.code()
    )
    .into_bytes()
}
fn parse(bytes: &[u8], revision: u16) -> Result<(Uuid, Language)> {
    if !(1..=MAX_BYTES).contains(&bytes.len()) || !(1..=MAX_REVISION).contains(&revision) {
        return Err(Error::Refused);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Refused)?;
    let (owner, tail) = text
        .strip_prefix(r#"{"schemaVersion":1,"owner":""#)
        .and_then(|text| text.split_once(r#"","revision":"#))
        .ok_or(Error::Refused)?;
    let (actual, language) = tail.split_once(r#","language":""#).ok_or(Error::Refused)?;
    let owner = Uuid::parse_str(owner).map_err(|_| Error::Refused)?;
    let raw = owner.as_bytes();
    let language = match language {
        "ru\"}" => Language::Russian,
        "en\"}" => Language::English,
        _ => return Err(Error::Refused),
    };
    if raw[6] >> 4 != 4
        || raw[8] & 0xc0 != 0x80
        || actual.parse::<u16>().ok() != Some(revision)
        || record(owner, revision, language) != bytes
    {
        return Err(Error::Refused);
    }
    Ok((owner, language))
}
fn leaf(revision: u16) -> String {
    format!("rev-{revision:03}.json")
}
fn staging(revision: u16) -> String {
    format!("stage-{revision:03}.json")
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Seal {
    identity: FileIdentity,
    bytes: Vec<u8>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct History {
    directory: FileIdentity,
    owner: Uuid,
    language: Language,
    records: Vec<Seal>,
}
/// Private observation lease. Native identities and UUID never reach the UI,
/// exported JSON, application protocol or startup diagnostic output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Snapshot {
    parent: FileIdentity,
    parent_path: PathBuf,
    history: Option<History>,
}
impl Snapshot {
    pub(crate) fn language(&self) -> Option<Language> {
        self.history.as_ref().map(|h| h.language)
    }
    pub(crate) fn capacity(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|h| h.records.len() >= usize::from(MAX_REVISION))
    }
}
fn names(parent: &NativeRoot) -> Result<Vec<String>> {
    parent
        .enumerate(SCOPE, usize::from(MAX_REVISION) + 1)
        .map_err(|_| Error::Refused)?
        .ok_or(Error::Refused)
}
fn history<'a>(
    parent: &NativeRoot,
    settings: &'a NativeRoot,
) -> Result<(History, Vec<PinnedFile<'a>>)> {
    settings
        .verify_no_named_streams()
        .map_err(|_| Error::Refused)?;
    let actual = names(parent)?;
    if actual.is_empty()
        || actual.len() > usize::from(MAX_REVISION)
        || actual
            .iter()
            .zip(1..=MAX_REVISION)
            .any(|(name, n)| *name != leaf(n))
    {
        return Err(Error::Refused);
    }
    let mut records = Vec::with_capacity(actual.len());
    let mut files = Vec::with_capacity(actual.len());
    let mut owner = None;
    let mut lang = Language::Russian;
    for (index, name) in actual.iter().enumerate() {
        let revision = u16::try_from(index + 1).map_err(|_| Error::Refused)?;
        let mut file = settings
            .open_file(name)
            .map_err(|_| Error::Refused)?
            .ok_or(Error::Refused)?;
        if file.len() > MAX_BYTES as u64 {
            return Err(Error::Refused);
        }
        file.verify_no_named_streams().map_err(|_| Error::Refused)?;
        let mut bytes = Vec::new();
        (&mut file)
            .take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Refused)?;
        file.verify_no_named_streams().map_err(|_| Error::Refused)?;
        let (id, value) = parse(&bytes, revision)?;
        if owner.is_some_and(|previous| previous != id) || bytes.len() as u64 != file.len() {
            return Err(Error::Refused);
        }
        owner = Some(id);
        lang = value;
        records.push(Seal {
            identity: file.identity(),
            bytes,
        });
        files.push(file);
    }
    if names(parent)? != actual
        || files
            .iter()
            .any(|file| file.verify_no_named_streams().is_err())
    {
        return Err(Error::Refused);
    }
    settings
        .verify_no_named_streams()
        .map_err(|_| Error::Refused)?;
    Ok((
        History {
            directory: settings.identity(),
            owner: owner.ok_or(Error::Refused)?,
            language: lang,
            records,
        },
        files,
    ))
}
fn snapshot(parent: &NativeRoot) -> Result<Snapshot> {
    let settings = parent.open_subdir(SCOPE).map_err(|_| Error::Refused)?;
    let history = settings
        .as_ref()
        .map(|settings| {
            if !preset_destination_clear(settings, None) {
                return Err(Error::Refused);
            }
            history(parent, settings).map(|(h, _)| h)
        })
        .transpose()?;
    Ok(Snapshot {
        parent: parent.identity(),
        parent_path: parent.path().into(),
        history,
    })
}
fn selected_pin(selected: Option<&Candidate>) -> Result<Option<NativeRoot>> {
    selected
        .map(|candidate| {
            let root = NativeRoot::open(candidate.local_path()).map_err(|_| Error::Refused)?;
            candidate
                .matches_observed_root(&root)
                .then_some(root)
                .ok_or(Error::Refused)
        })
        .transpose()
}
fn open_app_data(path: &Path, selected: Option<&NativeRoot>) -> Result<NativeRoot> {
    let parent = NativeRoot::open(path).map_err(|_| Error::Refused)?;
    if parent.verify_no_named_streams().is_err() || !preset_destination_clear(&parent, selected) {
        return Err(Error::Refused);
    }
    Ok(parent)
}
fn load_at(root: &Path) -> Result<Snapshot> {
    snapshot(&open_app_data(root, None)?)
}
pub(crate) fn load_current() -> Result<Snapshot> {
    let root = crate::desktop::local_data_root().map_err(|_| Error::Refused)?;
    load_at(&root)
}

fn handle(file: &File) -> HANDLE {
    file.as_raw_handle().cast()
}
fn exact_parent(root: &NativeRoot, file: &File) -> bool {
    root.verify_no_named_streams().is_ok()
        && case_insensitive(file)
        && identity(file, true)
            .is_some_and(|(volume, id)| root.identity().matches_native_parts(volume, id))
}
/// Fixed-name authority only. Neither paths nor caller-supplied names are
/// accepted at this mutation seam.
enum NewLeaf {
    Directory,
    Stage(u16),
}
fn create(parent: &File, kind: NewLeaf) -> Result<File> {
    let (name, desired, sharing, options) = match kind {
        NewLeaf::Directory => (
            SCOPE.into(),
            FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_DIRECTORY_FILE,
        ),
        NewLeaf::Stage(revision) if (1..=MAX_REVISION).contains(&revision) => (
            staging(revision),
            GENERIC_READ | GENERIC_WRITE | DELETE,
            0,
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT,
        ),
        _ => return Err(Error::Refused),
    };
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let length = (wide.len() * 2) as u16;
    wide.push(0);
    let unicode = UNICODE_STRING {
        Length: length,
        MaximumLength: length + 2,
        Buffer: wide.as_mut_ptr(),
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: handle(parent),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut raw = std::ptr::null_mut();
    let mut iosb = IO_STATUS_BLOCK::default();
    // SAFETY: exactly one fixed component under retained verified directory;
    // exclusive native FILE_CREATE (never open-existing), no EA/allocation.
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            desired | SYNCHRONIZE,
            &attrs,
            &mut iosb,
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            sharing,
            FILE_CREATE,
            options | FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null(),
            0,
        )
    };
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(if status < 0 {
            Error::Refused
        } else {
            Error::Uncertain
        });
    }
    // SAFETY: sole newly returned owned handle, closed on every return.
    let file = unsafe { File::from_raw_handle(raw.cast()) };
    if status != 0 || iosb.Information != 2 {
        return Err(Error::Uncertain);
    }
    Ok(file)
}
fn publish(file: &File, revision: u16, expected_len: u64) -> Result<()> {
    if !(1..=MAX_REVISION).contains(&revision) {
        return Err(Error::Refused);
    }
    let units: Vec<u16> = leaf(revision).encode_utf16().collect();
    let name_bytes = units.len() * 2;
    let head = offset_of!(FILE_RENAME_INFORMATION, FileName);
    let size = (head + name_bytes).max(size_of::<FILE_RENAME_INFORMATION>());
    let mut storage = vec![0u64; size.div_ceil(8)];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    // SAFETY: exact aligned variable-sized native record. ReplaceIfExists
    // remains FALSE. Null RootDirectory in Native FileRenameInformation uses
    // same parent and the single fixed leaf, as in the owned installer.
    unsafe {
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            units.as_ptr(),
            storage.as_mut_ptr().cast::<u8>().add(head).cast::<u16>(),
            units.len(),
        );
    }
    let mut iosb = IO_STATUS_BLOCK::default();
    // Default-stream sharing is not a named-stream exclusion guarantee.
    // Query the exact held stage immediately before rename, using the same
    // bounded native stream parser as the read-only postflight. No pathname
    // reopening or atomic per-stream exclusion is claimed.
    verify_held_regular_file_no_named_streams(file, expected_len).map_err(|_| Error::Uncertain)?;
    // SAFETY: exact exclusive DELETE-capable held stage handle; no replace,
    // POSIX flag, delete or destination path lookup outside this parent.
    let status = unsafe {
        NtSetInformationFile(
            handle(file),
            &mut iosb,
            info.cast(),
            size as u32,
            FileRenameInformation,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(Error::Uncertain)
    }
}

fn remember_at(
    root: &Path,
    expected: &Snapshot,
    language: Language,
    selected: Option<&Candidate>,
) -> Result<Snapshot> {
    let selected = selected_pin(selected)?;
    let parent = open_app_data(root, selected.as_ref())?;
    if parent.identity() != expected.parent || parent.path() != expected.parent_path {
        return Err(Error::Stale);
    }
    let mut settings = parent.open_subdir(SCOPE).map_err(|_| Error::Refused)?;
    let fresh = settings.is_none();
    if fresh != expected.history.is_none() {
        return Err(Error::Stale);
    }
    // A genuinely absent dedicated directory can be created ONLY by the
    // explicit Remember winner. An existing incomplete one is never adopted.
    let mut bootstrap_pin = None;
    if fresh {
        let directory = open_parent(&parent).map_err(|_| Error::Refused)?;
        if !exact_parent(&parent, &directory)
            || !preset_destination_clear(&parent, selected.as_ref())
            || !matches!(parent.open_subdir(SCOPE), Ok(None))
        {
            return Err(Error::Stale);
        }
        let created = create(&directory, NewLeaf::Directory)?;
        let created_id = identity(&created, true).ok_or(Error::Uncertain)?;
        let verified = parent
            .open_subdir(SCOPE)
            .map_err(|_| Error::Uncertain)?
            .ok_or(Error::Uncertain)?;
        if !verified
            .identity()
            .matches_native_parts(created_id.0, created_id.1)
        {
            return Err(Error::Uncertain);
        }
        bootstrap_pin = Some(created);
        settings = Some(verified);
    }
    let settings = settings.as_ref().ok_or(Error::Uncertain)?;
    let fail = if fresh {
        Error::Uncertain
    } else {
        Error::Refused
    };
    if !preset_destination_clear(settings, selected.as_ref()) {
        return Err(fail);
    }
    let (owner, revision, old_records, files) = if fresh {
        if !names(&parent).map_err(|_| fail)?.is_empty() {
            return Err(fail);
        }
        (Uuid::new_v4(), 1, Vec::new(), Vec::new())
    } else {
        let (before, files) = history(&parent, settings)?;
        if expected.history.as_ref() != Some(&before) {
            return Err(Error::Stale);
        }
        if before.language == language {
            return Ok(expected.clone());
        }
        let revision = u16::try_from(before.records.len())
            .map_err(|_| Error::Capacity)?
            .checked_add(1)
            .filter(|n| *n <= MAX_REVISION)
            .ok_or(Error::Capacity)?;
        (before.owner, revision, before.records, files)
    };
    let directory = open_parent(settings).map_err(|_| fail)?;
    let old_names: Vec<_> = (1..revision).map(leaf).collect();
    if !exact_parent(settings, &directory)
        || !preset_destination_clear(settings, selected.as_ref())
        || names(&parent).map_err(|_| fail)? != old_names
        || files.iter().any(|f| f.verify_no_named_streams().is_err())
    {
        return Err(fail);
    }
    let bytes = record(owner, revision, language);
    if bytes.len() > MAX_BYTES {
        return Err(fail);
    }
    let mut file = create(&directory, NewLeaf::Stage(revision))
        .map_err(|error| if fresh { Error::Uncertain } else { error })?;
    let file_id = identity(&file, false).ok_or(Error::Uncertain)?;
    if identity(&directory, true).is_none_or(|(volume, _)| volume != file_id.0) {
        return Err(Error::Uncertain);
    }
    let mut check = vec![0; bytes.len()];
    let mut staged_names = old_names.clone();
    staged_names.push(staging(revision));
    if file.write_all(&bytes).is_err()
        || file.sync_all().is_err()
        || file.seek(SeekFrom::Start(0)).is_err()
        || file.read_exact(&mut check).is_err()
        || check != bytes
        || file
            .metadata()
            .map_or(true, |m| m.len() != bytes.len() as u64)
        || identity(&file, false) != Some(file_id)
        || !exact_parent(settings, &directory)
        || !preset_destination_clear(settings, selected.as_ref())
        || names(&parent).map_err(|_| Error::Uncertain)? != staged_names
        || files.iter().any(|f| f.verify_no_named_streams().is_err())
    {
        return Err(Error::Uncertain);
    }
    publish(&file, revision, bytes.len() as u64)?;
    drop(file);
    let (after, _after_pins) = history(&parent, settings).map_err(|_| Error::Uncertain)?;
    if after.owner != owner
        || after.language != language
        || after.records.len() != usize::from(revision)
        || after.records[..old_records.len()] != old_records
        || after.records.last().is_none_or(|record| {
            !record.identity.matches_native_parts(file_id.0, file_id.1) || record.bytes != bytes
        })
        || !exact_parent(settings, &directory)
    {
        return Err(Error::Uncertain);
    }
    drop(bootstrap_pin);
    Ok(Snapshot {
        parent: parent.identity(),
        parent_path: parent.path().into(),
        history: Some(after),
    })
}
pub(crate) fn remember_current(
    expected: &Snapshot,
    language: Language,
    selected: Option<&Candidate>,
) -> Result<Snapshot> {
    let root = crate::desktop::local_data_root().map_err(|_| Error::Refused)?;
    remember_at(&root, expected, language, selected)
}

#[cfg(test)]
pub(crate) fn assert_native_fixture(base: &Path) {
    let root = base.join("language-app-data");
    std::fs::create_dir(&root).unwrap();
    let initial = load_at(&root).unwrap();
    assert_eq!(initial.language(), None);
    assert!(!root.join(SCOPE).exists());
    let one = remember_at(&root, &initial, Language::English, None).unwrap();
    assert_eq!(load_at(&root).unwrap(), one);
    assert_eq!(one.language(), Some(Language::English));
    let path = root.join(SCOPE).join(leaf(1));
    let original = std::fs::read(&path).unwrap();
    assert_eq!(
        remember_at(&root, &initial, Language::Russian, None),
        Err(Error::Stale)
    );
    let two = remember_at(&root, &one, Language::Russian, None).unwrap();
    assert_eq!(load_at(&root).unwrap(), two);
    assert_eq!(two.language(), Some(Language::Russian));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(
        remember_at(&root, &two, Language::Russian, None).unwrap(),
        two
    );
    assert_eq!(std::fs::read_dir(root.join(SCOPE)).unwrap().count(), 2);
    assert!(!root.join(gge_presets::storage::MANAGER_APP_ID).exists());
    // Current bytes/identity, not merely the revision number, are the lease.
    let latest = root.join(SCOPE).join(leaf(2));
    let latest_bytes = std::fs::read(&latest).unwrap();
    for invalid in [b"{}".as_slice(), b"partial fixture".as_slice()] {
        assert_eq!(parse(invalid, 2), Err(Error::Refused));
    }
    let foreign_stream = root.join(SCOPE).join("rev-002.json:fixture");
    std::fs::write(&foreign_stream, b"owned test stream").unwrap();
    assert_eq!(load_at(&root), Err(Error::Refused));
    assert_eq!(
        remember_at(&root, &two, Language::English, None),
        Err(Error::Refused)
    );
    assert_eq!(std::fs::read(&latest).unwrap(), latest_bytes);
    assert_eq!(
        std::fs::read(&foreign_stream).unwrap(),
        b"owned test stream"
    );
    std::fs::remove_file(&foreign_stream).unwrap();
    // A closed named stream on the exact stage is refused before rename.
    // Test-only close/reopen of the same identity makes the ADS fixture
    // deterministic even if a concurrent stream open would be sharing-denied.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let pinned = NativeRoot::open(&root.join(SCOPE)).unwrap();
        let directory = open_parent(&pinned).unwrap();
        let stage_path = root.join(SCOPE).join(staging(4));
        let target_path = root.join(SCOPE).join(leaf(4));
        let ads_path = root.join(SCOPE).join("stage-004.json:fixture");
        let mut stage = create(&directory, NewLeaf::Stage(4)).unwrap();
        let stage_bytes = record(two.history.as_ref().unwrap().owner, 4, Language::English);
        stage.write_all(&stage_bytes).unwrap();
        stage.sync_all().unwrap();
        let stage_id = identity(&stage, false).unwrap();
        drop(stage);
        std::fs::write(&ads_path, b"closed competing fixture stream").unwrap();
        let held = std::fs::OpenOptions::new()
            .access_mode(GENERIC_READ | DELETE | SYNCHRONIZE)
            .share_mode(0)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&stage_path)
            .unwrap();
        assert_eq!(identity(&held, false), Some(stage_id));
        assert!(
            verify_held_regular_file_no_named_streams(&held, stage_bytes.len() as u64).is_err()
        );
        assert_eq!(
            publish(&held, 4, stage_bytes.len() as u64),
            Err(Error::Uncertain)
        );
        drop(held);
        assert!(!target_path.exists());
        assert_eq!(std::fs::read(&stage_path).unwrap(), stage_bytes);
        assert_eq!(
            std::fs::read(&ads_path).unwrap(),
            b"closed competing fixture stream"
        );
    }
    // Actual no-clobber native publication: a competing destination created
    // after our stage must not be overwritten. Neither artifact is removed.
    let partial = root.join(SCOPE).join(staging(3));
    let collision = root.join(SCOPE).join(leaf(3));
    let pinned = NativeRoot::open(&root.join(SCOPE)).unwrap();
    let directory = open_parent(&pinned).unwrap();
    let mut stage = create(&directory, NewLeaf::Stage(3)).unwrap();
    stage.write_all(b"partial fixture").unwrap();
    stage.sync_all().unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&collision)
        .unwrap()
        .write_all(b"foreign revision fixture")
        .unwrap();
    assert_eq!(
        publish(&stage, 3, b"partial fixture".len() as u64),
        Err(Error::Uncertain)
    );
    drop(stage);
    drop(directory);
    drop(pinned);
    assert_eq!(load_at(&root), Err(Error::Refused));
    assert_eq!(
        remember_at(&root, &two, Language::English, None),
        Err(Error::Refused)
    );
    assert_eq!(std::fs::read(&partial).unwrap(), b"partial fixture");
    assert_eq!(
        std::fs::read(&collision).unwrap(),
        b"foreign revision fixture"
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let redirected = base.join("language-redirected-game");
    std::fs::create_dir(&redirected).unwrap();
    let pre = load_at(&redirected).unwrap();
    std::fs::write(redirected.join("GTA5.exe"), b"inert game marker").unwrap();
    assert_eq!(load_at(&redirected), Err(Error::Refused));
    assert_eq!(
        remember_at(&redirected, &pre, Language::English, None),
        Err(Error::Refused)
    );
    assert!(!redirected.join(SCOPE).exists());
    assert_eq!(
        std::fs::read(redirected.join("GTA5.exe")).unwrap(),
        b"inert game marker"
    );
}
