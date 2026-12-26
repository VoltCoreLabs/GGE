//! Actual odd-size WARP HDR bloom. Reuses the existing private device, F4
//! texture/arena/readback/state helpers. No actual game or timing claim.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    BLOOM_CONSTANT_BYTES, BloomConstants, BloomControlError, BloomRecipe, BloomStage,
};
use gge_shader_pack::{
    Layout, bloom, offline_manifest,
    preview::{Evidence, FrameKey, ProducerStage, View, ViewFormat},
    verify_bloom_owned_bundle,
};
use std::{ffi::CString, fs, io::Write as _, path::PathBuf};
const ON: PlanId = PlanId(19);
const PASSES: [PassId; 4] = [PassId(10), PassId(11), PassId(12), PassId(13)];
const STAGES: [BloomStage; 4] = [
    BloomStage::Extract,
    BloomStage::Horizontal,
    BloomStage::Vertical,
    BloomStage::Compose,
];
const HALF: [u32; 2] = [W.div_ceil(2), H.div_ceil(2)];
const HLSL_BLOOM: &[u8] = include_bytes!("../../../../shaders/post/owned_bloom_cs.hlsl");
fn half(domain: Domain) -> Shape {
    Shape {
        width: HALF[0],
        height: HALF[1],
        samples: 1,
        format: Format::Rgba32Float,
        domain,
    }
}
fn bloom_plan(active: bool, wrong_original: bool) -> CheckedExecutionPlan {
    let resources = [
        Resource {
            id: ResourceId(0),
            shape: SHAPE,
            storage: Storage::Input { backing: 10 },
        },
        Resource {
            id: ResourceId(1),
            shape: half(Domain::BloomBrightHalf),
            storage: Storage::Retained,
        },
        Resource {
            id: ResourceId(2),
            shape: half(Domain::BloomHorizontalHalf),
            storage: Storage::Retained,
        },
        Resource {
            id: ResourceId(3),
            shape: half(Domain::BloomVerticalHalf),
            storage: Storage::Retained,
        },
        Resource {
            id: ResourceId(4),
            shape: SHAPE,
            storage: Storage::Retained,
        },
        Resource {
            id: ResourceId(5),
            shape: SHAPE,
            storage: Storage::Input { backing: 11 },
        },
    ];
    let ports = resources.map(|r| Port {
        id: r.id,
        expected: r.shape,
    });
    let final_reads = [ports[if wrong_original { 5 } else { 0 }], ports[3]];
    let v = Variant::new(u8::from(active)).unwrap();
    let on = Variants::only(Variant::new(1).unwrap());
    let passes = [
        Pass {
            id: PASSES[0],
            name: "soft knee ceil half",
            reads: &ports[0..1],
            writes: &ports[1..2],
            after: &[],
            variants: on,
        },
        Pass {
            id: PASSES[1],
            name: "horizontal half",
            reads: &ports[1..2],
            writes: &ports[2..3],
            after: &[],
            variants: on,
        },
        Pass {
            id: PASSES[2],
            name: "vertical half",
            reads: &ports[2..3],
            writes: &ports[3..4],
            after: &[],
            variants: on,
        },
        Pass {
            id: PASSES[3],
            name: "bounded hdr compose",
            reads: &final_reads,
            writes: &ports[4..5],
            after: &[],
            variants: on,
        },
    ];
    let exports = [ResourceId(if active { 4 } else { 0 })];
    let compiled = compile(&resources, &passes, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        if active { ON } else { OFF },
        if active {
            Mode::Execute
        } else {
            Mode::Bypass {
                original: ResourceId(0),
            }
        },
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn compiled(d: &ID3D11Device) -> [ID3D11ComputeShader; 4] {
    // One fresh test-owned directory, the exact four strict compiler outputs
    // are used for their closed manifest, native reflection and native shaders.
    struct Bundle(PathBuf);
    impl Drop for Bundle {
        fn drop(&mut self) {
            for spec in Layout::BloomOwnedLab.specs() {
                let _ = fs::remove_file(self.0.join(spec.file));
            }
            let _ = fs::remove_file(self.0.join("manifest.json"));
            let _ = fs::remove_dir(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "gge-bloom-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let dir = Bundle(path);
    let mut originals = Vec::new();
    for spec in Layout::BloomOwnedLab.specs() {
        let entry = CString::new(spec.entry).unwrap();
        let (mut code, mut diagnostic) = (None, None);
        if let Err(e) = unsafe {
            D3DCompile(
                HLSL_BLOOM.as_ptr().cast(),
                HLSL_BLOOM.len(),
                s!("gge-owned-bloom.hlsl"),
                None,
                None::<&ID3DInclude>,
                PCSTR(entry.as_ptr().cast()),
                s!("cs_5_0"),
                D3DCOMPILE_ENABLE_STRICTNESS
                    | D3DCOMPILE_OPTIMIZATION_LEVEL3
                    | D3DCOMPILE_WARNINGS_ARE_ERRORS,
                0,
                &mut code,
                Some(&mut diagnostic),
            )
        } {
            let detail = diagnostic.map(|b| unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    b.GetBufferPointer().cast::<u8>(),
                    b.GetBufferSize(),
                ))
                .into_owned()
            });
            panic!("actual bloom {} compile {e:?} {detail:?}", spec.entry);
        }
        let code = code.unwrap();
        let bytes = unsafe {
            std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
        };
        fs::File::create_new(dir.0.join(spec.file))
            .unwrap()
            .write_all(bytes)
            .unwrap();
        originals.push(bytes.to_vec());
    }
    let manifest = offline_manifest(&dir.0, Layout::BloomOwnedLab).unwrap();
    fs::File::create_new(dir.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let pack = verify_bloom_owned_bundle(&dir.0).unwrap();
    let verified = [pack.extract, pack.horizontal, pack.vertical, pack.compose];
    std::array::from_fn(|i| {
        let bytes = &verified[i];
        assert_eq!(&**bytes, originals[i]);
        let mut raw = std::ptr::null_mut();
        unsafe {
            D3DReflect(
                bytes.as_ptr().cast(),
                bytes.len(),
                &ID3D11ShaderReflection::IID,
                &mut raw,
            )
            .unwrap()
        }
        assert!(!raw.is_null());
        let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
        let mut desc = D3D11_SHADER_DESC::default();
        unsafe { reflection.GetDesc(&mut desc).unwrap() }
        let compose = i == 3;
        assert_eq!(
            (desc.Version, desc.ConstantBuffers, desc.BoundResources),
            (0x0005_0050, 1, if compose { 4 } else { 3 })
        );
        let (mut x, mut y, mut z) = (0, 0, 0);
        assert_eq!(
            unsafe { reflection.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) },
            64
        );
        assert_eq!([x, y, z], [8, 8, 1]);
        let cb = unsafe {
            reflection
                .GetConstantBufferByName(s!("BloomConstants"))
                .unwrap()
        };
        let mut info = D3D11_SHADER_BUFFER_DESC::default();
        unsafe { cb.GetDesc(&mut info).unwrap() }
        assert_eq!(
            (info.Size, info.Variables),
            (BLOOM_CONSTANT_BYTES as u32, 2)
        );
        for (name, offset, ty) in [
            (s!("ThresholdKneeStrengthReserved"), 0, D3D_SVT_FLOAT),
            (s!("FullExtentRadiusReserved"), 16, D3D_SVT_UINT),
        ] {
            let member = unsafe { cb.GetVariableByName(name).unwrap() };
            let mut v = D3D11_SHADER_VARIABLE_DESC::default();
            let mut t = D3D11_SHADER_TYPE_DESC::default();
            unsafe {
                member.GetDesc(&mut v).unwrap();
                member.GetType().unwrap().GetDesc(&mut t).unwrap();
            }
            assert_eq!(
                (v.StartOffset, v.Size, t.Class, t.Type, t.Rows, t.Columns),
                (offset, 16, D3D_SVC_VECTOR, ty, 1, 4)
            );
        }
        let mut bindings = vec![
            (s!("BloomConstants"), D3D_SIT_CBUFFER, 0),
            (s!("Input0"), D3D_SIT_TEXTURE, 0),
            (s!("Output0"), D3D_SIT_UAV_RWTYPED, 0),
        ];
        if compose {
            bindings.push((s!("Input1"), D3D_SIT_TEXTURE, 1));
        }
        for (name, ty, slot) in bindings {
            let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
            unsafe {
                reflection
                    .GetResourceBindingDescByName(name, &mut b)
                    .unwrap()
            }
            assert_eq!((b.Type, b.BindPoint, b.BindCount), (ty, slot, 1));
            if ty != D3D_SIT_CBUFFER {
                assert_eq!(
                    (b.Dimension, b.ReturnType),
                    (D3D_SRV_DIMENSION_TEXTURE2D, D3D_RETURN_TYPE_FLOAT)
                );
            }
        }
        let mut result = None;
        unsafe {
            d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut result))
                .unwrap()
        };
        result.unwrap()
    })
}
// Independent f64 oracle. All three half images are calculated from the
// authored input, not any GPU-observed intermediate or reported stage.
fn valid(p: [f32; 4]) -> bool {
    // Raw source admission is exact even if the native caller uses DAZ.
    // The following color arithmetic itself remains independent f64.
    let bounded = |x: f32, cap: f32| {
        let v = x.to_bits();
        let m = v & 0x7fff_ffff;
        (v & 0x8000_0000 == 0 || m == 0) && m <= cap.to_bits()
    };
    p[..3].iter().all(|&x| bounded(x, 64.)) && bounded(p[3], 1.)
}

fn reference(chart: &[[f32; 4]], controls: bloom::Controls) -> ([Vec<[f64; 3]>; 3], Vec<[f64; 3]>) {
    let (threshold, knee, strength, radius) = controls.parameters();
    let (t, k, s) = (f64::from(threshold), f64::from(knee), f64::from(strength));
    let size = radius.half_pixel_radius() as i32;
    let [hw, hh] = HALF.map(|v| v as usize);
    let full = [W as usize, H as usize];
    let mut bright = vec![[0.; 3]; hw * hh];
    for hy in 0..hh {
        for hx in 0..hw {
            let mut n = 0;
            for y in 2 * hy..(2 * hy + 2).min(full[1]) {
                for x in 2 * hx..(2 * hx + 2).min(full[0]) {
                    n += 1;
                    let p = chart[y * full[0] + x];
                    if !valid(p) {
                        continue;
                    }
                    let rgb = [p[0], p[1], p[2]].map(f64::from);
                    let y = rgb
                        .into_iter()
                        .zip([0.2126, 0.7152, 0.0722])
                        .map(|(x, w)| x * w)
                        .sum::<f64>();
                    let delta = y - t;
                    let excess = if k == 0. || delta >= k {
                        delta.max(0.)
                    } else if delta <= -k {
                        0.
                    } else {
                        (delta + k).powi(2) / (4. * k)
                    };
                    let factor = if y > 0. {
                        (excess / y).clamp(0., 1.)
                    } else {
                        0.
                    };
                    for (to, x) in bright[hy * hw + hx].iter_mut().zip(rgb) {
                        *to += x * factor;
                    }
                }
            }
            bright[hy * hw + hx]
                .iter_mut()
                .for_each(|v| *v /= f64::from(n));
        }
    }
    let blur = |src: &[[f64; 3]], horizontal: bool| {
        (0..hw * hh)
            .map(|p| {
                let x = (p % hw) as i32;
                let y = (p / hw) as i32;
                let mut result = [0.; 3];
                let mut total = 0.;
                for j in -size..=size {
                    let weight = f64::from(size + 1 - j.abs());
                    total += weight;
                    let xx = (x + if horizontal { j } else { 0 }).clamp(0, hw as i32 - 1) as usize;
                    let yy = (y + if horizontal { 0 } else { j }).clamp(0, hh as i32 - 1) as usize;
                    for (to, v) in result.iter_mut().zip(src[yy * hw + xx]) {
                        *to += v * weight;
                    }
                }
                result.map(|v| v / total)
            })
            .collect::<Vec<_>>()
    };
    let horizontal = blur(&bright, true);
    let vertical = blur(&horizontal, false);
    let result = chart
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let rgb = [p[0], p[1], p[2]].map(f64::from);
            if !valid(p) {
                return rgb;
            }
            let xy = [i % full[0], i / full[0]];
            let half = [hw, hh];
            let pos = std::array::from_fn::<_, 2, _>(|j| {
                (((xy[j] as f64 + 0.5) / full[j] as f64) * half[j] as f64 - 0.5)
                    .clamp(0., (half[j] - 1) as f64)
            });
            let lo = pos.map(|p| p.floor() as usize);
            let hi = std::array::from_fn::<_, 2, _>(|j| (lo[j] + 1).min(half[j] - 1));
            let f = std::array::from_fn::<_, 2, _>(|j| pos[j] - lo[j] as f64);
            let mut sum = [0.; 3];
            for (x, wx) in [(lo[0], 1. - f[0]), (hi[0], f[0])] {
                for (y, wy) in [(lo[1], 1. - f[1]), (hi[1], f[1])] {
                    for (to, v) in sum.iter_mut().zip(vertical[y * hw + x]) {
                        *to += v * wx * wy;
                    }
                }
            }
            std::array::from_fn(|j| (rgb[j] + s * sum[j]).min(64.))
        })
        .collect();
    ([bright, horizontal, vertical], result)
}
fn exact(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}
fn consume(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    receipt: &gge_gfx_d3d11::graph_executor::NativeFrameReceipt<'_>,
    consumer: &Tex,
    expected: &ID3D11Texture2D,
) {
    let mut exports = receipt.exports();
    let output = exports.next().unwrap();
    assert!(exports.next().is_none());
    assert_eq!(identity(output.texture()), identity(expected));
    assert_ne!(identity(output.texture()), identity(&consumer.texture));
    unsafe {
        c.CopyResource(&consumer.texture, output.texture());
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
}
#[test]
fn actual_owned_hdr_bloom_odd_half_soft_knee_and_zero_route() {
    let (d, c) = device();
    let ep = epoch(1);
    let original = texture(&d);
    let consumer = texture(&d);
    let chart = [
        [-0., 0., 0., -0.],
        [0.75, 0.75, 0.75, 0.7],
        [0.1, 0.1, 0.1, 0.3],
        [8., 2., 1., 0.9],
        [2., 0.2, 6., 0.5],
        [0.2, 0.2, 0.2, 0.2],
        [0.1, 0., 0., 0.4],
        [-f32::from_bits(1), 5., 8., 0.6],
        [64., 64., 64., 1.],
        [65., 2., 3., 0.1],
        [0., -0., 0., 0.35],
        [0., 0., 12., 0.],
        [8., 8., 8., -0.01],
        [3., 0.3, 0.2, 0.75],
        [0., 16., 2., 0.25],
    ];
    assert_eq!(chart.len(), (W * H) as usize);
    upload(&c, &original, &chart);
    let source = View {
        resource: NonZeroU64::new(identity(&original.texture) as u64).unwrap(),
        format: ViewFormat::Rgba32Float,
        extent: [W, H],
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    };
    let frame = |n| FrameKey {
        device_generation: NonZeroU64::new(ep.device_generation).unwrap(),
        frame_id: NonZeroU64::new(n).unwrap(),
    };
    let binding = |n| NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(10),
        source: Source::Input {
            texture: &original.texture,
            srv: &original.srv,
            producer_epoch: ep,
            producer_submission: n,
        },
    };
    // Cold OFF and effective precision-zero before any optional GPU work.
    let mut off = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![bloom_plan(false, false)], &[]).unwrap()
    };
    for (i, (enabled, params)) in [
        (false, None),
        (
            true,
            Some(bloom::Controls::new(1., 0.5, f32::from_bits(1), bloom::Radius::Small).unwrap()),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as u64 + 1;
        assert_eq!(
            bloom::select(enabled, params, frame(n), source, None),
            Ok(bloom::Action::Original)
        );
        let inputs = [binding(n)];
        let receipt = unsafe { off.execute_frame(OFF, ep, n, None, &inputs).unwrap() };
        assert!(receipt.logical().bypass());
        consume(&d, &c, &receipt, &consumer, &original.texture);
        assert!(exact(&read(&d, &c, &consumer.texture), &chart));
        assert_eq!((off.issued_dispatches(), off.issued_draws()), (0, 0));
    }
    drop(off);
    let shaders = compiled(&d);
    let controls = unsafe { BloomConstants::new(&c, ep, [W, H]).unwrap() };
    let recipes: [PassRecipe; 4] = std::array::from_fn(|i| {
        PassRecipe::Bloom(BloomRecipe {
            plan: ON,
            pass: PASSES[i],
            stage: STAGES[i],
            shader: &shaders[i],
            constants: &controls,
        })
    });
    let mut generic = recipes;
    generic[0] = PassRecipe::Compute(ComputeRecipe {
        plan: ON,
        pass: PASSES[0],
        shader: &shaders[0],
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![bloom_plan(true, false)], &generic) },
        Err(GraphError::InvalidRecipe(..))
    ));
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![bloom_plan(true, true)], &recipes) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let other = unsafe { BloomConstants::new(&c, ep, [W, H]).unwrap() };
    let mut mixed = recipes;
    mixed[2] = PassRecipe::Bloom(BloomRecipe {
        plan: ON,
        pass: PASSES[2],
        stage: STAGES[2],
        shader: &shaders[2],
        constants: &other,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![bloom_plan(true, false)], &mixed) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![bloom_plan(true, false)], &recipes).unwrap()
    };
    let mut a = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let half_desc = ResourceDesc::Texture {
        width: HALF[0],
        height: HALF[1],
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let full_desc = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = a
        .configure(&[half_desc, half_desc, half_desc, full_desc])
        .unwrap()
    else {
        panic!()
    };
    let tickets: [Ticket; 4] = std::array::from_fn(|i| a.ticket(set, i).unwrap());
    let before = state(&c);
    let dark = chart.map(|p| {
        [
            -0.,
            0.1,
            f32::from_bits(1),
            if (0.0..=1.).contains(&p[3]) { p[3] } else { 0. },
        ]
    });
    for (i, (params, pixels)) in [
        (
            bloom::Controls::new(1., 0.5, 0.25, bloom::Radius::Small).unwrap(),
            &chart,
        ),
        (
            bloom::Controls::new(1., 0., 0.5, bloom::Radius::Medium).unwrap(),
            &chart,
        ),
        (
            bloom::Controls::new(2., 1., 0.4, bloom::Radius::Large).unwrap(),
            &chart,
        ),
        (
            bloom::Controls::new(1., 0.5, 0.5, bloom::Radius::Large).unwrap(),
            &dark,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let n = i as u64 + 3;
        upload(&c, &original, pixels);
        let f = frame(n);
        let proof = Evidence {
            frame: f,
            proven_view: source,
            stage: ProducerStage::OwnedPreUiSceneLinearRec709,
        };
        let bloom::Action::Apply(work) =
            bloom::select(true, Some(params), f, source, Some(proof)).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (work.source(), work.frame(), work.half_extent()),
            (source, f, HALF)
        );
        let inputs = [
            binding(n),
            NativeBinding {
                id: ResourceId(1),
                declared_backing: None,
                source: Source::Arena { ticket: tickets[0] },
            },
            NativeBinding {
                id: ResourceId(2),
                declared_backing: None,
                source: Source::Arena { ticket: tickets[1] },
            },
            NativeBinding {
                id: ResourceId(3),
                declared_backing: None,
                source: Source::Arena { ticket: tickets[2] },
            },
            NativeBinding {
                id: ResourceId(4),
                declared_backing: None,
                source: Source::Arena { ticket: tickets[3] },
            },
        ];
        assert!(matches!(
            unsafe { graph.execute_frame(ON, ep, n, Some(&a), &inputs) },
            Err(GraphError::InvalidBloomControls(..))
        ));
        if i == 0 {
            let mut bad = work.wire();
            bad[24..28].copy_from_slice(&4u32.to_le_bytes());
            assert_eq!(
                unsafe { controls.update(&c, ep, n - 1, &bad) },
                Err(BloomControlError::InvalidControls)
            );
        }
        unsafe { controls.update(&c, ep, n, &work.wire()).unwrap() };
        let receipt = unsafe { graph.execute_frame(ON, ep, n, Some(&a), &inputs).unwrap() };
        consume(&d, &c, &receipt, &consumer, arena_texture(&a, tickets[3]).0);
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (4 * (i as u64 + 1), 0)
        );
        assert_eq!(state(&c), before);
        let (expected, final_rgb) = reference(pixels, params);
        for (j, wanted) in expected.iter().enumerate() {
            let actual = read_extent(&d, &c, arena_texture(&a, tickets[j]).0, HALF);
            for (p, want) in actual.iter().zip(wanted) {
                assert_eq!(p[3].to_bits(), 0);
                assert!(
                    p[..3]
                        .iter()
                        .zip(want)
                        .all(|(&got, &next)| (0.0..=64.).contains(&got)
                            && (f64::from(got) - next).abs() < 2e-5),
                    "half stage {j}: {p:?} vs {want:?}"
                );
            }
            if j == 0 && i == 0 {
                assert!(actual[0][..3].iter().all(|&x| x > 0.));
            }
            if j == 0 && i == 1 {
                assert_eq!(actual[0], [0.; 4]);
            }
            if i == 3 {
                assert!(actual.iter().all(|p| *p == [0.; 4]));
            }
        }
        let out = read(&d, &c, &consumer.texture);
        let mut changed = 0;
        for (k, (&v, &p)) in out.iter().zip(pixels).enumerate() {
            assert_eq!(v[3].to_bits(), p[3].to_bits());
            if !valid(p) {
                assert_eq!(v.map(f32::to_bits), p.map(f32::to_bits));
                continue;
            }
            assert!(
                v[..3]
                    .iter()
                    .zip(final_rgb[k])
                    .all(|(&got, want)| (0.0..=64.).contains(&got)
                        && (f64::from(got) - want).abs() < 4e-5),
                "HDR pixel{k}: {v:?} vs {:?}",
                final_rgb[k]
            );
            changed += usize::from(v[..3] != p[..3]);
        }
        if i == 3 {
            assert!(exact(&out, pixels));
        } else {
            assert!(changed > 0);
        }
        assert!(exact(&read(&d, &c, &original.texture), pixels));
    }
    unsafe { d.GetDeviceRemovedReason().unwrap() };
}
