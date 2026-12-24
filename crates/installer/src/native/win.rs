//! The only native FFI boundary in the filesystem adapter. Each wrapper owns its buffers,
//! checks status/lengths and returns plain typed observations. No writable/process handles.
#![allow(unsafe_code)]

use super::{FileIdentity, NativeError, ProcessState};
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NO_MORE_FILES, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_CASE_SENSITIVE_INFO, FILE_ID_INFO, FILE_VER_GET_NEUTRAL,
    FileCaseSensitiveInfo, FileIdInfo, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetFileVersionInfoExW,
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
