use super::*;
use std::io::Cursor;
// Minimal same security vocabulary as the pinned GPUI application manifest.
pub(crate) const VALID:&[u8]=br#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo></assembly>"#;
fn put16(b: &mut [u8], i: usize, n: u16) {
    b[i..i + 2].copy_from_slice(&n.to_le_bytes());
}
fn put32(b: &mut [u8], i: usize, n: u32) {
    b[i..i + 4].copy_from_slice(&n.to_le_bytes());
}
fn region(payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 88];
    for (offset, id, target) in [
        (0, 24, DIRECTORY_FLAG | 24),
        (24, 1, DIRECTORY_FLAG | 48),
        (48, 0x409, 72),
    ] {
        put16(&mut b, offset + 14, 1);
        put32(&mut b, offset + 16, id);
        put32(&mut b, offset + 20, target);
    }
    put32(&mut b, 72, 0x1000 + 88);
    put32(&mut b, 76, payload.len() as u32);
    b.extend(payload);
    b
}
fn check(b: &[u8]) -> Result<ManifestObservation, ManifestError> {
    observe(
        &mut Cursor::new(b),
        ResourceRegion {
            file_offset: 0,
            rva: 0x1000,
            len: b.len() as u32,
        },
        b.len() as u64,
    )
}
#[test]
fn exact_resource_and_xml_accept_only_known_semantic_manifest() {
    let manifest = check(&region(VALID)).unwrap();
    assert_eq!(
        (manifest.language, manifest.bytes, manifest.sha256),
        (0x409, VALID.len() as u32, Sha256::digest(VALID).into())
    );
    let mut declaration =
        b"\xef\xbb\xbf<?xml version='1.0' encoding='UTF-8' standalone='yes'?>".to_vec();
    declaration.extend_from_slice(VALID);
    assert!(check(&region(&declaration)).is_ok());
    let valid = std::str::from_utf8(VALID).unwrap();
    // Match the known optional GPUI 0.3.0 nonsecurity sections, namespace
    //-aware rather than depending on resource compiler whitespace/prefixes.
    let full = valid.replace("</assembly>", concat!(
        r#"<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>"#,
        r#"<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness><heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType></windowsSettings></application>"#,
        r#"<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df"/></dependentAssembly></dependency></assembly>"#,
    ));
    assert!(check(&region(full.as_bytes())).is_ok());
    assert!(
        check(&region(
            full.replace("true/pm", "true/pm<![CDATA[other]]>")
                .as_bytes()
        ))
        .is_err()
    );
    for (before, after) in [
        ("asInvoker", "requireAdministrator"),
        ("uiAccess=\"false\"", "uiAccess=\"true\""),
        ("asm.v3", "asm.v1"),
        (
            "<requestedPrivileges>",
            "<autoElevate>true</autoElevate><requestedPrivileges>",
        ),
        (
            "<requestedExecutionLevel",
            "<unknown/><requestedExecutionLevel",
        ),
        (
            "uiAccess=\"false\"",
            "uiAccess=\"false\" uiAccess=\"false\"",
        ),
        (
            "</requestedPrivileges>",
            "<requestedExecutionLevel level=\"asInvoker\" uiAccess=\"false\"/></requestedPrivileges>",
        ),
        (
            "</assembly>",
            "<unknown xmlns=\"urn:schemas-microsoft-com:asm.v3\"/></assembly>",
        ),
        ("manifestVersion=\"1.0\"", "manifestVersion=\"2.0\""),
    ] {
        assert!(valid.contains(before));
        assert!(
            check(&region(valid.replacen(before, after, 1).as_bytes())).is_err(),
            "{after}"
        );
    }
    for declaration in [
        "<!DOCTYPE assembly SYSTEM 'file:///untrusted'>",
        "<?xml version='1.0' encoding='UTF-16'?>",
        "<?xml version='1.1'?>",
    ] {
        let b = format!("{declaration}{valid}");
        assert!(check(&region(b.as_bytes())).is_err());
    }
}
#[test]
fn bounded_numeric_manifest_branch_refuses_cycles_duplicates_offsets_and_oversize() {
    let b = region(VALID);
    for (offset, value) in [
        (16, 25),
        (20, DIRECTORY_FLAG),
        (40, 2),
        (44, DIRECTORY_FLAG | 24),
        (64, 0x80000409),
        (68, DIRECTORY_FLAG | 72),
        (68, 48),
        (72, 0x1000 + 72),
        (72, 0xfffffff0),
        (76, MAX_MANIFEST_BYTES + 1),
        (76, 0),
        (80, 1200),
        (84, 1),
    ] {
        let mut bad = b.clone();
        put32(&mut bad, offset, value);
        assert!(check(&bad).is_err(), "{offset} {value}");
    }
    for offset in [14, 38, 62] {
        let mut bad = b.clone();
        put16(&mut bad, offset, 2);
        assert!(check(&bad).is_err(), "ambiguous entries {offset}");
    }
    assert!(check(&b[..87]).is_err());
}
