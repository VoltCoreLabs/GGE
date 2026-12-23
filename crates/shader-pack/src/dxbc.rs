//! Bounded structural inspection, not a bytecode interpreter. D3D11 validates the program.
fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

pub(crate) fn check(bytes: &[u8], expected_version: u32) -> Result<(), &'static str> {
    if bytes.get(..4) != Some(b"DXBC")
        || word(bytes, 20) != Some(1)
        || word(bytes, 24).and_then(|n| usize::try_from(n).ok()) != Some(bytes.len())
    {
        return Err("invalid or truncated DXBC header");
    }
    let n = word(bytes, 28).ok_or("missing chunk count")? as usize;
    if !(1..=64).contains(&n) {
        return Err("unexpected chunk count");
    }
    let table_end = 32 + 4 * n;
    if table_end > bytes.len() {
        return Err("truncated chunk table");
    }
    let mut ranges = Vec::with_capacity(n);
    let mut have_program = false;
    for i in 0..n {
        let start = word(bytes, 32 + 4 * i).ok_or("missing chunk offset")? as usize;
        if start < table_end || !start.is_multiple_of(4) {
            return Err("invalid chunk offset");
        }
        let header_end = start
            .checked_add(8)
            .filter(|&v| v <= bytes.len())
            .ok_or("truncated chunk header")?;
        let size = word(bytes, start + 4).ok_or("missing chunk size")? as usize;
        let end = header_end
            .checked_add(size)
            .filter(|&v| v <= bytes.len())
            .ok_or("truncated chunk data")?;
        ranges.push((start, end));
        let name = &bytes[start..start + 4];
        if name == b"DXIL" {
            return Err("DXIL is not valid for this bundle");
        }
        if name == b"SHDR" || name == b"SHEX" {
            let code = &bytes[header_end..end];
            if have_program
                || code.len() <= 8
                || !code.len().is_multiple_of(4)
                || word(code, 0) != Some(expected_version)
                || word(code, 4).map(|w| w as usize) != Some(code.len() / 4)
            {
                return Err("unexpected program stage, model or length");
            }
            have_program = true;
        }
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|p| p[0].1 > p[1].0) {
        return Err("overlapping chunks");
    }
    if !have_program {
        return Err("missing SM5 program");
    }
    Ok(())
}
