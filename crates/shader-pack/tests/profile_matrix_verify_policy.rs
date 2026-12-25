//! Format-only in-memory fixtures; no synthetic native capture, shader
//! execution or physical performance evidence.
#[path = "profile_lab_support/capture_codec.rs"]
mod capture_codec;
#[path = "visual_evidence_support/codec.rs"]
#[allow(dead_code, reason = "exact original visual pair encoder shared")]
mod codec;
#[path = "../examples/matched_visual_verify_support/verify.rs"]
#[allow(
    dead_code,
    reason = "shared strict JSON parser also handles visual pairs"
)]
mod matched_verify;
#[path = "profile_lab_support/policy.rs"]
mod policy;
#[path = "../examples/profile_matrix_verify_support/verify.rs"]
#[allow(
    dead_code,
    reason = "native CLI also consumes directory and size bounds"
)]
mod verify;
use gge_shader_pack::{ao, sha256_hex};
use policy::{Effect, Plan, Profile};
use serde_json::{Value, json};
use verify::{Evidence, NAMES};
fn wire(e: Effect, p: Plan, i: usize) -> (Vec<u8>, Vec<u8>) {
    // Construct format-only metadata from the actual closed fixture settings,
    // not invalid zero-filled nonprofile lanes. Independent host encoding
    // and adversarial equal-across-mode mutations are checked below.
    verify::expected_wires(e, p, i).unwrap()
}
fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for v in b {
        write!(&mut s, "{v:02x}").unwrap();
    }
    s
}
fn rgba(x: f32) -> Vec<u8> {
    [x, 0.5, 0.125, -0.0f32]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>()
        .repeat(32 * 24)
}
struct Fixture {
    v: Value,
    manifest: Vec<u8>,
    programs: Vec<Vec<u8>>,
    data: [Vec<u8>; 11],
}
impl Fixture {
    fn new(e: Effect) -> Self {
        let n = verify::frames(e);
        let s = verify::scene(e, n - 1);
        let original = rgba(1.);
        let natural = rgba(0.75);
        let full = if e == Effect::Weather {
            natural.clone()
        } else {
            rgba(0.625)
        };
        let output = [natural, full.clone(), full.clone(), full];
        let images = capture_codec::encode(
            &original,
            std::array::from_fn(|i| output[i].as_slice()),
            [32, 24],
        )
        .unwrap();
        let mut source = Vec::new();
        for v in [1, s.seq, s.seq, s.clock, 0] {
            source.extend(v.to_le_bytes());
        }
        for v in [32, 24].into_iter().chain(s.origin).chain(s.projection) {
            source.extend(v.to_le_bytes());
        }
        for (role, width) in verify::roles(e) {
            source.extend((role.len() as u32).to_le_bytes());
            source.extend(role.as_bytes());
            source.extend((width as u32).to_le_bytes());
            source.extend(768u32.to_le_bytes());
            if width == 16 {
                source.extend(&original);
            } else {
                source.extend(0.5f32.to_le_bytes().repeat(768));
            }
        }
        let data = images
            .into_iter()
            .map(|(_, b)| b)
            .chain([source])
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let layout = verify::layout(e).unwrap();
        let programs = layout
            .specs()
            .iter()
            .enumerate()
            .map(|(i, _)| vec![1, 2, 3, i as u8])
            .collect::<Vec<_>>();
        let shader_rows=layout.specs().iter().zip(&programs).map(|(s,b)|json!({"id":s.id,"file":s.file,"entry":s.entry,"profile":s.profile,"bytes":b.len(),"sha256":sha256_hex(b)})).collect::<Vec<_>>();
        let manifest=serde_json::to_vec(&json!({"schema":2,"abi":layout.abi(),"effect":{"scope":"owned_synthetic_fixture"},"shaders":shader_rows})).unwrap();
        let refs = programs.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let program_rows = codec::program_rows(layout, &manifest, &refs).unwrap();
        let sha = sha256_hex(&manifest);
        let adapter = json!({"backend":"warp","software":true,"name":"format-only test adapter","vendor":0,"device":0,"subsys":0,"revision":0,"flags":2,"feature_level":0xb000});
        let data: [Vec<u8>; 11] = data;
        let input_sha = sha256_hex(&data[10]);
        let original_sha = sha256_hex(&original);
        let profiles=Profile::ALL.into_iter().enumerate().map(|(idx,profile)|{
            let p=profile.plan(e).unwrap();let b=p.bound;
            let frames=(0..n).map(|i|{
                let s=verify::scene(e,i);let (wire,extra)=wire(e,p,i);
                json!({"generation":1,"frame":s.seq,"submission":s.seq,"clock_ns":s.clock,"camera_cut":false,"extent":[32,24],"origin_bits":s.origin,"projection_bits":s.projection,"input_sha256":if i+1==n{input_sha.clone()}else{sha256_hex(&[i as u8])},"original_sha256":original_sha,"output_sha256":sha256_hex(&output[idx]),"wire_sha256":sha256_hex(&wire),"wire_le_hex":hex(&wire),"extra_wire_sha256":(!extra.is_empty()).then(||sha256_hex(&extra)),"extra_wire_le_hex":(!extra.is_empty()).then(||hex(&extra)),"actual_dispatches":b.dispatches,"changed_rgb_pixels":768})
            }).collect::<Vec<_>>();
            json!({"scope":"owned_native_warp_profile_lab_not_product","effect":e.name(),"mode":profile.name(),"tier":p.tier.name(),"primary_control":p.primary,"secondary_control":p.secondary,"structural_bounds":{"dispatches":b.dispatches,"kernel_taps":b.kernel_taps,"visibility_probes_per_tap":b.visibility_probes_per_tap,"rays":b.rays,"march_steps_per_ray":b.march_steps_per_ray,"refinement_per_ray":b.refinements_per_ray,"medium_intervals":b.medium_intervals,"temporal_clamp_neighbors":b.temporal_clamp_neighbors},"adapter":adapter,"fxc_manifest_sha256":sha,"exact_matched_source":true,"actual_frames":frames,"gpu_timing":null,"fps":null,"physical_gpu":false,"game":false,"production_preset":false})
        }).collect::<Vec<_>>();
        let files = NAMES[..12]
            .iter()
            .zip(data.iter().chain([&manifest]))
            .map(|(name, data)| json!({"file":name,"bytes":data.len(),"sha256":sha256_hex(data)}))
            .collect::<Vec<_>>();
        let v = json!({"schema":1,"scope":"owned_native_warp_profile_matrix_visual_only","matrix":verify::name(e),"effect":e.name(),"capture_utc_unix_seconds":1,"capture_utc_subsec_nanos":0,
            "source_semantics":"same verified actual native final-frame upstream source and four immutable current-frame readback snapshots; earlier active frames are hashes/metadata only; not a whole-engine off benchmark",
            "extent":[32,24],"generation":1,"frame":s.seq,"submission":s.seq,"clock_ns":s.clock,"camera_cut":false,"origin_bits":s.origin,"projection_bits":s.projection,
            "actual_source_inputs_sha256":input_sha,"actual_original_sha256":original_sha,"active_frames_per_mode":n,"raw_format":"top_left_RGBA32F_little_endian_exact_bits","preview_format":"top_down_BGRA8_BMP_V4_Reinhard_IEC_sRGB_once_straight_alpha",
            "adapter":adapter,"test_executable_sha256":"a".repeat(64),"shader_manifest_sha256":sha,"programs":program_rows,"profiles":profiles,"files":files,"alpha_raw_equal":true,"physical_gpu":false,"game":false,"gpu_timing":null,"fps":null,"production_preset":false,"whole_test_or_release_acceptance":false});
        Self {
            v,
            manifest,
            programs,
            data,
        }
    }
    fn check(&self) -> Result<verify::ResultMatrix, String> {
        self.check_bytes(&serde_json::to_vec(&self.v).unwrap())
    }
    fn check_bytes(&self, receipt: &[u8]) -> Result<verify::ResultMatrix, String> {
        let programs = self.programs.iter().map(Vec::as_slice).collect::<Vec<_>>();
        verify::verify(Evidence {
            receipt,
            manifest: &self.manifest,
            trusted_manifest: &self.manifest,
            programs: &programs,
            data: std::array::from_fn(|i| self.data[i].as_slice()),
        })
    }
    fn rehash_source(&mut self) {
        let sha = sha256_hex(&self.data[10]);
        self.v["actual_source_inputs_sha256"] = json!(sha);
        self.v["files"][10]["sha256"] = json!(sha);
        self.v["files"][10]["bytes"] = json!(self.data[10].len());
        for p in self.v["profiles"].as_array_mut().unwrap() {
            p["actual_frames"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap()["input_sha256"] = json!(sha);
        }
    }
}
#[test]
fn all_nine_closed_profile_groups_format_only() {
    for effect in Effect::ALL
        .into_iter()
        .filter(|e| Profile::Natural.plan(*e).is_some())
    {
        let f = Fixture::new(effect);
        let r = f.check().unwrap_or_else(|e| panic!("{effect:?}: {e}"));
        assert_eq!(r.name, verify::name(effect));
        assert_eq!(r.changed_pixels, [768; 4]);
    }
}
#[test]
fn rejects_mismatched_closed_receipt_source_and_images_even_with_rehashed_packet() {
    let e = Effect::Water;
    let f = Fixture::new(e);
    let receipt = serde_json::to_string(&f.v).unwrap();
    let duplicate = receipt.replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1);
    assert!(f.check_bytes(duplicate.as_bytes()).is_err());
    let duplicate = receipt.replacen(
        "\"backend\":\"warp\"",
        "\"backend\":\"warp\",\"backend\":\"warp\"",
        1,
    );
    assert!(f.check_bytes(duplicate.as_bytes()).is_err());
    for (path, value) in [
        ("/physical_gpu", json!(true)),
        ("/fps", json!(60)),
        ("/profiles/1/mode", json!("natural")),
        ("/profiles/0/actual_frames/2/clock_ns", json!(6)),
        ("/profiles/0/actual_frames/2/changed_rgb_pixels", json!(1)),
        (
            "/profiles/0/actual_frames/0/input_sha256",
            json!("b".repeat(64)),
        ),
        ("/profiles/0/structural_bounds/dispatches", json!(2)),
        ("/files/11/bytes", json!(0)),
        (
            "/profiles/0/actual_frames/2/output_sha256",
            json!("b".repeat(64)),
        ),
        ("/programs/0/sha256", json!("b".repeat(64))),
    ] {
        let mut f = Fixture::new(e);
        *f.v.pointer_mut(path).unwrap() = value;
        assert!(f.check().is_err(), "{path}");
    }
    let mut f = Fixture::new(e);
    f.v["profiles"][0]["unexpected"] = json!(true);
    assert!(f.check().is_err());
    for offset in [0, 76, 80, 85, 89] {
        let mut f = Fixture::new(e);
        f.data[10][offset] ^= 1;
        f.rehash_source();
        assert!(f.check().is_err(), "packet {offset}");
    }
    let mut f = Fixture::new(e);
    f.data[10][93..97].copy_from_slice(&f32::NAN.to_le_bytes());
    f.rehash_source();
    assert!(f.check().is_err());
    let mut f = Fixture::new(e);
    f.data[10].push(0);
    f.rehash_source();
    assert!(f.check().is_err());
    let mut f = Fixture::new(e);
    let len = f.data[10].len();
    f.data[10][len - 4..].copy_from_slice(&0f32.to_le_bytes());
    f.rehash_source();
    assert!(f.check().is_err());
    let mut f = Fixture::new(e);
    f.data[1][122] ^= 1;
    assert!(f.check().is_err());
    let mut f = Fixture::new(e);
    f.data[2][12..16].copy_from_slice(&0f32.to_le_bytes());
    assert!(f.check().is_err());
}
#[test]
fn rejects_rehashed_different_nonprofile_and_wrong_temporal_geometry_wires() {
    let e = Effect::Ao;
    for (extra, offset) in [(false, 4), (false, 6), (true, 8), (true, 14)] {
        let mut f = Fixture::new(e);
        let mut b = wire(e, Profile::Performance.plan(e).unwrap(), 2);
        let bytes = if extra { &mut b.1 } else { &mut b.0 };
        bytes[offset * 4] ^= 1;
        let row = &mut f.v["profiles"][1]["actual_frames"][2];
        let (key, sha) = if extra {
            ("extra_wire_le_hex", "extra_wire_sha256")
        } else {
            ("wire_le_hex", "wire_sha256")
        };
        row[key] = json!(hex(bytes));
        row[sha] = json!(sha256_hex(bytes));
        assert!(f.check().is_err(), "{extra} {offset}");
    }
}

#[test]
fn exact_ao_wire_matches_original_typed_host_encoder() {
    use std::num::NonZeroU64;
    let p = Profile::Natural.plan(Effect::Ao).unwrap();
    let scene = verify::scene(Effect::Ao, 2);
    let f = ao::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::MIN,
            frame: NonZeroU64::new(scene.seq).unwrap(),
            submission: NonZeroU64::new(scene.seq).unwrap(),
        },
        extent: [32, 24],
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin: [0.41, 0.06, 0.],
        clock_ns: 33_333_333,
        camera_cut: false,
        projection: ao::Projection {
            near: 0.5,
            far: 20.,
            tan_half_fov: [0.72, 0.54],
        },
        settings: ao::Settings {
            radius_m: 1.5,
            angular_bias: 0.04,
            strength: 0.625,
            quality: ao::Quality::Balanced,
        },
    };
    let (b, _) = verify::expected_wires(Effect::Ao, p, 2).unwrap();
    assert_eq!(b, f.march_constants().unwrap());
    assert!(
        ao::Frame {
            settings: ao::Settings {
                radius_m: 0.,
                ..f.settings
            },
            ..f
        }
        .march_constants()
        .is_err()
    );
}
#[test]
fn rejects_same_malformed_nonprofile_constants_across_all_four_rehashed_modes() {
    // All four rows and all earlier frame receipts are altered coherently,
    // simulating a consistent hash chain with impossible authored controls.
    for (effect, extra, offset, bad) in [
        (Effect::Ao, false, 4, f32::NAN.to_bits()),
        (Effect::Ao, false, 4, 0),
        (Effect::Ao, true, 11, 1),
        (Effect::Ssr, false, 4, 0),
        (Effect::Diffuse, true, 15, 0),
        (Effect::Contact, false, 10, 1),
        (Effect::Fog, false, 9, f32::NAN.to_bits()),
        (Effect::Water, false, 5, 0),
        (Effect::Material, false, 11, 1),
        (Effect::Weather, false, 15, 1),
        (Effect::CloudShadow, true, 5, 1),
        (Effect::CloudShadow, false, 4, f32::NAN.to_bits()),
    ] {
        let mut f = Fixture::new(effect);
        for (row, mode) in f.v["profiles"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(Profile::ALL)
        {
            for (i, frame) in row["actual_frames"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                let mut b = wire(effect, mode.plan(effect).unwrap(), i);
                let bytes = if extra { &mut b.1 } else { &mut b.0 };
                bytes[offset * 4..(offset + 1) * 4].copy_from_slice(&bad.to_le_bytes());
                let (hex_field, sha_field) = if extra {
                    ("extra_wire_le_hex", "extra_wire_sha256")
                } else {
                    ("wire_le_hex", "wire_sha256")
                };
                frame[hex_field] = json!(hex(bytes));
                frame[sha_field] = json!(sha256_hex(bytes));
            }
        }
        assert!(f.check().is_err(), "{effect:?} {extra} {offset} {bad}");
    }
}

#[test]
fn all_closed_wires_match_original_typed_host_encoders() {
    // Abstract test-only view IDs exercise the original CPU planning/encoding
    // functions. No COM object, GPU operation, native capture or execution
    // receipt is constructed; this is only an independent wire parity oracle.
    use ao::Format::{DepthR32Float as D, Float4 as F};
    use gge_shader_pack::{
        cloud, cloud_shadow, contact, diffuse, fog, material, ssr, water, weather_light as wl,
    };
    use policy::Tier;
    use std::num::NonZeroU64;
    macro_rules! quality {
        ($m:ident,$p:expr) => {
            match $p.tier {
                Tier::Low | Tier::Fixed => $m::Quality::Low,
                Tier::Balanced => $m::Quality::Balanced,
                Tier::High => $m::Quality::High,
            }
        };
    }
    macro_rules! proof {
        ($m:ident,$g:expr,$r:ident,$id:literal,$fmt:expr) => {
            $m::Proven {
                stamp: $g.stamp,
                role: $m::Role::$r,
                view: ao::View {
                    resource: NonZeroU64::new($id).unwrap(),
                    format: $fmt,
                    extent: $g.extent,
                    samples: 1,
                    mip: 0,
                    slice: 0,
                },
            }
        };
    }
    fn geom(e: Effect, i: usize, p: Plan) -> ao::Frame {
        let s = verify::scene(e, i);
        let id = NonZeroU64::new(s.seq).unwrap();
        ao::Frame {
            stamp: ao::Stamp {
                generation: NonZeroU64::MIN,
                frame: id,
                submission: id,
            },
            extent: [32, 24],
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: s.origin.map(f32::from_bits),
            clock_ns: s.clock,
            camera_cut: false,
            projection: ao::Projection {
                near: 0.5,
                far: 20.,
                tan_half_fov: [0.72, 0.54],
            },
            settings: ao::Settings {
                radius_m: 1.5,
                angular_bias: 0.04,
                strength: if e == Effect::Ao {
                    p.primary.unwrap()
                } else {
                    1.
                },
                quality: if e == Effect::Ao {
                    quality!(ao, p)
                } else {
                    ao::Quality::Low
                },
            },
        }
    }
    for profile in Profile::ALL {
        let mut fog_planner = fog::Planner::default();
        let mut water_planner = water::Planner::default();
        let mut weather_planner = wl::Planner::default();
        for effect in Effect::ALL
            .into_iter()
            .filter(|e| profile.plan(*e).is_some())
        {
            let p = profile.plan(effect).unwrap();
            let strength = p.primary.unwrap_or(0.);
            let secondary = p.secondary.unwrap_or(0.);
            for i in 0..verify::frames(effect) {
                let g = geom(effect, i, p);
                let old = (i > 0).then(|| geom(effect, i - 1, p));
                let weather = |target| wl::Frame {
                    geometry: g,
                    solar_ns: 12 * 3600 * wl::SECOND_NS,
                    target: Some(if i == 0 { wl::Weather::Clear } else { target }),
                    duration_ns: 10 * wl::SECOND_NS,
                };
                let actual = match effect {
                    Effect::Ao => {
                        let input = ao::Inputs {
                            original: proof!(ao, g, OriginalLinear, 1, F),
                            ambient: proof!(ao, g, OwnedDiffuseAmbient, 2, F),
                            depth: proof!(ao, g, NativeDepthLess, 3, D),
                            normal: proof!(ao, g, WorldNormalValid, 4, F),
                            motion: Some(proof!(ao, g, PreviousUvMotionStatus, 5, F)),
                        };
                        let ao::Action::Active(w) = ao::select(true, g, Some(input), old).unwrap()
                        else {
                            panic!("AO plan")
                        };
                        (
                            w.current().march_constants().unwrap().to_vec(),
                            w.resolve_constants().to_vec(),
                        )
                    }
                    Effect::Ssr => {
                        let settings = ssr::Settings {
                            distance_m: 8.,
                            thickness_m: 0.25,
                            strength,
                            quality: quality!(ssr, p),
                        };
                        let f = ssr::Frame {
                            geometry: g,
                            settings,
                        };
                        let input = ssr::Inputs {
                            depth: proof!(ssr, g, Depth, 1, D),
                            normal: proof!(ssr, g, WorldNormal, 2, F),
                            material: proof!(ssr, g, Material, 3, F),
                            base: proof!(ssr, g, LinearBase, 4, F),
                            motion: Some(proof!(ssr, g, Motion, 5, F)),
                        };
                        let ssr::Action::Trace(w) = ssr::select(
                            true,
                            f,
                            Some(input),
                            old.map(|geometry| ssr::Frame { geometry, settings }),
                        )
                        .unwrap() else {
                            panic!("SSR plan")
                        };
                        (
                            w.current().trace_constants().unwrap().to_vec(),
                            w.resolve_constants().to_vec(),
                        )
                    }
                    Effect::Diffuse => {
                        let settings = diffuse::Settings {
                            radius_m: 3.75,
                            thickness_m: 0.16,
                            bounce: strength,
                            sky: secondary,
                            quality: quality!(diffuse, p),
                        };
                        let f = diffuse::Frame {
                            geometry: g,
                            settings,
                        };
                        let input = diffuse::Inputs {
                            depth: proof!(diffuse, g, Depth, 1, D),
                            normal: proof!(diffuse, g, WorldNormal, 2, F),
                            direct: proof!(diffuse, g, DirectRadiance, 3, F),
                            albedo: proof!(diffuse, g, DiffuseAlbedo, 4, F),
                            sky: proof!(diffuse, g, ExplicitSky, 5, F),
                            base: proof!(diffuse, g, LinearBase, 6, F),
                            motion: Some(proof!(diffuse, g, Motion, 7, F)),
                        };
                        let diffuse::Action::Gather(w) = diffuse::select(
                            true,
                            f,
                            Some(input),
                            old.map(|geometry| diffuse::Frame { geometry, settings }),
                        )
                        .unwrap() else {
                            panic!("GI plan")
                        };
                        (
                            w.current().gather_constants().unwrap().to_vec(),
                            w.resolve_constants().to_vec(),
                        )
                    }
                    Effect::Contact => {
                        let settings = contact::Settings {
                            to_light: [0., 0.6, -0.8],
                            distance_m: 1.75,
                            thickness_m: 0.16,
                            strength,
                            quality: quality!(contact, p),
                        };
                        let f = contact::Frame {
                            geometry: g,
                            settings,
                        };
                        let input = contact::Inputs {
                            depth: proof!(contact, g, Depth, 1, D),
                            normal: proof!(contact, g, WorldNormal, 2, F),
                            mask: proof!(contact, g, ReceiverCasterMask, 3, F),
                            direct: proof!(contact, g, DirectLight, 4, F),
                            base: proof!(contact, g, LinearBase, 5, F),
                            motion: Some(proof!(contact, g, Motion, 6, F)),
                        };
                        let contact::Action::Trace(w) = contact::select(
                            true,
                            f,
                            Some(input),
                            old.map(|geometry| contact::Frame { geometry, settings }),
                        )
                        .unwrap() else {
                            panic!("contact plan")
                        };
                        (
                            w.current().trace_constants().unwrap().to_vec(),
                            w.resolve_constants().to_vec(),
                        )
                    }
                    Effect::Fog => {
                        let f = fog::Frame {
                            weather: weather(wl::Weather::Fog),
                            settings: fog::Settings {
                                density_scale: strength,
                                max_distance: 80.,
                                base_height: 0.,
                                anisotropy: 0.35,
                                quality: quality!(fog, p),
                            },
                            light: fog::Light {
                                to_sun: [0., 0.6, -0.8],
                                direct: [2., 1.5, 1.],
                                ambient: [0.3, 0.4, 0.8],
                            },
                        };
                        let input = fog::Inputs {
                            original: proof!(fog, g, Original, 1, F),
                            background: proof!(fog, g, Background, 2, F),
                            back_depth: proof!(fog, g, BackDepth, 3, D),
                            front: proof!(fog, g, Front, 4, F),
                            front_depth: proof!(fog, g, FrontDepth, 5, D),
                            mask: proof!(fog, g, Mask, 6, F),
                        };
                        let fog::Action::Apply(w) = fog_planner.plan(true, f, Some(input)).unwrap()
                        else {
                            panic!("fog plan")
                        };
                        fog_planner.commit(w).unwrap();
                        (w.constants().to_vec(), vec![])
                    }
                    Effect::Water => {
                        let f = water::Frame {
                            weather: weather(wl::Weather::Rain),
                            settings: water::Settings {
                                water_strength: strength,
                                wetness_strength: secondary,
                                max_distance: 10.,
                                thickness: 0.35,
                                absorption: [0.18, 0.08, 0.035],
                                quality: quality!(water, p),
                            },
                            light: water::Light {
                                to_sun: [0., 0.8, -0.6],
                                radiance: [2., 1.5, 1.],
                            },
                        };
                        let input = water::Inputs {
                            original: proof!(water, g, Original, 1, F),
                            surface_depth: proof!(water, g, SurfaceDepth, 2, D),
                            surface_normal: proof!(water, g, SurfaceNormal, 3, F),
                            material: proof!(water, g, Material, 4, F),
                            diffuse: proof!(water, g, Diffuse, 5, F),
                            background_depth: proof!(water, g, BackgroundDepth, 6, D),
                            background_normal: proof!(water, g, BackgroundNormal, 7, F),
                            background_color: proof!(water, g, BackgroundColor, 8, F),
                        };
                        let water::Action::Apply(w) =
                            water_planner.plan(true, f, Some(input)).unwrap()
                        else {
                            panic!("water plan")
                        };
                        water_planner.commit(w).unwrap();
                        (w.constants().to_vec(), vec![])
                    }
                    Effect::Material => {
                        let f = material::Frame {
                            geometry: g,
                            strength,
                            light: material::Light {
                                to_light: [0., 0.6, -0.8],
                                direct: [2., 1.5, 1.],
                                ambient: [0.3, 0.4, 0.5],
                            },
                        };
                        let input = material::Inputs {
                            original: proof!(material, g, Original, 1, F),
                            depth: proof!(material, g, Depth, 2, D),
                            normal: proof!(material, g, Normal, 3, F),
                            material: proof!(material, g, Material, 4, F),
                            albedo: proof!(material, g, Albedo, 5, F),
                            old_direct: proof!(material, g, OldDirect, 6, F),
                            old_ambient: proof!(material, g, OldAmbient, 7, F),
                            skin: proof!(material, g, Skin, 8, F),
                        };
                        let material::Action::Apply(w) = material::Planner::default()
                            .plan(true, f, Some(input))
                            .unwrap()
                        else {
                            panic!("material plan")
                        };
                        (w.constants().to_vec(), vec![])
                    }
                    Effect::Weather => {
                        let input = wl::Inputs {
                            base: proof!(wl, g, Base, 1, F),
                            direct: proof!(wl, g, Direct, 2, F),
                            ambient: proof!(wl, g, Ambient, 3, F),
                            sky: proof!(wl, g, ExplicitSky, 4, F),
                            mask: proof!(wl, g, Mask, 5, F),
                            depth: proof!(wl, g, Depth, 6, D),
                        };
                        let wl::Action::Apply(w) = weather_planner
                            .plan(true, weather(wl::Weather::Rain), Some(input))
                            .unwrap()
                        else {
                            panic!("weather plan")
                        };
                        weather_planner.commit(w).unwrap();
                        (w.constants().unwrap().to_vec(), vec![])
                    }
                    Effect::CloudShadow => {
                        use cloud::temporal;
                        let q = quality!(temporal, p);
                        let params = cloud::weather::Parameters {
                            cloud: cloud::Settings {
                                origin: g.origin,
                                time_seconds: 0.,
                                box_min: [-1.6, 2., 3.7],
                                box_max: [1.6, 5., 6.4],
                                extinction_per_meter: 0.65,
                                variation: 0.65,
                                wind: [0.85, 0.28],
                                noise_scale: 0.45,
                                sun_direction: [0., 1., 0.],
                                anisotropy: 0.35,
                                sun_radiance: [2., 1.5, 1.],
                                ambient: [0.3, 0.4, 0.5],
                                steps: q.steps(),
                                seed: 0x1234_5678,
                            },
                            weather: cloud::weather::Blend::endpoint(
                                cloud::weather::Profile::Storm,
                            ),
                        };
                        let f = cloud_shadow::Frame {
                            geometry: g,
                            volume: temporal::Frame {
                                generation: 1,
                                sequence: 2,
                                extent: g.extent,
                                camera: temporal::Camera {
                                    origin: g.origin,
                                    right: [1., 0., 0.],
                                    up: [0., 1., 0.],
                                    forward: [0., 0., 1.],
                                    tan_half_fov: g.projection.tan_half_fov,
                                },
                                params,
                                quality: q,
                                cut: false,
                            },
                            strength,
                        };
                        let input = cloud_shadow::Inputs {
                            original: proof!(cloud_shadow, g, Original, 1, F),
                            direct: proof!(cloud_shadow, g, Direct, 2, F),
                            depth: proof!(cloud_shadow, g, Depth, 3, D),
                            normal: proof!(cloud_shadow, g, Normal, 4, F),
                            mask: proof!(cloud_shadow, g, Mask, 5, F),
                        };
                        let cloud_shadow::Action::Apply(w) = cloud_shadow::Planner::default()
                            .plan(true, f, Some(input))
                            .unwrap()
                        else {
                            panic!("cloud plan")
                        };
                        let (a, b) = w.constants().unwrap();
                        (a.to_vec(), b.to_vec())
                    }
                    _ => unreachable!(),
                };
                assert_eq!(
                    verify::expected_wires(effect, p, i).unwrap(),
                    actual,
                    "{effect:?} {profile:?} frame{i}"
                );
            }
        }
    }
}
