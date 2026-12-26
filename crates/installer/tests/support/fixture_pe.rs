/// Test-only physical temp root. GitHub Windows TEMP may use a DOS short alias; production
/// deliberately forbids that spelling, so tests create fixtures beneath its observed canonical
/// long path rather than relaxing the adapter. Never canonicalize caller paths in production.
pub(crate) fn fixture_tempdir() -> tempfile::TempDir {
    let physical = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let path = physical
        .to_str()
        .unwrap()
        .strip_prefix(r"\\?\")
        .unwrap_or(physical.to_str().unwrap());
    tempfile::tempdir_in(path).unwrap()
}

fn u16_set(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}
fn u32_set(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn u64_set(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}
fn padded(bytes: &mut Vec<u8>) {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}
fn utf16(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}
fn version_node(key: &str, ty: u16, value_len: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut node = vec![0u8; 6];
    node.extend(utf16(key));
    padded(&mut node);
    node.extend(value);
    for child in children {
        padded(&mut node);
        node.extend(child);
    }
    let len = node.len() as u16;
    u16_set(&mut node, 0, len);
    u16_set(&mut node, 2, value_len);
    u16_set(&mut node, 4, ty);
    node
}
fn version_string(key: &str, value: &str) -> Vec<u8> {
    let bytes = utf16(value);
    version_node(key, 1, (bytes.len() / 2) as u16, &bytes, &[])
}
pub(crate) fn fixture_pe(original_filename: &str, product_name: &str, build: [u16; 4]) -> Vec<u8> {
    let ms = u32::from(build[0]) << 16 | u32::from(build[1]);
    let ls = u32::from(build[2]) << 16 | u32::from(build[3]);
    let fixed: Vec<u8> = [
        0xfeef04bd, 0x00010000, ms, ls, ms, ls, 0x3f, 0, 0x40004, 1, 0, 0, 0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let table = version_node(
        "040904b0",
        1,
        0,
        &[],
        &[
            version_string("OriginalFilename", original_filename),
            version_string("ProductName", product_name),
            version_string("FileDescription", "GGE P03.1 data-only fixture"),
        ],
    );
    let strings = version_node("StringFileInfo", 1, 0, &[], &[table]);
    let translation = version_node("Translation", 0, 4, &[0x09, 0x04, 0xb0, 0x04], &[]);
    let vars = version_node("VarFileInfo", 1, 0, &[], &[translation]);
    let version = version_node("VS_VERSION_INFO", 0, 52, &fixed, &[strings, vars]);
    // IMAGE_RESOURCE_DIRECTORY: RT_VERSION → id 1 → language 0x0409 → data entry.
    let mut resource = vec![0u8; 88];
    u16_set(&mut resource, 14, 1);
    u32_set(&mut resource, 16, 16);
    u32_set(&mut resource, 20, 0x80000018);
    u16_set(&mut resource, 24 + 14, 1);
    u32_set(&mut resource, 40, 1);
    u32_set(&mut resource, 44, 0x80000030);
    u16_set(&mut resource, 48 + 14, 1);
    u32_set(&mut resource, 64, 0x0409);
    u32_set(&mut resource, 68, 72);
    u32_set(&mut resource, 72, 0x1000 + 88);
    u32_set(&mut resource, 76, version.len() as u32);
    u32_set(&mut resource, 80, 1200);
    resource.extend(version);
    let virtual_len = resource.len() as u32;
    resource.resize(resource.len().next_multiple_of(512), 0);
    let raw_len = resource.len() as u32;
    let mut pe = vec![0u8; 0x200];
    pe[..2].copy_from_slice(b"MZ");
    u32_set(&mut pe, 0x3c, 0x80);
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    u16_set(&mut pe, 0x84, 0x8664);
    u16_set(&mut pe, 0x86, 1);
    u16_set(&mut pe, 0x94, 0xf0);
    u16_set(&mut pe, 0x96, 0x0022);
    let opt = 0x98;
    u16_set(&mut pe, opt, 0x020b);
    u32_set(&mut pe, opt + 8, raw_len); // initialized data, no code, zero entrypoint
    u64_set(&mut pe, opt + 24, 0x0000000140000000);
    u32_set(&mut pe, opt + 32, 0x1000);
    u32_set(&mut pe, opt + 36, 0x200);
    u16_set(&mut pe, opt + 40, 6);
    u16_set(&mut pe, opt + 48, 6);
    u32_set(
        &mut pe,
        opt + 56,
        (0x1000 + virtual_len).next_multiple_of(0x1000),
    );
    u32_set(&mut pe, opt + 60, 0x200);
    u16_set(&mut pe, opt + 68, 3);
    u64_set(&mut pe, opt + 72, 0x100000);
    u64_set(&mut pe, opt + 80, 0x1000);
    u64_set(&mut pe, opt + 88, 0x100000);
    u64_set(&mut pe, opt + 96, 0x1000);
    u32_set(&mut pe, opt + 108, 16);
    u32_set(&mut pe, opt + 128, 0x1000);
    u32_set(&mut pe, opt + 132, virtual_len);
    let section = opt + 0xf0;
    pe[section..section + 5].copy_from_slice(b".rsrc");
    u32_set(&mut pe, section + 8, virtual_len);
    u32_set(&mut pe, section + 12, 0x1000);
    u32_set(&mut pe, section + 16, raw_len);
    u32_set(&mut pe, section + 20, 0x200);
    u32_set(&mut pe, section + 36, 0x40000040);
    pe.extend(resource);
    pe
}
