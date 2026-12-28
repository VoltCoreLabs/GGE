//! Distinct current-only actual WARP horizon-inspired AO alternative.
use super::*;
use gge_shader_pack::{
    Layout, ao, horizon_ao as horizon, offline_manifest, verify_horizon_ao_owned_bundle,
};
use std::io::Write;
const ACTIVE: PlanId = PlanId(1);
const PASS: PassId = PassId(10);
const CENTER: usize = ((H / 2) * W + W / 2) as usize;
const TINY: usize = CENTER + W as usize;
const TINY_RESIDUAL: usize = CENTER - W as usize;
const SKY: usize = 0;
const BAD_NORMAL: usize = 1;
const BAD_DEPTH: usize = 2;
const BAD_AMBIENT: usize = 3;
const BAD_SOURCE: usize = 4;
const LIT: usize = ((H - 2) * W + 1) as usize;
const SHAPES: [Shape; 6] = [
    HDR,
    Shape {
        domain: Domain::HorizonAoDepth,
        ..DEPTH
    },
    Shape {
        domain: Domain::HorizonAoNormal,
        ..NORMAL
    },
    Shape {
        domain: Domain::HorizonAoAmbient,
        ..HDR
    },
    HDR,
    Shape {
        domain: Domain::HorizonAoFactor,
        ..HDR
    },
];
fn route(which: PlanId) -> CheckedExecutionPlan {
    let decl: [Resource; 6] = std::array::from_fn(|i| {
        resource(
            i as u16,
            SHAPES[i],
            if i < 4 {
                Storage::Input {
                    backing: 400 + i as u64,
                }
            } else {
                Storage::Retained
            },
        )
    });
    let ports: [Port; 6] = std::array::from_fn(|i| port(i as u16, SHAPES[i]));
    let v = Variant::new(which.0).unwrap();
    let pass = [Pass {
        id: PASS,
        name: "explicit current owned horizon-inspired ambient visibility",
        reads: &ports[..4],
        writes: &ports[4..],
        after: &[],
        variants: Variants::only(Variant::new(1).unwrap()),
    }];
    let (exports, mode) = if which == OFF {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    } else {
        ([ResourceId(4)], Mode::Execute)
    };
    let compiled = compile(&decl, &pass, &exports, v).unwrap();
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &pass,
            exports: &exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .unwrap()
}
fn depth_input(d: &ID3D11Device, values: &[f32], capable: bool) -> Input {
    assert_eq!(values.len(), PIXELS);
    let bind = D3D11_BIND_SHADER_RESOURCE.0 as u32
        | if capable {
            D3D11_BIND_DEPTH_STENCIL.0 as u32
        } else {
            0
        };
    let mut t = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32_TYPELESS,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: bind,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: values.as_ptr().cast(),
                SysMemPitch: W * 4,
                SysMemSlicePitch: 0,
            }),
            Some(&mut t),
        )
        .unwrap();
    }
    let texture = t.unwrap();
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(
            &texture,
            Some(&D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_FLOAT,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            }),
            Some(&mut srv),
        )
        .unwrap();
    }
    if capable {
        let mut dsv = None;
        unsafe {
            d.CreateDepthStencilView(
                &texture,
                Some(&D3D11_DEPTH_STENCIL_VIEW_DESC {
                    Format: DXGI_FORMAT_D32_FLOAT,
                    ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
                    Flags: 0,
                    Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_DSV { MipSlice: 0 },
                    },
                }),
                Some(&mut dsv),
            )
            .unwrap();
        }
        let dsv = dsv.unwrap();
        let mut desc = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
        unsafe {
            dsv.GetDesc(&mut desc);
            assert_eq!(id(&dsv.GetResource().unwrap()), id(&texture));
        }
        assert_eq!(
            (desc.Format, desc.ViewDimension, desc.Flags),
            (DXGI_FORMAT_D32_FLOAT, D3D11_DSV_DIMENSION_TEXTURE2D, 0)
        );
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn pixel_input(d: &ID3D11Device, pixels: &[[f32; 4]]) -> Input {
    assert_eq!(pixels.len(), PIXELS);
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: W,
                Height: H,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: W * 16,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )
        .unwrap();
    }
    let texture = texture.unwrap();
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
    }
    Input {
        texture,
        srv: srv.unwrap(),
    }
}

struct Scene {
    base: Vec<[f32; 4]>,
    depth: Vec<f32>,
    normal: Vec<[f32; 4]>,
    ambient: Vec<[f32; 4]>,
}
fn authored() -> Scene {
    // Host-owned current metric scene chart: a front-facing plane at 6 m,
    // symmetric protruding occluder samples on multiple radial rings.
    // These are actual explicit D32 values and actual independently known
    // unoccluded ambient+nonambient pair, never inferred from the final image.
    let encode = |z: f32| (1. - NEAR / z) / (1. - NEAR / FAR);
    let mut scene = Scene {
        base: vec![[0.8, 0.5, 0.4, 0.7]; PIXELS],
        depth: vec![encode(6.); PIXELS],
        normal: vec![[0., 0., -1., 1.]; PIXELS],
        ambient: vec![[0.2, 0.15, 0.1, 0.]; PIXELS],
    };
    for off in [1, 2, 3] {
        let z = if off == 1 { 5.65 } else { 5.55 };
        scene.depth[CENTER - off] = encode(z);
        scene.depth[CENTER + off] = encode(z);
    }
    // Raw inactive channels on a real occluded receiver, and independently
    // authored nonambient residual; alpha must never be modified.
    scene.base[CENTER] = [-0., f32::from_bits(1), 0.4, -0.];
    scene.ambient[CENTER] = [0., -0., 0.1, 0.];
    // Two actual occluded receivers: a positive min-normal ambient can
    // attenuate to a subnormal even if its final color remains normal.
    // The symmetric receiver has a positive subnormal residual instead.
    scene.base[TINY][0] = f32::MIN_POSITIVE;
    scene.ambient[TINY][0] = f32::MIN_POSITIVE;
    scene.base[TINY][1] = 2. * f32::MIN_POSITIVE;
    scene.ambient[TINY][1] = f32::MIN_POSITIVE;
    scene.ambient[TINY_RESIDUAL][0] = 4. * f32::MIN_POSITIVE;
    scene.base[TINY_RESIDUAL][0] = f32::from_bits(scene.ambient[TINY_RESIDUAL][0].to_bits() + 1);
    scene.depth[SKY] = 1.;
    scene.normal[BAD_NORMAL][3] = 0.;
    scene.depth[BAD_DEPTH] = -f32::from_bits(1);
    scene.ambient[BAD_AMBIENT][0] = 1.;
    scene.base[BAD_SOURCE][0] = -f32::from_bits(1);
    scene
}
fn raw(a: &[[f32; 4]], b: &[[f32; 4]]) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.map(f32::to_bits), y.map(f32::to_bits));
    }
}
fn frame(ep: GraphEpoch, submission: u64) -> horizon::Frame {
    let n = NonZeroU64::new(submission).unwrap();
    horizon::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::new(ep.resource_generation).unwrap(),
            frame: n,
            submission: n,
        },
        extent: [W, H],
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: TAN,
        },
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        radius: RADIUS,
        bias: BIAS,
        strength: STRENGTH,
    }
}
fn proof(frame: horizon::Frame, inputs: [&Input; 4]) -> horizon::Inputs {
    let proven = |i: usize, role, format| horizon::Proven {
        stamp: frame.stamp,
        role,
        view: ao::View {
            resource: NonZeroU64::new(id(&inputs[i].texture) as u64).unwrap(),
            format,
            extent: [W, H],
            samples: 1,
            mip: 0,
            slice: 0,
        },
    };
    use ao::Format::{DepthR32Float as D, Float4 as F};
    use horizon::Role as R;
    horizon::Inputs {
        pair: horizon::KnownAmbientPair {
            original: proven(0, R::OriginalWithKnownUnoccludedAmbient, F),
            component: proven(3, R::KnownUnoccludedAmbientComponent, F),
        },
        depth: proven(1, R::NativeDepth, D),
        normal: proven(2, R::WorldNormal, F),
    }
}
fn pins(inputs: [&Input; 4]) -> [HorizonAoNativeInput<'_>; 4] {
    inputs.map(|v| HorizonAoNativeInput {
        texture: &v.texture,
        srv: &v.srv,
    })
}
fn rows(
    inputs: [&Input; 4],
    epoch: GraphEpoch,
    submission: u64,
    ts: [Ticket; 2],
) -> Vec<NativeBinding<'_>> {
    route(ACTIVE)
        .resources()
        .iter()
        .map(|r| {
            let i = usize::from(r.resource.id.0);
            if i < 4 {
                NativeBinding {
                    id: r.resource.id,
                    declared_backing: Some(400 + i as u64),
                    source: Source::Input {
                        texture: &inputs[i].texture,
                        srv: &inputs[i].srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                }
            } else {
                NativeBinding {
                    id: r.resource.id,
                    declared_backing: None,
                    source: Source::Arena { ticket: ts[i - 4] },
                }
            }
        })
        .collect()
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(v: [f64; 3]) -> [f64; 3] {
    let len = dot(v, v).sqrt();
    v.map(|x| x / len)
}
fn geometry_valid(scene: &Scene, i: usize) -> bool {
    let d = scene.depth[i];
    let n = scene.normal[i];
    d.is_finite()
        && d.to_bits() & 0x8000_0000 == 0
        && (0. ..1.).contains(&d)
        && n[3].to_bits() == 1f32.to_bits()
        && (n[..3].iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() - 1.).abs() <= 0.0001
}
struct Oracle {
    factor: [f64; 4],
    sector: [f64; 8],
    sum_all: f64,
}
fn expected_horizon(scene: &Scene, i: usize) -> Oracle {
    let mut out = Oracle {
        factor: [1., 0., 0., 0.],
        sector: [0.; 8],
        sum_all: 0.,
    };
    if !geometry_valid(scene, i) || i == BAD_AMBIENT || i == BAD_SOURCE {
        return out;
    }
    let depth = scene.depth[i];
    let center = point(i, z64(depth));
    let n = unit(std::array::from_fn(|k| f64::from(scene.normal[i][k])));
    if dot(n, center) >= -0.001 {
        return out;
    }
    let (_, axis_index) = n
        .iter()
        .enumerate()
        .fold((f64::INFINITY, 0), |(best, j), (k, x)| {
            if x.abs() < best {
                (x.abs(), k)
            } else {
                (best, j)
            }
        });
    let axis = std::array::from_fn(|k| if k == axis_index { 1. } else { 0. });
    let u = unit(cross(axis, n));
    let v = unit(cross(n, u));
    // Discrete sample locations use the specified native ordered binary32
    // metric footprint and round-ties-even; radiometry and sector assignment
    // are independent f64 using atan2, not the shader's max-dot branches.
    let z = NEAR / (1. - depth * (1. - NEAR / FAR));
    let footprint = [
        RADIUS * W as f32 / (2. * TAN[0] * z),
        RADIUS * H as f32 / (2. * TAN[1] * z),
    ];
    let d = std::f32::consts::FRAC_1_SQRT_2;
    let directions = [
        [1., 0.],
        [0., 1.],
        [-1., 0.],
        [0., -1.],
        [d, d],
        [-d, d],
        [-d, -d],
        [d, -d],
    ];
    for dir in directions {
        for ring in 1..=4 {
            let frac = ring as f32 / 5.;
            let dx = (footprint[0] * dir[0] * frac).round_ties_even() as i32;
            let dy = (footprint[1] * dir[1] * frac).round_ties_even() as i32;
            if dx == 0 && dy == 0 {
                continue;
            }
            let x = (i % W as usize) as i32 + dx;
            let y = (i / W as usize) as i32 + dy;
            if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
                continue;
            }
            let j = (y * W as i32 + x) as usize;
            if !geometry_valid(scene, j) {
                continue;
            }
            let p = point(j, z64(scene.depth[j]));
            let delta = std::array::from_fn(|k| p[k] - center[k]);
            let len2 = dot(delta, delta);
            let r = f64::from(RADIUS);
            let b = f64::from(BIAS);
            if len2 <= 1e-8 || len2 >= r * r || delta[2].abs() > r * 0.75 {
                continue;
            }
            let len = len2.sqrt();
            let elevation = dot(n, delta) / len;
            let x = dot(u, delta);
            let y = dot(v, delta);
            if elevation <= b || x * x + y * y <= len2 * 1e-8 {
                continue;
            }
            let score = (((elevation - b) / (1. - b)).clamp(0., 1.) * (1. - len / r)).powi(2);
            if score < f64::from(f32::MIN_POSITIVE) {
                continue;
            }
            let angle = y.atan2(x) / std::f64::consts::FRAC_PI_4;
            // None of the authored positive samples lies at a sector tie.
            assert!((angle.fract().abs() - 0.5).abs() > 1e-6);
            let sector = (angle.round() as i32).rem_euclid(8) as usize;
            out.sector[sector] = out.sector[sector].max(score);
            out.sum_all += score;
            out.factor[1] += 1.;
        }
    }
    let sum = out.sector.iter().sum::<f64>();
    out.factor[0] = (1. - 0.65 * f64::from(STRENGTH) * sum / 8.).clamp(0.35, 1.);
    out.factor[2] = out.sector.into_iter().filter(|v| *v > 0.).count() as f64;
    out.factor[3] = 1.;
    out
}
#[inline(never)]
pub(super) fn run() {
    let (d, c) = device();
    let scene = authored();
    let base = pixel_input(&d, &scene.base);
    let ambient = pixel_input(&d, &scene.ambient);
    let depth = depth_input(&d, &scene.depth, true);
    let normal = pixel_input(&d, &scene.normal);
    let inputs = [&base, &depth, &normal, &ambient];
    for (native, pixels) in [
        (&base, &scene.base),
        (&normal, &scene.normal),
        (&ambient, &scene.ambient),
    ] {
        raw(&four(&d, &c, &native.texture), pixels);
    }
    assert_eq!(
        read_floats(&d, &c, &depth.texture, 1)
            .into_iter()
            .map(f32::to_bits)
            .collect::<Vec<_>>(),
        scene.depth.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let desc = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena.configure(&[desc; 2]).unwrap() else {
        panic!("horizon native arena");
    };
    let ts: [Ticket; 2] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let ep = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let src = include_str!("../../../../shaders/ao/ao_horizon_cs.hlsl");
    let include = "#include \"ao_common.hlsli\"";
    assert_eq!(src.matches(include).count(), 1);
    let bytes = compile_native(
        &src.replacen(include, COMMON, 1),
        s!("CSHorizonAo"),
        s!("cs_5_0"),
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::File::create_new(dir.path().join(Layout::HorizonAoOwnedLab.specs()[0].file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(dir.path(), Layout::HorizonAoOwnedLab).unwrap();
    std::fs::File::create_new(dir.path().join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let verified = verify_horizon_ao_owned_bundle(dir.path()).unwrap();
    assert_eq!(&*verified, bytes);
    let shader = compute_bytes(
        &d,
        &verified,
        &[
            "Original",
            "DeviceDepth",
            "WorldNormal",
            "UnoccludedAmbient",
        ],
        &["Composite", "HorizonFactor"],
        Some(48),
    );
    let holder = unsafe { HorizonAoConstants::new(&c, ep, [W, H]).unwrap() };
    let recipes = [PassRecipe::HorizonAo(HorizonAoRecipe {
        plan: ACTIVE,
        pass: PASS,
        shader: &shader,
        constants: &holder,
    })];
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(&c, ep, vec![route(OFF), route(ACTIVE)], &recipes).unwrap()
    };
    assert!(unsafe { graph.create_profiler(&[OFF, ACTIVE], 1) }.is_err());
    let f = frame(ep, 1);
    let mut zero = f;
    zero.strength = -0.;
    let mut bypass = horizon::Planner::default();
    assert_eq!(bypass.plan(true, zero, None), Ok(horizon::Action::Original));
    let mut alias = proof(f, inputs);
    alias.pair.component.view.resource = alias.pair.original.view.resource;
    let mut refused = horizon::Planner::default();
    assert_eq!(
        refused.plan(true, f, Some(alias)),
        Err(horizon::Error::Aliased)
    );
    // An actual R32_TYPELESS native SRV lacking D32 capability is not an
    // alternative depth source even when the typed inputs otherwise match.
    let bad_depth = depth_input(&d, &scene.depth, false);
    let bad_inputs = [&base, &bad_depth, &normal, &ambient];
    let mut bad = horizon::Planner::default();
    let horizon::Action::Apply(bad_work) = bad.plan(true, f, Some(proof(f, bad_inputs))).unwrap()
    else {
        panic!("depth guard work");
    };
    let bad_holder = unsafe { HorizonAoConstants::new(&c, ep, [W, H]).unwrap() };
    assert_eq!(
        unsafe { bad_holder.update(&c, ep, 1, bad_work, pins(bad_inputs)) },
        Err(HorizonAoControlError::InvalidInputs)
    );
    let mut planner = horizon::Planner::default();
    let horizon::Action::Apply(work) = planner.plan(true, f, Some(proof(f, inputs))).unwrap()
    else {
        panic!("active horizon work");
    };
    let native = rows(inputs, ep, 1, ts);
    assert!(matches!(
        unsafe { graph.execute_frame(ACTIVE, ep, 1, Some(&arena), &native) },
        Err(GraphError::InvalidHorizonAoControls(ACTIVE, PASS))
    ));
    unsafe { holder.update(&c, ep, 1, work, pins(inputs)).unwrap() };
    for is_alias in [true, false] {
        let mut wrong = native.clone();
        let source = if is_alias {
            wrong.iter().find(|r| r.id == ResourceId(0)).unwrap().source
        } else {
            Source::Input {
                texture: &ambient.texture,
                srv: &ambient.srv,
                producer_epoch: ep,
                producer_submission: 0,
            }
        };
        wrong
            .iter_mut()
            .find(|r| r.id == ResourceId(3))
            .unwrap()
            .source = source;
        assert!(matches!(
            unsafe { graph.execute_frame(ACTIVE, ep, 1, Some(&arena), &wrong) },
            Err(GraphError::InvalidHorizonAoControls(ACTIVE, PASS))
        ));
    }
    assert_eq!(graph.issued_dispatches(), 0);
    let before = state(&c);
    {
        let receipt = unsafe {
            graph
                .execute_frame(ACTIVE, ep, 1, Some(&arena), &native)
                .unwrap()
        };
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[0]))
        );
    }
    assert_eq!(state(&c), before);
    let [color, factors] = ts.map(|t| four(&d, &c, texture(&arena, t)));
    let mut changed = 0usize;
    for i in 0..PIXELS {
        let expected = expected_horizon(&scene, i);
        close(factors[i], expected.factor, 0.00008);
        if expected.factor[3] == 0. || expected.factor[0] == 1. {
            assert_eq!(color[i].map(f32::to_bits), scene.base[i].map(f32::to_bits));
            continue;
        }
        let mut expected_color = scene.base[i].map(f64::from);
        for (k, c) in expected_color[..3].iter_mut().enumerate() {
            *c -= f64::from(scene.ambient[i][k]) * (1. - expected.factor[0]);
        }
        close(color[i], expected_color, 0.00008);
        assert_eq!(color[i][3].to_bits(), scene.base[i][3].to_bits());
        changed += usize::from(color[i].map(f32::to_bits) != scene.base[i].map(f32::to_bits));
    }
    let center = expected_horizon(&scene, CENTER);
    let summed = (1. - 0.65 * f64::from(STRENGTH) * center.sum_all / 8.).max(0.35);
    assert!(center.factor[1] > center.factor[2] && center.factor[2] >= 2.);
    assert!(center.factor[0] - summed > 0.001);
    assert!(f64::from(factors[CENTER][0]) - summed > 0.001);
    assert!(
        center
            .sector
            .iter()
            .zip(center.sector.iter().cycle().skip(4))
            .take(8)
            .all(|(a, b)| (a - b).abs() < 1e-9)
    );
    assert!(color[CENTER][2] < scene.base[CENTER][2] && changed > 0);
    assert_eq!(color[CENTER][0].to_bits(), scene.base[CENTER][0].to_bits());
    assert_eq!(color[CENTER][1].to_bits(), scene.base[CENTER][1].to_bits());
    let min_normal = f64::from(f32::MIN_POSITIVE);
    let tiny = expected_horizon(&scene, TINY).factor;
    let tiny_residual = expected_horizon(&scene, TINY_RESIDUAL).factor;
    for (i, factor) in [(TINY, tiny), (TINY_RESIDUAL, tiny_residual)] {
        assert!(factor[0] < 1. && factor[2] > 0.);
        assert!(factors[i][0] < 1. && factors[i][2] > 0.);
        assert!(color[i][2] < scene.base[i][2]);
        assert_eq!(color[i][3].to_bits(), scene.base[i][3].to_bits());
    }
    let attenuated = f64::from(scene.ambient[TINY][0]) * tiny[0];
    assert!(attenuated > 0. && attenuated < min_normal);
    assert!(f64::from(scene.base[TINY][1] - scene.ambient[TINY][1]) + attenuated > min_normal);
    let residual =
        f64::from(scene.base[TINY_RESIDUAL][0]) - f64::from(scene.ambient[TINY_RESIDUAL][0]);
    assert!(residual > 0. && residual < min_normal);
    assert!(f64::from(scene.ambient[TINY_RESIDUAL][0]) * tiny_residual[0] > min_normal);
    assert_eq!(color[TINY][0].to_bits(), scene.base[TINY][0].to_bits());
    assert_eq!(color[TINY][1].to_bits(), scene.base[TINY][1].to_bits());
    assert_eq!(
        color[TINY_RESIDUAL][0].to_bits(),
        scene.base[TINY_RESIDUAL][0].to_bits()
    );
    assert_eq!(factors[LIT], [1., 0., 0., 1.]);
    planner.commit(work).unwrap();
    assert_eq!(
        planner.plan(false, frame(ep, 2), None),
        Ok(horizon::Action::Original)
    );
    let off = [NativeBinding {
        id: ResourceId(0),
        declared_backing: Some(400),
        source: Source::Input {
            texture: &base.texture,
            srv: &base.srv,
            producer_epoch: ep,
            producer_submission: 2,
        },
    }];
    let receipt = unsafe { graph.execute_frame(OFF, ep, 2, None, &off).unwrap() };
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (1, 0));
    assert!(planner.committed().is_none());
    assert_eq!(state(&c), before);
    raw(&four(&d, &c, &base.texture), &scene.base);
    raw(&four(&d, &c, texture(&arena, ts[0])), &color);
    writeln!(std::io::stdout().lock(),"PASS owned horizon-inspired G02 WARP changed={} center_positive_taps={} center_positive_sectors={} max_not_sum=true raw_alpha_and_inactive=true active_dispatches=1 off_dispatches=0 physical_GPU_timing=not_measured GTA=unverified",changed,factors[CENTER][1],factors[CENTER][2]).unwrap();
}
