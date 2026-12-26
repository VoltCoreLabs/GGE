//! Shared private example-only read-only evidence IO. Exact native cloud reader moved mechanically; no new public API or mutations.
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::Read,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{ERROR_HANDLE_EOF, HANDLE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FileIdInfo, FileStreamInfo, GetDriveTypeW, GetFileInformationByHandle,
            GetFileInformationByHandleEx, GetFinalPathNameByHandleW, VOLUME_NAME_GUID,
        },
    },
    core::PCWSTR,
};
pub(crate) type R<T> = Result<T, Box<dyn std::error::Error>>;
fn handle(f: &File) -> HANDLE {
    HANDLE(f.as_raw_handle())
}
pub(crate) fn exact_name(f: &File, path: &Path) -> R<()> {
    let mut buffer = [0u16; 32768];
    // SAFETY: live file handle and bounded array, normalized DOS name.
    let len =
        unsafe { GetFinalPathNameByHandleW(handle(f), &mut buffer, FILE_NAME_NORMALIZED) } as usize;
    if len == 0
        || len >= buffer.len()
        || String::from_utf16(&buffer[..len])?
            != format!(r"\\?\{}", path.to_str().ok_or("non-Unicode path")?)
    {
        return Err("native capture path alias or changed path".into());
    }
    Ok(())
}
fn valid_component(s: &str) -> bool {
    if s.is_empty()
        || matches!(s, "." | "..")
        || s.ends_with(['.', ' '])
        || s.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].into_iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|x| {
            matches!(
                x,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}
fn components(p: &Path) -> R<(PathBuf, Vec<String>)> {
    let s = p
        .to_str()
        .ok_or("explicit Unicode local path required")?
        .replace('/', "\\");
    let b = s.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
        return Err("absolute existing local drive directory required, no namespace or UNC".into());
    }
    let parts = s[3..].split('\\').map(str::to_owned).collect::<Vec<_>>();
    if parts.len() > 64 || parts.iter().any(|s| !valid_component(s)) {
        return Err("unsafe path component".into());
    }
    Ok((PathBuf::from(&s[..3]), parts))
}
pub(crate) fn file_info(f: &File) -> R<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: live handle, initialized writable struct.
    unsafe {
        GetFileInformationByHandle(handle(f), &mut info)
            .map_err(|e| format!("native file identity: {e}"))?;
    }
    Ok(info)
}
// Use the full native volume/file identity rather than a DOS drive-letter
// spelling or the legacy truncated file index. No pathname is reopened.
fn directory_id(file: &File) -> R<(u64, [u8; 16])> {
    let mut id = FILE_ID_INFO::default();
    // SAFETY: exact initialized FileIdInfo output structure and live pinned handle.
    unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )?;
    }
    if id.VolumeSerialNumber == 0
        || id.FileId.Identifier == [0; 16]
        || id.FileId.Identifier == [u8::MAX; 16]
    {
        return Err("unavailable native directory identity".into());
    }
    Ok((id.VolumeSerialNumber, id.FileId.Identifier))
}
pub(crate) fn streams(f: &File, expected: Option<u64>) -> R<()> {
    let mut bytes = [u64::MAX; 512];
    // SAFETY: initialized aligned bounded FileStreamInfo output, live handle.
    match unsafe {
        GetFileInformationByHandleEx(
            handle(f),
            FileStreamInfo,
            bytes.as_mut_ptr().cast(),
            std::mem::size_of_val(&bytes) as u32,
        )
    } {
        Err(e)
            if expected.is_none() && e.code().0 == (0x8007_0000u32 | ERROR_HANDLE_EOF.0) as i32 =>
        {
            return Ok(());
        }
        Err(e) => return Err(format!("native stream inventory: {e}").into()),
        Ok(()) => {}
    }
    let Some(expected) = expected else {
        return Err(
            "capture directory contains named stream or unsupported stream inventory".into(),
        );
    };
    // SAFETY: initialized u64 array, all bytes defined, exact bounded view.
    let b = unsafe {
        std::slice::from_raw_parts(bytes.as_ptr().cast::<u8>(), std::mem::size_of_val(&bytes))
    };
    const NAME: &[u8] = b":\0:\0$\0D\0A\0T\0A\0";
    if u32::from_le_bytes(b[..4].try_into().unwrap()) != 0
        || u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize != NAME.len()
        || u64::try_from(i64::from_le_bytes(b[8..16].try_into().unwrap())).ok() != Some(expected)
        || i64::from_le_bytes(b[16..24].try_into().unwrap()) < 0
        || &b[24..24 + NAME.len()] != NAME
    {
        return Err("capture file named/unknown/default stream mismatch".into());
    }
    Ok(())
}
fn pin_dir(p: &Path) -> R<File> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(p)?;
    let m = f.metadata()?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("capture directory reparse or non-directory".into());
    }
    exact_name(&f, p)?;
    Ok(f)
}
pub(crate) struct Root {
    path: PathBuf,
    volume: u32,
    guards: Vec<File>,
}
impl Root {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn same_volume(&self, info: &BY_HANDLE_FILE_INFORMATION) -> bool {
        info.dwVolumeSerialNumber == self.volume
    }
    pub(crate) fn same_directory(&self, other: &Self) -> R<bool> {
        Ok(
            directory_id(self.guards.last().ok_or("missing native root pin")?)?
                == directory_id(other.guards.last().ok_or("missing native root pin")?)?,
        )
    }
    /// For an output operation, prove that the first DOS drive guard really
    /// starts at a physical volume root. A SUBST-like mapping to a subdirectory
    /// would otherwise conceal its earlier physical ancestors.
    #[allow(
        dead_code,
        reason = "only the opt-in preview writer needs pre-create ancestry proof"
    )]
    fn require_physical_volume_root(&self) -> R<()> {
        let first = self.guards.first().ok_or("missing native drive pin")?;
        let mut buffer = [0u16; 128];
        // FILE_NAME_NORMALIZED is zero; VOLUME_NAME_GUID selects the normalized
        // physical GUID path rather than an alternate DOS spelling.
        // SAFETY: live first directory handle and bounded writable UTF-16 buffer.
        let n = unsafe { GetFinalPathNameByHandleW(handle(first), &mut buffer, VOLUME_NAME_GUID) }
            as usize;
        if n == 0 || n >= buffer.len() {
            return Err("cannot prove native drive is a physical volume root".into());
        }
        let name = String::from_utf16(&buffer[..n])?;
        let root = name.strip_suffix('\\').unwrap_or(&name);
        let guid = root
            .strip_prefix(r"\\?\Volume{")
            .and_then(|v| v.strip_suffix('}'))
            .ok_or("native drive mapping conceals physical volume ancestors")?;
        if guid.len() != 36
            || !guid.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Err("native volume GUID root mismatch".into());
        }
        Ok(())
    }
    /// All original directory handles remain pinned. Compare the candidate
    /// input ROOT against every output ancestor, including the output root,
    /// even if the native volume has another DOS letter.
    #[allow(
        dead_code,
        reason = "only the opt-in preview writer needs pre-create ancestry proof"
    )]
    pub(crate) fn contains_pinned_root(&self, input: &Self) -> R<bool> {
        self.require_physical_volume_root()?;
        input.require_physical_volume_root()?;
        let wanted = directory_id(input.guards.last().ok_or("missing input root pin")?)?;
        for guard in &self.guards {
            if directory_id(guard)? == wanted {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(crate) fn open(path: &Path) -> R<Self> {
        let (mut current, parts) = components(path)?;
        let wide: Vec<_> = current
            .to_str()
            .ok_or("invalid drive")?
            .encode_utf16()
            .chain([0])
            .collect();
        if !matches!(unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }, 2 | 3 | 6) {
            return Err("capture path is not a local drive".into());
        }
        let mut guards = vec![pin_dir(&current)?];
        for part in parts {
            current.push(part);
            guards.push(pin_dir(&current)?);
        }
        let root = guards.last().unwrap();
        streams(root, None)?;
        let info = file_info(root)?;
        Ok(Self {
            path: current,
            volume: info.dwVolumeSerialNumber,
            guards,
        })
    }
    pub(crate) fn inventory(&self, expected: &[String]) -> R<()> {
        exact_name(self.guards.last().unwrap(), &self.path)?;
        streams(self.guards.last().unwrap(), None)?;
        let expected: BTreeSet<_> = expected.iter().map(String::as_str).collect();
        let mut seen = BTreeSet::new();
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "non-Unicode capture name")?;
            if !expected.contains(name.as_str())
                || !seen.insert(name)
                || seen.len() > expected.len()
            {
                return Err("unexpected/duplicate capture inventory filename".into());
            }
            let meta = fs::symlink_metadata(entry.path())?;
            if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err("capture inventory includes nonregular/reparse object".into());
            }
        }
        if seen.len() != expected.len() {
            return Err("missing expected capture files".into());
        }
        Ok(())
    }
    pub(crate) fn file(&self, name: &str, limit: usize) -> R<(File, Vec<u8>)> {
        if !valid_component(name) {
            return Err("invalid closed capture filename".into());
        }
        let path = self.path.join(name);
        let mut f = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        let m = f.metadata()?;
        if !m.is_file()
            || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || m.len() == 0
            || m.len() > limit as u64
        {
            return Err("capture file not ordinary or exceeds exact read bound".into());
        }
        exact_name(&f, &path)?;
        let a = file_info(&f)?;
        let native_len = (u64::from(a.nFileSizeHigh) << 32) | u64::from(a.nFileSizeLow);
        if a.nNumberOfLinks != 1 || !self.same_volume(&a) || native_len != m.len() {
            return Err("capture file hard link/volume/identity mismatch".into());
        }
        streams(&f, Some(m.len()))?;
        let mut bytes = Vec::with_capacity(m.len() as usize);
        (&mut f).take(m.len() + 1).read_to_end(&mut bytes)?;
        let b = file_info(&f)?;
        if bytes.len() as u64 != m.len()
            || f.metadata()?.len() != m.len()
            || b.nNumberOfLinks != 1
            || b.dwVolumeSerialNumber != a.dwVolumeSerialNumber
            || b.nFileIndexHigh != a.nFileIndexHigh
            || b.nFileIndexLow != a.nFileIndexLow
            || b.ftLastWriteTime != a.ftLastWriteTime
        {
            return Err("capture file changed during bounded read".into());
        }
        exact_name(&f, &path)?;
        streams(&f, Some(m.len()))?;
        Ok((f, bytes))
    }
    pub(crate) fn read(&self, name: &str, limit: usize) -> R<Vec<u8>> {
        Ok(self.file(name, limit)?.1)
    }
}
