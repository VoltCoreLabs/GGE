//! Checked PE32+ application header and native fixed file version metadata. No file runs,
//! no signature or product trust is inferred from strings and no filename classifies edition.
use super::{FileIdentity, MAX_HASH_BYTES, NativeError, PinnedFile, extended, win};
use crate::release_manifest::{self, ManifestError, ManifestObservation, ResourceRegion};
use gge_core::compatibility::GameBuild;
use std::io::{Read, Seek, SeekFrom};

pub struct PeMetadata {
    pub identity: FileIdentity,
    pub build: GameBuild,
    pub original_filename: Option<String>,
    pub product_name: Option<String>,
    pub file_description: Option<String>,
}
const MAX_PE_OFFSET: u64 = 1024 * 1024;
const MAX_RESOURCE_BYTES: u32 = 64 * 1024 * 1024;
const MAX_TRANSLATIONS: usize = 16;
const MAX_VERSION_STRING_UNITS: usize = 256;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, NativeError> {
    Ok(u16::from_le_bytes(
        bytes
            .get(offset..offset + 2)
            .ok_or(NativeError::MalformedPe)?
            .try_into()
            .map_err(|_| NativeError::MalformedPe)?,
    ))
}
fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, NativeError> {
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or(NativeError::MalformedPe)?
            .try_into()
            .map_err(|_| NativeError::MalformedPe)?,
    ))
}
fn seek_read(file: &mut PinnedFile<'_>, offset: u64, bytes: &mut [u8]) -> Result<(), NativeError> {
    offset
        .checked_add(bytes.len() as u64)
        .filter(|end| *end <= file.len())
        .ok_or(NativeError::MalformedPe)?;
    file.file
        .file
        .seek(SeekFrom::Start(offset))
        .and_then(|_| file.file.file.read_exact(bytes))
        .map_err(|error| match NativeError::from_io(&error) {
            NativeError::Locked => NativeError::Locked,
            _ => NativeError::MalformedPe,
        })
}
struct PeHeader {
    resource: ResourceRegion,
    strict_resource: bool,
    raw_end: u64,
    certificate_table: Option<(u32, u32)>,
}
fn pe_header(file: &mut PinnedFile<'_>) -> Result<PeHeader, NativeError> {
    let mut dos = [0u8; 64];
    seek_read(file, 0, &mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(NativeError::MalformedPe);
    }
    let nt_offset = u64::from(u32_at(&dos, 0x3c)?);
    if !(64..=MAX_PE_OFFSET).contains(&nt_offset) {
        return Err(NativeError::MalformedPe);
    }
    let mut nt = [0u8; 24];
    seek_read(file, nt_offset, &mut nt)?;
    if &nt[..4] != b"PE\0\0" || u16_at(&nt, 4)? != 0x8664 {
        return Err(NativeError::MalformedPe);
    }
    let sections = u16_at(&nt, 6)? as usize;
    let optional_len = u16_at(&nt, 20)? as usize;
    let characteristics = u16_at(&nt, 22)?;
    if !(1..=96).contains(&sections)
        || !(136..=4096).contains(&optional_len)
        || characteristics & 0x0002 == 0
        || characteristics & 0x2000 != 0
    {
        return Err(NativeError::MalformedPe);
    }
    let optional_offset = nt_offset + nt.len() as u64;
    let mut optional = vec![0u8; optional_len];
    seek_read(file, optional_offset, &mut optional)?;
    if u16_at(&optional, 0)? != 0x020b || u32_at(&optional, 108)? < 3 {
        return Err(NativeError::MalformedPe);
    }
    // PE32+ data directory index 2 is resources. Require physically backed, nonempty
    // resource data well within a declared section (not an unmapped RVA or overflow).
    let resource_rva = u32_at(&optional, 112 + 16)?;
    let resource_size = u32_at(&optional, 112 + 20)?;
    if resource_rva == 0 || resource_size == 0 || resource_size > MAX_RESOURCE_BYTES {
        return Err(NativeError::MalformedPe);
    }
    let section_offset = optional_offset + optional_len as u64;
    let mut table = vec![0u8; sections * 40];
    seek_read(file, section_offset, &mut table)?;
    let header_size = u64::from(u32_at(&optional, 60)?);
    if section_offset + table.len() as u64 > header_size || header_size > file.len() {
        return Err(NativeError::MalformedPe);
    }
    let certificate_table = if u32_at(&optional, 108)? >= 5 && optional_len >= 152 {
        Some((u32_at(&optional, 144)?, u32_at(&optional, 148)?))
    } else {
        None
    };
    let mut resource = None;
    let mut raw_end = header_size;
    for (index, section) in table.as_chunks::<40>().0.iter().enumerate() {
        let virtual_address = u32_at(section, 12)?;
        let raw_len = u32_at(section, 16)?;
        let raw_offset = u32_at(section, 20)?;
        if raw_len != 0
            && (u64::from(raw_offset) < header_size
                || u64::from(raw_offset) + u64::from(raw_len) > file.len())
        {
            return Err(NativeError::MalformedPe);
        }
        raw_end = raw_end.max(u64::from(raw_offset) + u64::from(raw_len));
        if let Some(delta) = resource_rva.checked_sub(virtual_address).filter(|delta| {
            delta
                .checked_add(resource_size)
                .is_some_and(|end| end <= raw_len)
        }) {
            if resource.is_some() {
                return Err(NativeError::MalformedPe);
            }
            resource = Some((
                index,
                ResourceRegion {
                    file_offset: u64::from(raw_offset) + u64::from(delta),
                    rva: resource_rva,
                    len: resource_size,
                },
                delta
                    .checked_add(resource_size)
                    .is_some_and(|end| end <= u32_at(section, 8).expect("fixed section header")),
            ));
        }
    }
    let (selected, resource, mut strict_resource) = resource.ok_or(NativeError::MalformedPe)?;
    // These stronger region ambiguity checks are for the narrow release
    // consumer manifest path only; the established general game PE observer
    // retains its prior header/version admission.
    let resource_end = resource.file_offset + u64::from(resource.len);
    let virtual_end = u64::from(resource.rva) + u64::from(resource.len);
    for (index, section) in table.as_chunks::<40>().0.iter().enumerate() {
        if index == selected {
            continue;
        }
        let va = u64::from(u32_at(section, 12)?);
        let raw_len = u64::from(u32_at(section, 16)?);
        let raw = u64::from(u32_at(section, 20)?);
        let virtual_len = u64::from(u32_at(section, 8)?).max(raw_len);
        if (raw_len != 0 && raw < resource_end && resource.file_offset < raw + raw_len)
            || (virtual_len != 0 && va < virtual_end && u64::from(resource.rva) < va + virtual_len)
        {
            strict_resource = false;
        }
    }
    Ok(PeHeader {
        resource,
        strict_resource,
        raw_end,
        certificate_table,
    })
}

/// The selected file's security directory is a physical file offset, never an
/// RVA. An unsigned image (zero/zero) is still only an unsigned observation;
/// for a present table accept exactly one physically framed WIN_CERTIFICATE
/// record, then leave DER/signature/chain interpretation to WinVerifyTrust.
/// Its selected/secondary signature count is not evidence that an ambiguous
/// physical certificate table contained only one record.
fn certificate_framing(
    file: &mut PinnedFile<'_>,
    header: &PeHeader,
) -> Result<bool, ManifestError> {
    let (offset, size) = header
        .certificate_table
        .ok_or(ManifestError::MalformedCertificate)?;
    if (offset, size) == (0, 0) {
        return Ok(false);
    }
    let cursor = u64::from(offset);
    let end = cursor
        .checked_add(u64::from(size))
        .filter(|end| *end <= file.len())
        .ok_or(ManifestError::MalformedCertificate)?;
    if !cursor.is_multiple_of(8) || cursor < header.raw_end || size < 8 || !size.is_multiple_of(8) {
        return Err(ManifestError::MalformedCertificate);
    }
    let mut bytes = [0; 8];
    seek_read(file, cursor, &mut bytes).map_err(|_| ManifestError::Unreadable)?;
    let len = u64::from(u32_at(&bytes, 0).map_err(|_| ManifestError::MalformedCertificate)?);
    if len <= 8 || u16_at(&bytes, 4).ok() != Some(0x0200) || u16_at(&bytes, 6).ok() != Some(2) {
        return Err(ManifestError::MalformedCertificate);
    }
    let next = cursor
        .checked_add(len.next_multiple_of(8))
        .filter(|next| *next <= end)
        .ok_or(ManifestError::MalformedCertificate)?;
    if next != end {
        // Multiple complete records or any trailing undeclared bytes are
        // outside this consumer scope. No native signature observation is
        // made, and no inferred record count or signer is reported.
        return Err(ManifestError::AmbiguousCertificateTable);
    }
    let padding = (next - cursor - len) as usize;
    if padding != 0 {
        let mut pad = [0; 7];
        seek_read(file, cursor + len, &mut pad[..padding])
            .map_err(|_| ManifestError::Unreadable)?;
        if pad[..padding].iter().any(|b| *b != 0) {
            return Err(ManifestError::MalformedCertificate);
        }
    }
    Ok(true)
}
/// Exact embedded application manifest from the held raw selected image. No
/// LoadLibrary, MUI lookup, SDK tool, external manifest or executable launch.
pub(super) fn inspect_release_manifest(
    file: &mut PinnedFile<'_>,
) -> Result<(ManifestObservation, bool), ManifestError> {
    file.verify_package_streams()
        .map_err(|_| ManifestError::Unreadable)?;
    let header = pe_header(file).map_err(|e| match e {
        NativeError::MalformedPe => ManifestError::MalformedResource,
        NativeError::Limit => ManifestError::SizeLimit,
        _ => ManifestError::Unreadable,
    })?;
    if !header.strict_resource {
        return Err(ManifestError::MalformedResource);
    }
    let embedded_certificate_table_present = certificate_framing(file, &header)?;
    let len = file.len();
    let observed = release_manifest::observe(&mut file.file.file, header.resource, len)?;
    file.verify_package_streams()
        .map_err(|_| ManifestError::Unreadable)?;
    Ok((observed, embedded_certificate_table_present))
}
fn text(raw: &[u8]) -> Result<String, NativeError> {
    if raw.len() < 2 || !raw.len().is_multiple_of(2) || raw.len() / 2 > MAX_VERSION_STRING_UNITS + 1
    {
        return Err(NativeError::MalformedPe);
    }
    let values: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    let value = values.strip_suffix(&[0]).ok_or(NativeError::MalformedPe)?;
    let value = String::from_utf16(value).map_err(|_| NativeError::MalformedPe)?;
    if value.is_empty() || value.chars().any(|c| c.is_control()) {
        return Err(NativeError::MalformedPe);
    }
    Ok(value)
}
fn translations(block: &win::VersionBlock) -> Result<Vec<(u16, u16)>, NativeError> {
    let Some(raw) = block.query("\\VarFileInfo\\Translation", 1)? else {
        return Ok(Vec::new());
    };
    if raw.is_empty() || !raw.len().is_multiple_of(4) || raw.len() / 4 > MAX_TRANSLATIONS {
        return Err(NativeError::MalformedPe);
    }
    let mut translations = Vec::new();
    for p in raw.as_chunks::<4>().0 {
        let pair = (u16_at(p, 0)?, u16_at(p, 2)?);
        if translations.contains(&pair) {
            return Err(NativeError::MalformedPe);
        }
        translations.push(pair);
    }
    Ok(translations)
}
/// A disputed/missing localized value is unavailable; never choose an arbitrary language
/// as product identity. File and product names remain untrusted textual observations.
fn string_field(
    block: &win::VersionBlock,
    languages: &[(u16, u16)],
    name: &str,
) -> Result<Option<String>, NativeError> {
    let mut seen: Option<String> = None;
    for &(language, codepage) in languages {
        let path = format!("\\StringFileInfo\\{language:04x}{codepage:04x}\\{name}");
        let Some(raw) = block.query(&path, 2)? else {
            return Ok(None);
        };
        let value = text(raw)?;
        if seen.as_ref().is_some_and(|old| *old != value) {
            return Ok(None);
        }
        seen = Some(value);
    }
    Ok(seen)
}
pub(super) fn inspect(file: &mut PinnedFile<'_>) -> Result<PeMetadata, NativeError> {
    if file.len() > MAX_HASH_BYTES {
        return Err(NativeError::Limit);
    }
    file.verify_stable()?;
    pe_header(file)?;
    // Exact pinned regular file and ancestors/no delete share. Neutral fixed version data
    // is queried; associated MUI files may supply localized, untrusted strings. Recheck
    // the selected binary's handle/path before and after, without treating strings as identity.
    let block = win::VersionBlock::read(&extended(&file.file.path)?)?;
    file.verify_stable()?;
    let fixed = block.query("\\", 1)?.ok_or(NativeError::MalformedPe)?;
    if fixed.len() != 52
        || u32_at(fixed, 0)? != 0xfeef04bd
        || u32_at(fixed, 4)? != 0x00010000
        || u32_at(fixed, 36)? != 1
    {
        return Err(NativeError::MalformedPe);
    }
    let ms = u32_at(fixed, 8)?;
    let ls = u32_at(fixed, 12)?;
    let build = GameBuild([(ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16]);
    if build.0 == [0; 4] {
        return Err(NativeError::MalformedPe);
    }
    let languages = translations(&block)?;
    let metadata = PeMetadata {
        identity: file.identity(),
        build,
        original_filename: string_field(&block, &languages, "OriginalFilename")?,
        product_name: string_field(&block, &languages, "ProductName")?,
        file_description: string_field(&block, &languages, "FileDescription")?,
    };
    file.verify_stable()?;
    Ok(metadata)
}
