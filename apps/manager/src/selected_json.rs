//! Bounded, read-only exact selected JSON. Only the typed local consumers
//! choose their fixed input envelope; no file path is retained or exported.
use gge_installer::native::NativeRoot;
use std::{io::Read, path::Path};

pub(crate) enum Kind {
    OwnedLab,
    OwnedMemory,
    Preset,
}
pub(crate) fn read_selected(path: &Path, kind: Kind) -> Result<Vec<u8>, ()> {
    let max = match kind {
        Kind::OwnedLab => gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES + 2,
        Kind::OwnedMemory => gge_ipc::diagnostics::MAX_VIDEO_MEMORY_REPORT_BYTES + 2,
        Kind::Preset => gge_presets::MAX_DOCUMENT_BYTES,
    };
    if !path.is_absolute() || path.extension().and_then(|s| s.to_str()) != Some("json") {
        return Err(());
    }
    let root = NativeRoot::open(path.parent().ok_or(())?).map_err(|_| ())?;
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(())?;
    // The NativeRoot gate also rejects reserved names, aliases, path
    // ambiguity and ADS. Keep the preset's bounded basename explicit.
    if matches!(kind, Kind::Preset)
        && (name.contains(['/', '\\', ':', '\0'])
            || !(1..=255).contains(&name.encode_utf16().count()))
    {
        return Err(());
    }
    let mut file = root.open_file(name).map_err(|_| ())?.ok_or(())?;
    if file.is_empty() || file.len() > max as u64 {
        return Err(());
    }
    file.verify_no_named_streams().map_err(|_| ())?;
    let mut data = Vec::new();
    data.try_reserve_exact(file.len() as usize)
        .map_err(|_| ())?;
    (&mut file)
        .take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| ())?;
    if data.len() > max || data.len() as u64 != file.len() {
        return Err(());
    }
    file.verify_no_named_streams().map_err(|_| ())?;
    Ok(data)
}
