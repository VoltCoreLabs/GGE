//! Bounded, read-only consumer PE manifest projection. No target load, SDK,
//! DTD/entity resolver, filesystem path lookup or release/signing authority.
use roxmltree::{Document, Node, ParsingOptions};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom},
    ops::Range,
};

const MAX_MANIFEST_BYTES: u32 = 64 * 1024;
const MAX_DIRECTORY_ENTRIES: u16 = 256;
const DIRECTORY_FLAG: u32 = 0x8000_0000;
const ASM1: &str = "urn:schemas-microsoft-com:asm.v1";
const ASM3: &str = "urn:schemas-microsoft-com:asm.v3";
const COMPAT: &str = "urn:schemas-microsoft-com:compatibility.v1";
const DPI_2005: &str = "http://schemas.microsoft.com/SMI/2005/WindowsSettings";
const DPI_2016: &str = "http://schemas.microsoft.com/SMI/2016/WindowsSettings";
const HEAP_2020: &str = "http://schemas.microsoft.com/SMI/2020/WindowsSettings";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManifestError {
    Missing,
    MalformedResource,
    #[cfg(windows)]
    MalformedCertificate,
    #[cfg(windows)]
    AmbiguousCertificateTable,
    SizeLimit,
    InvalidXml,
    UnsupportedManifest,
    Unreadable,
}
/// Exact embedded numeric RT_MANIFEST #1 evidence. A constructed receipt is
/// never an install/launch token or signature assertion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManifestObservation {
    pub language: u16,
    pub bytes: u32,
    pub sha256: [u8; 32],
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct ResourceRegion {
    pub file_offset: u64,
    pub rva: u32,
    pub len: u32,
}
struct Reader<'a, R> {
    source: &'a mut R,
    region: ResourceRegion,
    occupied: Vec<Range<u32>>,
}
fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("fixed widths"))
}
fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("fixed widths"))
}
impl<R: Read + Seek> Reader<'_, R> {
    fn span(&self, offset: u32, len: u32) -> Result<Range<u32>, ManifestError> {
        let end = offset
            .checked_add(len)
            .filter(|end| *end <= self.region.len)
            .ok_or(ManifestError::MalformedResource)?;
        if !offset.is_multiple_of(4) || len == 0 {
            return Err(ManifestError::MalformedResource);
        }
        Ok(offset..end)
    }
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> Result<(), ManifestError> {
        self.span(
            offset,
            u32::try_from(buf.len()).map_err(|_| ManifestError::SizeLimit)?,
        )?;
        let absolute = self
            .region
            .file_offset
            .checked_add(u64::from(offset))
            .ok_or(ManifestError::MalformedResource)?;
        self.source
            .seek(SeekFrom::Start(absolute))
            .and_then(|_| self.source.read_exact(buf))
            .map_err(|_| ManifestError::Unreadable)
    }
    fn claim(&mut self, offset: u32, len: u32) -> Result<(), ManifestError> {
        let span = self.span(offset, len)?;
        if self
            .occupied
            .iter()
            .any(|other| span.start < other.end && other.start < span.end)
        {
            return Err(ManifestError::MalformedResource);
        }
        self.occupied.push(span);
        Ok(())
    }
    // Current locked GGE release resources are numeric RC types, numeric IDs,
    // numeric language. Never accept named alternatives or duplicated entries.
    fn directory(
        &mut self,
        offset: u32,
        children_are_dirs: bool,
    ) -> Result<Vec<(u16, u32)>, ManifestError> {
        let mut header = [0; 16];
        self.read(offset, &mut header)?;
        let count = u16_at(&header, 14);
        if u16_at(&header, 12) != 0 || count == 0 || count > MAX_DIRECTORY_ENTRIES {
            return Err(ManifestError::MalformedResource);
        }
        let table_len = u32::from(count) * 8;
        self.claim(offset, 16 + table_len)?;
        let mut table = vec![0; table_len as usize];
        self.read(
            offset
                .checked_add(16)
                .ok_or(ManifestError::MalformedResource)?,
            &mut table,
        )?;
        let mut entries = Vec::with_capacity(count as usize);
        for entry in table.as_chunks::<8>().0 {
            let id =
                u16::try_from(u32_at(entry, 0)).map_err(|_| ManifestError::MalformedResource)?;
            let raw = u32_at(entry, 4);
            let target = raw & !DIRECTORY_FLAG;
            if (raw & DIRECTORY_FLAG != 0) != children_are_dirs
                || entries.last().is_some_and(|(previous, _)| *previous >= id)
                || entries.iter().any(|(_, other)| *other == target)
            {
                return Err(ManifestError::MalformedResource);
            }
            self.span(target, 16)?;
            entries.push((id, target));
        }
        Ok(entries)
    }
}
/// Follow only one exact manifest branch inside the already checked physically
/// backed PE resource data-directory span; no image mapping or arbitrary RVA.
/// Directory/entry/payload overlaps and other root-type aliases into this
/// manifest's claimed ranges refuse. Unrelated resource bodies are not parsed.
pub(crate) fn observe<R: Read + Seek>(
    source: &mut R,
    region: ResourceRegion,
    file_len: u64,
) -> Result<ManifestObservation, ManifestError> {
    if region.rva == 0
        || !region.rva.is_multiple_of(4)
        || !region.file_offset.is_multiple_of(4)
        || region.len == 0
        || region.rva.checked_add(region.len).is_none()
        || region
            .file_offset
            .checked_add(u64::from(region.len))
            .is_none_or(|end| end > file_len)
    {
        return Err(ManifestError::MalformedResource);
    }
    let mut r = Reader {
        source,
        region,
        occupied: Vec::with_capacity(5),
    };
    let types = r.directory(0, true)?;
    let root = types
        .iter()
        .find(|(id, _)| *id == 24)
        .map(|(_, offset)| *offset)
        .ok_or(ManifestError::Missing)?;
    let manifest_ids = r.directory(root, true)?;
    let [(1, language_offset)] = manifest_ids.as_slice() else {
        return Err(ManifestError::MalformedResource);
    };
    let languages = r.directory(*language_offset, false)?;
    let [(language, data_offset)] = languages.as_slice() else {
        return Err(ManifestError::MalformedResource);
    };
    r.claim(*data_offset, 16)?;
    let mut entry = [0; 16];
    r.read(*data_offset, &mut entry)?;
    let offset = u32_at(&entry, 0)
        .checked_sub(region.rva)
        .ok_or(ManifestError::MalformedResource)?;
    let len = u32_at(&entry, 4);
    if len == 0 || len > MAX_MANIFEST_BYTES {
        return Err(ManifestError::SizeLimit);
    }
    // Binary RC resources or explicit UTF-8. Other code pages/manifest
    // encodings are outside this exact supported consumer format.
    if !matches!(u32_at(&entry, 8), 0 | 65001) || u32_at(&entry, 12) != 0 {
        return Err(ManifestError::MalformedResource);
    }
    r.claim(offset, len)?;
    for (id, other) in types {
        if id != 24
            && r.occupied
                .iter()
                .any(|span| other < span.end && span.start < other + 16)
        {
            return Err(ManifestError::MalformedResource);
        }
    }
    let mut payload = vec![0; len as usize];
    r.read(offset, &mut payload)?;
    validate_xml(&payload)?;
    Ok(ManifestObservation {
        language: *language,
        bytes: len,
        sha256: Sha256::digest(&payload).into(),
    })
}

// roxmltree's declaration tokenizer accepts an encoding label without
// transcoding; explicitly admit only XML 1.0 UTF-8 declarations (or none), so
// the consumer's expected encoding cannot conflict with the parsed bytes.
fn declaration(mut text: &str) -> Result<(), ManifestError> {
    if !text.starts_with("<?xml") {
        return Ok(());
    }
    text = text
        .strip_prefix("<?xml")
        .ok_or(ManifestError::InvalidXml)?;
    let (mut attrs, _) = text.split_once("?>").ok_or(ManifestError::InvalidXml)?;
    if attrs.len() > 256 {
        return Err(ManifestError::InvalidXml);
    }
    fn attr<'a>(input: &mut &'a str, name: &str) -> Result<&'a str, ManifestError> {
        let rest = input
            .trim_start_matches(|c: char| c.is_ascii_whitespace())
            .strip_prefix(name)
            .ok_or(ManifestError::InvalidXml)?;
        let rest = rest
            .trim_start_matches(|c: char| c.is_ascii_whitespace())
            .strip_prefix('=')
            .ok_or(ManifestError::InvalidXml)?
            .trim_start_matches(|c: char| c.is_ascii_whitespace());
        let quote = rest
            .chars()
            .next()
            .filter(|ch| matches!(ch, '\'' | '"'))
            .ok_or(ManifestError::InvalidXml)?;
        let (value, after) = rest[1..]
            .split_once(quote)
            .ok_or(ManifestError::InvalidXml)?;
        *input = after;
        Ok(value)
    }
    if attr(&mut attrs, "version")? != "1.0" {
        return Err(ManifestError::UnsupportedManifest);
    }
    if attrs.trim_start().starts_with("encoding")
        && !attr(&mut attrs, "encoding")?.eq_ignore_ascii_case("UTF-8")
    {
        return Err(ManifestError::UnsupportedManifest);
    }
    if attrs.trim_start().starts_with("standalone")
        && !matches!(attr(&mut attrs, "standalone")?, "yes" | "no")
    {
        return Err(ManifestError::UnsupportedManifest);
    }
    if !attrs.trim().is_empty() {
        return Err(ManifestError::InvalidXml);
    }
    Ok(())
}
fn tag(node: Node<'_, '_>, ns: &str, name: &str) -> bool {
    node.has_tag_name((ns, name))
}
fn attrs(node: Node<'_, '_>, expected: &[(&str, &str)]) -> bool {
    node.attributes().len() == expected.len()
        && node.attributes().all(|a| {
            a.namespace().is_none()
                && expected
                    .iter()
                    .any(|(k, v)| a.name() == *k && a.value() == *v)
        })
}
fn elements<'a, 'input>(node: Node<'a, 'input>) -> Result<Vec<Node<'a, 'input>>, ManifestError> {
    if node.children().any(|n| {
        !(n.is_element()
            || n.is_comment()
            || (n.is_text() && n.text().is_some_and(|t| t.chars().all(xml_space))))
    }) {
        return Err(ManifestError::UnsupportedManifest);
    }
    Ok(node.children().filter(Node::is_element).collect())
}
fn only<'a, 'input>(
    node: Node<'a, 'input>,
    ns: &str,
    name: &str,
) -> Result<Node<'a, 'input>, ManifestError> {
    if !attrs(node, &[]) {
        return Err(ManifestError::UnsupportedManifest);
    }
    let children = elements(node)?;
    match children.as_slice() {
        [one] if tag(*one, ns, name) => Ok(*one),
        _ => Err(ManifestError::UnsupportedManifest),
    }
}
fn empty(node: Node<'_, '_>, expected: &[(&str, &str)]) -> Result<(), ManifestError> {
    if attrs(node, expected) && elements(node)?.is_empty() {
        Ok(())
    } else {
        Err(ManifestError::UnsupportedManifest)
    }
}
fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}
fn text_leaf(node: Node<'_, '_>, expected: &str) -> bool {
    let mut children = node.children();
    attrs(node, &[])
        && children.next().is_some_and(|child| {
            child.is_text()
                && child
                    .text()
                    .is_some_and(|t| t.trim_matches(xml_space) == expected)
        })
        && children.next().is_none()
}
/// Closed GPUI 0.3.0-compatible application manifest vocabulary. Privilege
/// chain required exactly once; other known nonsecurity sections may be absent
/// but, if present, must match their known local semantics exactly. No unknown
/// elements/attrs, security decoys, scripts, external references or DTDs.
fn validate_xml(bytes: &[u8]) -> Result<(), ManifestError> {
    if bytes.is_empty() || bytes.len() > MAX_MANIFEST_BYTES as usize {
        return Err(ManifestError::SizeLimit);
    }
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|_| ManifestError::InvalidXml)?;
    declaration(text)?;
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 256,
            entity_resolver: None,
        },
    )
    .map_err(|_| ManifestError::InvalidXml)?;
    if doc.descendants().any(|n| n.is_pi()) {
        return Err(ManifestError::UnsupportedManifest);
    }
    let root = doc.root_element();
    if !tag(root, ASM1, "assembly") || !attrs(root, &[("manifestVersion", "1.0")]) {
        return Err(ManifestError::UnsupportedManifest);
    }
    let (mut trust, mut compatibility, mut settings, mut dependency) = (false, false, false, false);
    for child in elements(root)? {
        if tag(child, ASM3, "trustInfo") && !trust {
            trust = true;
            let security = only(child, ASM3, "security")?;
            let privileges = only(security, ASM3, "requestedPrivileges")?;
            empty(
                only(privileges, ASM3, "requestedExecutionLevel")?,
                &[("level", "asInvoker"), ("uiAccess", "false")],
            )?;
        } else if tag(child, COMPAT, "compatibility") && !compatibility {
            compatibility = true;
            let app = only(child, COMPAT, "application")?;
            empty(
                only(app, COMPAT, "supportedOS")?,
                &[("Id", "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}")],
            )?;
        } else if tag(child, ASM3, "application") && !settings {
            settings = true;
            let win = only(child, ASM3, "windowsSettings")?;
            if !attrs(win, &[]) {
                return Err(ManifestError::UnsupportedManifest);
            }
            let children = elements(win)?;
            let mut seen = [false; 3];
            for setting in children {
                let (i, value) = if tag(setting, DPI_2005, "dpiAware") {
                    (0, "true/pm")
                } else if tag(setting, DPI_2016, "dpiAwareness") {
                    (1, "PerMonitorV2")
                } else if tag(setting, HEAP_2020, "heapType") {
                    (2, "SegmentHeap")
                } else {
                    return Err(ManifestError::UnsupportedManifest);
                };
                if seen[i] || !text_leaf(setting, value) {
                    return Err(ManifestError::UnsupportedManifest);
                }
                seen[i] = true;
            }
            if !seen.into_iter().any(|present| present) {
                return Err(ManifestError::UnsupportedManifest);
            }
        } else if tag(child, ASM1, "dependency") && !dependency {
            dependency = true;
            let dependent = only(child, ASM1, "dependentAssembly")?;
            empty(
                only(dependent, ASM1, "assemblyIdentity")?,
                &[
                    ("type", "win32"),
                    ("name", "Microsoft.Windows.Common-Controls"),
                    ("version", "6.0.0.0"),
                    ("processorArchitecture", "*"),
                    ("publicKeyToken", "6595b64144ccf1df"),
                ],
            )?;
        } else {
            return Err(ManifestError::UnsupportedManifest);
        }
    }
    if !trust {
        return Err(ManifestError::UnsupportedManifest);
    }
    Ok(())
}
#[cfg(test)]
mod tests;
