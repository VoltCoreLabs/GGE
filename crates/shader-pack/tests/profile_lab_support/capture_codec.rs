//! Encode only immutable actual native profile readbacks provided by the caller.
//! No generation of source pixels, no persistent output, no GPU performance.
use super::codec;
const NAMES: [(&str, &str); 5] = [
    ("original.rgba32f", "original.bmp"),
    ("natural.rgba32f", "natural.bmp"),
    ("performance.rgba32f", "performance.bmp"),
    ("balanced.rgba32f", "balanced.bmp"),
    ("quality.rgba32f", "quality.bmp"),
];
type R<T> = Result<T, String>;
fn pixels(bytes: &[u8], extent: [u32; 2]) -> R<Vec<[f32; 4]>> {
    let count = extent[0]
        .checked_mul(extent[1])
        .ok_or("profile image extent overflow")? as usize;
    if count == 0
        || count > codec::MAX_PIXELS
        || extent.iter().any(|&v| v > 4096)
        || bytes.len() != count * 16
    {
        return Err("profile actual image length/extent mismatch".into());
    }
    Ok(bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|p| {
            std::array::from_fn(|i| {
                f32::from_bits(u32::from_le_bytes(
                    p[i * 4..(i + 1) * 4].try_into().unwrap(),
                ))
            })
        })
        .collect())
}
pub(crate) fn encode(
    original: &[u8],
    output: [&[u8]; 4],
    extent: [u32; 2],
) -> R<Vec<(&'static str, Vec<u8>)>> {
    let source = pixels(original, extent)?;
    if !source.iter().any(|p| p[..3].iter().any(|&v| v > 0.)) {
        return Err("profile original has no positive RGB".into());
    }
    let mut files = Vec::with_capacity(10);
    for (i, raw) in std::iter::once(original).chain(output).enumerate() {
        let p = pixels(raw, extent)?;
        if i != 0
            && (p
                .iter()
                .zip(&source)
                .any(|(a, b)| a[3].to_bits() != b[3].to_bits())
                || !p.iter().zip(&source).any(|(a, b)| a[..3] != b[..3]))
        {
            return Err("profile actual alpha changed or effect result is unchanged".into());
        }
        let (encoded, bmp) = codec::encode_pixels(extent, &p)?;
        if encoded != raw {
            return Err("profile exact preserved native raw bytes mismatch".into());
        }
        files.push((NAMES[i].0, encoded));
        files.push((NAMES[i].1, bmp));
    }
    // Final raw and preview files never require more than the independently
    // declared five-image bound; no persistent writer receives unbounded data.
    if files.iter().map(|(_, b)| b.len()).sum::<usize>() > 5 * (codec::MAX_PIXELS * 20 + 122) {
        return Err("profile images exceed bounded inventory".into());
    }
    Ok(files)
}
