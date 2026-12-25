//! Private hosted observer: exact native file identity/link count, no writers.
//! ABI matches Windows SDK BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO and
//! FILE_STREAM_INFO (GetFileInformationByHandle[Ex]); no extra package dependency.
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::c_void,
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};

#[repr(C)]
#[derive(Default)]
struct ByHandleInfo {
    attributes: u32,
    times: [u32; 6],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[repr(C)]
#[derive(Default)]
struct FileIdInfo {
    volume: u64,
    id: [u8; 16],
}
#[repr(C, align(8))]
struct StreamBuffer([u8; 4096]);
const _: () = {
    assert!(std::mem::size_of::<ByHandleInfo>() == 52);
    assert!(std::mem::size_of::<FileIdInfo>() == 24);
};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut ByHandleInfo) -> i32;
    fn GetFileInformationByHandleEx(
        file: *mut c_void,
        class: i32,
        info: *mut c_void,
        size: u32,
    ) -> i32;
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct FileObservation {
    pub relative: String,
    pub native_id: String,
    pub links: u32,
    pub sha256: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Native {
    id: String,
    links: u32,
    len: u64,
}
fn native(file: &File) -> Result<Native, &'static str> {
    let mut basic = ByHandleInfo::default();
    let mut id = FileIdInfo::default();
    // SAFETY: held ordinary file handle, writable exact SDK-layout structures
    // of their statically asserted sizes; these calls do not change the file.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut basic) } == 0
        || unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                18, // FileIdInfo
                (&mut id as *mut FileIdInfo).cast(),
                std::mem::size_of::<FileIdInfo>() as u32,
            )
        } == 0
        || basic.attributes & (0x10 | 0x400) != 0 // directory or reparse
        || id.id == [0; 16]
        || basic.links == 0
    {
        return Err("unavailable ordinary file identity");
    }
    let len = (u64::from(basic.size_high) << 32) | u64::from(basic.size_low);
    if len == 0 || len > 256 * 1024 {
        return Err("fixture record size refused");
    }
    let mut label = format!("{:016x}:", id.volume);
    for b in id.id {
        write!(label, "{b:02x}").map_err(|_| "identity formatting failed")?;
    }
    Ok(Native {
        id: label,
        links: basic.links,
        len,
    })
}
fn no_named_streams(file: &File, len: u64) -> Result<(), &'static str> {
    let mut buffer = StreamBuffer([0; 4096]);
    // SAFETY: held file and aligned writable bounded native FILE_STREAM_INFO
    // buffer. Successful exact sole default stream is required; any overflow,
    // error, alternate stream, malformed offsets or size discrepancy refuses.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            7, // FileStreamInfo
            buffer.0.as_mut_ptr().cast(),
            buffer.0.len() as u32,
        )
    } == 0
    {
        return Err("fixture stream information unavailable");
    }
    let b = &buffer.0;
    let next = u32::from_le_bytes(b[0..4].try_into().unwrap());
    let name_bytes = u32::from_le_bytes(b[4..8].try_into().unwrap());
    let size = i64::from_le_bytes(b[8..16].try_into().unwrap());
    let expected: Vec<u8> = "::$DATA"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    if next != 0
        || name_bytes as usize != expected.len()
        || b[24..24 + expected.len()] != expected
        || u64::try_from(size).ok() != Some(len)
    {
        return Err("fixture has unexpected named streams");
    }
    Ok(())
}
fn pin(path: &Path, relative: String) -> Result<(File, FileObservation, Native), &'static str> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ only: no write/delete while held
        .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
        .open(path)
        .map_err(|_| "fixture file pin refused")?;
    let before = native(&file)?;
    no_named_streams(&file, before.len)?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(before.len + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "fixture file read refused")?;
    if bytes.len() as u64 != before.len || native(&file)? != before {
        return Err("fixture bytes/identity changed");
    }
    let mut sha256 = String::with_capacity(64);
    for b in Sha256::digest(&bytes) {
        write!(sha256, "{b:02x}").map_err(|_| "fixture digest formatting failed")?;
    }
    let observation = FileObservation {
        relative,
        native_id: before.id.clone(),
        links: before.links,
        sha256,
    };
    Ok((file, observation, before))
}
fn exact_names(root: &Path, expected: &[String]) -> Result<(), &'static str> {
    let mut names = fs::read_dir(root)
        .map_err(|_| "fixture namespace refused")?
        .take(expected.len() + 1)
        .map(|entry| {
            entry
                .map_err(|_| "fixture namespace refused")?
                .file_name()
                .into_string()
                .map_err(|_| "fixture name refused")
        })
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    if names != expected {
        return Err("fixture namespace differs from exact stage/final layout");
    }
    Ok(())
}
/// The Store caller retains private directory pins. This helper retains each
/// exact file handle through full pair verification, never creates or deletes.
pub(crate) fn observe_files(
    app: &Path,
    revision: u16,
) -> Result<Vec<FileObservation>, &'static str> {
    if revision == 0 || revision > super::MAX_FIXTURE_REVISION {
        return Err("fixture revision refused");
    }
    const HISTORY: &str = "gge-preset-history-v1";
    const OWNER: &str = "gge-preset-owner-v1";
    const OWNER_STAGE: &str = "gge-preset-owner-stage-001.gge";
    let top = vec![HISTORY.into(), OWNER_STAGE.into(), OWNER.into()];
    let mut history = vec!["owner".into()];
    for prefix in ["rev", "stage"] {
        for seq in 1..=revision {
            history.push(format!("{prefix}-{seq:03}.gge"));
        }
    }
    exact_names(app, &top)?;
    exact_names(&app.join(HISTORY), &history)?;
    let mut names = vec![OWNER.into(), OWNER_STAGE.into()];
    names.extend(history.iter().map(|name| format!("{HISTORY}/{name}")));
    let held = names
        .into_iter()
        .map(|relative| pin(&app.join(&relative), relative))
        .collect::<Result<Vec<_>, _>>()?;
    let file = |name: &str| {
        held.iter()
            .find(|(_, info, _)| info.relative == name)
            .map(|(_, info, _)| info)
            .ok_or("missing exact fixture file")
    };
    let mut ids = BTreeSet::new();
    let marker = file(&format!("{HISTORY}/owner"))?;
    if marker.links != 1 || !ids.insert(marker.native_id.as_str()) {
        return Err("fixture marker must have exactly one native link");
    }
    let mut pair = |final_name: &str, stage_name: &str| -> Result<(), &'static str> {
        let final_file = file(final_name)?;
        let stage_file = file(stage_name)?;
        if final_file.links != 2
            || stage_file.links != 2
            || final_file.native_id != stage_file.native_id
            || final_file.sha256 != stage_file.sha256
            || !ids.insert(final_file.native_id.as_str())
        {
            return Err("fixture stage/final must be one distinct exact two-link backing");
        }
        Ok(())
    };
    pair(OWNER, OWNER_STAGE)?;
    for seq in 1..=revision {
        pair(
            &format!("{HISTORY}/rev-{seq:03}.gge"),
            &format!("{HISTORY}/stage-{seq:03}.gge"),
        )?;
    }
    // Reobserve exact directory names and native metadata/streams while all
    // file pins are held. No arbitrary foreign subtree is traversed.
    exact_names(app, &top)?;
    exact_names(&app.join(HISTORY), &history)?;
    for (file, _, before) in &held {
        if native(file)? != *before {
            return Err("fixture native identity changed during observation");
        }
        no_named_streams(file, before.len)?;
    }
    Ok(held.into_iter().map(|(_, info, _)| info).collect())
}
