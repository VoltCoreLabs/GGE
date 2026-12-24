//! Narrow local NTFS handle boundary for the private transaction adapter.
//! An existing parent is pinned and every child name is a single checked component.
#![allow(unsafe_code)]

use super::{DiskId, NativeError, Result};
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, FileRenameInformation, NtCreateFile,
    NtSetInformationFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_HANDLE_EOF, ERROR_MORE_DATA, ERROR_NO_MORE_FILES,
    ERROR_PATH_NOT_FOUND, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_CASE_SENSITIVE_INFO,
    FILE_DISPOSITION_INFO, FILE_ID_BOTH_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STREAM_INFO, FILE_TRAVERSE,
    FileCaseSensitiveInfo, FileDispositionInfo, FileIdBothDirectoryInfo,
    FileIdBothDirectoryRestartInfo, FileIdInfo, FileStreamInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW,
    SYNCHRONIZE, SetFileInformationByHandle,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

const MAX_ENUM_NAMES: usize = 8192;
const QUERY_WORDS: usize = 8192;
const MAX_WIDE_PATH: usize = 2048;
const STREAM_WORDS: usize = 512;
const STREAM_HEADER: usize = std::mem::offset_of!(FILE_STREAM_INFO, StreamName);
const DIR_HEADER: usize = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
const _: () = assert!(STREAM_HEADER == 24);
const DEFAULT_STREAM: &[u8] = b":\0:\0$\0D\0A\0T\0A\0";

fn handle(file: &File) -> HANDLE {
    file.as_raw_handle().cast()
}
fn error_code() -> u32 {
    // SAFETY: immediate thread-local status of the failed Win32 call.
    unsafe { GetLastError() }
}
fn last_error() -> NativeError {
    NativeError::from_code(error_code())
}
fn scalar<const N: usize>(raw: &[u8], offset: usize) -> Result<[u8; N]> {
    raw.get(offset..offset.checked_add(N).ok_or(NativeError::Limit)?)
        .and_then(|v| v.try_into().ok())
        .ok_or(NativeError::Integrity)
}
fn wide_string(raw: &[u8]) -> Result<String> {
    let (pairs, rest) = raw.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(NativeError::Integrity);
    }
    let units: Vec<_> = pairs.iter().map(|p| u16::from_le_bytes(*p)).collect();
    if units.contains(&0) {
        return Err(NativeError::Integrity);
    }
    String::from_utf16(&units).map_err(|_| NativeError::LinkOrAlias)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Identity {
    pub volume: u64,
    pub id: [u8; 16],
}
impl Identity {
    pub fn token(self) -> DiskId {
        let mut hash = Sha256::new();
        hash.update(b"GGE observed Windows filesystem scope 1\0");
        hash.update(self.volume.to_le_bytes());
        hash.update(self.id);
        let digest = hash.finalize();
        let mut token = [0; 16];
        token.copy_from_slice(&digest[..16]);
        token
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Info {
    pub identity: Identity,
    pub directory: bool,
    pub len: u64,
    attributes: u32,
    links: u32,
    write_time: u64,
}
pub(super) fn info(file: &File) -> Result<Info> {
    let mut standard = BY_HANDLE_FILE_INFORMATION::default();
    let mut id = FILE_ID_INFO::default();
    // SAFETY: a live owned handle and exact initialized repr(C) output buffers.
    if unsafe { GetFileInformationByHandle(handle(file), &mut standard) } == 0 {
        return Err(last_error());
    }
    // SAFETY: FileIdInfo accepts this exact structure.
    if unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    let attributes = standard.dwFileAttributes;
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || id.FileId.Identifier == [0; 16] {
        return Err(NativeError::LinkOrAlias);
    }
    if attributes & FILE_ATTRIBUTE_DEVICE != 0 {
        return Err(NativeError::NonRegular);
    }
    let directory = attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    if !directory && standard.nNumberOfLinks != 1 {
        return Err(NativeError::LinkOrAlias);
    }
    Ok(Info {
        identity: Identity {
            volume: id.VolumeSerialNumber,
            id: id.FileId.Identifier,
        },
        directory,
        len: u64::from(standard.nFileSizeHigh) << 32 | u64::from(standard.nFileSizeLow),
        attributes,
        links: standard.nNumberOfLinks,
        write_time: u64::from(standard.ftLastWriteTime.dwHighDateTime) << 32
            | u64::from(standard.ftLastWriteTime.dwLowDateTime),
    })
}
pub(super) fn case_insensitive(file: &File) -> Result<()> {
    let mut info = FILE_CASE_SENSITIVE_INFO::default();
    // SAFETY: live directory handle and exact initialized output.
    if unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileCaseSensitiveInfo,
            (&mut info as *mut FILE_CASE_SENSITIVE_INFO).cast(),
            size_of::<FILE_CASE_SENSITIVE_INFO>() as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    if info.Flags != 0 {
        return Err(NativeError::LinkOrAlias);
    }
    Ok(())
}
pub(super) fn final_path(file: &File) -> Result<String> {
    let mut path = [0u16; MAX_WIDE_PATH];
    // SAFETY: live handle, bounded initialized UTF-16 output; normalized DOS volume path.
    let len =
        unsafe { GetFinalPathNameByHandleW(handle(file), path.as_mut_ptr(), path.len() as u32, 0) }
            as usize;
    if len == 0 {
        return Err(last_error());
    }
    if len >= path.len() {
        return Err(NativeError::Limit);
    }
    String::from_utf16(&path[..len]).map_err(|_| NativeError::LinkOrAlias)
}
pub(super) fn require_ntfs(file: &File) -> Result<()> {
    let mut filesystem = [0u16; 32];
    // SAFETY: only the bounded filesystem-name output is supplied; remaining optional
    // outputs are null. The handle is already tied to the exact approved local root.
    if unsafe {
        GetVolumeInformationByHandleW(
            handle(file),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            filesystem.as_mut_ptr(),
            filesystem.len() as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    let len = filesystem
        .iter()
        .position(|v| *v == 0)
        .ok_or(NativeError::NotLocal)?;
    if filesystem[..len] != [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16] {
        return Err(NativeError::NotLocal);
    }
    Ok(())
}
pub(super) fn same_case(a: &str, b: &str) -> Result<bool> {
    let a: Vec<_> = a.encode_utf16().collect();
    let b: Vec<_> = b.encode_utf16().collect();
    let n = i32::try_from(a.len()).map_err(|_| NativeError::Limit)?;
    let m = i32::try_from(b.len()).map_err(|_| NativeError::Limit)?;
    // SAFETY: bounded retained UTF-16 input slices, explicit lengths, ordinal ignore-case.
    let status = unsafe { CompareStringOrdinal(a.as_ptr(), n, b.as_ptr(), m, 1) };
    match status {
        CSTR_EQUAL => Ok(true),
        1 | 3 => Ok(false),
        _ => Err(last_error()),
    }
}
pub(super) fn reject_system_root(path: &Path) -> Result<()> {
    let value = path.to_str().ok_or(NativeError::InvalidPath)?;
    if path.parent().is_none() {
        return Err(NativeError::InvalidPath);
    }
    let mut buffer = [0u16; MAX_WIDE_PATH];
    // SAFETY: initialized bounded output; actual OS system Windows path, not environment hints.
    let len =
        unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(NativeError::Unavailable);
    }
    let system = String::from_utf16(&buffer[..len]).map_err(|_| NativeError::Unavailable)?;
    let system = system.trim_end_matches('\\');
    let value = value.trim_end_matches('\\');
    // Compare components rather than an arbitrary byte prefix (Unicode Windows ordinal).
    let wanted: Vec<_> = value.split('\\').collect();
    let protected: Vec<_> = system.split('\\').collect();
    if wanted.len() >= protected.len()
        && wanted
            .iter()
            .zip(&protected)
            .try_fold(true, |same, (a, b)| {
                Ok::<_, NativeError>(same && same_case(a, b)?)
            })?
    {
        return Err(NativeError::InvalidPath);
    }
    if wanted.get(1).is_some_and(|part| {
        [
            "System Volume Information",
            "$Recycle.Bin",
            "Recovery",
            "Boot",
            "EFI",
        ]
        .iter()
        .any(|blocked| part.eq_ignore_ascii_case(blocked))
    }) {
        return Err(NativeError::InvalidPath);
    }
    Ok(())
}
pub(super) fn streams(file: &File, expected: Option<u64>) -> Result<()> {
    let mut buffer = [u64::MAX; STREAM_WORDS];
    // SAFETY: stable live handle and aligned, initialized fixed output allocation.
    let status = unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileStreamInfo,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
        )
    };
    if status == 0 {
        return match error_code() {
            ERROR_HANDLE_EOF if expected.is_none() => Ok(()),
            ERROR_MORE_DATA => Err(NativeError::Limit),
            code => Err(NativeError::from_code(code)),
        };
    }
    let len = expected.ok_or(NativeError::LinkOrAlias)?;
    // SAFETY: initialized fixed u64 array; immutable byte view bounded by allocation.
    let raw =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size_of_val(&buffer)) };
    if u32::from_le_bytes(scalar(raw, 0)?) != 0 {
        return Err(NativeError::LinkOrAlias);
    }
    let n = u32::from_le_bytes(scalar(raw, 4)?) as usize;
    let size = i64::from_le_bytes(scalar(raw, 8)?);
    let allocation = i64::from_le_bytes(scalar(raw, 16)?);
    if u64::try_from(size).ok() != Some(len) || allocation < 0 {
        return Err(NativeError::Integrity);
    }
    if raw.get(STREAM_HEADER..STREAM_HEADER.checked_add(n).ok_or(NativeError::Limit)?)
        != Some(DEFAULT_STREAM)
    {
        return Err(NativeError::LinkOrAlias);
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct Entry {
    pub name: String,
    pub short: Option<String>,
    pub directory: bool,
}
/// Enumerate an existing directory directly by its live handle, bounded and restarted each
/// call. No path-following FindFirstFile and no guessed interpretation of a DOS short alias.
pub(super) fn entries(dir: &File) -> Result<Vec<Entry>> {
    let mut result = Vec::new();
    let mut first = true;
    for _ in 0..=MAX_ENUM_NAMES {
        let mut buffer = [0u64; QUERY_WORDS];
        let class = if first {
            FileIdBothDirectoryRestartInfo
        } else {
            FileIdBothDirectoryInfo
        };
        first = false;
        // SAFETY: stable owned directory handle and aligned, initialized bounded buffer.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle(dir),
                class,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
            )
        };
        if ok == 0 {
            return match error_code() {
                ERROR_NO_MORE_FILES => Ok(result),
                code => Err(NativeError::from_code(code)),
            };
        }
        // SAFETY: initialized fixed u64 array; no data beyond the allocation is inspected.
        let bytes = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size_of_val(&buffer))
        };
        let mut offset = 0usize;
        loop {
            let raw = bytes.get(offset..).ok_or(NativeError::Integrity)?;
            let next = u32::from_le_bytes(scalar(raw, 0)?) as usize;
            let file_len = u32::from_le_bytes(scalar(
                raw,
                std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileNameLength),
            )?) as usize;
            let attributes = u32::from_le_bytes(scalar(
                raw,
                std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, FileAttributes),
            )?);
            let short_len = usize::from(
                *raw.get(std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, ShortNameLength))
                    .ok_or(NativeError::Integrity)?,
            );
            let end = DIR_HEADER.checked_add(file_len).ok_or(NativeError::Limit)?;
            if file_len == 0
                || file_len > 510
                || end > raw.len()
                || short_len > 24
                || (next != 0 && (next < end || !next.is_multiple_of(8) || next >= raw.len()))
            {
                return Err(NativeError::Integrity);
            }
            let name = wide_string(raw.get(DIR_HEADER..end).ok_or(NativeError::Integrity)?)?;
            let start = std::mem::offset_of!(FILE_ID_BOTH_DIR_INFO, ShortName);
            let short = if short_len == 0 {
                None
            } else {
                Some(wide_string(
                    raw.get(start..start + short_len)
                        .ok_or(NativeError::Integrity)?,
                )?)
            };
            if name != "." && name != ".." {
                if result.len() >= MAX_ENUM_NAMES {
                    return Err(NativeError::Limit);
                }
                result.push(Entry {
                    name,
                    short,
                    directory: attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
                });
            }
            if next == 0 {
                break;
            }
            offset = offset.checked_add(next).ok_or(NativeError::Limit)?;
        }
    }
    Err(NativeError::Limit)
}

#[derive(Clone, Copy)]
pub(super) enum Access {
    Directory,
    ReadFile,
    ExclusiveFile,
    MoveFile,
    NewFile,
    NewDirectory,
    RemoveDirectory,
}
impl Access {
    fn create(self) -> bool {
        matches!(self, Self::NewFile | Self::NewDirectory)
    }
}
/// Atomic FILE_CREATE for a genuinely new object (not create-dir then reopen); FILE_OPEN
/// for an existing object. A final symlink/reparse handle can be inspected but never followed.
/// Directory creation uses FILE_DIRECTORY_FILE with OBJECT_ATTRIBUTES.DONT_REPARSE
/// (refuse reparsing rather than follow a racing final junction). FILE_CREATE cannot
/// open an existing object; the supported filesystem is local NTFS only. No OPEN_IF, overwrite, supersede, arbitrary device,
/// reparse creation, privileges, or delete-on-close mode.
pub(super) fn child(parent: &File, component: &str, access: Access) -> Result<Option<File>> {
    if component.is_empty() || component.contains(['\\', '/', ':', '\0']) {
        return Err(NativeError::InvalidPath);
    }
    let mut name: Vec<_> = component.encode_utf16().collect();
    if name.len() > 255 {
        return Err(NativeError::InvalidPath);
    }
    let n = u16::try_from(name.len() * 2).map_err(|_| NativeError::Limit)?;
    name.push(0);
    let unicode = UNICODE_STRING {
        Length: n,
        MaximumLength: n + 2,
        Buffer: name.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: handle(parent),
        ObjectName: &unicode,
        // The general OBJECT_ATTRIBUTES contract documents DONT_REPARSE; use it for
        // new objects as well as native no-clobber FILE_CREATE, never retry without it.
        Attributes: OBJ_CASE_INSENSITIVE | if access.create() { OBJ_DONT_REPARSE } else { 0 },
        ..Default::default()
    };
    let dir = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES;
    // FileRenameInformation with a non-null RootDirectory internally opens the
    // destination directory for FILE_ADD_FILE / FILE_ADD_SUBDIRECTORY. Permit that
    // write sharing on namespace pins, but never DELETE sharing: retain the exact
    // directory identity while checking attributes, streams and names before/after.
    // Leaf data handles and mutation sources keep their restrictive sharing masks.
    // See Microsoft's FILE_RENAME_INFORMATION and MS-FSA FileRenameInformation
    // destination open semantics.
    let directory_sharing = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let (desired, sharing, options) = match access {
        Access::Directory => (dir, directory_sharing, FILE_OPEN_REPARSE_POINT),
        Access::ReadFile => (GENERIC_READ, FILE_SHARE_READ, FILE_OPEN_REPARSE_POINT),
        Access::ExclusiveFile => (GENERIC_READ, 0, FILE_OPEN_REPARSE_POINT),
        Access::MoveFile => (GENERIC_READ | DELETE, 0, FILE_OPEN_REPARSE_POINT),
        Access::NewFile => (
            GENERIC_READ | GENERIC_WRITE | DELETE,
            0,
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT,
        ),
        Access::NewDirectory => (dir, directory_sharing, FILE_DIRECTORY_FILE),
        Access::RemoveDirectory => (dir | DELETE, 0, FILE_OPEN_REPARSE_POINT),
    };
    let mut raw = std::ptr::null_mut();
    let mut iosb = IO_STATUS_BLOCK::default();
    // SAFETY: exactly one validated, NUL-terminated component under a retained parent handle.
    // Synchronous create/open, no optional allocation/EA data, valid exact output objects.
    let status = unsafe {
        NtCreateFile(
            &mut raw,
            desired | SYNCHRONIZE,
            &attributes,
            &mut iosb,
            std::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            sharing,
            if access.create() {
                FILE_CREATE
            } else {
                FILE_OPEN
            },
            options | FILE_SYNCHRONOUS_IO_NONALERT,
            std::ptr::null(),
            0,
        )
    };
    let valid = !raw.is_null() && raw != INVALID_HANDLE_VALUE;
    let file = if valid {
        // SAFETY: returned new owned handle, never reused or a pseudo handle; close on every error.
        Some(unsafe { File::from_raw_handle(raw.cast()) })
    } else {
        None
    };
    if status != 0 {
        // SAFETY: convert the captured native failure status; no name or sensitive payload.
        let code = unsafe { RtlNtStatusToDosError(status) };
        #[cfg(test)]
        eprintln!("NtCreateFile status {status:#x} / Win32 {code}");
        return match code {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND if !access.create() => Ok(None),
            _ => Err(NativeError::from_code(code)),
        };
    }
    // Documented IO_STATUS_BLOCK information: FILE_CREATED = 2, FILE_OPENED = 1.
    if iosb.Information != if access.create() { 2 } else { 1 } {
        return Err(NativeError::Integrity);
    }
    file.map(Some).ok_or(NativeError::Unavailable)
}
/// Rename only this exact live DELETE-capable source to a single name under the pinned target
/// directory, with ReplaceIfExists FALSE. The OS is the final no-clobber arbiter.
pub(super) fn rename(file: &File, parent: &File, name: &str, same_parent: bool) -> Result<()> {
    if name.is_empty() || name.contains(['\\', '/', ':', '\0']) {
        return Err(NativeError::InvalidPath);
    }
    let units: Vec<u16> = name.encode_utf16().collect();
    if units.len() > 255 {
        return Err(NativeError::Limit);
    }
    let name_bytes = units.len() * 2;
    let head = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
    let size = (head + name_bytes).max(size_of::<FILE_RENAME_INFORMATION>());
    let mut storage = vec![0u64; size.div_ceil(8)];
    let record = storage.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    // SAFETY: aligned initialized allocation has complete fixed struct + UTF-16 name.
    // ReplaceIfExists FALSE stays zero. This uses the documented Native FileRenameInformation
    // class, NOT Win32 FILE_RENAME_INFO (whose null-root relative path can be process CWD).
    // For same directory use its simple new leaf and NULL RootDirectory; for a different
    // directory use the retained target-directory handle and one relative leaf.
    unsafe {
        (*record).RootDirectory = if same_parent {
            std::ptr::null_mut()
        } else {
            handle(parent)
        };
        (*record).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            units.as_ptr(),
            storage.as_mut_ptr().cast::<u8>().add(head).cast::<u16>(),
            units.len(),
        );
    }
    let mut iosb = IO_STATUS_BLOCK::default();
    // SAFETY: source is the synchronous, exclusive DELETE-capable pinned file; target parent
    // remains pinned. Exact initialized variable-length native buffer. No replace/POSIX flag.
    let status = unsafe {
        NtSetInformationFile(
            handle(file),
            &mut iosb,
            record.cast::<c_void>(),
            size as u32,
            FileRenameInformation,
        )
    };
    if status != 0 {
        // SAFETY: captured native status converted without another pathname operation.
        let code = unsafe { RtlNtStatusToDosError(status) };
        #[cfg(test)]
        eprintln!("NtSetInformationFile(FileRenameInformation) status {status:#x} / Win32 {code}");
        return Err(NativeError::from_code(code));
    }
    Ok(())
}
pub(super) fn disposition(file: &File) -> Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: live exact DELETE-capable verified owned handle; native class rejects nonempty
    // directories and sharing conflicts. No POSIX override, recursive deletion, or path unlink.
    if unsafe {
        SetFileInformationByHandle(
            handle(file),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(())
}
