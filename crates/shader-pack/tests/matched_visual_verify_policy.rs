#[path = "visual_evidence_support/codec.rs"]
#[allow(
    dead_code,
    reason = "exact original visual encoder reused for format-only fixture"
)]
mod codec;
#[path = "../examples/matched_visual_verify_support/verify.rs"]
#[allow(dead_code, reason = "Windows native CLI uses remaining report fields")]
mod verify;
use codec::{Adapter, Case, Context, Effect, Pair, Quality, Wire};
use gge_shader_pack::{ao, sha256_hex};
use serde_json::{Value, json};
use std::num::NonZeroU64;
fn frame(seq: u64, clock: u64, origin: [f32; 3], q: Quality) -> ao::Frame {
    let id = NonZeroU64::new(seq).unwrap();
    ao::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::MIN,
            frame: id,
            submission: id,
        },
        extent: [32, 24],
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin,
        clock_ns: clock,
        camera_cut: false,
        projection: ao::Projection {
            near: 0.5,
            far: 20.,
            tan_half_fov: [0.72, 0.54],
        },
        settings: ao::Settings {
            radius_m: 1.5,
            angular_bias: 0.04,
            strength: 1.,
            quality: match q {
                Quality::Reference | Quality::Low => ao::Quality::Low,
                Quality::Balanced => ao::Quality::Balanced,
                Quality::High => ao::Quality::High,
            },
        },
    }
}
struct Fixture {
    encoded: codec::Encoded,
    program_bytes: Vec<Vec<u8>>,
    manifest: Vec<u8>,
}
fn fixture(c: Case) -> Fixture {
    // Format-only synthetic pixel bytes and metadata to exercise every closed
    // case; explicitly no actual native capture or DXBC execution claimed.
    let (g, prior, seed) = match c.effect {
        Effect::Ao => (
            frame(4, 33_333_333, [0.41, 0.06, 0.], c.quality),
            Some(frame(3, 0, [0.; 3], c.quality)),
            None,
        ),
        Effect::Ssr | Effect::Diffuse | Effect::Contact => (
            frame(4, 133_333_332, [0.15, 0., 0.], c.quality),
            Some(frame(3, 99_999_999, [0.; 3], c.quality)),
            None,
        ),
        Effect::Fog | Effect::Water | Effect::Weather => {
            (frame(4, 6_000_000_000, [0.; 3], c.quality), None, None)
        }
        Effect::Material => (frame(2, 20_000_000, [0.; 3], c.quality), None, None),
        Effect::CloudShadow => (frame(2, 0, [0.; 3], c.quality), None, Some(0x1234_5678)),
    };
    let ctx = Context {
        case: c,
        geometry: g,
        prior,
        seed,
        adapter: Adapter {
            name: "portable format-only synthetic receipt".into(),
            vendor_id: 0,
            device_id: 0,
            subsys_id: 0,
            revision: 0,
            flags: 2,
            feature_level: 0xb000,
        },
        executable_sha256: "a".repeat(64),
        utc_unix_seconds: 1,
        utc_subsec_nanos: 0,
    };
    let (steps, dirs, rings) = match c.quality {
        Quality::Low => (16, 4, 2),
        Quality::Balanced => (32, 8, 2),
        Quality::High => (64, 8, 4),
        Quality::Reference => (0, 0, 0),
    };
    let (name, len, extent, control): (_, _, _, Vec<(usize, u32)>) = match c.effect {
        Effect::Ao => ("ao_reconstruct_cs", 48, 8, vec![(10, dirs), (11, rings)]),
        Effect::Ssr => ("ssr_trace_cs", 48, 8, vec![(10, steps), (11, 5)]),
        Effect::Diffuse => ("diffuse_gather_cs", 48, 8, vec![(10, dirs), (11, rings)]),
        Effect::Contact => ("contact_trace_cs", 64, 12, vec![(14, steps), (15, 4)]),
        Effect::Weather => ("weather_light_cs", 64, 12, vec![]),
        Effect::Fog => ("fog_volume_cs", 128, 28, vec![(30, steps), (31, 0)]),
        Effect::Water => ("water_wetness_cs", 96, 20, vec![(22, steps), (23, 5)]),
        Effect::Material => ("material_lighting_cs", 80, 16, vec![]),
        Effect::CloudShadow => (
            "cloud_shadow_cs",
            144,
            28,
            vec![(30, steps), (31, 0x1234_5678)],
        ),
    };
    let put =
        |b: &mut [u8], i: usize, v: u32| b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    let proj = [
        g.projection.near,
        g.projection.far,
        g.projection.tan_half_fov[0],
        g.projection.tan_half_fov[1],
    ]
    .map(f32::to_bits);
    let mut first = vec![0; len];
    let mut second = vec![0; 64];
    if c.effect == Effect::CloudShadow {
        for (i, v) in g.origin.map(f32::to_bits).into_iter().enumerate() {
            put(&mut first, i, v);
        }
        put(&mut first, 3, ((g.clock_ns as f64 / 1e9) as f32).to_bits());
        for (i, v) in proj.into_iter().enumerate() {
            put(&mut second, i, v);
        }
    } else if c.effect != Effect::Weather {
        for (i, v) in proj.into_iter().enumerate() {
            put(&mut first, i, v);
        }
        if c.effect == Effect::Fog {
            for (i, v) in g.origin.map(f32::to_bits).into_iter().enumerate() {
                put(&mut first, i + 4, v);
            }
        }
    }
    put(&mut first, extent, 32);
    put(&mut first, extent + 1, 24);
    for (i, v) in control {
        put(&mut first, i, v);
    }
    let mut wires = vec![Wire {
        program: name,
        slot: 0,
        bytes: &first,
    }];
    if let Some(p) = prior {
        for (i, v) in proj.into_iter().enumerate() {
            put(&mut second, i, v);
        }
        for (i, v) in g.origin.map(f32::to_bits).into_iter().enumerate() {
            put(&mut second, i + 4, v);
        }
        for (i, v) in p.origin.map(f32::to_bits).into_iter().enumerate() {
            put(&mut second, i + 8, v);
        }
        put(&mut second, 12, 32);
        put(&mut second, 13, 24);
        put(&mut second, 14, 1);
        let id = match c.effect {
            Effect::Ao => "ao_temporal_cs",
            Effect::Ssr => "ssr_temporal_cs",
            Effect::Diffuse => "diffuse_temporal_cs",
            Effect::Contact => "contact_temporal_cs",
            _ => unreachable!(),
        };
        wires.push(Wire {
            program: id,
            slot: 0,
            bytes: &second,
        });
    } else if c.effect == Effect::CloudShadow {
        wires.push(Wire {
            program: name,
            slot: 1,
            bytes: &second[..32],
        });
    }
    let layout = c.effect.layout();
    let program_bytes = layout
        .specs()
        .iter()
        .map(|s| format!("portable fake byte fixture for {}", s.id).into_bytes())
        .collect::<Vec<_>>();
    let programs = program_bytes.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let rows=layout.specs().iter().zip(&programs).map(|(s,b)|json!({"id":s.id,"file":s.file,"entry":s.entry,"profile":s.profile,"bytes":b.len(),"sha256":sha256_hex(b)})).collect::<Vec<_>>();
    let manifest=serde_json::to_vec(&json!({"schema":2,"abi":layout.abi(),"effect":{"scope":"owned_synthetic_fixture"},"shaders":rows})).unwrap();
    let a = vec![[1., 2., 3., 0.5]; 32 * 24];
    let mut b = a.clone();
    b[4][1] = 1.25;
    let encoded = codec::encode(
        &ctx,
        Pair {
            manifest: &manifest,
            programs: &programs,
            wires: &wires,
            before: &a,
            after: &b,
        },
    )
    .unwrap();
    Fixture {
        encoded,
        program_bytes,
        manifest,
    }
}
fn check(
    f: &Fixture,
    receipt: &[u8],
    files: Option<&[Vec<u8>; 5]>,
    trusted: Option<&[u8]>,
) -> Result<verify::ResultPair, String> {
    let programs = f
        .program_bytes
        .iter()
        .map(Vec::as_slice)
        .collect::<Vec<_>>();
    let file = |i: usize| files.map_or(f.encoded.files[i].1.as_slice(), |v| v[i].as_slice());
    verify::verify(verify::Evidence {
        receipt,
        manifest: file(4),
        trusted_manifest: trusted.unwrap_or(&f.manifest),
        programs: &programs,
        original: file(0),
        after: file(1),
        original_bmp: file(2),
        after_bmp: file(3),
    })
}
#[test]
fn all_23_selected_cases_reverify_raw_and_complete_records() {
    let mut names = std::collections::BTreeSet::new();
    for effect in [
        Effect::Ao,
        Effect::Ssr,
        Effect::Diffuse,
        Effect::Contact,
        Effect::Weather,
        Effect::Fog,
        Effect::Water,
        Effect::Material,
        Effect::CloudShadow,
    ] {
        let qs: &[_] = if matches!(effect, Effect::Weather | Effect::Material) {
            &[Quality::Reference]
        } else {
            &[Quality::Low, Quality::Balanced, Quality::High]
        };
        for &quality in qs {
            let f = fixture(Case { effect, quality });
            let result = check(&f, &f.encoded.receipt, None, None).unwrap();
            assert!(names.insert(result.case));
            assert_eq!(result.changed_pixels, 1);
            assert_eq!(result.extent, [32, 24]);
            assert_eq!(result.declared_test_exe_sha, "a".repeat(64));
        }
    }
    assert_eq!(names.len(), 23);
}
#[test]
fn malformed_duplicate_shape_stamp_wire_hash_and_preview_refused() {
    let f = fixture(Case {
        effect: Effect::Ao,
        quality: Quality::Balanced,
    });
    let good: Value = serde_json::from_slice(&f.encoded.receipt).unwrap();
    // Source/export and reader can be built with different serde_json map
    // order features; key order is irrelevant, duplicate/unknown is not.
    let mut keys = good
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    keys.reverse();
    let reversed = format!(
        "{{{}}}",
        keys.iter()
            .map(|k| format!(
                "{}:{}",
                serde_json::to_string(k).unwrap(),
                serde_json::to_string(&good[k]).unwrap()
            ))
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(check(&f, reversed.as_bytes(), None, None).is_ok());

    for (key, value) in [
        ("schema", json!(2)),
        ("physical_gpu", json!(true)),
        ("game", json!(true)),
        ("changed_rgb_pixels", json!(0)),
        ("timing", json!("valid")),
        ("source_semantics", json!("fake hardware source")),
        ("test_executable_sha256", json!("not a hash")),
        ("unknown", json!(1)),
    ] {
        let mut v = good.clone();
        v[key] = value;
        assert!(
            check(&f, &serde_json::to_vec(&v).unwrap(), None, None).is_err(),
            "{key}"
        );
    }
    let mut duplicate = String::from_utf8(f.encoded.receipt.clone()).unwrap();
    duplicate.pop();
    duplicate.push_str(",\"schema\":1}");
    assert!(check(&f, duplicate.as_bytes(), None, None).is_err());
    let duplicate = r#"{"outer":{"x":1,"x":1}}"#;
    assert!(verify::strict_json(duplicate.as_bytes()).is_err());
    let mut v = good.clone();
    v["frame"]["submission"] = json!(5);
    assert!(check(&f, &serde_json::to_vec(&v).unwrap(), None, None).is_err());
    let mut v = good.clone();
    v["prior_frame"]["origin_bits"][0] = json!(0.125f32.to_bits());
    assert!(check(&f, &serde_json::to_vec(&v).unwrap(), None, None).is_err());
    let mut v = good.clone();
    v["frame"]["clock_ns"] = json!(33_333_334);
    assert!(check(&f, &serde_json::to_vec(&v).unwrap(), None, None).is_err());
    let mut v = good.clone();
    v["constant_wires"][0]["slot"] = json!(1);
    assert!(check(&f, &serde_json::to_vec(&v).unwrap(), None, None).is_err());
    let mut v = good.clone();
    v["constant_wires"][0]["sha256"] = json!("0".repeat(64));
    assert!(check(&f, &serde_json::to_vec(&v).unwrap(), None, None).is_err());
    assert!(
        check(
            &f,
            &f.encoded.receipt,
            None,
            Some(b"different trusted manifest")
        )
        .is_err()
    );
    let files: [Vec<u8>; 5] = std::array::from_fn(|i| f.encoded.files[i].1.clone());
    let mut bad = files.clone();
    bad[3][150] ^= 1;
    let mut v = good.clone();
    v["files"][3]["sha256"] = json!(sha256_hex(&bad[3]));
    assert!(check(&f, &serde_json::to_vec(&v).unwrap(), Some(&bad), None).is_err());
    let mut bad = files.clone();
    bad[1][12..16].copy_from_slice(&0.25f32.to_bits().to_le_bytes());
    assert!(check(&f, &f.encoded.receipt, Some(&bad), None).is_err());
    let mut bad = files.clone();
    bad[1] = bad[0].clone();
    assert!(check(&f, &f.encoded.receipt, Some(&bad), None).is_err());
    let mut bad = files.clone();
    bad[0][..4].copy_from_slice(&f32::NAN.to_bits().to_le_bytes());
    assert!(check(&f, &f.encoded.receipt, Some(&bad), None).is_err());
}
