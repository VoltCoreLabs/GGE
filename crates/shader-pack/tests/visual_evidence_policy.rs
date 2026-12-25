#[path = "visual_evidence_support/codec.rs"]
#[allow(
    dead_code,
    reason = "native callers exercise remaining closed effect cases"
)]
mod codec;
#[path = "ao_support/scene.rs"]
#[allow(
    dead_code,
    reason = "reuse exact independent geometry frame in pure codec tests"
)]
mod scene;
use codec::{Adapter, Case, Context, Effect, Pair, Quality, Wire};
use gge_shader_pack::{ao, sha256_hex};
use serde_json::json;
fn context() -> Context {
    Context {
        case: Case {
            effect: Effect::Fog,
            quality: Quality::High,
        },
        geometry: scene::frame(1, 1, [2, 1], [0.; 3], 0, ao::Quality::Low, false),
        prior: None,
        seed: None,
        adapter: Adapter {
            name: "portable codec fixture (not actual hardware)".into(),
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
    }
}
fn manifest(ctx: &Context, blob: &[u8]) -> Vec<u8> {
    let l = ctx.case.effect.layout();
    let s = &l.specs()[0];
    serde_json::to_vec(&json!({"schema":2,"abi":l.abi(),"effect":{"scope":"owned_synthetic_fixture"},"shaders":[{"id":s.id,"file":s.file,"entry":s.entry,"profile":s.profile,"bytes":blob.len(),"sha256":sha256_hex(blob)}]})).unwrap()
}
fn wire() -> [u8; 128] {
    let mut b = [0; 128];
    for (i, v) in [
        (0, 0.5f32.to_bits()),
        (1, 20.0f32.to_bits()),
        (2, 0.72f32.to_bits()),
        (3, 0.54f32.to_bits()),
        (28, 2u32),
        (29, 1),
        (30, 64),
    ] {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    b
}
fn pixels() -> ([[f32; 4]; 2], [[f32; 4]; 2]) {
    (
        [[-0., f32::from_bits(1), 0., -0.], [1., 2., 3., 0.5]],
        [[-0., f32::from_bits(1), 0., -0.], [0.5, 1.5, 3., 0.5]],
    )
}
#[test]
fn raw_bits_and_bmp_v4_top_left_exact_and_complete_receipt() {
    let ctx = context();
    let blob = b"portable manifest fixture, not DXBC";
    let manifest = manifest(&ctx, blob);
    let wire = wire();
    let (a, b) = pixels();
    let result = codec::encode(
        &ctx,
        Pair {
            manifest: &manifest,
            programs: &[blob],
            wires: &[Wire {
                program: "fog_volume_cs",
                slot: 0,
                bytes: &wire,
            }],
            before: &a,
            after: &b,
        },
    )
    .unwrap();
    assert_eq!(result.changed_pixels, 1);
    assert_eq!(result.files.len(), 5);
    assert_eq!(
        result.files[0].1,
        a.into_iter()
            .flatten()
            .flat_map(|x| x.to_bits().to_le_bytes())
            .collect::<Vec<_>>()
    );
    let bmp = &result.files[2].1;
    let u32_at = |i| u32::from_le_bytes(bmp[i..i + 4].try_into().unwrap());
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(u32_at(2), 130);
    assert_eq!(u32_at(10), 122);
    assert_eq!(u32_at(14), 108);
    assert_eq!(u32_at(18), 2);
    assert_eq!(u32_at(22), (-1i32) as u32);
    assert_eq!(u32_at(30), 3);
    assert_eq!(&bmp[122..126], &[0, 0, 0, 0]);
    assert_eq!(bmp[129], 128);
    assert_eq!(&result.files[4].1, &manifest);
    let receipt: serde_json::Value = serde_json::from_slice(&result.receipt).unwrap();
    assert_eq!(receipt["changed_rgb_pixels"], 1);
    assert_eq!(receipt["alpha_raw_equal"], true);
    assert_eq!(receipt["timing"], "not_measured");
    assert_eq!(receipt["game"], false);
    assert_eq!(receipt["whole_test_or_release_acceptance"], false);
    for (record, (name, bytes)) in receipt["files"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&result.files)
    {
        assert_eq!(record["file"], *name);
        assert_eq!(record["sha256"], sha256_hex(bytes));
        assert_eq!(record["bytes"], bytes.len());
    }
}
#[test]
fn malformed_source_alpha_extent_identity_quality_and_program_refused() {
    let mut ctx = context();
    let blob = b"portable not DXBC";
    let manifest = manifest(&ctx, blob);
    let wire = wire();
    let (a, b) = pixels();
    let check = |ctx: &Context,
                 manifest: &[u8],
                 program: &[u8],
                 wire: &[u8],
                 a: &[[f32; 4]],
                 b: &[[f32; 4]]| {
        codec::encode(
            ctx,
            Pair {
                manifest,
                programs: &[program],
                wires: &[Wire {
                    program: "fog_volume_cs",
                    slot: 0,
                    bytes: wire,
                }],
                before: a,
                after: b,
            },
        )
        .is_err()
    };
    assert!(check(&ctx, &manifest, b"tamper", &wire, &a, &b));
    assert!(check(&ctx, b"{}", &blob[..], &wire, &a, &b));
    assert!(check(&ctx, &manifest, blob, &wire[..127], &a, &b));
    assert!(check(&ctx, &manifest, blob, &wire, &a[..1], &b));
    let mut bad = b;
    bad[0][3] = 0.;
    assert!(check(&ctx, &manifest, blob, &wire, &a, &bad)); // -0 vs +0 exact
    bad = b;
    bad[1][0] = -f32::from_bits(1);
    assert!(check(&ctx, &manifest, blob, &wire, &a, &bad));
    bad = b;
    bad[1][0] = f32::NAN;
    assert!(check(&ctx, &manifest, blob, &wire, &a, &bad));
    assert!(check(&ctx, &manifest, blob, &wire, &a, &a));
    let mut w = wire;
    w[120..124].copy_from_slice(&32u32.to_le_bytes());
    assert!(check(&ctx, &manifest, blob, &w, &a, &b));
    ctx.adapter.flags = 0;
    assert!(check(&ctx, &manifest, blob, &wire, &a, &b));
    ctx = context();
    ctx.seed = Some(7);
    assert!(check(&ctx, &manifest, blob, &wire, &a, &b));
    ctx = context();
    ctx.geometry.extent = [4096, 4096];
    assert!(check(&ctx, &manifest, blob, &wire, &a, &b));
}

#[test]
fn all_23_effect_quality_layouts_and_temporal_provenance_are_closed() {
    // Metadata-format fixtures only. These are deliberately not compiled HLSL,
    // a hardware claim, or files written as native evidence.
    let blobs: [&[u8]; 3] = [
        b"codec fixture one",
        b"codec fixture two",
        b"codec fixture three",
    ];
    let put =
        |b: &mut [u8], i: usize, n: u32| b[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
    let mut cases = std::collections::BTreeSet::new();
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
        let reference = matches!(effect, Effect::Weather | Effect::Material);
        let qualities: &[_] = if reference {
            &[Quality::Reference]
        } else {
            &[Quality::Low, Quality::Balanced, Quality::High]
        };
        for &quality in qualities {
            let mut ctx = context();
            ctx.case = Case { effect, quality };
            ctx.geometry = scene::frame(
                4,
                1,
                [2, 1],
                [0.25, 0., 0.],
                33_333_333,
                ao::Quality::Low,
                false,
            );
            let steps = match quality {
                Quality::Low => 16,
                Quality::Balanced => 32,
                Quality::High => 64,
                Quality::Reference => 0,
            };
            let (dirs, rings) = match quality {
                Quality::Low => (4, 2),
                Quality::Balanced => (8, 2),
                Quality::High => (8, 4),
                Quality::Reference => (0, 0),
            };
            let (name, len, extent, control): (_, _, _, Vec<(usize, u32)>) = match effect {
                Effect::Ao => ("ao_reconstruct_cs", 48, 8, vec![(10, dirs), (11, rings)]),
                Effect::Ssr => ("ssr_trace_cs", 48, 8, vec![(10, steps), (11, 5)]),
                Effect::Diffuse => ("diffuse_gather_cs", 48, 8, vec![(10, dirs), (11, rings)]),
                Effect::Contact => ("contact_trace_cs", 64, 12, vec![(14, steps), (15, 4)]),
                Effect::Weather => ("weather_light_cs", 64, 12, vec![]),
                Effect::Fog => ("fog_volume_cs", 128, 28, vec![(30, steps), (31, 0)]),
                Effect::Water => ("water_wetness_cs", 96, 20, vec![(22, steps), (23, 5)]),
                Effect::Material => ("material_lighting_cs", 80, 16, vec![]),
                Effect::CloudShadow => ("cloud_shadow_cs", 144, 28, vec![(30, steps), (31, 731)]),
            };
            let mut first = vec![0; len];
            let projection = ctx.geometry.projection;
            let projection_bits = [
                projection.near,
                projection.far,
                projection.tan_half_fov[0],
                projection.tan_half_fov[1],
            ]
            .map(f32::to_bits);
            if effect == Effect::CloudShadow {
                for (i, v) in ctx
                    .geometry
                    .origin
                    .map(f32::to_bits)
                    .into_iter()
                    .enumerate()
                {
                    put(&mut first, i, v);
                }
                put(
                    &mut first,
                    3,
                    ((ctx.geometry.clock_ns as f64 / 1e9) as f32).to_bits(),
                );
            } else if effect != Effect::Weather {
                for (i, v) in projection_bits.into_iter().enumerate() {
                    put(&mut first, i, v);
                }
                if effect == Effect::Fog {
                    for (i, v) in ctx
                        .geometry
                        .origin
                        .map(f32::to_bits)
                        .into_iter()
                        .enumerate()
                    {
                        put(&mut first, 4 + i, v);
                    }
                }
            }
            put(&mut first, extent, 2);
            put(&mut first, extent + 1, 1);
            for (i, n) in control {
                put(&mut first, i, n);
            }
            let mut second = vec![0; 64];
            let temporal = match effect {
                Effect::Ao => Some("ao_temporal_cs"),
                Effect::Ssr => Some("ssr_temporal_cs"),
                Effect::Diffuse => Some("diffuse_temporal_cs"),
                Effect::Contact => Some("contact_temporal_cs"),
                _ => None,
            };
            let mut wires = vec![Wire {
                program: name,
                slot: 0,
                bytes: &first,
            }];
            if let Some(name) = temporal {
                ctx.prior = Some(scene::frame(
                    3,
                    1,
                    [2, 1],
                    [0.; 3],
                    0,
                    ao::Quality::Low,
                    false,
                ));
                for (i, v) in projection_bits.into_iter().enumerate() {
                    put(&mut second, i, v);
                }
                for (i, v) in ctx
                    .geometry
                    .origin
                    .map(f32::to_bits)
                    .into_iter()
                    .enumerate()
                {
                    put(&mut second, 4 + i, v);
                }
                for (i, v) in ctx
                    .prior
                    .unwrap()
                    .origin
                    .map(f32::to_bits)
                    .into_iter()
                    .enumerate()
                {
                    put(&mut second, 8 + i, v);
                }
                put(&mut second, 12, 2);
                put(&mut second, 13, 1);
                put(&mut second, 14, 1);
                wires.push(Wire {
                    program: name,
                    slot: 0,
                    bytes: &second,
                });
            } else if effect == Effect::CloudShadow {
                ctx.seed = Some(731);
                for (i, v) in projection_bits.into_iter().enumerate() {
                    put(&mut second, i, v);
                }
                wires.push(Wire {
                    program: name,
                    slot: 1,
                    bytes: &second[..32],
                });
            }
            let layout = effect.layout();
            let programs = &blobs[..layout.specs().len()];
            let rows = layout.specs().iter().zip(programs).map(|(s,b)| json!({"id":s.id,"file":s.file,"entry":s.entry,"profile":s.profile,"bytes":b.len(),"sha256":sha256_hex(b)})).collect::<Vec<_>>();
            let manifest = serde_json::to_vec(&json!({"schema":2,"abi":layout.abi(),"effect":{"scope":"owned_synthetic_fixture"},"shaders":rows})).unwrap();
            let (a, b) = pixels();
            let pair = || Pair {
                manifest: &manifest,
                programs,
                wires: &wires,
                before: &a,
                after: &b,
            };
            let encoded = codec::encode(&ctx, pair())
                .unwrap_or_else(|e| panic!("{effect:?}/{quality:?}: {e}"));
            let receipt: serde_json::Value = serde_json::from_slice(&encoded.receipt).unwrap();
            assert!(cases.insert(receipt["case"].as_str().unwrap().to_owned()));
            let geometry = ctx.geometry;
            ctx.geometry.projection.far += 1.;
            assert_eq!(
                codec::encode(&ctx, pair()).is_ok(),
                effect == Effect::Weather
            );
            ctx.geometry = geometry;
            ctx.geometry.origin[0] += 0.125;
            assert_eq!(
                codec::encode(&ctx, pair()).is_ok(),
                matches!(effect, Effect::Weather | Effect::Water | Effect::Material)
            );
            ctx.geometry = geometry;
            if effect == Effect::CloudShadow {
                ctx.geometry.clock_ns += 1_000_000;
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.geometry = geometry;
            }
            if temporal.is_some() {
                assert_eq!(receipt["prior_frame"]["submission"], 3);
                let mut changed_prior = ctx.prior.unwrap();
                changed_prior.origin[0] = 0.125;
                let saved = ctx.prior.replace(changed_prior);
                assert!(codec::encode(&ctx, pair()).is_err());
                changed_prior = saved.unwrap();
                changed_prior.projection.far += 1.;
                ctx.prior = Some(changed_prior);
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.prior = saved;
                ctx.geometry.camera_cut = true;
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.geometry = geometry;
                let old = ctx.prior.take();
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.prior = Some(scene::frame(
                    2,
                    1,
                    [2, 1],
                    [0.; 3],
                    0,
                    ao::Quality::Low,
                    false,
                ));
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.prior = Some(scene::frame(
                    3,
                    2,
                    [2, 1],
                    [0.; 3],
                    0,
                    ao::Quality::Low,
                    false,
                ));
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.prior = old;
            } else {
                assert!(receipt["prior_frame"].is_null());
                ctx.prior = Some(scene::frame(
                    3,
                    1,
                    [2, 1],
                    [0.; 3],
                    0,
                    ao::Quality::Low,
                    false,
                ));
                assert!(codec::encode(&ctx, pair()).is_err());
                ctx.prior = None;
            }
            assert!(codec::encode(&ctx, pair()).is_ok());
            let mut bad = ctx.case;
            bad.quality = if reference {
                Quality::High
            } else {
                Quality::Reference
            };
            ctx.case = bad;
            assert!(codec::encode(&ctx, pair()).is_err());
        }
    }
    assert_eq!(cases.len(), 23);
}
