//! One explicit fresh private native preview leaf. The read-only Root pins each
//! exact ordinary directory; no existing leaf is opened for write. No deletion,
//! rename, temp directory or replacement. Failure after creation may leave an
//! unaccepted partial new file, never silently retries.
use crate::evidence_input::{self, R, Root};
use std::{
    fs::{File, OpenOptions},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

pub(crate) fn safe_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".avi") else {
        return false;
    };
    if stem.is_empty()
        || stem.len() > 64
        || !stem
            .bytes()
            .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit() || matches!(v, b'-' | b'_'))
        || matches!(stem, "con" | "prn" | "aux" | "nul")
    {
        return false;
    }
    !["com", "lpt"].into_iter().any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|suffix| suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit())
    })
}

pub(crate) fn separate_parent(capture: &Root, bundle: &Root, parent: &Root) -> R<()> {
    if capture.same_directory(bundle)? {
        return Err(
            "preview capture and trusted bundle must be distinct native directories".into(),
        );
    }
    if parent.path().starts_with(capture.path())
        || parent.path().starts_with(bundle.path())
        || parent.contains_pinned_root(capture)?
        || parent.contains_pinned_root(bundle)?
    {
        return Err("preview parent must be outside capture and trusted bundle directories".into());
    }
    Ok(())
}

pub(crate) struct NewPreview<'a> {
    parent: &'a Root,
    path: PathBuf,
    file: File,
    original: BY_HANDLE_FILE_INFORMATION,
}
impl<'a> NewPreview<'a> {
    pub(crate) fn create(capture: &Root, bundle: &Root, parent: &'a Root, name: &str) -> R<Self> {
        if !safe_name(name) {
            return Err("preview requires a fresh lowercase ASCII .avi leaf".into());
        }
        // Repeat the actual native ancestry gate immediately before CREATE_NEW.
        // No writer call can accidentally bypass the input-root authority.
        separate_parent(capture, bundle, parent)?;
        let path = parent.path().join(name);
        // All ancestors are already pinned, and CREATE_NEW is atomic no-clobber
        // for the final object, even a pre-existing hardlink/reparse/alias.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        let original = Self::check(&file, &path, 0)?;
        if !parent.same_volume(&original) {
            return Err("preview leaf not on pinned parent volume".into());
        }
        Ok(Self {
            parent,
            path,
            file,
            original,
        })
    }
    fn check(file: &File, path: &std::path::Path, expected: u64) -> R<BY_HANDLE_FILE_INFORMATION> {
        let m = file.metadata()?;
        if !m.is_file()
            || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || m.len() != expected
        {
            return Err("preview ordinary native file/length mismatch".into());
        }
        evidence_input::exact_name(file, path)?;
        let identity = evidence_input::file_info(file)?;
        if identity.nNumberOfLinks != 1
            || (u64::from(identity.nFileSizeHigh) << 32 | u64::from(identity.nFileSizeLow))
                != expected
        {
            return Err("preview leaf hard-link/native length mismatch".into());
        }
        evidence_input::streams(file, Some(expected))?;
        Ok(identity)
    }
    pub(crate) fn file(&mut self) -> &mut File {
        &mut self.file
    }
    pub(crate) fn seal(&self, expected: u64) -> R<BY_HANDLE_FILE_INFORMATION> {
        // Borrowing the parent keeps all native ancestor pins alive.
        if self.path.parent() != Some(self.parent.path()) {
            return Err("preview lost exact pinned parent".into());
        }
        let current = Self::check(&self.file, &self.path, expected)?;
        if current.dwVolumeSerialNumber != self.original.dwVolumeSerialNumber
            || current.nFileIndexHigh != self.original.nFileIndexHigh
            || current.nFileIndexLow != self.original.nFileIndexLow
        {
            return Err("preview native file identity changed".into());
        }
        Ok(current)
    }
}
