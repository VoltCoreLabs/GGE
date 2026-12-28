//! Select the exact admitted installed Manager in Windows Explorer, never run it.
//! Only the closed Setup backend can invoke this local shell action.
#![allow(unsafe_code)]
use super::MANAGER_EXE;
use super::native::{Directory, NativeError, Pin, Result, Root, Seal};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::{
    Common::ITEMIDLIST, GPFIDL_DEFAULT, SHGetPathFromIDListEx, SHOpenFolderAndSelectItems,
    SHParseDisplayName,
};

struct Apartment;
impl Apartment {
    fn open() -> Result<Self> {
        // SAFETY: this is the synchronous native worker, never the GPUI thread.
        let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if hr < 0 {
            return Err(NativeError::Unavailable);
        }
        // COM must be uninitialized for both S_OK and S_FALSE.
        let apartment = Self;
        if hr != 0 && hr != 1 {
            return Err(NativeError::Unavailable);
        }
        Ok(apartment)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances exactly one successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

struct ShellItem(*mut ITEMIDLIST);
impl Drop for ShellItem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the PIDL is allocated by SHParseDisplayName and owned here.
            unsafe { CoTaskMemFree(self.0.cast()) };
        }
    }
}

pub(super) fn select(
    parent: &Directory,
    pin: &Pin,
    seal: Seal,
    recheck: &dyn Fn() -> Result<()>,
) -> Result<()> {
    if pin.path() != parent.path().join(MANAGER_EXE)
        || pin.id() != seal.identity
        || !pin.path().is_absolute()
    {
        return Err(NativeError::Conflict);
    }
    parent.verify()?;
    pin.verify_identity()?;
    let expected: Vec<u16> = pin.path().as_os_str().encode_wide().collect();
    if expected.is_empty() || expected.len() > 1024 || expected.contains(&0) {
        return Err(NativeError::InvalidPath);
    }
    let terminated: Vec<u16> = expected.iter().copied().chain([0]).collect();
    let _apartment = Apartment::open()?;
    let mut item = ShellItem(std::ptr::null_mut());
    // SAFETY: bounded absolute NUL-terminated path from the retained native
    // file pin; no arbitrary shell name, bind context or external command.
    let parsed = unsafe {
        SHParseDisplayName(
            terminated.as_ptr(),
            std::ptr::null_mut(),
            &mut item.0,
            0,
            std::ptr::null_mut(),
        )
    };
    if parsed != 0 || item.0.is_null() {
        return Err(NativeError::Unavailable);
    }
    let mut resolved = [0u16; 2048];
    // SAFETY: the live absolute PIDL and initialized bounded output buffer.
    if unsafe {
        SHGetPathFromIDListEx(
            item.0,
            resolved.as_mut_ptr(),
            resolved.len() as u32,
            GPFIDL_DEFAULT,
        )
    } == 0
    {
        return Err(NativeError::Unavailable);
    }
    let end = resolved
        .iter()
        .position(|u| *u == 0)
        .ok_or(NativeError::Integrity)?;
    if resolved[..end] != expected {
        return Err(NativeError::Conflict);
    }
    let path = PathBuf::from(OsString::from_wide(&resolved[..end]));
    let reopened = Root::open(path.parent().ok_or(NativeError::InvalidPath)?)?;
    let actual = reopened
        .dir
        .open_file(MANAGER_EXE)?
        .ok_or(NativeError::Modified)?;
    if reopened.dir.id() != parent.id() || actual.id() != pin.id() || actual.path() != pin.path() {
        return Err(NativeError::Conflict);
    }
    recheck()?;
    reopened.dir.verify()?;
    actual.verify_identity()?;
    // SAFETY: a live exact filesystem PIDL of our verified file. With cidl=0
    // and no selection array, Shell opens its parent and selects this item.
    // Flags=0: no edit mode, no open verb, execution or supplied arguments.
    let requested = unsafe { SHOpenFolderAndSelectItems(item.0, 0, std::ptr::null(), 0) };
    if requested != 0 {
        return Err(NativeError::Unavailable);
    }
    // S_OK is a successful Shell request, not proof of any rendered window.
    actual.verify_identity()?;
    reopened.dir.verify()
}
