//! Explicit Windows read-only exact native capture directory and trusted bundle.
//! Refuse aliases/reparse/hard links/extra streams; no write/delete operations.
use super::policy::{self, Bundle, FRAMES, PNG_LIMIT, RAW_BYTES, REPORT_LIMIT, Report};
use crate::evidence_input::{R, Root};
use gge_shader_pack::{Layout, verify_cloud_temporal_bundle};
#[cfg(test)]
use std::{fs, path::PathBuf};
use std::{fs::File, io::Cursor, path::Path};
const MANIFEST_LIMIT: usize = 128 * 1024;
const PROGRAM_LIMIT: usize = 16 * 1024 * 1024;
/// Inspect exact captured PNG chunk set, then bounded real decoder checks CRC
/// and exact RGBA8 data. No alternate animation, trailing bytes, ICC or text
/// decompression accepted from this fixed exporter.
pub(crate) fn decode_png(bytes: &[u8], tick: u64) -> R<Vec<u8>> {
    if bytes.len() < 8 || bytes.len() > PNG_LIMIT || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("capture PNG signature/bound".into());
    }
    let (mut offset, mut header, mut srgb, mut text, mut data, mut ended) =
        (8usize, 0usize, 0usize, 0usize, 0usize, false);
    while offset < bytes.len() {
        let h = bytes.get(offset..offset + 8).ok_or("truncated PNG chunk")?;
        let len = u32::from_be_bytes(h[..4].try_into().unwrap()) as usize;
        let end = offset
            .checked_add(12)
            .and_then(|v| v.checked_add(len))
            .ok_or("PNG chunk overflow")?;
        if end > bytes.len() || ended {
            return Err("truncated/trailing PNG chunk".into());
        }
        match &h[4..8] {
            b"IHDR" if offset == 8 && len == 13 => header += 1,
            b"sRGB" if header == 1 && data == 0 && len == 1 => srgb += 1,
            b"tEXt" if header == 1 && data == 0 && len <= 512 => text += 1,
            b"IDAT" if header == 1 && srgb == 1 && text == 1 && len > 0 => data += 1,
            b"IEND"
                if len == 0
                    && header == 1
                    && srgb == 1
                    && text == 1
                    && data > 0
                    && end == bytes.len() =>
            {
                ended = true
            }
            _ => return Err("unexpected captured PNG chunk type/ordering".into()),
        }
        if header > 1 || srgb > 1 || text > 1 || data > 1024 {
            return Err("PNG chunk count bound".into());
        }
        offset = end;
    }
    if !ended {
        return Err("capture PNG missing IEND".into());
    }
    let decoder =
        png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: 1024 * 1024 });
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    if (info.width, info.height)
        != (
            crate::cloud_scene::CAPTURE_EXTENT[0],
            crate::cloud_scene::CAPTURE_EXTENT[1],
        )
        || info.bit_depth != png::BitDepth::Eight
        || info.color_type != png::ColorType::Rgba
        || info.interlaced
        || info.srgb != Some(png::SrgbRenderingIntent::RelativeColorimetric)
        || info.animation_control.is_some()
        || info.icc_profile.is_some()
        || info.uncompressed_latin1_text.len() != 1
    {
        return Err("capture PNG format/metadata mismatch".into());
    }
    let txt = &info.uncompressed_latin1_text[0];
    if txt.keyword != "Source"
        || txt.text
            != format!(
                "GGE owned cloud; native linear RGBA32F readback; tick={tick}/{}; top-left; Reinhard then IEC sRGB; straight alpha",
                crate::cloud_scene::TIMEBASE
            )
    {
        return Err("capture PNG source tick/metadata mismatch".into());
    }
    let size = policy::PIXELS * 4;
    if reader.output_buffer_size() != Some(size) {
        return Err("unexpected PNG decoded size".into());
    }
    let mut out = vec![0; size];
    let actual = reader.next_frame(&mut out)?;
    if actual.buffer_size() != size {
        return Err("incomplete PNG decoded image".into());
    }
    reader.finish()?;
    Ok(out)
}
pub(crate) fn run(capture: &Path, bundle: &Path) -> R<Report> {
    let cap = Root::open(capture)?;
    let trusted = Root::open(bundle)?;
    Ok(verify_pinned(&cap, &trusted, |_, _| Ok(()))?.report)
}

// Exact checked summary retained so the separate preview exporter can keep
// the same pinned input directories and recheck them after its readback.
pub(crate) struct Verified<'a> {
    pub(crate) report: Report,
    capture: &'a Root,
    summaries: [(&'static str, Vec<u8>, usize); 5],
    _bundle_files: [File; 3],
}
impl Verified<'_> {
    pub(crate) fn recheck(&self) -> R<()> {
        self.capture.inventory(&policy::names())?;
        for (name, old, limit) in &self.summaries {
            if self.capture.read(name, *limit)? != *old {
                return Err("capture summary changed during verification".into());
            }
        }
        Ok(())
    }
}
/// Same strict read-only verifier, retaining the pinned caller root and
/// original summary. The optional observer sees a PNG only after that
/// frame's raw and decoded pixels pass every existing guard. It must not
/// publish output before the full sequence and summary recheck succeed.
pub(crate) fn verify_pinned<'a>(
    cap: &'a Root,
    trusted: &Root,
    mut observe: impl FnMut(usize, &[u8]) -> R<()>,
) -> R<Verified<'a>> {
    if cap.path() == trusted.path() || cap.same_directory(trusted)? {
        return Err("capture and verified shader bundle must be distinct".into());
    }
    let specs = Layout::CloudTemporalLab.specs();
    let bundle_names = vec![
        "manifest.json".into(),
        specs[0].file.into(),
        specs[1].file.into(),
    ];
    trusted.inventory(&bundle_names)?;
    // Retain original exact read-only handles while existing checked bundle
    // verifier loads actual DXBC/manifest. Compare all bytes independently.
    let (manifest_handle, manifest_bytes) = trusted.file("manifest.json", MANIFEST_LIMIT)?;
    let (march_handle, march_bytes) = trusted.file(specs[0].file, PROGRAM_LIMIT)?;
    let (resolve_handle, resolve_bytes) = trusted.file(specs[1].file, PROGRAM_LIMIT)?;
    let pack = verify_cloud_temporal_bundle(trusted.path())?;
    if pack.manifest.as_ref() != manifest_bytes
        || pack.march.as_ref() != march_bytes
        || pack.resolve.as_ref() != resolve_bytes
    {
        return Err("trusted bundle bytes changed while verifying".into());
    }
    let expected = policy::names();
    cap.inventory(&expected)?;
    let complete = cap.read("complete.txt", 4096)?;
    let metadata = cap.read("capture.csv", 16384)?;
    let frames = cap.read("frames.csv", REPORT_LIMIT)?;
    let queries = cap.read("gpu-queries.csv", REPORT_LIMIT)?;
    let recorded_manifest = cap.read("manifest.json", MANIFEST_LIMIT)?;
    if recorded_manifest.as_slice() != pack.manifest.as_ref() {
        return Err("capture manifest differs from exact independently checked bundle".into());
    }
    let report = policy::parse_reports(
        &metadata,
        &frames,
        &queries,
        &complete,
        &Bundle {
            manifest: &pack.manifest,
            march: &pack.march,
            resolve: &pack.resolve,
        },
    )?;
    for (tick, row) in report.frames.iter().enumerate() {
        let raw = cap.read(&format!("frame-{tick:04}.rgba32f"), RAW_BYTES)?;
        let png = cap.read(&format!("frame-{tick:04}.png"), PNG_LIMIT)?;
        let decoded =
            decode_png(&png, tick as u64).map_err(|e| format!("frame {tick} PNG: {e}"))?;
        policy::verify_pixels_for(report.info.kind, row, &raw, &png, &decoded)
            .map_err(|e| format!("frame {tick} pixels: {e}"))?;
        observe(tick, &png)?;
    }
    // Final inventory and all summary bytes rechecked; input is explicitly
    // trusted private offline capture, not a transaction against same-user
    // concurrent rewriting of already closed per-frame file handles.
    let verified = Verified {
        report,
        capture: cap,
        summaries: [
            ("complete.txt", complete, 4096),
            ("capture.csv", metadata, 16384),
            ("frames.csv", frames, REPORT_LIMIT),
            ("gpu-queries.csv", queries, REPORT_LIMIT),
            ("manifest.json", recorded_manifest, MANIFEST_LIMIT),
        ],
        _bundle_files: [manifest_handle, march_handle, resolve_handle],
    };
    verified.recheck()?;
    if verified.report.frames.len() != FRAMES {
        return Err("incomplete final capture verification".into());
    }
    Ok(verified)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn physical(path: &Path) -> R<PathBuf> {
        let p = path.canonicalize()?;
        let s = p.to_str().ok_or("test temp path Unicode")?;
        Ok(PathBuf::from(
            s.strip_prefix(r"\\?\")
                .ok_or("test fixture must be local DOS")?,
        ))
    }
    #[test]
    fn actual_windows_read_only_root_hardlinks_and_named_streams_refused() {
        // All writes here are private test data creation, never a capture nor a
        // verifier write. No native image or evidence is claimed.
        let temp = tempfile::tempdir().unwrap();
        let path = physical(temp.path()).unwrap();
        fs::write(
            path.join("ordinary"),
            b"private native read-only parser fixture",
        )
        .unwrap();
        fs::write(path.join("linked"), b"hardlink refusal fixture").unwrap();
        fs::hard_link(path.join("linked"), path.join("alias")).unwrap();
        fs::write(path.join("named"), b"ordinary default bytes").unwrap();
        fs::write(
            path.join("named:extra"),
            b"untrusted stream must not be read",
        )
        .unwrap();
        let root = Root::open(&path).unwrap();
        let names = ["ordinary", "linked", "alias", "named"].map(str::to_owned);
        root.inventory(&names).unwrap();
        assert_eq!(
            root.read("ordinary", 128).unwrap(),
            b"private native read-only parser fixture"
        );
        assert!(root.read("ordinary", 2).is_err());
        assert!(root.read("linked", 128).is_err());
        assert!(root.read("alias", 128).is_err());
        assert!(root.read("named", 128).is_err());
        assert!(root.read("named:extra", 128).is_err());
        assert!(root.read("..", 128).is_err());
        assert!(root.inventory(&names[..3]).is_err());
        drop(root);
        assert_eq!(
            fs::read(path.join("ordinary")).unwrap(),
            b"private native read-only parser fixture"
        );
        assert_eq!(
            fs::read(path.join("named:extra")).unwrap(),
            b"untrusted stream must not be read"
        );
    }
    #[test]
    fn actual_png_codec_rejects_bad_metadata_and_trailing_or_corrupted_bytes() {
        // Synthetic format-test pixels only, explicitly not an actual capture.
        fn png(tick: u64) -> Vec<u8> {
            let mut out = Vec::new();
            {
                let [w, h] = crate::cloud_scene::CAPTURE_EXTENT;
                let mut e = png::Encoder::new(&mut out, w, h);
                e.set_color(png::ColorType::Rgba);
                e.set_depth(png::BitDepth::Eight);
                e.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
                e.add_text_chunk("Source".into(),format!("GGE owned cloud; native linear RGBA32F readback; tick={tick}/{}; top-left; Reinhard then IEC sRGB; straight alpha",crate::cloud_scene::TIMEBASE)).unwrap();
                let mut w = e.write_header().unwrap();
                w.write_image_data(&[13, 22, 44, 128].repeat(policy::PIXELS))
                    .unwrap();
                w.finish().unwrap();
            }
            out
        }
        let bytes = png(5);
        assert_eq!(
            decode_png(&bytes, 5).unwrap(),
            [13, 22, 44, 128].repeat(policy::PIXELS)
        );
        assert!(decode_png(&bytes, 6).is_err());
        let mut bad = bytes.clone();
        bad.push(0);
        assert!(decode_png(&bad, 5).is_err());
        let mut bad = bytes.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(decode_png(&bad, 5).is_err());
        assert!(decode_png(&bytes[..bytes.len() - 1], 5).is_err());
    }
}
