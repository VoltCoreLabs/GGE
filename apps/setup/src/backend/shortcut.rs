//! Real native ShellLink persistence to memory. No IPersistFile path save, no shell
//! execution/resolution and no parsing bytes until the caller proved their ownership seal.
#![allow(unsafe_code)]
use super::native::{MAX_SHORTCUT, NativeError, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::{IShellLinkW, SHCreateMemStream, SLGP_RAWPATH, ShellLink};
use windows::core::{Interface, PCWSTR};
struct Apartment;
impl Apartment {
    fn open() -> Result<Self> {
        // SAFETY: initialize COM on this backend worker thread; exactly one matching uninit.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|_| NativeError::Unavailable)?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn path16(path: &Path) -> Result<Vec<u16>> {
    let value: Vec<_> = path.as_os_str().encode_wide().collect();
    if value.contains(&0) || value.len() > 1024 || !path.is_absolute() {
        return Err(NativeError::InvalidPath);
    }
    Ok(value.into_iter().chain([0]).collect())
}
fn link() -> Result<IShellLinkW> {
    // SAFETY: fixed local in-process ShellLink class, initialized apartment; no external
    // object/class reference supplied by bytes, package or user.
    unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|_| NativeError::Unavailable)
}
pub(super) fn create(target: &Path) -> Result<Vec<u8>> {
    let _apartment = Apartment::open()?;
    let item = link()?;
    let file = path16(target)?;
    let working = path16(target.parent().ok_or(NativeError::InvalidPath)?)?;
    let description: Vec<_> = "GGE Manager".encode_utf16().chain([0]).collect();
    // SAFETY: retained NUL-terminated exact fixed target paths and empty arguments.
    unsafe {
        item.SetPath(PCWSTR(file.as_ptr()))
            .map_err(|_| NativeError::Unavailable)?;
        item.SetWorkingDirectory(PCWSTR(working.as_ptr()))
            .map_err(|_| NativeError::Unavailable)?;
        item.SetDescription(PCWSTR(description.as_ptr()))
            .map_err(|_| NativeError::Unavailable)?;
        item.SetArguments(PCWSTR([0u16].as_ptr()))
            .map_err(|_| NativeError::Unavailable)?;
    }
    let persistence: IPersistStream = item.cast().map_err(|_| NativeError::Unavailable)?;
    // SAFETY: create a bounded-memory persistence stream; no pathname or resolver.
    let stream = unsafe { SHCreateMemStream(None) }.ok_or(NativeError::Unavailable)?;
    let mut stat = STATSTG::default();
    unsafe {
        if persistence
            .GetSizeMax()
            .map_err(|_| NativeError::Unavailable)?
            > MAX_SHORTCUT as u64
        {
            return Err(NativeError::Limit);
        }
        persistence
            .Save(&stream, true)
            .map_err(|_| NativeError::Unavailable)?;
        stream
            .Stat(&mut stat, STATFLAG_NONAME)
            .map_err(|_| NativeError::Unavailable)?;
        stream
            .Seek(0, STREAM_SEEK_SET, None)
            .map_err(|_| NativeError::Unavailable)?;
    }
    if stat.cbSize == 0 || stat.cbSize > MAX_SHORTCUT as u64 {
        return Err(NativeError::Limit);
    }
    let mut bytes = vec![0u8; stat.cbSize as usize];
    let mut read = 0u32;
    // SAFETY: exact initialized writable bounded memory, live stream.
    unsafe {
        stream.Read(
            bytes.as_mut_ptr().cast(),
            bytes.len() as u32,
            Some(&mut read),
        )
    }
    .ok()
    .map_err(|_| NativeError::Unavailable)?;
    if read as usize != bytes.len() {
        return Err(NativeError::Integrity);
    }
    verify_inner(&bytes, target)?;
    Ok(bytes)
}
fn verify_inner(bytes: &[u8], target: &Path) -> Result<()> {
    if bytes.is_empty() || bytes.len() > MAX_SHORTCUT {
        return Err(NativeError::Limit);
    }
    let link = link()?;
    let persistence: IPersistStream = link.cast().map_err(|_| NativeError::Integrity)?;
    // SAFETY: bytes from the verified owned receipt or freshly made in-process link.
    // Parse in memory through the fixed ShellLink class; never Resolve or execute a link.
    let stream = unsafe { SHCreateMemStream(Some(bytes)) }.ok_or(NativeError::Unavailable)?;
    unsafe { persistence.Load(&stream) }.map_err(|_| NativeError::Integrity)?;
    let mut file = [0u16; 2048];
    let mut working = [0u16; 2048];
    let mut args = [0u16; 1024];
    // SAFETY: exact initialized output slices; RAWPATH does not call Resolve.
    unsafe {
        link.GetPath(&mut file, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(|_| NativeError::Integrity)?;
        link.GetWorkingDirectory(&mut working)
            .map_err(|_| NativeError::Integrity)?;
        link.GetArguments(&mut args)
            .map_err(|_| NativeError::Integrity)?;
    }
    let actual = file
        .iter()
        .position(|u| *u == 0)
        .ok_or(NativeError::Integrity)?;
    let work = working
        .iter()
        .position(|u| *u == 0)
        .ok_or(NativeError::Integrity)?;
    let expected = path16(target)?;
    let expected_work = path16(target.parent().ok_or(NativeError::InvalidPath)?)?;
    if file[..actual] != expected[..expected.len() - 1]
        || working[..work] != expected_work[..expected_work.len() - 1]
        || args[0] != 0
    {
        return Err(NativeError::Modified);
    }
    Ok(())
}
pub(super) fn verify(bytes: &[u8], target: &Path) -> Result<()> {
    let _apartment = Apartment::open()?;
    verify_inner(bytes, target)
}
