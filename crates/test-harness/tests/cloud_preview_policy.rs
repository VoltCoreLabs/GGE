//! Portable AVI container format tests only. No native capture is generated.
#[path = "../examples/cloud_capture_preview_support/avi.rs"]
mod avi;
#[path = "cloud_preview_support/packets.rs"]
mod fixture;
use fixture::PACKETS;
use std::io::Cursor;

fn format_fixture() -> (Vec<u8>, avi::Plan) {
    let plan = avi::Plan::new([2, 2], &PACKETS.map(<[u8]>::len)).unwrap();
    let mut output = Vec::new();
    avi::write(&mut output, &plan, |tick| Ok(PACKETS[tick].to_vec())).unwrap();
    assert_eq!(output.len() as u64, plan.file_bytes());
    (output, plan)
}
fn verify(bytes: &[u8], plan: &avi::Plan) -> avi::R<()> {
    let mut count = 0;
    avi::readback(&mut Cursor::new(bytes), plan, |tick, packet| {
        if tick != count || packet != PACKETS[tick] {
            return Err("synthetic original PNG packet differs".into());
        }
        count += 1;
        Ok(())
    })?;
    if count != PACKETS.len() {
        return Err("synthetic packet count".into());
    }
    Ok(())
}
#[test]
fn exact_lossless_png_packet_order_riff_lengths_and_index_readback() {
    let (bytes, plan) = format_fixture();
    verify(&bytes, &plan).unwrap();
    // Independently calculated RIFF and index locations for this tiny actual
    // three-packet format sample. At least one packet needs a physical pad.
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8,
        bytes.len()
    );
    assert_eq!(&bytes[212..216], b"LIST");
    assert_eq!(&bytes[220..224], b"movi");
    assert!(PACKETS.iter().any(|p| p.len() % 2 == 1));
    let idx = 224
        + PACKETS
            .iter()
            .map(|p| 8 + p.len() + (p.len() & 1))
            .sum::<usize>();
    assert_eq!(&bytes[idx..idx + 4], b"idx1");
    assert_eq!(
        u32::from_le_bytes(bytes[idx + 4..idx + 8].try_into().unwrap()),
        48
    );
    assert_eq!(
        u32::from_le_bytes(bytes[idx + 16..idx + 20].try_into().unwrap()),
        4
    );
}
#[test]
fn refuses_malformed_riff_stream_timing_index_order_and_payloads() {
    let (bytes, plan) = format_fixture();
    let idx = 224
        + PACKETS
            .iter()
            .map(|p| 8 + p.len() + (p.len() & 1))
            .sum::<usize>();
    let odd = PACKETS.iter().position(|p| p.len() & 1 != 0).unwrap();
    let pad = 224
        + PACKETS[..odd]
            .iter()
            .map(|p| 8 + p.len() + (p.len() & 1))
            .sum::<usize>()
        + 8
        + PACKETS[odd].len();
    for offset in [
        0,
        4,
        8,
        12,
        16,
        20,
        24,
        28, // RIFF/hdrl/avih
        32,
        36,
        44,
        48,
        56,
        64,
        68,
        72, // timebase/max/rate/count/stream/extent/reserved
        88,
        92,
        96,
        100,
        104, // strl/strh extent/type
        108,
        112,
        120,
        124,
        128,
        132,
        136,
        140,
        144,
        148,
        152, // stream type, codec, scale, rate, count etc.
        160,
        164,
        168,
        172,
        176,
        180,
        184,
        188,
        192, // strf and exact compressed bit format
        212,
        216,
        220,
        224,
        228,
        232, // movi and first packet tag/len/content
        pad,
        idx,
        idx + 4,
        idx + 8,
        idx + 12,
        idx + 16,
        idx + 20,
        idx + 32,
    ] {
        let mut bad = bytes.clone();
        bad[offset] ^= 0x80;
        assert!(
            verify(&bad, &plan).is_err(),
            "accepted mutated byte {offset}"
        );
    }
    let mut reordered = bytes.clone();
    let first = reordered[idx + 8..idx + 24].to_vec();
    let last = reordered[idx + 40..idx + 56].to_vec();
    reordered[idx + 8..idx + 24].copy_from_slice(&last);
    reordered[idx + 40..idx + 56].copy_from_slice(&first);
    assert!(verify(&reordered, &plan).is_err());
    for end in [0, 12, 223, 232, pad, idx, bytes.len() - 1] {
        assert!(
            verify(&bytes[..end], &plan).is_err(),
            "accepted truncated {end}"
        );
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(verify(&extra, &plan).is_err());
    // Writer also refuses changed packet lengths and an upstream source error.
    assert!(avi::write(&mut Vec::new(), &plan, |_| Ok(vec![0])).is_err());
    assert!(
        avi::write(&mut Vec::new(), &plan, |_| Err(
            "fixture source unavailable".into()
        ))
        .is_err()
    );
}
#[test]
fn exact_production_duration_and_bounded_riff_plan_without_capture_generation() {
    // Only tiny synthetic format samples are multiplexed here. The exact
    // production dimensions/maximum packet cap are tested by arithmetic only.
    let lengths = [512 * 1024usize; 1800];
    let worst = avi::Plan::new([256, 144], &lengths).unwrap();
    assert_eq!(worst.file_bytes(), 224 + 1800 * (8 + 512 * 1024 + 16) + 8);
    assert!(worst.file_bytes() < 1024 * 1024 * 1024);
    for lengths in [
        vec![],
        vec![0],
        vec![512 * 1024 + 1],
        vec![usize::MAX],
        vec![1; 1801],
    ] {
        assert!(avi::Plan::new([256, 144], &lengths).is_err());
    }
    assert!(avi::Plan::new([0, 144], &[1]).is_err());
    assert!(avi::Plan::new([4097, 144], &[1]).is_err());
    let lengths: Vec<_> = (0..1800).map(|i| PACKETS[i % 3].len()).collect();
    let plan = avi::Plan::new([2, 2], &lengths).unwrap();
    let mut buf = Vec::new();
    avi::write(&mut buf, &plan, |tick| Ok(PACKETS[tick % 3].to_vec())).unwrap();
    let mut seen = 0;
    avi::readback(&mut Cursor::new(&buf), &plan, |tick, bytes| {
        assert_eq!(tick, seen);
        assert_eq!(bytes, PACKETS[tick % 3]);
        seen += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, 1800);
    // Actual declared stream rational, rather than rounded avih microseconds.
    let scale = u32::from_le_bytes(buf[128..132].try_into().unwrap());
    let rate = u32::from_le_bytes(buf[132..136].try_into().unwrap());
    let frames = u32::from_le_bytes(buf[140..144].try_into().unwrap());
    assert_eq!((scale, rate, frames), (1, 30, 1800));
    assert_eq!(frames * scale / rate, 60);
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../examples/evidence_input/mod.rs"]
#[allow(
    dead_code,
    reason = "reuse exact directory/file pinning for test-only output leaf"
)]
mod evidence_input;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../examples/cloud_capture_preview_support/output.rs"]
mod output;
#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn actual_windows_preview_new_leaf_no_overwrite_hardlink_named_stream_or_path_escape() {
    use std::{
        fs,
        io::{Seek, SeekFrom},
        path::PathBuf,
    };
    let temp = tempfile::tempdir().unwrap();
    let canonical = temp.path().canonicalize().unwrap();
    let path = PathBuf::from(canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
    fs::write(path.join("existing.avi"), b"keep existing").unwrap();
    fs::hard_link(path.join("existing.avi"), path.join("link.avi")).unwrap();
    fs::write(path.join("named.avi"), b"keep default").unwrap();
    fs::write(path.join("named.avi:extra"), b"keep named").unwrap();
    fs::create_dir(path.join("dir.avi")).unwrap();
    fs::create_dir(path.join("capture")).unwrap();
    fs::create_dir(path.join("capture").join("nested")).unwrap();
    fs::create_dir(path.join("bundle")).unwrap();
    let root = evidence_input::Root::open(&path).unwrap();
    let capture = evidence_input::Root::open(&path.join("capture")).unwrap();
    let nested = evidence_input::Root::open(&path.join("capture").join("nested")).unwrap();
    let bundle = evidence_input::Root::open(&path.join("bundle")).unwrap();
    // Distinct live native handles to the same actual directory, and physical
    // ancestor comparison independent of the lexical starts_with shortcut.
    let same_capture = evidence_input::Root::open(&path.join("capture")).unwrap();
    assert!(capture.same_directory(&same_capture).unwrap());
    assert!(!capture.same_directory(&bundle).unwrap());
    assert!(same_capture.contains_pinned_root(&capture).unwrap());
    assert!(nested.contains_pinned_root(&same_capture).unwrap());
    assert!(!root.contains_pinned_root(&capture).unwrap());
    assert!(!bundle.contains_pinned_root(&capture).unwrap());
    assert!(output::separate_parent(&capture, &bundle, &root).is_ok());
    assert!(output::separate_parent(&capture, &same_capture, &root).is_err());
    for parent in [&same_capture, &nested, &bundle] {
        assert!(output::separate_parent(&capture, &bundle, parent).is_err());
        assert!(
            output::NewPreview::create(&capture, &bundle, parent, "must-not-create.avi").is_err()
        );
        assert!(!parent.path().join("must-not-create.avi").exists());
    }
    for bad in [
        "../other.avi",
        "sub/file.avi",
        r"sub\file.avi",
        "name.avi:stream",
        "CON.avi",
        "con.avi",
        "lpt1.avi",
        ".avi",
        "odd.avi.",
        "C:\\escape.avi",
        "existing.avi",
        "link.avi",
        "named.avi",
        "dir.avi",
    ] {
        assert!(
            output::NewPreview::create(&capture, &bundle, &root, bad).is_err(),
            "accepted {bad}"
        );
    }
    let (expected, plan) = format_fixture();
    let mut leaf =
        output::NewPreview::create(&capture, &bundle, &root, "private-format-test.avi").unwrap();
    avi::write(leaf.file(), &plan, |tick| Ok(PACKETS[tick].to_vec())).unwrap();
    leaf.file().sync_all().unwrap();
    leaf.seal(plan.file_bytes()).unwrap();
    leaf.file().seek(SeekFrom::Start(0)).unwrap();
    avi::readback(leaf.file(), &plan, |tick, packet| {
        assert_eq!(packet, PACKETS[tick]);
        let decoder =
            png::Decoder::new_with_limits(Cursor::new(packet), png::Limits { bytes: 1024 * 1024 });
        let mut reader = decoder.read_info()?;
        assert_eq!((reader.info().width, reader.info().height), (2, 2));
        assert_eq!(reader.info().color_type, png::ColorType::Rgba);
        assert_eq!(reader.info().bit_depth, png::BitDepth::Eight);
        assert_eq!(reader.output_buffer_size(), Some(16));
        let mut decoded = [0; 16];
        assert_eq!(reader.next_frame(&mut decoded)?.buffer_size(), 16);
        reader.finish()?;
        assert_eq!(decoded, fixture::RGBA[tick]);
        Ok(())
    })
    .unwrap();
    leaf.seal(plan.file_bytes()).unwrap();
    drop(leaf);
    assert!(
        output::NewPreview::create(&capture, &bundle, &root, "private-format-test.avi").is_err()
    );
    drop((capture, same_capture, nested, bundle, root));
    assert_eq!(
        fs::read(path.join("private-format-test.avi")).unwrap(),
        expected
    );
    assert_eq!(
        fs::read(path.join("existing.avi")).unwrap(),
        b"keep existing"
    );
    assert_eq!(fs::read(path.join("link.avi")).unwrap(), b"keep existing");
    assert_eq!(fs::read(path.join("named.avi")).unwrap(), b"keep default");
    assert_eq!(
        fs::read(path.join("named.avi:extra")).unwrap(),
        b"keep named"
    );
}
