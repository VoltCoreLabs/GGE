//! Narrow read-only system WinTrust FFI. No caller-selected DLL or provider,
//! no mutable artifact handle, no network retrieval or signing.
//! All provider pointers remain within the successful VERIFY/CLOSE lease.
#![allow(unsafe_code)]
use super::super::{extended, read_error};
use super::{Error, MAX_CERT_DER, NativeObservation, PinnedFile};
use sha2::{Digest, Sha256 as Hasher};
use std::{
    ffi::c_void,
    io::{Seek, SeekFrom},
    mem::{size_of, transmute},
    os::windows::io::AsRawHandle,
};
use windows_sys::{
    Win32::{
        Foundation::{FreeLibrary, HANDLE, HMODULE, HWND, INVALID_HANDLE_VALUE},
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        Security::WinTrust::{
            CRYPT_PROVIDER_CERT, CRYPT_PROVIDER_DATA, CRYPT_PROVIDER_SGNR,
            WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
            WINTRUST_SIGNATURE_SETTINGS, WSS_GET_SECONDARY_SIG_COUNT, WSS_VERIFY_SPECIFIC,
            WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_DISABLE_MD2_MD4,
            WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE,
            WTD_STATEACTION_VERIFY, WTD_UI_NONE,
        },
        System::{
            LibraryLoader::{
                GetModuleFileNameW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
            },
            SystemInformation::GetSystemDirectoryW,
        },
    },
    core::GUID,
};

type VerifyFn = unsafe extern "system" fn(HWND, *mut GUID, *mut c_void) -> i32;
type DataFn = unsafe extern "system" fn(HANDLE) -> *mut CRYPT_PROVIDER_DATA;
type SignerFn =
    unsafe extern "system" fn(*mut CRYPT_PROVIDER_DATA, u32, i32, u32) -> *mut CRYPT_PROVIDER_SGNR;
type CertFn = unsafe extern "system" fn(*mut CRYPT_PROVIDER_SGNR, u32) -> *mut CRYPT_PROVIDER_CERT;
struct SystemModule(HMODULE);
impl Drop for SystemModule {
    fn drop(&mut self) {
        // SAFETY: this is exactly our reference returned by LoadLibraryExW.
        unsafe { FreeLibrary(self.0) };
    }
}
const MAX_SYSTEM_PATH_UNITS: usize = 32768;
fn expected_system_module_path() -> Result<Vec<u16>, Error> {
    let mut buffer = vec![0u16; MAX_SYSTEM_PATH_UNITS];
    // SAFETY: exact initialized writable bounded UTF16 buffer for the OS path.
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if !(3..buffer.len()).contains(&len) || buffer[len] != 0 || buffer[..len].contains(&0) {
        return Err(Error::ProviderUnavailable);
    }
    buffer.truncate(len);
    // Require an ordinary absolute drive path, not UNC/device/relative,
    // a trailing alias or caller-controlled string.
    if !matches!(buffer[0],65..=90|97..=122)
        || buffer[1] != b':' as u16
        || buffer[2] != b'\\' as u16
        || buffer[3..]
            .split(|c| *c == b'\\' as u16)
            .any(|p| p.is_empty() || p == [b'.' as u16] || p == [b'.' as u16, b'.' as u16])
    {
        return Err(Error::ProviderUnavailable);
    }
    buffer.extend("\\wintrust.dll".encode_utf16());
    if buffer.len() >= MAX_SYSTEM_PATH_UNITS {
        return Err(Error::ProviderUnavailable);
    }
    buffer.push(0);
    Ok(buffer)
}
fn module_is_expected(module: HMODULE, expected: &[u16]) -> bool {
    let mut actual = vec![0u16; MAX_SYSTEM_PATH_UNITS];
    // SAFETY: the module lease is live; exact initialized bounded output.
    let len =
        unsafe { GetModuleFileNameW(module, actual.as_mut_ptr(), actual.len() as u32) } as usize;
    if len == 0
        || len >= actual.len()
        || actual[len] != 0
        || actual[..len].contains(&0)
        || expected.last() != Some(&0)
    {
        return false;
    }
    let n = expected.len() - 1;
    if len != n {
        return false;
    }
    // SAFETY: both full paths are exact lengths within bounded initialized
    // buffers. Windows ordinal ignore-case only; no alias expansion or basename matching.
    (unsafe { CompareStringOrdinal(actual.as_ptr(), len as i32, expected.as_ptr(), n as i32, 1) })
        == CSTR_EQUAL
}
struct Provider {
    _module: SystemModule,
    verify: VerifyFn,
    data: DataFn,
    signer: SignerFn,
    cert: CertFn,
}
impl Provider {
    fn load() -> Result<Self, Error> {
        let name = expected_system_module_path()?;
        // SAFETY: bounded absolute OS-reported system directory plus fixed
        // filename, terminated, SYSTEM32 dependency search only. Never reuse
        // an arbitrary already-loaded same-basename provider.
        let module = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err(Error::ProviderUnavailable);
        }
        let module = SystemModule(module);
        if !module_is_expected(module.0, &name) {
            return Err(Error::ProviderUnavailable);
        }
        let symbol = |name: &'static [u8]| {
            unsafe { GetProcAddress(module.0, name.as_ptr()) }.ok_or(Error::ProviderUnavailable)
        };
        // SAFETY: all symbols are the fixed, documented Windows ABI functions,
        // retrieved from our held system module, not arbitrary external code.
        // Microsoft documents dynamic resolution for WTHelper* APIs.
        let verify = unsafe {
            transmute::<unsafe extern "system" fn() -> isize, VerifyFn>(symbol(
                b"WinVerifyTrust\0",
            )?)
        };
        let data = unsafe {
            transmute::<unsafe extern "system" fn() -> isize, DataFn>(symbol(
                b"WTHelperProvDataFromStateData\0",
            )?)
        };
        let signer = unsafe {
            transmute::<unsafe extern "system" fn() -> isize, SignerFn>(symbol(
                b"WTHelperGetProvSignerFromChain\0",
            )?)
        };
        let cert = unsafe {
            transmute::<unsafe extern "system" fn() -> isize, CertFn>(symbol(
                b"WTHelperGetProvCertFromChain\0",
            )?)
        };
        Ok(Self {
            _module: module,
            verify,
            data,
            signer,
            cert,
        })
    }
    fn signer_digest(&self, handle: HANDLE) -> Option<[u8; 32]> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: success from our live WinVerifyTrust state; pointers are
        // provider-owned, never retained past CLOSE. Check each before use.
        let data = unsafe { (self.data)(handle) };
        let d = unsafe { data.as_ref() }?;
        if d.cbStruct < size_of::<CRYPT_PROVIDER_DATA>() as u32
            || d.csSigners != 1
            || d.dwFinalError != 0
        {
            return None;
        }
        let signer = unsafe { (self.signer)(data, 0, 0, 0) };
        let s = unsafe { signer.as_ref() }?;
        if s.cbStruct < size_of::<CRYPT_PROVIDER_SGNR>() as u32
            || s.csCertChain == 0
            || s.dwError != 0
        {
            return None;
        }
        let cert = unsafe { (self.cert)(signer, 0) };
        let c = unsafe { cert.as_ref() }?;
        if c.cbStruct < size_of::<CRYPT_PROVIDER_CERT>() as u32 || c.dwError != 0 {
            return None;
        }
        let context = unsafe { c.pCert.as_ref() }?;
        let n = context.cbCertEncoded as usize;
        if context.pbCertEncoded.is_null() || n == 0 || n > MAX_CERT_DER {
            return None;
        }
        // SAFETY: documented CERT_CONTEXT owns exactly cbCertEncoded bytes
        // through its live provider state; copy only a fixed-size digest.
        let der = unsafe { std::slice::from_raw_parts(context.pbCertEncoded, n) };
        let digest: [u8; 32] = Hasher::digest(der).into();
        (digest != [0; 32]).then_some(digest)
    }
}
struct VerifyState<'a> {
    provider: &'a Provider,
    action: &'a mut GUID,
    data: &'a mut WINTRUST_DATA,
    close_due: bool,
}
impl VerifyState<'_> {
    fn invoke(&mut self) -> i32 {
        // SAFETY: exact repr(C) data/action with pointed-to file info and
        // settings alive in the caller, synchronous provider call, no UI.
        unsafe {
            (self.provider.verify)(
                INVALID_HANDLE_VALUE,
                self.action,
                (self.data as *mut WINTRUST_DATA).cast(),
            )
        }
    }
    fn close(&mut self) -> i32 {
        self.data.dwStateAction = WTD_STATEACTION_CLOSE;
        self.close_due = false;
        self.invoke()
    }
}
impl Drop for VerifyState<'_> {
    fn drop(&mut self) {
        if self.close_due {
            let _ = self.close();
        }
    }
}
pub(super) fn observe(file: &mut PinnedFile<'_>) -> Result<NativeObservation, Error> {
    file.verify_package_streams()?;
    file.file
        .file
        .seek(SeekFrom::Start(0))
        .map_err(read_error)?;
    let provider = Provider::load()?;
    let path: Vec<u16> = extended(&file.file.path)?
        .encode_utf16()
        .chain([0])
        .collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: file.file.file.as_raw_handle().cast(),
        ..Default::default()
    };
    let mut settings = WINTRUST_SIGNATURE_SETTINGS {
        cbStruct: size_of::<WINTRUST_SIGNATURE_SETTINGS>() as u32,
        dwFlags: WSS_GET_SECONDARY_SIG_COUNT | WSS_VERIFY_SPECIFIC,
        dwIndex: 0,
        cSecondarySigs: u32::MAX,
        dwVerifiedSigIndex: u32::MAX,
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        // Cache-only chain/revocation retrieval; do not silently retry with
        // revocation disabled or dispatch any interactive provider.
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL
            | WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
            | WTD_DISABLE_MD2_MD4,
        pSignatureSettings: &mut settings,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let mut state = VerifyState {
        provider: &provider,
        action: &mut action,
        data: &mut data,
        close_due: true,
    };
    let verify_status = state.invoke();
    let secondary_signatures =
        (settings.cSecondarySigs != u32::MAX).then_some(settings.cSecondarySigs);
    let signer_certificate_sha256 = if verify_status == 0
        && settings.dwVerifiedSigIndex == 0
        && secondary_signatures == Some(0)
    {
        provider.signer_digest(state.data.hWVTStateData)
    } else {
        None
    };
    // Exactly one explicit CLOSE, including nonzero VERIFY status. Drop also
    // handles any earlier unwinding while the pointed-to buffers remain live.
    let close_status = state.close();
    Ok(NativeObservation {
        verify_status,
        close_status,
        signer_certificate_sha256,
        secondary_signatures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_provider_module_is_exact_system_directory_file_not_basename_fallback() {
        let expected = expected_system_module_path().unwrap();
        let provider = Provider::load().expect("actual system WinTrust provider");
        assert!(module_is_expected(provider._module.0, &expected));
        let other: Vec<_> = "C:\\not-the-system-directory\\wintrust.dll"
            .encode_utf16()
            .chain([0])
            .collect();
        assert!(!module_is_expected(provider._module.0, &other));
        // No artificial foreign DLL is loaded, no search path is modified.
    }
}
