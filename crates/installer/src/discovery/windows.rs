//! Only fixed OS-local registry values and known folders. No expansion, writes,
//! registry enumeration, process execution or reading arbitrary caller keys in production.
#![allow(unsafe_code)]
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_SZ,
    RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramData, FOLDERID_ProgramFiles, SHGetKnownFolderPath,
};
use windows_sys::core::GUID;

const MAX_WIDE: usize = 1025;
#[derive(Clone, Copy)]
pub(super) enum Hive {
    CurrentUser,
    LocalMachine,
}
#[derive(Clone, Copy)]
pub(super) enum View {
    Native,
    X86,
    X64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SourceError {
    Unavailable,
    Invalid,
    Limit,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// Only callers in native discovery can choose a key; production uses fixed constants.
// A fixed buffer and RRF_RT_REG_SZ refuse expansion, oversized or non-string values.
pub(super) fn registry_path(
    hive: Hive,
    view: View,
    key: &str,
    name: &str,
) -> Result<Option<PathBuf>, SourceError> {
    let h: HKEY = match hive {
        Hive::CurrentUser => HKEY_CURRENT_USER,
        Hive::LocalMachine => HKEY_LOCAL_MACHINE,
    };
    let flags = RRF_RT_REG_SZ
        | RRF_NOEXPAND
        | match view {
            View::Native => 0,
            View::X86 => RRF_SUBKEY_WOW6432KEY,
            View::X64 => RRF_SUBKEY_WOW6464KEY,
        };
    let key = wide(key);
    let name = wide(name);
    let mut buffer = [0u16; MAX_WIDE];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    let mut kind = 0;
    // SAFETY: predefined registry handle, terminated UTF-16 names and fixed writable buffer;
    // API cannot exceed the passed byte count. No key handle is acquired/retained.
    let rc = unsafe {
        RegGetValueW(
            h,
            key.as_ptr(),
            name.as_ptr(),
            flags,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match rc {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(None),
        ERROR_SUCCESS => {}
        windows_sys::Win32::Foundation::ERROR_MORE_DATA => return Err(SourceError::Limit),
        _ => return Err(SourceError::Unavailable),
    }
    let words = (bytes as usize) / 2;
    if kind != REG_SZ
        || !bytes.is_multiple_of(2)
        || !(2..=MAX_WIDE).contains(&words)
        || buffer[words - 1] != 0
        || buffer[..words - 1].contains(&0)
    {
        return Err(SourceError::Invalid);
    }
    // Reject invalid UTF-16; native path lexical checks subsequently refuse ambiguous names.
    String::from_utf16(&buffer[..words - 1]).map_err(|_| SourceError::Invalid)?;
    Ok(Some(PathBuf::from(OsString::from_wide(
        &buffer[..words - 1],
    ))))
}

fn known_folder(id: &GUID) -> Result<PathBuf, SourceError> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: fixed GUID, no token override or folder creation flags, initialized out pointer.
    let rc = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) };
    if rc < 0 || raw.is_null() {
        if !raw.is_null() {
            unsafe { CoTaskMemFree(raw.cast()) };
        }
        return Err(SourceError::Unavailable);
    }
    // SAFETY: SHGetKnownFolderPath returns a CoTaskMem allocated NUL-terminated PWSTR.
    // Read only until its terminator, capped to the same lexical path limit, then free once.
    let result = unsafe {
        let mut len = 0;
        while len < MAX_WIDE && *raw.add(len) != 0 {
            len += 1;
        }
        if len == 0 || len == MAX_WIDE {
            Err(SourceError::Limit)
        } else {
            let chars = std::slice::from_raw_parts(raw, len);
            String::from_utf16(chars)
                .map(|_| PathBuf::from(OsString::from_wide(chars)))
                .map_err(|_| SourceError::Invalid)
        }
    };
    // SAFETY: matching allocator from successful known-folder API.
    unsafe { CoTaskMemFree(raw.cast()) };
    result
}
pub(super) fn program_data() -> Result<PathBuf, SourceError> {
    known_folder(&FOLDERID_ProgramData)
}
pub(super) fn program_files() -> Result<PathBuf, SourceError> {
    known_folder(&FOLDERID_ProgramFiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::tests::fixture_tempdir;
    use winreg::enums::{HKEY_CURRENT_USER as TEST_HKCU, REG_CREATED_NEW_KEY, REG_EXPAND_SZ};
    use winreg::{RegKey, RegValue};
    #[test]
    fn actual_bounded_registry_values_refuse_expansion_and_oversize() {
        let t = fixture_tempdir();
        let key = format!(
            "Software\\GGE_P031RegistryBounds_{}_{}",
            std::process::id(),
            t.path().file_name().unwrap().to_string_lossy()
        );
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                RegKey::predef(TEST_HKCU)
                    .delete_subkey_all(&self.0)
                    .unwrap();
            }
        }
        let (handle, created) = RegKey::predef(TEST_HKCU).create_subkey(&key).unwrap();
        assert_eq!(created, REG_CREATED_NEW_KEY);
        let _cleanup = Cleanup(key.clone());
        handle
            .set_value("Path", &t.path().to_str().unwrap())
            .unwrap();
        assert_eq!(
            registry_path(Hive::CurrentUser, View::Native, &key, "Path")
                .unwrap()
                .unwrap(),
            t.path()
        );
        handle.set_value("Path", &"x".repeat(MAX_WIDE * 2)).unwrap();
        assert_eq!(
            registry_path(Hive::CurrentUser, View::Native, &key, "Path"),
            Err(SourceError::Limit)
        );
        let bytes = "%SystemRoot%\\never-expand"
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        handle
            .set_raw_value(
                "Path",
                &RegValue {
                    bytes,
                    vtype: REG_EXPAND_SZ,
                },
            )
            .unwrap();
        assert!(registry_path(Hive::CurrentUser, View::Native, &key, "Path").is_err());
        assert_eq!(
            registry_path(Hive::CurrentUser, View::Native, &key, "Absent"),
            Ok(None)
        );
        drop(handle);
    }
}
