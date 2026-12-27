//! Explicit typed new diagnostic, preset and timing CSV files, not a general writer. Keep exact
//! existing parent identity pinned; create only one leaf, never replace, rename,
//! delete or create directories. Post-create failure preserves the artifact.
use crate::{
    advanced_diagnostics::{ExportBytes, ReportStatus},
    lab_diagnostics::{CsvDocumentName, DocumentName, TimingCsv},
};
use gge_installer::discovery::Candidate;
use gge_installer::native::NativeRoot;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    mem::size_of,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT,
            FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
        },
    },
    Win32::{
        Foundation::{
            GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE,
            OBJ_DONT_REPARSE, UNICODE_STRING,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_CASE_SENSITIVE_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
            FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            FILE_TRAVERSE, FileCaseSensitiveInfo, FileIdInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx, SYNCHRONIZE,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};
fn handle(file: &File) -> HANDLE {
    file.as_raw_handle().cast()
}

pub(crate) fn identity(file: &File, directory: bool) -> Option<(u64, [u8; 16])> {
    let mut standard = BY_HANDLE_FILE_INFORMATION::default();
    let mut id = FILE_ID_INFO::default();
    // SAFETY: held live handle and exact writable repr(C) output buffers.
    if unsafe { GetFileInformationByHandle(handle(file), &mut standard) } == 0
        || unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileIdInfo,
                (&mut id as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
    {
        return None;
    }
    let attributes = standard.dwFileAttributes;
    if attributes & (FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || (attributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        || (!directory && standard.nNumberOfLinks != 1)
        || id.FileId.Identifier == [0; 16]
    {
        return None;
    }
    Some((id.VolumeSerialNumber, id.FileId.Identifier))
}
pub(crate) fn case_insensitive(file: &File) -> bool {
    let mut info = FILE_CASE_SENSITIVE_INFO::default();
    // SAFETY: live directory handle and exact repr(C) output buffer.
    (unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileCaseSensitiveInfo,
            (&mut info as *mut FILE_CASE_SENSITIVE_INFO).cast(),
            size_of::<FILE_CASE_SENSITIVE_INFO>() as u32,
        )
    } != 0)
        && info.Flags == 0
}

pub(crate) fn open_parent(root: &NativeRoot) -> std::io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.path())
}
pub(crate) fn write_new(path: &Path, report: &ExportBytes) -> ReportStatus {
    write_closed(
        path,
        report.bytes(),
        gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES,
        WriteScope::Diagnostic,
    )
}

/// A separate opaque validated saved preset, not diagnostic ExportBytes.
/// The explicit filename must be directly in the actual selected Documents
/// Known Folder; no arbitrary directory creation or game-target publication.
pub(crate) fn write_preset_new(
    path: &Path,
    documents: &Path,
    selected_game: Option<&gge_installer::discovery::Candidate>,
    preset: &crate::preset_files::PresetFile,
) -> ReportStatus {
    if path.parent() != Some(documents) {
        return ReportStatus::Refused;
    }
    write_closed(
        path,
        preset.bytes(),
        gge_presets::MAX_DOCUMENT_BYTES,
        WriteScope::Documents {
            selected_game,
            expected_root: None,
        },
    )
}

/// Separate closed support capability. A completed selected-root observation
/// is mandatory; the held identity and game markers still guard Documents.
pub(crate) fn write_support_new(
    path: &Path,
    documents: &NativeRoot,
    selected_game: &gge_installer::discovery::Candidate,
    report: &crate::offline_support::SupportBytes,
) -> ReportStatus {
    if path.parent() != Some(documents.path()) {
        return ReportStatus::Refused;
    }
    write_closed(
        path,
        report.bytes(),
        crate::offline_support::MAX_SUPPORT_EXPORT_BYTES,
        WriteScope::Documents {
            selected_game: Some(selected_game),
            expected_root: Some(documents.identity()),
        },
    )
}
#[derive(Clone, Copy)]
enum WriteScope<'a> {
    Diagnostic,
    Documents {
        selected_game: Option<&'a gge_installer::discovery::Candidate>,
        expected_root: Option<gge_installer::native::FileIdentity>,
    },
}

/// The retained NativeRoot already holds every ordinary physical ancestor
/// (no reparse/volume crossing). Re-open only those exact ancestor names for
/// fixed known-shape probes and native-identity comparison. No game bytes,
/// process, inventory recursion, unrelated file content or compatibility
/// claim. Any present/ambiguous name or inaccessible ancestor refuses.
pub(crate) fn preset_destination_clear(root: &NativeRoot, selected: Option<&NativeRoot>) -> bool {
    fn clear(root: &NativeRoot, selected: Option<&NativeRoot>) -> bool {
        !selected.is_some_and(|game| game.identity() == root.identity())
            && [
                "GTA5.exe",
                "GTA5_Enhanced.exe",
                "x64a.rpf",
                "update/update.rpf",
            ]
            .into_iter()
            .all(|name| matches!(root.open_file(name), Ok(None)))
    }
    clear(root, selected)
        && root
            .path()
            .ancestors()
            .skip(1)
            .all(|path| NativeRoot::open(path).is_ok_and(|ancestor| clear(&ancestor, selected)))
}

/// The accessible route is narrower than the existing visual chooser: an
/// exact new filename inside the actual current-user Documents Known Folder.
/// The already retained root and selected game's original identity are held
/// through native publication. There is no arbitrary path/byte entry point.
pub(crate) fn write_imported_documents_new(
    documents: &NativeRoot,
    name: &DocumentName,
    report: &ExportBytes,
    selected_game: Option<&Candidate>,
) -> ReportStatus {
    write_imported_documents_with_resolver(
        documents,
        name,
        report,
        selected_game,
        &crate::desktop::current_documents_path,
    )
}

fn write_imported_documents_with_resolver(
    documents: &NativeRoot,
    name: &DocumentName,
    report: &ExportBytes,
    selected_game: Option<&Candidate>,
    resolve: &dyn Fn() -> Option<PathBuf>,
) -> ReportStatus {
    write_imported_document(
        documents,
        ImportedDocument::Json(name, report),
        selected_game,
        resolve,
    )
}

/// Separate typed CSV output, with the exact same actual Documents/root/game
/// guard and new-file mechanism. No arbitrary path or bytes are accepted.
pub(crate) fn write_imported_csv_documents_new(
    documents: &NativeRoot,
    name: &CsvDocumentName,
    report: &TimingCsv,
    selected_game: Option<&Candidate>,
) -> ReportStatus {
    write_imported_csv_documents_with_resolver(
        documents,
        name,
        report,
        selected_game,
        &crate::desktop::current_documents_path,
    )
}
fn write_imported_csv_documents_with_resolver(
    documents: &NativeRoot,
    name: &CsvDocumentName,
    report: &TimingCsv,
    selected_game: Option<&Candidate>,
    resolve: &dyn Fn() -> Option<PathBuf>,
) -> ReportStatus {
    write_imported_document(
        documents,
        ImportedDocument::Csv(name, report),
        selected_game,
        resolve,
    )
}
enum ImportedDocument<'a> {
    Json(&'a DocumentName, &'a ExportBytes),
    Csv(&'a CsvDocumentName, &'a TimingCsv),
}
fn write_imported_document(
    documents: &NativeRoot,
    document: ImportedDocument<'_>,
    selected_game: Option<&Candidate>,
    resolve: &dyn Fn() -> Option<PathBuf>,
) -> ReportStatus {
    let (name, bytes) = match document {
        ImportedDocument::Json(name, report) => (name.as_str(), report.bytes()),
        ImportedDocument::Csv(name, report) => (name.as_str(), report.bytes()),
    };
    if documents
        .path()
        .parent()
        .is_none_or(|parent| parent.parent().is_none())
        || bytes.is_empty()
        || bytes.len() > gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES
    {
        return ReportStatus::Refused;
    }
    let selected = match selected_game {
        Some(candidate) => match NativeRoot::open(candidate.local_path()) {
            Ok(game) if candidate.matches_observed_root(&game) => Some(game),
            _ => return ReportStatus::Refused,
        },
        None => None,
    };
    let guard = |root: &NativeRoot| {
        // Reobserve the actual Known Folder immediately before native
        // admission (twice across the exact parent open). Any changed path,
        // replaced directory, alias or unavailable ancestor is refused.
        resolve().is_some_and(|path| {
            path == root.path()
                && NativeRoot::open(&path).is_ok_and(|current| {
                    current.identity() == root.identity()
                        && preset_destination_clear(root, selected.as_ref())
                })
        })
    };
    write_rooted(documents, name, bytes, Some(&guard))
}

// Private mechanical writer, accessible only through the typed and
// independently bounded wrappers above.
fn write_closed(path: &Path, bytes: &[u8], max: usize, scope: WriteScope<'_>) -> ReportStatus {
    let Some(parent) = path.parent().filter(|p| p.parent().is_some()) else {
        return ReportStatus::Refused;
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return ReportStatus::Refused;
    };
    if path.extension().and_then(|s| s.to_str()) != Some("json")
        || !path.is_absolute()
        || name.contains(['/', '\\', ':', '\0'])
        || !(1..=255).contains(&name.encode_utf16().count())
        || bytes.is_empty()
        || bytes.len() > max
    {
        return ReportStatus::Refused;
    }
    let Ok(root) = NativeRoot::open(parent) else {
        return ReportStatus::Refused;
    };
    // Support also retains the exact Documents directory observed before
    // the chooser; no same-spelling replacement may acquire authority.
    if matches!(scope, WriteScope::Documents { expected_root: Some(expected), .. } if root.identity() != expected)
    {
        return ReportStatus::Refused;
    }
    // If a game root was explicitly selected, keep its actual native identity
    // pinned through the write. A missing/unverified selected root is not
    // treated as disjoint. The destination's own pinned ancestors are retained.
    let selected = match scope {
        WriteScope::Documents {
            selected_game: Some(candidate),
            ..
        } => match NativeRoot::open(candidate.local_path()) {
            Ok(game) if candidate.matches_observed_root(&game) => Some(game),
            _ => return ReportStatus::Refused,
        },
        _ => None,
    };
    let guard = |root: &NativeRoot| preset_destination_clear(root, selected.as_ref());
    let guard = matches!(scope, WriteScope::Documents { .. })
        .then_some(&guard as &dyn Fn(&NativeRoot) -> bool);
    write_rooted(&root, name, bytes, guard)
}

fn write_rooted(
    root: &NativeRoot,
    name: &str,
    bytes: &[u8],
    destination_guard: Option<&dyn Fn(&NativeRoot) -> bool>,
) -> ReportStatus {
    // Existing file, case alias, traversal, reserved name, ADS, reparse or invalid
    // parent is refused by the existing exact read-only path gate.
    if destination_guard.is_some_and(|guard| !guard(root))
        || !matches!(root.open_file(name), Ok(None))
    {
        return ReportStatus::Refused;
    }
    let Ok(directory) = open_parent(root) else {
        return ReportStatus::Refused;
    };
    let Some((volume, id)) = identity(&directory, true) else {
        return ReportStatus::Refused;
    };
    if !root.identity().matches_native_parts(volume, id)
        || !case_insensitive(&directory)
        || !matches!(root.open_file(name), Ok(None))
        || destination_guard.is_some_and(|guard| !guard(root))
    {
        return ReportStatus::Refused;
    }
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let n = (wide.len() * 2) as u16;
    wide.push(0);
    let unicode = UNICODE_STRING {
        Length: n,
        MaximumLength: n + 2,
        Buffer: wide.as_mut_ptr(),
    };
    let attr = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: handle(&directory),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut raw = std::ptr::null_mut();
    let mut iosb = IO_STATUS_BLOCK::default();
    // SAFETY: one validated component under the retained exact parent; no
    // overwrite/open-existing/EA/optional allocation and no write/delete share.
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
            &attr,
            &mut iosb,
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            0,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null(),
            0,
        )
    };
    let valid = !raw.is_null() && raw != INVALID_HANDLE_VALUE;
    if !valid {
        return if status < 0 {
            ReportStatus::Refused
        } else {
            ReportStatus::Uncertain
        };
    }
    // SAFETY: unique owned HANDLE returned from NtCreateFile, closed on every exit.
    let mut file = unsafe { File::from_raw_handle(raw.cast()) };
    if status != 0 || iosb.Information != 2 {
        return ReportStatus::Uncertain;
    }
    let Some(file_identity) = identity(&file, false) else {
        return ReportStatus::Uncertain;
    };
    if file_identity.0 != volume {
        return ReportStatus::Uncertain;
    }
    let mut check = vec![0u8; bytes.len()];
    if file.write_all(bytes).is_err()
        || file.sync_all().is_err()
        || file.seek(SeekFrom::Start(0)).is_err()
        || file.read_exact(&mut check).is_err()
        || check != bytes
        || file
            .metadata()
            .map_or(true, |m| m.len() != bytes.len() as u64)
        || identity(&file, false) != Some(file_identity)
    {
        return ReportStatus::Uncertain;
    }
    drop(file);
    verify_published(root, &directory, name, file_identity, bytes, &mut check)
}
fn verify_published(
    root: &NativeRoot,
    directory: &File,
    name: &str,
    file_identity: (u64, [u8; 16]),
    bytes: &[u8],
    check: &mut [u8],
) -> ReportStatus {
    // Reopen with restrictive read sharing under the original pinned root;
    // a replaced name, changed data, named stream or extra hard link is not success.
    let Ok(Some(mut pinned)) = root.open_file(name) else {
        return ReportStatus::Uncertain;
    };
    if !pinned
        .identity()
        .matches_native_parts(file_identity.0, file_identity.1)
        || pinned.len() != bytes.len() as u64
        || pinned.verify_no_named_streams().is_err()
        || pinned.read_exact(check).is_err()
        || check != bytes
        || pinned.verify_no_named_streams().is_err()
        || identity(directory, true)
            .is_none_or(|(volume, id)| !root.identity().matches_native_parts(volume, id))
        || !case_insensitive(directory)
    {
        return ReportStatus::Uncertain;
    }
    ReportStatus::Saved
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{advanced_diagnostics::fixture_report, state::Target};
    use std::{fs, path::PathBuf, process::Command};
    #[test]
    fn actual_new_report_file_is_exact_and_never_adopts_or_overwrites_existing_names() {
        let temp = tempfile::tempdir().unwrap();
        let canonical = temp.path().canonicalize().unwrap();
        let dir = PathBuf::from(
            canonical
                .to_str()
                .unwrap()
                .strip_prefix(r"\\?\")
                .unwrap_or(canonical.to_str().unwrap()),
        );
        let folder = dir.join("Cyrillic отчёт");
        fs::create_dir(&folder).unwrap();
        let report = fixture_report(Target {
            session: "0123456789abcdef0123456789abcdef".into(),
            revision: "1".into(),
        })
        .export();
        let path = folder.join("report.json");
        assert_eq!(write_new(&path, &report), ReportStatus::Saved);
        assert_eq!(fs::read(&path).unwrap(), report.bytes());
        for other in [
            "report.json",
            "REPORT.json",
            "report.json:other",
            "NUL.json",
            "bad.txt",
        ] {
            assert_eq!(
                write_new(&folder.join(other), &report),
                ReportStatus::Refused,
                "{other}"
            );
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(fs::read(&path).unwrap(), report.bytes());
        let hard = folder.join("alias.json");
        fs::hard_link(&path, &hard).unwrap();
        assert_eq!(write_new(&hard, &report), ReportStatus::Refused);
        assert_eq!(fs::read(&hard).unwrap(), report.bytes());
        assert_eq!(
            write_new(&folder.join("missing").join("new.json"), &report),
            ReportStatus::Refused
        );
        let junction = dir.join("junction");
        let out = Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&folder)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            write_new(&junction.join("new.json"), &report),
            ReportStatus::Refused
        );
        assert!(!folder.join("new.json").exists());
        fs::remove_dir(&junction).unwrap();
        crate::language_preference::assert_native_fixture(&dir);

        // Same private destination guard with independently typed redacted
        // bytes. The selected root is an inert test folder, not a game claim.
        let game = dir.join("owned-support-game");
        fs::create_dir(&game).unwrap();
        let candidate = gge_installer::discovery::manual_candidate(&game).unwrap();
        let support = crate::offline_support::fixture_support_bytes();
        let output = folder.join("support.json");
        let documents = NativeRoot::open(&folder).unwrap();
        assert_eq!(
            write_support_new(&output, &documents, &candidate, &support),
            ReportStatus::Saved
        );
        assert_eq!(fs::read(&output).unwrap(), support.bytes());
        assert_eq!(
            write_support_new(&output, &documents, &candidate, &support),
            ReportStatus::Refused
        );
        let forbidden = game.join("support.json");
        let game_as_documents = NativeRoot::open(&game).unwrap();
        assert_eq!(
            write_support_new(&forbidden, &game_as_documents, &candidate, &support),
            ReportStatus::Refused
        );
        assert!(!forbidden.exists());
        assert_eq!(fs::read(&output).unwrap(), support.bytes());

        // Same proven writer, narrower explicit Documents scope. Synthetic
        // private roots only; no real user Known Folder writes in Rust tests.
        let docs = dir.join("documents-fixture");
        fs::create_dir(&docs).unwrap();
        let root = NativeRoot::open(&docs).unwrap();
        let name = DocumentName::parse("owned-lab.json").unwrap();
        let exact = || Some(docs.clone());
        assert_eq!(
            write_imported_documents_with_resolver(&root, &name, &report, None, &exact),
            ReportStatus::Saved
        );
        assert_eq!(fs::read(docs.join(name.as_str())).unwrap(), report.bytes());
        assert_eq!(
            write_imported_documents_with_resolver(&root, &name, &report, None, &exact),
            ReportStatus::Refused
        );
        let next = DocumentName::parse("other.json").unwrap();
        let changed = std::cell::Cell::new(false);
        let redirected = || {
            if changed.replace(true) {
                Some(folder.clone())
            } else {
                Some(docs.clone())
            }
        };
        assert_eq!(
            write_imported_documents_with_resolver(&root, &next, &report, None, &redirected),
            ReportStatus::Refused
        );
        assert!(changed.get());
        let selected = gge_installer::discovery::manual_candidate(&dir).unwrap();
        assert_eq!(
            write_imported_documents_with_resolver(&root, &next, &report, Some(&selected), &exact),
            ReportStatus::Refused
        );
        let standalone = gge_ipc::diagnostics::export_json(
            &gge_ipc::diagnostics::RuntimeReport::unavailable(
                gge_ipc::diagnostics::RuntimeUnavailable::NotRead,
            ),
            &gge_ipc::diagnostics::LabReport::unavailable(
                gge_ipc::diagnostics::LabUnavailable::NotMeasured,
            ),
            None,
        )
        .unwrap();
        let imported = gge_ipc::diagnostics::ImportedLabReport::parse_stdout(&standalone).unwrap();
        let csv = TimingCsv::from_imported(&imported).unwrap();
        let csv_name = CsvDocumentName::parse("owned-timing.csv").unwrap();
        let csv_path = docs.join(csv_name.as_str());
        assert_eq!(
            write_imported_csv_documents_with_resolver(&root, &csv_name, &csv, None, &exact),
            ReportStatus::Saved
        );
        assert_eq!(fs::read(&csv_path).unwrap(), csv.bytes());
        assert_eq!(
            write_imported_csv_documents_with_resolver(&root, &csv_name, &csv, None, &exact),
            ReportStatus::Refused
        );
        let other_csv = CsvDocumentName::parse("other.csv").unwrap();
        assert_eq!(
            write_imported_csv_documents_with_resolver(
                &root,
                &other_csv,
                &csv,
                Some(&selected),
                &exact
            ),
            ReportStatus::Refused
        );
        assert!(!docs.join(other_csv.as_str()).exists());
        fs::write(dir.join("GTA5.exe"), b"inert marker only").unwrap();
        assert_eq!(
            write_imported_documents_with_resolver(&root, &next, &report, None, &exact),
            ReportStatus::Refused
        );
        assert_eq!(
            fs::read(dir.join("GTA5.exe")).unwrap(),
            b"inert marker only"
        );
        assert!(!docs.join(next.as_str()).exists());
        assert_eq!(
            write_imported_csv_documents_with_resolver(&root, &other_csv, &csv, None, &exact),
            ReportStatus::Refused
        );
        assert!(!docs.join(other_csv.as_str()).exists());
        assert_eq!(fs::read(&csv_path).unwrap(), csv.bytes());
        assert_eq!(fs::read(docs.join(name.as_str())).unwrap(), report.bytes());
    }
    #[test]
    fn actual_post_create_stream_or_same_byte_name_replacement_is_uncertain_without_deletion() {
        let temp = tempfile::tempdir().unwrap();
        let canonical = temp.path().canonicalize().unwrap();
        let folder = PathBuf::from(
            canonical
                .to_str()
                .unwrap()
                .strip_prefix(r"\\?\")
                .unwrap_or(canonical.to_str().unwrap()),
        );
        let report = fixture_report(Target {
            session: "0123456789abcdef0123456789abcdef".into(),
            revision: "1".into(),
        })
        .export();
        let path = folder.join("received.json");
        assert_eq!(write_new(&path, &report), ReportStatus::Saved);
        let root = NativeRoot::open(&folder).unwrap();
        let directory = open_parent(&root).unwrap();
        let file_identity = identity(&File::open(&path).unwrap(), false).unwrap();
        let mut check = vec![0; report.bytes().len()];
        assert_eq!(
            verify_published(
                &root,
                &directory,
                "received.json",
                file_identity,
                report.bytes(),
                &mut check
            ),
            ReportStatus::Saved
        );

        let stream = folder.join("received.json:fixture");
        fs::write(&stream, b"foreign stream witness").unwrap();
        assert!(
            root.open_file("received.json")
                .unwrap()
                .unwrap()
                .verify_no_named_streams()
                .is_err()
        );
        assert_eq!(
            verify_published(
                &root,
                &directory,
                "received.json",
                file_identity,
                report.bytes(),
                &mut check
            ),
            ReportStatus::Uncertain
        );
        assert_eq!(write_new(&path, &report), ReportStatus::Refused);
        assert_eq!(fs::read(&path).unwrap(), report.bytes());
        assert_eq!(fs::read(&stream).unwrap(), b"foreign stream witness");
        // Preserve the actual original (including ADS); replace only the name in this fixture.
        let original = folder.join("original.json");
        fs::rename(&path, &original).unwrap();
        fs::write(&path, report.bytes()).unwrap();
        let replacement = identity(&File::open(&path).unwrap(), false).unwrap();
        assert_ne!(replacement, file_identity);
        assert_eq!(
            verify_published(
                &root,
                &directory,
                "received.json",
                file_identity,
                report.bytes(),
                &mut check
            ),
            ReportStatus::Uncertain
        );
        assert_eq!(write_new(&path, &report), ReportStatus::Refused);
        assert_eq!(fs::read(&path).unwrap(), report.bytes());
        assert_eq!(fs::read(&original).unwrap(), report.bytes());
        assert_eq!(
            fs::read(folder.join("original.json:fixture")).unwrap(),
            b"foreign stream witness"
        );
    }
}
