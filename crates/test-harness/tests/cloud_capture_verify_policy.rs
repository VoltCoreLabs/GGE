//! Portable codec/math tests only. These deliberately synthetic report strings
//! and in-memory pixels are not actual captured native evidence.
#[path = "../src/cloud_scene.rs"]
#[allow(
    dead_code,
    reason = "pure capture parser reuses exact owned source scene"
)]
mod cloud_scene;
#[path = "../examples/cloud_capture_verify_support/policy.rs"]
#[allow(
    dead_code,
    reason = "native example uses remaining receipt report fields"
)]
mod policy;
use gge_shader_pack::{cloud::temporal::Quality, sha256_hex};
use policy::*;
use std::fmt::Write;
fn fixture_bundle() -> Bundle<'static> {
    Bundle {
        manifest: b"portable fake metadata fixture, not DXBC",
        march: b"fake march parser fixture",
        resolve: b"fake resolve parser fixture",
    }
}
fn metadata(bundle: &Bundle<'_>) -> Vec<u8> {
    let f = cloud_scene::frame(
        1,
        1,
        0,
        cloud_scene::CAPTURE_EXTENT,
        Quality::Balanced,
        None,
    );
    let s = f.params.cloud;
    let v3 = |a: [f32; 3]| format!("{} {} {}", a[0], a[1], a[2]);
    format!("scope,owned_synthetic_cloud_not_game\ndriver,warp\nadapter,\"portable \"\"fixture\"\" only\"\nvendor_id,0\ndevice_id,0\nsubsys_id,0\nrevision,0\nsoftware_adapter,true\nfeature_level,0xb000\nframe_count,1800\ntimebase_hz,30\nsequence_duration_seconds,60\nwidth,256\nheight,144\nraw_format,RGBA32F_little_endian_top_left\npng_format,RGBA8_sRGB_Reinhard_straight_alpha\nmanifest_sha256,{}\nmarch_sha256,{}\nresolve_sha256,{}\nquality_steps,32\nwall_capture_ms,123\nwall_time_is_not_gpu_FPS,true\npackage_version,{}\nbox_min_m,{}\nbox_max_m,{}\nextinction_per_m,{}\nvariation,{}\nnoise_cells_per_m,{}\nsun_direction,{}\nsun_radiance_linear,{}\nambient_linear,{}\nanisotropy,{}\n\n",sha256_hex(bundle.manifest),sha256_hex(bundle.march),sha256_hex(bundle.resolve),env!("CARGO_PKG_VERSION"),v3(s.box_min),v3(s.box_max),s.extinction_per_meter,s.variation,s.noise_scale,v3(s.sun_direction),v3(s.sun_radiance),v3(s.ambient),s.anisotropy).into_bytes()
}
fn frames() -> (Vec<u8>, u64) {
    let mut out = format!("{FRAME_HEADER}\n");
    let mut prior = None;
    let mut total = 0;
    for tick in 0..FRAMES as u64 {
        let (f, fields, history) = expected_prefix(tick, Quality::Balanced, prior).unwrap();
        prior = Some(f);
        let n = u64::from(history);
        total += n;
        let hash = if tick == 0 {
            "a".repeat(64)
        } else {
            "b".repeat(64)
        };
        writeln!(
            &mut out,
            "{},{n},{n},1,1,2,{hash},{}",
            fields.join(","),
            "c".repeat(64)
        )
        .unwrap();
    }
    (out.into_bytes(), total)
}
fn queries() -> Vec<u8> {
    let mut out = format!("{QUERY_HEADER}\n");
    for pass in ["cloud_march", "cloud_temporal_resolve"] {
        for frame in 1..=FRAMES {
            let suffix = if pass == "cloud_march" {
                match frame {
                    1 => "valid,10,20,1000000000,10,",
                    2 => "discarded_ClockDisjoint,,,,,",
                    3 => "abandoned_native_query_failure,,,,,0x80004005",
                    _ => "native_queries_unavailable,,,,,0x80004005",
                }
            } else {
                "queries_init_Native(-2147467259),,,,,0x80004005"
            };
            writeln!(&mut out, "{frame},warp,{pass},{suffix}").unwrap();
        }
    }
    out.into_bytes()
}
fn receipt(m: &[u8], f: &[u8], q: &[u8], n: u64) -> Vec<u8> {
    format!("owned cloud capture complete\nframes=1800\ntimebase=30/1 Hz\nsequence_duration_seconds=60\nreused_pixels={n}\nchanged_pixels=1800\nopaque_pixels=1800\nframes_csv_sha256={}\ngpu_queries_csv_sha256={}\ncapture_csv_sha256={}\nphysical_quality_and_game_acceptance=not_claimed\n",sha256_hex(f),sha256_hex(q),sha256_hex(m)).into_bytes()
}
fn replace(bytes: &[u8], a: &str, b: &str) -> Vec<u8> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .replacen(a, b, 1)
        .into_bytes()
}

fn light_cycle_format_only(bundle: &Bundle<'_>) {
    use cloud_scene::CaptureKind;
    let old = cloud_scene::frame(
        1,
        1,
        0,
        cloud_scene::CAPTURE_EXTENT,
        Quality::Balanced,
        None,
    )
    .params
    .cloud;
    let new =
        cloud_scene::light_cycle_frame(1, 1, 0, cloud_scene::CAPTURE_EXTENT, Quality::Balanced)
            .unwrap()
            .frame
            .params
            .cloud;
    let v3 = |a: [f32; 3]| format!("{} {} {}", a[0], a[1], a[2]);
    let meta = String::from_utf8(metadata(bundle))
        .unwrap()
        .replace(
            "scope,owned_synthetic_cloud_not_game",
            &format!("scope,{}", cloud_scene::LIGHT_CYCLE_ID),
        )
        .replace(
            &format!("sun_direction,{}", v3(old.sun_direction)),
            &format!("initial_sun_direction,{}", v3(new.sun_direction)),
        )
        .replace(
            &format!("sun_radiance_linear,{}", v3(old.sun_radiance)),
            &format!("initial_sun_radiance_linear,{}", v3(new.sun_radiance)),
        )
        .replace(
            &format!("ambient_linear,{}", v3(old.ambient)),
            &format!("initial_ambient_linear,{}", v3(new.ambient)),
        )
        .replace(
            &format!("anisotropy,{}\n\n", old.anisotropy),
            &format!(
                "anisotropy,{}\ntimeline,{}\n\n",
                new.anisotropy,
                cloud_scene::LIGHT_CYCLE_ID
            ),
        );
    let mut frames = format!(
        "{FRAME_HEADER},solar_ns,sun_x,sun_y,sun_z,sun_radiance_r,sun_radiance_g,sun_radiance_b,ambient_r,ambient_g,ambient_b,sky_r,sky_g,sky_b\n"
    );
    let (mut prior, mut active, mut reused, mut changed, mut rejected) =
        (None, Vec::new(), 0_u64, 0_u64, 0_u64);
    for tick in 0..FRAMES as u64 {
        let f = expected_frame(tick, Quality::Balanced, prior, CaptureKind::LightCycle).unwrap();
        prior = f.active.then_some(f.frame);
        active.push(f.active);
        let history = u64::from(f.history);
        let work = u64::from(f.active);
        reused += history;
        changed += work;
        rejected += u64::from(f.settings_rejected);
        let hash = if tick == 0 {
            "a".repeat(64)
        } else {
            "b".repeat(64)
        };
        writeln!(
            frames,
            "{},{history},{history},{work},1,{},{hash},{},{}",
            f.fields.join(","),
            2 * work,
            "c".repeat(64),
            f.extra.join(",")
        )
        .unwrap();
    }
    let mut queries = format!("{QUERY_HEADER}\n");
    for pass in ["cloud_march", "cloud_temporal_resolve"] {
        for (i, &enabled) in active.iter().enumerate() {
            let suffix = if enabled {
                "queries_init_MissingQuery,,,,,"
            } else {
                "no_dispatch,,,,,"
            };
            writeln!(queries, "{},warp,{pass},{suffix}", i + 1).unwrap();
        }
    }
    let original = FRAMES as u64 - changed;
    let receipt = |f: &str, q: &str| {
        format!(
            "owned cloud light-cycle capture-v2 complete\nframes=1800\ntimebase=30/1 Hz\nsequence_duration_seconds=60\nreused_pixels={reused}\nchanged_pixels={changed}\nopaque_pixels=1800\noriginal_frames={original}\nactive_frames={changed}\nsettings_rejected_frames={rejected}\nframes_csv_sha256={}\ngpu_queries_csv_sha256={}\ncapture_csv_sha256={}\nphysical_quality_and_game_acceptance=not_claimed\n",
            sha256_hex(f.as_bytes()),
            sha256_hex(q.as_bytes()),
            sha256_hex(meta.as_bytes())
        )
    };
    let parse = |f: &str, q: &str| {
        parse_reports(
            meta.as_bytes(),
            f.as_bytes(),
            q.as_bytes(),
            receipt(f, q).as_bytes(),
            bundle,
        )
    };
    let r = parse(&frames, &queries).unwrap();
    assert_eq!(r.info.kind, CaptureKind::LightCycle);
    assert_eq!(original, 181);
    assert_eq!(r.queries.no_dispatch, [181; 2]);
    assert!(rejected > 0 && reused > 0);
    // Format-only negative cases: no fake timing for Clear and no retagged solar fields.
    let bad = queries.replacen(
        "1,warp,cloud_march,no_dispatch,,,,,",
        "1,warp,cloud_march,valid,10,20,1000000000,10,",
        1,
    );
    assert!(parse(&frames, &bad).is_err());
    let mut rows: Vec<_> = frames.lines().map(str::to_owned).collect();
    let mut fields: Vec<_> = rows[1].split(',').map(str::to_owned).collect();
    *fields.last_mut().unwrap() = "9".into();
    rows[1] = fields.join(",");
    assert!(parse(&(rows.join("\n") + "\n"), &queries).is_err());
}
#[test]
fn full_exact_report_inventory_and_adversarial_schema_hash_and_timing() {
    let bundle = fixture_bundle();
    light_cycle_format_only(&bundle);
    let metadata = metadata(&bundle);
    let (frames, n) = frames();
    let queries = queries();
    let complete = receipt(&metadata, &frames, &queries, n);
    let result = parse_reports(&metadata, &frames, &queries, &complete, &bundle).unwrap();
    assert_eq!(result.info.adapter, "portable \"fixture\" only");
    assert_eq!(result.frames.len(), 1800);
    assert_eq!(result.queries.valid, [1, 0]);
    assert_eq!(result.queries.unavailable, [1799, 1800]);
    assert_eq!(result.total_reused, n);
    assert_eq!(result.total_changed, 1800);
    assert_eq!(result.total_opaque, 1800);
    assert_eq!(names().len(), 3605);
    assert_eq!(
        names()
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3605
    );
    for bad in [
        replace(&metadata, "software_adapter,true", "software_adapter,false"),
        replace(&metadata, "driver,warp", "driver,hardware"),
        replace(&metadata, "quality_steps,32", "quality_steps,64"),
        replace(&metadata, "frame_count,1800", "frame_count,1799"),
        replace(
            &metadata,
            "wall_time_is_not_gpu_FPS,true",
            "wall_time_is_not_gpu_FPS,false",
        ),
        replace(&metadata, "adapter,\"portable", "adapter,unquoted"),
        replace(&metadata, "subsys_id,0", "device_id,0"),
    ] {
        // Re-hash mutated metadata to ensure schema, not merely receipt SHA, refuses.
        let r = receipt(&bad, &frames, &queries, n);
        assert!(parse_reports(&bad, &frames, &queries, &r, &bundle).is_err());
    }
    for bad in [
        replace(&frames, "0,30,1,1,256,144", "0,30,1,1,255,144"),
        replace(&frames, "0,30,1,1", "1,30,1,1"),
        replace(&frames, "NoPrevious,0,0", "NoPrevious,1,1"),
        replace(&frames, "32,false", "16,false"),
        replace(&frames, "false,NoPrevious", "true,NoPrevious"),
        replace(&frames, "NoPrevious", "Reproject"),
        [&frames[..], b"extra\n"].concat(),
    ] {
        let r = receipt(&metadata, &bad, &queries, n);
        assert!(parse_reports(&metadata, &bad, &queries, &r, &bundle).is_err());
    }
    for bad in [
        replace(
            &queries,
            "valid,10,20,1000000000,10,",
            "valid,10,20,1000000000,11,",
        ),
        replace(
            &queries,
            "valid,10,20,1000000000,10,",
            "valid,20,10,1000000000,10,",
        ),
        replace(&queries, "valid,10,20,1000000000,10,", "valid,10,20,0,0,"),
        replace(
            &queries,
            "discarded_ClockDisjoint,,,,,",
            "discarded_ClockDisjoint,0,0,1,0,",
        ),
        replace(
            &queries,
            "queries_init_Native(-2147467259),,,,,0x80004005",
            "queries_init_Native(-2147467259),,,,,0x80004004",
        ),
        replace(
            &queries,
            "abandoned_native_query_failure,,,,,0x80004005",
            "abandoned_native_query_failure,,,,,0x00000000",
        ),
        replace(&queries, "discarded_ClockDisjoint,,,,,", "no_dispatch,,,,,"),
        replace(
            &queries,
            "native_queries_unavailable,,,,,0x80004005",
            "valid,10,20,1000000000,10,",
        ),
        replace(
            &queries,
            "native_queries_unavailable,,,,,0x80004005",
            "native_queries_unavailable,,,,,0x80004004",
        ),
        replace(&queries, "2,warp,cloud_march", "1,warp,cloud_march"),
    ] {
        let r = receipt(&metadata, &frames, &bad, n);
        assert!(parse_reports(&metadata, &frames, &bad, &r, &bundle).is_err());
    }
    assert!(
        parse_reports(
            &metadata,
            &frames,
            &queries,
            &replace(&complete, "frames=1800", "frames=1799"),
            &bundle
        )
        .is_err()
    );
    assert!(
        parse_reports(
            &metadata,
            &frames,
            &queries,
            &replace(&complete, "reused_pixels=", "other="),
            &bundle
        )
        .is_err()
    );
    assert!(
        parse_reports(
            &metadata,
            &frames,
            &queries,
            &complete,
            &Bundle {
                manifest: b"other bytes",
                ..bundle
            }
        )
        .is_err()
    );
}
#[test]
fn actual_format_math_and_raw_count_checks_not_native_evidence() {
    let f = cloud_scene::frame(
        1,
        1,
        0,
        cloud_scene::CAPTURE_EXTENT,
        Quality::Balanced,
        None,
    );
    let scene = cloud_scene::scene(f).unwrap();
    let mut pixels = scene.source.clone();
    pixels[0][0] += 0.5;
    let raw: Vec<_> = pixels
        .iter()
        .flatten()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .collect();
    let preview: Vec<_> = pixels
        .iter()
        .flat_map(|p| {
            let code = |v: f32| {
                let a = v / (1. + v);
                if a <= 0.0031308 {
                    (12.92 * a * 255.).round() as u8
                } else {
                    ((1.055 * a.powf(1. / 2.4) - 0.055) * 255.).round() as u8
                }
            };
            [
                code(p[0]),
                code(p[1]),
                code(p[2]),
                (p[3] * 255.).round() as u8,
            ]
        })
        .collect();
    let png_marker = b"portable fake encoded bytes for comparator test, not a PNG";
    let mut row = Row {
        frame: f,
        reused: 0,
        shifted: 0,
        changed: 1,
        opaque: scene
            .rays
            .iter()
            .filter(|r| r.opaque_distance != gge_shader_pack::cloud::MAX_DISTANCE)
            .count() as u64,
        raw_hash: sha256_hex(&raw),
        png_hash: sha256_hex(png_marker),
    };
    verify_pixels(&row, &raw, png_marker, &preview).unwrap();
    let mut bad = preview.clone();
    bad[0] ^= 1;
    assert!(verify_pixels(&row, &raw, png_marker, &bad).is_err());
    row.changed = 0;
    assert!(verify_pixels(&row, &raw, png_marker, &preview).is_err());
    row.changed = 1;
    let mut bad = raw.clone();
    bad[12..16].copy_from_slice(&0.125f32.to_le_bytes());
    row.raw_hash = sha256_hex(&bad);
    assert!(verify_pixels(&row, &bad, png_marker, &preview).is_err());
    let mut bad = raw.clone();
    bad[..4].copy_from_slice(&f32::NAN.to_le_bytes());
    row.raw_hash = sha256_hex(&bad);
    assert!(verify_pixels(&row, &bad, png_marker, &preview).is_err());
}

#[test]
fn exact_actual_exporter_header_matches_reader() {
    // The producer owns its format. Do not validate a synthetic copy of the
    // reader's header alone; verify against the exact existing writer literal.
    let exporter = include_str!("../src/native/cloud_lab/capture.rs");
    let literal = format!(r#""{FRAME_HEADER}\n""#);
    assert_eq!(
        exporter.match_indices(&literal).count(),
        1,
        "actual exporter header differs from strict verifier"
    );
}
fn bounded_query_fixture(terminal: &str, count: usize) -> Vec<u8> {
    let mut out = format!("{QUERY_HEADER}\n");
    for pass in ["cloud_march", "cloud_temporal_resolve"] {
        for frame in 1..=FRAMES {
            let suffix = if frame <= 8 {
                "valid,10,20,1000000000,10,"
            } else if frame == 9 {
                "submission_SkippedFull,,,,,"
            } else if frame < 10 + count {
                if terminal == "timeout" {
                    "unresolved_teardown_timeout,,,,,"
                } else {
                    "abandoned_native_query_failure,,,,,0x80004005"
                }
            } else if terminal == "timeout" {
                "submission_SkippedFull,,,,,"
            } else {
                "native_queries_unavailable,,,,,0x80004005"
            };
            writeln!(&mut out, "{frame},warp,{pass},{suffix}").unwrap();
        }
    }
    out.into_bytes()
}
#[test]
fn eight_slot_necessary_bounds_and_impossible_status_rejection() {
    for status in ["timeout", "abandoned"] {
        let valid = bounded_query_fixture(status, 8);
        let q = parse_queries(&valid, "warp").unwrap();
        assert_eq!(q.valid, [8, 8]);
        assert_eq!(q.unavailable, [FRAMES - 8; 2]);
        assert!(parse_queries(&bounded_query_fixture(status, 9), "warp").is_err());
        assert!(
            parse_queries(
                &replace(
                    &valid,
                    "1,warp,cloud_march,valid,10,20,1000000000,10,",
                    "1,warp,cloud_march,submission_SkippedFull,,,,,"
                ),
                "warp"
            )
            .is_err()
        );
        assert!(
            parse_queries(
                &replace(
                    &valid,
                    "8,warp,cloud_march,valid,10,20,1000000000,10,",
                    "8,warp,cloud_march,submission_SkippedFull,,,,,"
                ),
                "warp"
            )
            .is_err()
        );
        assert!(
            parse_queries(
                &replace(
                    &valid,
                    "9,warp,cloud_march,submission_SkippedFull,,,,,",
                    "9,warp,cloud_march,submission_Unavailable,,,,,"
                ),
                "warp"
            )
            .is_err()
        );
    }
}
