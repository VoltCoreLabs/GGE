//! Fixed current-user Known Folders only. Never read arbitrary environment path overrides.
#![allow(unsafe_code)]
use super::native::{NativeError, Result};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Programs, SHGetKnownFolderPath,
};
fn folder(id: &windows_sys::core::GUID) -> Result<PathBuf> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: fixed system Known Folder ID, current-user token, no creation flags.
    let result = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) };
    let path = if result < 0 || raw.is_null() {
        Err(NativeError::Unavailable)
    } else {
        // SAFETY: Windows allocation is NUL terminated; bounded scan before borrowing.
        let len = (0..32768)
            .find(|i| unsafe { *raw.add(*i) == 0 })
            .ok_or(NativeError::Limit);
        len.map(|len| {
            PathBuf::from(OsString::from_wide(unsafe {
                std::slice::from_raw_parts(raw, len)
            }))
        })
        .and_then(|path| {
            if path.is_absolute() {
                Ok(path)
            } else {
                Err(NativeError::InvalidPath)
            }
        })
    };
    if !raw.is_null() {
        unsafe { CoTaskMemFree(raw.cast()) };
    }
    path
}
pub(super) fn local_data() -> Result<PathBuf> {
    folder(&FOLDERID_LocalAppData)
}
pub(super) fn programs() -> Result<PathBuf> {
    folder(&FOLDERID_Programs)
}
