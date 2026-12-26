//! Closed AVI 1.0 / MPNG packet container. No image encoder, media source or audio.
//! The caller supplies already verified original PNG bytes in capture tick order.
use std::io::{Read, Write};

pub(crate) type R<T> = Result<T, Box<dyn std::error::Error>>;
const RATE: u32 = 30;
const MAX_FRAMES: usize = 1800;
const MAX_PACKET: usize = 512 * 1024;
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const HEADER_LIST_BYTES: u32 = 192;
const STREAM_LIST_BYTES: u32 = 116;
const PREFIX_BYTES: u64 = 224; // RIFF + hdrl LIST + movi LIST header + movi type
const KEY_FRAME: u32 = 0x10;
const HAS_INDEX: u32 = 0x10;

#[derive(Debug)]
pub(crate) struct Plan {
    extent: [u32; 2],
    lengths: Vec<u32>,
    offsets: Vec<u32>,
    max_packet: u32,
    movie_bytes: u32,
    file_bytes: u64,
}
impl Plan {
    /// Production passes only the exact existing 256x144, 1800-frame capture.
    /// Smaller dimensions/counts are used solely for codec-format unit tests.
    pub(crate) fn new(extent: [u32; 2], lengths: &[usize]) -> R<Self> {
        if extent.into_iter().any(|v| v == 0 || v > 4096)
            || lengths.is_empty()
            || lengths.len() > MAX_FRAMES
            || lengths.iter().any(|&v| v == 0 || v > MAX_PACKET)
        {
            return Err("preview extent/frame/PNG packet bound".into());
        }
        let lengths: Vec<_> = lengths.iter().map(|&v| v as u32).collect();
        let mut movie_bytes = 4u64; // relative to the 'movi' FOURCC, not LIST header
        let mut offsets = Vec::with_capacity(lengths.len());
        for &len in &lengths {
            offsets.push(u32::try_from(movie_bytes)?);
            movie_bytes = movie_bytes
                .checked_add(8 + u64::from(len) + u64::from(len & 1))
                .ok_or("preview movi length overflow")?;
        }
        let index_bytes = 16u64
            .checked_mul(lengths.len() as u64)
            .ok_or("preview index overflow")?;
        let file_bytes = (PREFIX_BYTES - 4)
            .checked_add(movie_bytes)
            .and_then(|v| v.checked_add(8 + index_bytes))
            .ok_or("preview AVI length overflow")?;
        if file_bytes > MAX_FILE || file_bytes - 8 > u64::from(u32::MAX) {
            return Err("preview exceeds 1 GiB closed AVI 1.0 limit".into());
        }
        Ok(Self {
            extent,
            max_packet: *lengths.iter().max().unwrap(),
            lengths,
            offsets,
            movie_bytes: u32::try_from(movie_bytes)?,
            file_bytes,
        })
    }
    pub(crate) fn file_bytes(&self) -> u64 {
        self.file_bytes
    }
    fn count(&self) -> u32 {
        self.lengths.len() as u32
    }
    fn rgb_bytes(&self) -> u32 {
        self.extent[0] * self.extent[1] * 4
    }
    fn maximum_bytes_per_second(&self) -> u32 {
        (8 + self.max_packet + (self.max_packet & 1)) * RATE
    }
}
fn u32s(w: &mut impl Write, words: &[u32]) -> R<()> {
    for &v in words {
        w.write_all(&v.to_le_bytes())?;
    }
    Ok(())
}
fn chunk(w: &mut impl Write, id: &[u8; 4], bytes: u32) -> R<()> {
    w.write_all(id)?;
    u32s(w, &[bytes])
}
fn list(w: &mut impl Write, bytes: u32, kind: &[u8; 4]) -> R<()> {
    chunk(w, b"LIST", bytes)?;
    w.write_all(kind)?;
    Ok(())
}
/// One immutable complete PNG per video sample (MPNG), all intra/keyframes.
/// Microsoft AVI RIFF layout: https://learn.microsoft.com/windows/win32/directshow/avi-riff-file-reference
pub(crate) fn write(
    w: &mut impl Write,
    plan: &Plan,
    mut packet: impl FnMut(usize) -> R<Vec<u8>>,
) -> R<()> {
    chunk(w, b"RIFF", u32::try_from(plan.file_bytes - 8)?)?;
    w.write_all(b"AVI ")?;
    list(w, HEADER_LIST_BYTES, b"hdrl")?;
    chunk(w, b"avih", 56)?;
    u32s(
        w,
        &[
            (1_000_000 + RATE / 2) / RATE,
            plan.maximum_bytes_per_second(),
            0,
            HAS_INDEX,
            plan.count(),
            0,
            1,
            plan.max_packet,
            plan.extent[0],
            plan.extent[1],
            0,
            0,
            0,
            0,
        ],
    )?;
    list(w, STREAM_LIST_BYTES, b"strl")?;
    chunk(w, b"strh", 56)?;
    w.write_all(b"vidsMPNG")?;
    // flags; priority/language; initial frames; scale/rate; start; exact sample count;
    // max packet; default quality; variable packet size.
    u32s(
        w,
        &[
            0,
            0,
            0,
            1,
            RATE,
            0,
            plan.count(),
            plan.max_packet,
            u32::MAX,
            0,
        ],
    )?;
    for v in [0u16, 0, plan.extent[0] as u16, plan.extent[1] as u16] {
        w.write_all(&v.to_le_bytes())?;
    }
    chunk(w, b"strf", 40)?;
    u32s(w, &[40, plan.extent[0], plan.extent[1]])?;
    w.write_all(&1u16.to_le_bytes())?;
    w.write_all(&32u16.to_le_bytes())?;
    w.write_all(b"MPNG")?;
    u32s(w, &[plan.rgb_bytes(), 0, 0, 0, 0])?;

    list(w, plan.movie_bytes, b"movi")?;
    for (tick, &len) in plan.lengths.iter().enumerate() {
        let bytes = packet(tick)?;
        if bytes.len() != len as usize {
            return Err("verified PNG packet length changed before AVI write".into());
        }
        chunk(w, b"00dc", len)?;
        w.write_all(&bytes)?;
        if len & 1 != 0 {
            w.write_all(&[0])?;
        }
    }
    chunk(w, b"idx1", 16 * plan.count())?;
    for (&offset, &len) in plan.offsets.iter().zip(&plan.lengths) {
        w.write_all(b"00dc")?;
        u32s(w, &[KEY_FRAME, offset, len])?;
    }
    Ok(())
}

fn read_exact<const N: usize>(r: &mut impl Read) -> R<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn word(r: &mut impl Read) -> R<u32> {
    Ok(u32::from_le_bytes(read_exact(r)?))
}
fn tag(r: &mut impl Read, id: &[u8; 4]) -> R<()> {
    if &read_exact::<4>(r)? != id {
        return Err("unexpected AVI FOURCC/order".into());
    }
    Ok(())
}
fn length(r: &mut impl Read, id: &[u8; 4], bytes: u32) -> R<()> {
    tag(r, id)?;
    if word(r)? != bytes {
        return Err("invalid AVI chunk extent".into());
    }
    Ok(())
}
fn get<const N: usize>(bytes: &[u8; N], byte_offset: usize) -> u32 {
    u32::from_le_bytes(bytes[byte_offset..byte_offset + 4].try_into().unwrap())
}
/// Strict independent reader of this closed one-stream AVI subset. Parses actual
/// declared chunk sizes/fields and scans each actual packet, then checks the
/// index against the observed offsets. Does not compare a re-encoded header
/// or merely trust the writer's index. Caller decodes/verifies each PNG.
pub(crate) fn readback(
    r: &mut impl Read,
    plan: &Plan,
    mut verify_packet: impl FnMut(usize, &[u8]) -> R<()>,
) -> R<()> {
    tag(r, b"RIFF")?;
    let riff_len = u64::from(word(r)?);
    if riff_len + 8 != plan.file_bytes || riff_len + 8 > MAX_FILE {
        return Err("AVI RIFF size mismatch/bound".into());
    }
    tag(r, b"AVI ")?;
    length(r, b"LIST", 192)?;
    tag(r, b"hdrl")?;
    length(r, b"avih", 56)?;
    let main = read_exact::<56>(r)?;
    let count = get(&main, 16);
    let extent = [get(&main, 32), get(&main, 36)];
    if get(&main, 0) != 33_333
        || get(&main, 4) != plan.maximum_bytes_per_second()
        || get(&main, 8) != 0
        || get(&main, 12) != 0x10
        || count as usize != plan.lengths.len()
        || get(&main, 20) != 0
        || get(&main, 24) != 1
        || get(&main, 28) != plan.max_packet
        || extent != plan.extent
        || main[40..] != [0; 16]
    {
        return Err("AVI main header scope/timing/count mismatch".into());
    }
    length(r, b"LIST", 116)?;
    tag(r, b"strl")?;
    length(r, b"strh", 56)?;
    let stream = read_exact::<56>(r)?;
    let (scale, rate, samples) = (get(&stream, 20), get(&stream, 24), get(&stream, 32));
    let rect = [
        u16::from_le_bytes(stream[48..50].try_into().unwrap()),
        u16::from_le_bytes(stream[50..52].try_into().unwrap()),
        u16::from_le_bytes(stream[52..54].try_into().unwrap()),
        u16::from_le_bytes(stream[54..56].try_into().unwrap()),
    ];
    // The stream rational is authoritative, not the rounded microseconds field.
    if &stream[..8] != b"vidsMPNG"
        || stream[8..20] != [0; 12]
        || scale != 1
        || rate != 30
        || get(&stream, 28) != 0
        || samples != count
        || get(&stream, 36) != plan.max_packet
        || get(&stream, 40) != u32::MAX
        || get(&stream, 44) != 0
        || rect != [0, 0, extent[0] as u16, extent[1] as u16]
    {
        return Err("AVI video stream/rational timing mismatch".into());
    }
    length(r, b"strf", 40)?;
    let format = read_exact::<40>(r)?;
    if get(&format, 0) != 40
        || [get(&format, 4), get(&format, 8)] != extent
        || format[12..16] != [1, 0, 32, 0]
        || &format[16..20] != b"MPNG"
        || get(&format, 20) != extent[0] * extent[1] * 4
        || format[24..] != [0; 16]
    {
        return Err("AVI PNG format mismatch".into());
    }

    tag(r, b"LIST")?;
    let declared_movie = u64::from(word(r)?);
    tag(r, b"movi")?;
    let mut movie_consumed = 4u64;
    let mut scanned = Vec::with_capacity(count as usize);
    for (tick, &original_len) in plan.lengths.iter().enumerate() {
        tag(r, b"00dc")?;
        let len = word(r)?;
        if len != original_len || len == 0 || len as usize > MAX_PACKET {
            return Err("AVI PNG packet length/order mismatch".into());
        }
        let next = movie_consumed
            .checked_add(8 + u64::from(len) + u64::from(len & 1))
            .ok_or("AVI packet overflow")?;
        if next > declared_movie {
            return Err("AVI packet crosses declared movi bound".into());
        }
        let mut packet = vec![0; len as usize];
        r.read_exact(&mut packet)?;
        verify_packet(tick, &packet)?;
        if len & 1 != 0 && read_exact::<1>(r)? != [0] {
            return Err("AVI nonzero RIFF padding".into());
        }
        scanned.push((u32::try_from(movie_consumed)?, len));
        movie_consumed = next;
    }
    if movie_consumed != declared_movie || declared_movie != u64::from(plan.movie_bytes) {
        return Err("AVI movi extent/count mismatch".into());
    }
    length(
        r,
        b"idx1",
        count.checked_mul(16).ok_or("AVI index overflow")?,
    )?;
    for (offset, len) in scanned {
        tag(r, b"00dc")?;
        if word(r)? != 0x10 || word(r)? != offset || word(r)? != len {
            return Err("AVI index not an exact ordered key-frame map".into());
        }
    }
    if 220 + movie_consumed + 8 + u64::from(count) * 16 != riff_len + 8 {
        return Err("AVI exact container length mismatch".into());
    }
    let mut extra = [0; 1];
    if r.read(&mut extra)? != 0 {
        return Err("trailing AVI bytes/streams".into());
    }
    Ok(())
}
