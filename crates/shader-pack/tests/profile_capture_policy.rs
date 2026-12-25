#[path = "profile_lab_support/capture_codec.rs"]
mod capture_codec;
#[path = "visual_evidence_support/codec.rs"]
#[allow(
    dead_code,
    reason = "exact original diagnostic raw/BMP encoder reused by profile snapshot codec"
)]
mod codec;
fn raw(p: &[[f32; 4]]) -> Vec<u8> {
    p.iter()
        .flatten()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .collect()
}
#[test]
fn raw_profile_comparison_decodes_only_provided_pixels_and_closed_names() {
    // In-memory format-only synthetic pixels, never a native capture or actual
    // profile output. The real caller provides four actual immutable readbacks.
    let a = raw(&[[-0., f32::from_bits(1), 0., -0.], [1., 2., 3., 0.5]]);
    let b = raw(&[[-0., f32::from_bits(1), 0., -0.], [0.5, 2., 3., 0.5]]);
    let c = raw(&[[-0., f32::from_bits(1), 0., -0.], [1., 1.5, 3., 0.5]]);
    let d = raw(&[[-0., f32::from_bits(1), 0., -0.], [1., 2., 2.5, 0.5]]);
    let all = capture_codec::encode(&a, [&b, &c, &d, &d], [2, 1]).unwrap();
    assert_eq!(all.len(), 10);
    for (i, (name, expected)) in ["original", "natural", "performance", "balanced", "quality"]
        .into_iter()
        .zip([&a, &b, &c, &d, &d])
        .enumerate()
    {
        assert_eq!(all[i * 2].0, format!("{name}.rgba32f"));
        assert_eq!(&all[i * 2].1, expected);
        assert_eq!(all[i * 2 + 1].0, format!("{name}.bmp"));
        let bmp = &all[i * 2 + 1].1;
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(bmp.len(), 130);
        assert_eq!(&bmp[122..126], &[0, 0, 0, 0]);
        assert_eq!(bmp[129], 128);
    }
    let mut bad = b.clone();
    bad[12..16].copy_from_slice(&0f32.to_le_bytes()); // signed-zero alpha mismatch
    assert!(capture_codec::encode(&a, [&bad, &c, &d, &d], [2, 1]).is_err());
    let mut bad = b.clone();
    bad[16..20].copy_from_slice(&f32::NAN.to_bits().to_le_bytes());
    assert!(capture_codec::encode(&a, [&bad, &c, &d, &d], [2, 1]).is_err());
    assert!(capture_codec::encode(&a, [&a, &c, &d, &d], [2, 1]).is_err());
    assert!(capture_codec::encode(&[0; 32], [&b, &c, &d, &d], [2, 1]).is_err());
    assert!(capture_codec::encode(&a, [&b[..16], &c, &d, &d], [2, 1]).is_err());
    assert!(capture_codec::encode(&a, [&b, &c, &d, &d], [4096, 4096]).is_err());
}
