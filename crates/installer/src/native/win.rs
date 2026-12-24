//! The only native FFI boundary in the filesystem adapter. Each wrapper owns its buffers,
//! checks status/lengths and returns plain typed observations. No writable/process handles.
#![allow(unsafe_code)]

use super::{FileIdentity, NativeError, ProcessState};
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, ERROR_NO_MORE_FILES,
    GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_CASE_SENSITIVE_INFO, FILE_ID_INFO, FILE_STREAM_INFO,
    FILE_VER_GET_NEUTRAL, FileCaseSensitiveInfo, FileIdInfo, FileStreamInfo, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetFileInformationByHandle, GetFileInformationByHandleEx, GetFileVersionInfoExW,
    GetFileVersionInfoSizeExW, GetFinalPathNameByHandleW, VerQueryValueW,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

const MAX_WIDE_PATH: usize = 2048;
const MAX_VERSION_BYTES: usize = 256 * 1024;
const MAX_PROCESSES: usize = 16_384;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
fn handle(file: &File) -> HANDLE {
    file.as_raw_handle().cast()
}
fn last_error() -> NativeError {
    NativeError::from_io(&std::io::Error::last_os_error())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Info {
    pub identity: FileIdentity,
    pub attributes: u32,
    pub links: u32,
    pub len: u64,
    pub write_time: u64,
}
pub(super) fn info(file: &File) -> Result<Info, NativeError> {
    let mut standard = BY_HANDLE_FILE_INFORMATION::default();
    let mut id = FILE_ID_INFO::default();
    // SAFETY: File owns a live HANDLE throughout the calls. Both output objects are writable
    // initialized repr(C) structs of the exact native size; no pointer is retained.
    if unsafe { GetFileInformationByHandle(handle(file), &mut standard) } == 0 {
        return Err(last_error());
    }
    // SAFETY: FileIdInfo specifically accepts a FILE_ID_INFO buffer of this exact size.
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
    if id.FileId.Identifier == [0; 16] {
        return Err(NativeError::Unusable);
    }
    Ok(Info {
        identity: FileIdentity {
            volume: id.VolumeSerialNumber,
            id: id.FileId.Identifier,
        },
        attributes: standard.dwFileAttributes,
        links: standard.nNumberOfLinks,
        len: u64::from(standard.nFileSizeHigh) << 32 | u64::from(standard.nFileSizeLow),
        write_time: u64::from(standard.ftLastWriteTime.dwHighDateTime) << 32
            | u64::from(standard.ftLastWriteTime.dwLowDateTime),
    })
}
/// Only an explicitly verified case-insensitive parent may resolve a differently cased
/// discovery hint. Unsupported/unknown flags fail closed; an exact path does not need this.
pub(super) fn case_insensitive_directory(file: &File) -> Result<bool, NativeError> {
    let mut info = FILE_CASE_SENSITIVE_INFO::default();
    // SAFETY: live directory File handle and exact writable repr(C) buffer for this query.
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
    // FILE_CS_FLAG_CASE_SENSITIVE_DIR is bit 0; unknown flags are also not permission.
    Ok(info.Flags == 0)
}
// Win32 FILE_STREAM_INFO records are aligned to 8 bytes. Only one ordinary unnamed
// file record can pass, so a modest fixed query buffer is sufficient. Overflow is refusal,
// never retry with an unbounded allocation or accept a prefix of the stream inventory.
const STREAM_QUERY_WORDS: usize = 512;
const STREAM_HEADER: usize = std::mem::offset_of!(FILE_STREAM_INFO, StreamName);
const _: () = assert!(STREAM_HEADER == 24);
const DEFAULT_STREAM_NAME: &[u8] = b":\0:\0$\0D\0A\0T\0A\0";

fn single_default_stream(bytes: &[u8], expected_len: u64) -> Result<(), NativeError> {
    let header = bytes.get(..STREAM_HEADER).ok_or(NativeError::Unusable)?;
    let next = u32::from_le_bytes(header[..4].try_into().map_err(|_| NativeError::Unusable)?);
    // Any further record (even malformed, unaligned or outside the buffer) refuses;
    // no need to traverse attacker-controlled offsets to prove a single stream.
    if next != 0 {
        return Err(NativeError::LinkOrAlias);
    }
    let name_len =
        u32::from_le_bytes(header[4..8].try_into().map_err(|_| NativeError::Unusable)?) as usize;
    let stream_len = i64::from_le_bytes(
        header[8..16]
            .try_into()
            .map_err(|_| NativeError::Unusable)?,
    );
    let allocation = i64::from_le_bytes(
        header[16..24]
            .try_into()
            .map_err(|_| NativeError::Unusable)?,
    );
    if !name_len.is_multiple_of(2)
        || u64::try_from(stream_len).ok() != Some(expected_len)
        || allocation < 0
    {
        return Err(NativeError::Unusable);
    }
    let end = STREAM_HEADER
        .checked_add(name_len)
        .ok_or(NativeError::Unusable)?;
    let name = bytes.get(STREAM_HEADER..end).ok_or(NativeError::Unusable)?;
    if name != DEFAULT_STREAM_NAME {
        return Err(NativeError::LinkOrAlias);
    }
    Ok(())
}

/// Query attached data streams through the already-open handle, not a second pathname.
/// An ordinary package file must expose exactly one unnamed default data stream, with its
/// length matching the previously observed handle. A directory has no default data stream;
/// only the documented no-stream EOF is accepted for it. Unsupported filesystems, failed
/// or oversized queries, malformed records and unknown stream names all fail closed.
/// https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-getfileinformationbyhandleex
/// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-findfirststreamw
/// https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_stream_info
pub(super) fn verify_package_stream(
    file: &File,
    expected_file_len: Option<u64>,
) -> Result<(), NativeError> {
    let mut buffer = [u64::MAX; STREAM_QUERY_WORDS];
    // SAFETY: File owns the live handle, the initialized u64 array has the documented
    // 8-byte alignment and exact advertised writable size. FileStreamInfo only queries.
    let status = unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileStreamInfo,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
        )
    };
    if status == 0 {
        // SAFETY: read the thread-local error immediately after the failed call.
        let error = unsafe { GetLastError() };
        return match error {
            ERROR_HANDLE_EOF if expected_file_len.is_none() => Ok(()),
            ERROR_INSUFFICIENT_BUFFER | ERROR_MORE_DATA => Err(NativeError::Limit),
            _ => Err(NativeError::from_io(&std::io::Error::from_raw_os_error(
                error as i32,
            ))),
        };
    }
    // A directory returning a data stream has an attachment, not an ordinary default stream.
    let expected_len = expected_file_len.ok_or(NativeError::LinkOrAlias)?;
    // SAFETY: every byte in the array was initialized before the call; all u64 bit patterns
    // are valid and the immutable byte view is bounded by the actual allocation size.
    let bytes =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size_of_val(&buffer)) };
    single_default_stream(bytes, expected_len)
}

pub(super) fn final_path(file: &File) -> Result<String, NativeError> {
    let mut path = [0u16; MAX_WIDE_PATH];
    // SAFETY: live file handle and writable array, count is its capacity in UTF-16 units.
    // Flags zero requests normalized name and DOS volume (not an opened-name alias).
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
pub(super) fn fixed_drive(root: &str) -> bool {
    let root = wide(root);
    // SAFETY: nul-terminated retained string. DRIVE_FIXED == 3; all other types refuse.
    unsafe { GetDriveTypeW(root.as_ptr()) == 3 }
}
pub(super) fn ordinal_case_cmp(left: &str, right: &str) -> Result<std::cmp::Ordering, NativeError> {
    let a: Vec<u16> = left.encode_utf16().collect();
    let b: Vec<u16> = right.encode_utf16().collect();
    let na = i32::try_from(a.len()).map_err(|_| NativeError::Limit)?;
    let nb = i32::try_from(b.len()).map_err(|_| NativeError::Limit)?;
    // SAFETY: lengths are in UTF-16 code units within the live input arrays. The call only reads.
    let result = unsafe { CompareStringOrdinal(a.as_ptr(), na, b.as_ptr(), nb, 1) };
    match result {
        1 => Ok(std::cmp::Ordering::Less),
        CSTR_EQUAL => Ok(std::cmp::Ordering::Equal),
        3 => Ok(std::cmp::Ordering::Greater),
        _ => Err(last_error()),
    }
}
pub(super) fn same_case_insensitive(left: &str, right: &str) -> Result<bool, NativeError> {
    ordinal_case_cmp(left, right).map(|ordering| ordering.is_eq())
}
pub(super) fn free_space(path: &str) -> Result<u64, NativeError> {
    let path = wide(path);
    let mut available = 0u64;
    // SAFETY: nul-terminated path, one valid output u64, other documented optional outputs null.
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(last_error());
    }
    Ok(available)
}

/// Natively read bounded version metadata using the exact pathname whose ordinary file handle
/// and ancestors the caller pins. FILE_VER_GET_NEUTRAL requests fixed numeric information
/// from the language-neutral binary; Windows may still use associated MUI resources for
/// localized strings. These strings are untrusted observations, not pinned identity evidence.
/// https://learn.microsoft.com/en-us/windows/win32/api/winver/nf-winver-getfileversioninfoexw
pub(super) struct VersionBlock {
    // A DWORD-aligned buffer; only the indicated byte prefix is passed/inspected.
    words: Vec<u32>,
    len: usize,
}
impl VersionBlock {
    pub fn read(path: &str) -> Result<Self, NativeError> {
        let path = wide(path);
        let mut unused = 0;
        // SAFETY: nul-terminated path and valid output; no file execution is requested.
        let len =
            unsafe { GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, path.as_ptr(), &mut unused) }
                as usize;
        if len == 0 {
            return Err(match last_error() {
                NativeError::Locked => NativeError::Locked,
                _ => NativeError::MalformedPe,
            });
        }
        if len > MAX_VERSION_BYTES {
            return Err(NativeError::Limit);
        }
        let mut words = vec![0u32; len.div_ceil(4)];
        // SAFETY: aligned, initialized allocation has at least len writable bytes; native call
        // only reads the pinned path and fills the version buffer, not executable code.
        if unsafe {
            GetFileVersionInfoExW(
                FILE_VER_GET_NEUTRAL,
                path.as_ptr(),
                0,
                len as u32,
                words.as_mut_ptr().cast(),
            )
        } == 0
        {
            return Err(match last_error() {
                NativeError::Locked => NativeError::Locked,
                _ => NativeError::MalformedPe,
            });
        }
        Ok(Self { words, len })
    }
    /// A native query returns a pointer into this block and either byte or UTF-16-unit length.
    /// Never construct a slice from the returned pointer: check offset/length against our
    /// own allocation first, then slice the already-owned bytes.
    pub fn query(&self, subblock: &str, unit_bytes: usize) -> Result<Option<&[u8]>, NativeError> {
        let subblock = wide(subblock);
        let mut pointer: *mut c_void = std::ptr::null_mut();
        let mut count = 0u32;
        // SAFETY: the aligned retained block was filled by GetFileVersionInfoExW; native query
        // receives valid block, nul-terminated subblock and output locations. Pointer is not used
        // to dereference data; only checked as an offset into our allocation.
        if unsafe {
            VerQueryValueW(
                self.words.as_ptr().cast(),
                subblock.as_ptr(),
                &mut pointer,
                &mut count,
            )
        } == 0
        {
            return Ok(None);
        }
        let offset = (pointer as usize)
            .checked_sub(self.words.as_ptr() as usize)
            .ok_or(NativeError::MalformedPe)?;
        let len = (count as usize)
            .checked_mul(unit_bytes)
            .ok_or(NativeError::MalformedPe)?;
        let end = offset
            .checked_add(len)
            .filter(|v| *v <= self.len)
            .ok_or(NativeError::MalformedPe)?;
        // SAFETY: all u32 words initialized, len <= allocation byte size, immutable borrow.
        let bytes =
            unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), self.len) };
        Ok(Some(&bytes[offset..end]))
    }
}

struct Snapshot(HANDLE);
impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: this RAII object owns the valid, non-inheritable Toolhelp snapshot handle.
        unsafe { CloseHandle(self.0) };
    }
}
pub(super) fn process_state(names: &[&str]) -> ProcessState {
    // SAFETY: TH32CS_SNAPPROCESS requests only the system's process-name snapshot, no process
    // handles, process memory, modules, threads, command lines or write access.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return ProcessState::Unknown;
    }
    let snapshot = Snapshot(raw);
    let mut row = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: exact initialized writable PROCESSENTRY32W with correct dwSize; live snapshot.
    if unsafe { Process32FirstW(snapshot.0, &mut row) } == 0 {
        return ProcessState::Unknown;
    }
    let mut uncertain = false;
    for _ in 0..MAX_PROCESSES {
        match row
            .szExeFile
            .iter()
            .position(|u| *u == 0)
            .and_then(|n| String::from_utf16(&row.szExeFile[..n]).ok())
        {
            Some(name) if !name.is_empty() => {
                if names.iter().any(|target| name.eq_ignore_ascii_case(target)) {
                    return ProcessState::Running;
                }
            }
            _ => uncertain = true,
        }
        // SAFETY: same exact struct and live snapshot, no access to the listed processes.
        if unsafe { Process32NextW(snapshot.0, &mut row) } == 0 {
            // SAFETY: only read thread-local error immediately after failed API call.
            let ended = unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
            return if ended && !uncertain {
                ProcessState::ClearSnapshot
            } else {
                ProcessState::Unknown
            };
        }
    }
    ProcessState::Unknown
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    fn record(name: &str, len: i64, allocation: i64, next: u32) -> Vec<u8> {
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut bytes = Vec::new();
        bytes.extend(next.to_le_bytes());
        bytes.extend((name.len() as u32).to_le_bytes());
        bytes.extend(len.to_le_bytes());
        bytes.extend(allocation.to_le_bytes());
        bytes.extend(name);
        bytes
    }
    #[test]
    fn stream_record_requires_exact_single_default_name_length_and_complete_header() {
        let good = record("::$DATA", 4, 4096, 0);
        assert_eq!(single_default_stream(&good, 4), Ok(()));
        assert_eq!(
            single_default_stream(&record("::$DATA", 0, 0, 0), 0),
            Ok(())
        );
        for n in 0..good.len() {
            assert!(single_default_stream(&good[..n], 4).is_err());
        }
        assert!(single_default_stream(&good, 5).is_err());
        assert!(single_default_stream(&record("::$DATA", -1, 0, 0), 4).is_err());
        assert!(single_default_stream(&record("::$DATA", 4, -1, 0), 4).is_err());
        for name in [
            ":hidden:$DATA",
            ":$DATA:$DATA",
            "::$INDEX_ALLOCATION",
            "",
            "::$data",
        ] {
            assert!(single_default_stream(&record(name, 4, 4096, 0), 4).is_err());
        }
        for next in [1, 40, u32::MAX] {
            assert!(single_default_stream(&record("::$DATA", 4, 4096, next), 4).is_err());
        }
        let mut malformed = good;
        malformed[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(single_default_stream(&malformed, 4).is_err());
    }
}
