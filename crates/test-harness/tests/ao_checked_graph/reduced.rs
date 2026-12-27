//! One owned current native reduced/full quality group, reusing original chart,
//! compiler, readback/state and independent f64 metric AO oracle. No GTA/IPC ACK.
use super::*;
use gge_core::frame_graph::depth_hierarchy::DepthHierarchyLayout;
use gge_presets::{BuiltinProfile, Preset, QualityTier};
use gge_shader_pack::ao::{self, Quality};
const PERF: PlanId = PlanId(3);
const BALANCED: PlanId = PlanId(4);
const RANGE: ResourceId = ResourceId(13);
const HALF: ResourceId = ResourceId(14);
const HALF_EXTENT: [u32; 2] = [W.div_ceil(2), H.div_ceil(2)];
const COMMON_REDUCED: &str = include_str!("../../../../shaders/ao/ao_reduced_common.hlsli");
const REDUCED_GATHER: &str = include_str!("../../../../shaders/ao/ao_reduced_gather_cs.hlsl");
const UPSAMPLE: &str = include_str!("../../../../shaders/ao/ao_edge_upsample_cs.hlsl");
fn depth_layout() -> DepthHierarchyLayout {
    DepthHierarchyLayout::new([W, H], 1).unwrap()
}
fn reduced_plan(which: PlanId) -> CheckedExecutionPlan {
    reduced_plan_with_spatial(which, false)
}
fn reduced_plan_with_spatial(which: PlanId, spatial: bool) -> CheckedExecutionPlan {
    let range = depth_layout().shape(1).unwrap();
    let sample = Shape {
        domain: Domain::AoReducedSample,
        ..range
    };
    let mut decl = DECL.to_vec();
    decl.extend([
        resource(RANGE.0, range, Storage::Retained),
        resource(HALF.0, sample, Storage::Retained),
    ]);
    let spatial_shape = Shape {
        domain: Domain::AmbientOcclusionSpatialFactor,
        ..AO
    };
    if spatial {
        decl.push(resource(15, spatial_shape, Storage::Retained));
    }
    let spatial_reads = [port(7, AO), port(6, POSITION), port(3, NORMAL)];
    let spatial_writes = [port(15, spatial_shape)];
    let spatial_composite = [port(0, HDR), port(1, AMBIENT), spatial_writes[0]];
    let variant = Variant::new(which.0).unwrap();
    let active = Variants::only(variant);
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual current geometry",
            reads: &[],
            writes: &[port(3, NORMAL), port(4, MOTION), port(2, DEPTH)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(15),
            name: "shared depth first level",
            reads: &[port(2, DEPTH)],
            writes: &[port(RANGE.0, range)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "coherent half AO",
            reads: &[port(2, DEPTH), port(3, NORMAL), port(RANGE.0, range)],
            writes: &[port(HALF.0, sample)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(25),
            name: "edge-aware full AO",
            reads: &[
                port(2, DEPTH),
                port(3, NORMAL),
                port(RANGE.0, range),
                port(HALF.0, sample),
            ],
            writes: &[port(5, AO), port(6, POSITION)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "existing cold resolve",
            reads: &[port(5, AO), port(6, POSITION), port(3, NORMAL)],
            writes: &[port(7, AO), port(8, DIAG)],
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(40),
            name: "existing ambient composite",
            reads: &[port(0, HDR), port(1, AMBIENT), port(7, AO)],
            writes: &[port(9, HDR)],
            after: &[],
            variants: active,
        },
    ];
    let mut passes = passes.to_vec();
    if spatial {
        passes.last_mut().unwrap().reads = &spatial_composite;
        passes.insert(
            5,
            Pass {
                id: PassId(35),
                name: "unqualified reduced-to-full spatial route",
                reads: &spatial_reads,
                writes: &spatial_writes,
                after: &[],
                variants: active,
            },
        );
    }
    let exports = [ResourceId(9)];
    let compiled = compile(&decl, &passes, &exports, variant).unwrap();
    CheckedExecutionPlan::new(
        which,
        Mode::Execute,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports: &exports,
            history: &HISTORY,
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn reduced_bindings<'a>(
    p: &CheckedExecutionPlan,
    ep: GraphEpoch,
    submission: u64,
    base: &'a Input,
    ambient: &'a Input,
    tickets: [Ticket; 11],
    half: [Ticket; 2],
) -> Vec<NativeBinding<'a>> {
    let old = super::bindings(
        &super::plan(COLD),
        ep,
        submission,
        base,
        ambient,
        tickets,
        0,
    );
    p.resources()
        .iter()
        .map(|r| {
            let id = r.resource.id;
            match id {
                RANGE | HALF => NativeBinding {
                    id,
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: half[usize::from(id.0 - RANGE.0)],
                    },
                },
                _ => *old
                    .iter()
                    .find(|r| r.id == id)
                    .expect("ordinary original AO loan"),
            }
        })
        .collect()
}
fn expand(source: &str) -> String {
    let inc = "#include \"ao_reduced_common.hlsli\"";
    assert_eq!(source.matches(inc).count(), 1);
    source.replacen(inc, COMMON_REDUCED, 1)
}
fn half_pixels(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    t: Ticket,
) -> Vec<[f32; 4]> {
    read_floats_extent(d, c, texture(arena, t), 4, HALF_EXTENT)
        .as_chunks::<4>()
        .0
        .to_vec()
}
fn preset(tier: QualityTier, active: bool) -> Preset {
    let base = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&base.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(active);
    json["effects"]["ao"]["enabled"] = serde_json::json!(true);
    json["effects"]["ao"]["intensity"] = serde_json::json!(STRENGTH);
    json["quality"]["tier"] = serde_json::to_value(tier).unwrap();
    Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn selection(config: &Preset) -> (PlanId, Option<Quality>) {
    let intent = &config.effects().expect("validated schema v2").ao;
    if !config.master_requested() || !intent.enabled || intent.intensity == 0. {
        return (OFF, None);
    }
    match config.tier() {
        QualityTier::Performance => (PERF, Some(Quality::Low)),
        QualityTier::Balanced => (BALANCED, Some(Quality::Balanced)),
        QualityTier::Quality | QualityTier::Ultra => (COLD, Some(Quality::High)),
    }
}
fn wire(ep: GraphEpoch, submission: u64, config: &Preset, quality: Quality) -> [u8; 48] {
    let stamp = NonZeroU64::new(submission).unwrap();
    ao::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::new(ep.resource_generation).unwrap(),
            frame: stamp,
            submission: stamp,
        },
        extent: [W, H],
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin: [0.; 3],
        clock_ns: submission * 16_000_000,
        camera_cut: true,
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: TAN,
        },
        settings: ao::Settings {
            radius_m: RADIUS,
            angular_bias: BIAS,
            strength: config.effects().unwrap().ao.intensity as f32,
            quality,
        },
    }
    .march_constants()
    .unwrap()
}
fn dot(a: [f32; 4], b: [f32; 4]) -> f64 {
    (0..3).map(|k| f64::from(a[k]) * f64::from(b[k])).sum()
}
fn threshold(z: f64) -> f64 {
    0.025f64.max(0.02 * z)
}
fn valid(depth: f32, normal: [f32; 4]) -> bool {
    depth < 1. && normal[3] == 1.
}
fn oracle_half(
    depth: &[f32],
    normals: &[[f32; 4]],
    kernel: [u32; 2],
) -> (Vec<[f64; 4]>, usize, usize) {
    let mut out = Vec::new();
    let (mut rejected_depth, mut rejected_normal) = (0, 0);
    for hy in 0..HALF_EXTENT[1] {
        for hx in 0..HALF_EXTENT[0] {
            let (x, y) = (hx * 2, hy * 2);
            let i = (y * W + x) as usize;
            let pixels: Vec<_> = (y..(y + 2).min(H))
                .flat_map(|sy| (x..(x + 2).min(W)).map(move |sx| (sy * W + sx) as usize))
                .collect();
            let all_valid = pixels.iter().all(|&j| valid(depth[j], normals[j]));
            let lo = pixels
                .iter()
                .map(|&j| z64(depth[j]))
                .fold(f64::INFINITY, f64::min);
            let hi = pixels.iter().map(|&j| z64(depth[j])).fold(0., f64::max);
            let depth_ok = all_valid
                && hi - lo <= threshold(lo)
                && pixels
                    .iter()
                    .all(|&j| (z64(depth[j]) - z64(depth[i])).abs() <= threshold(z64(depth[i])));
            let normal_ok =
                all_valid && pixels.iter().all(|&j| dot(normals[j], normals[i]) >= 0.92);
            if depth_ok && normal_ok {
                let (f, _) = expected_kernel(i, depth, Some(normals), kernel, STRENGTH);
                out.push([f[0], f[1], f64::from(x), f64::from(y)]);
            } else {
                if all_valid && !depth_ok {
                    rejected_depth += 1;
                }
                if all_valid && depth_ok && !normal_ok {
                    rejected_normal += 1;
                }
                out.push([1., 0., -1., -1.]);
            }
        }
    }
    (out, rejected_depth, rejected_normal)
}
fn oracle_full(
    i: usize,
    depth: &[f32],
    normal: &[[f32; 4]],
    half: &[[f64; 4]],
) -> ([f64; 4], [f64; 4], bool) {
    if !valid(depth[i], normal[i]) {
        return ([1., 0., 0., 0.], [0.; 4], false);
    }
    let z = z64(depth[i]);
    let p = point(i, z);
    let (x, y) = (i % W as usize, i / W as usize);
    let grid = [(x as f64 + 0.5) * 0.5 - 0.5, (y as f64 + 0.5) * 0.5 - 0.5];
    let base = grid.map(|v| v.floor() as i32);
    let f = [grid[0] - f64::from(base[0]), grid[1] - f64::from(base[1])];
    let (mut total, mut weight) = (0., 0.);
    for dy in 0..=1 {
        for dx in 0..=1 {
            let q = [base[0] + dx, base[1] + dy];
            if q[0] < 0
                || q[1] < 0
                || q[0] >= HALF_EXTENT[0] as i32
                || q[1] >= HALF_EXTENT[1] as i32
            {
                continue;
            }
            let sample = half[(q[1] as u32 * HALF_EXTENT[0] + q[0] as u32) as usize];
            if sample[2] < 0. {
                continue;
            }
            let j = sample[3] as usize * W as usize + sample[2] as usize;
            let zr = z64(depth[j]);
            // Independent source-based range check, not the native hierarchy readback.
            let (rx, ry) = (sample[2] as u32, sample[3] as u32);
            let values = (ry..(ry + 2).min(H)).flat_map(|sy| {
                (rx..(rx + 2).min(W)).map(move |sx| z64(depth[(sy * W + sx) as usize]))
            });
            let lo = values.clone().fold(f64::INFINITY, f64::min);
            let hi = values.fold(0., f64::max);
            if (zr - z).abs() > threshold(z)
                || dot(normal[i], normal[j]) < 0.92
                || z < lo - threshold(z)
                || z > hi + threshold(z)
            {
                continue;
            }
            let a =
                (if dx == 0 { 1. - f[0] } else { f[0] }) * (if dy == 0 { 1. - f[1] } else { f[1] });
            total += a * sample[0];
            weight += a;
        }
    }
    (
        [
            if weight > 0. {
                (total / weight).clamp(0.35, 1.)
            } else {
                1.
            },
            0.,
            1.,
            0.,
        ],
        [p[0], p[1], p[2], 1.],
        weight > 0.,
    )
}
#[test]
fn actual_reduced_ao_owned_quality_edge_resolve_and_distinct_consumer() {
    let (d, c) = device();
    let dxgi: windows::Win32::Graphics::Dxgi::IDXGIDevice = d.cast().unwrap();
    let adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter1 =
        unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags
            & windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    let base = input(&d, COLOR);
    let ambient = input(&d, LIGHT);
    let consumer = input(&d, [0.; 4]);
    let host = input(&d, [0.25, 0.5, 0.75, 1.]);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let ds = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let color = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Color,
    };
    let store = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let half = ResourceDesc::Texture {
        width: HALF_EXTENT[0],
        height: HALF_EXTENT[1],
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let Configured::Allocated(set) = arena
        .configure(&[
            ds, ds, color, color, store, store, color, store, store, store, store, half, half,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let ht = [
        arena.ticket(set, 11).unwrap(),
        arena.ticket(set, 12).unwrap(),
    ];
    let ep = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let alloc = arena.stats();
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap();
    }
    let vs = vs.unwrap();
    let geo = geo_shader(&d);
    // The existing chart shader remains byte-identical. This test-only chart
    // changes just the actual MRT normal authoring, preserving hardware D32.
    let line = "o.normal = sky ? 0.f : float4(0.f, 0.f, -1.f, 1.f);";
    assert_eq!(GEOMETRY.matches(line).count(), 1);
    let chart=GEOMETRY.replacen(line,"bool hole=p.x>=1u&&p.x<=8u&&p.y>=10u&&p.y<=17u&&!(p.x==4u&&p.y==14u); o.normal = sky||hole ? 0.f : (p.x>=23u ? float4(-.6f,0.f,-.8f,1.f) : float4(0.f,0.f,-1.f,1.f));",1);
    let edge_geo = geo_shader_from(&d, &chart);
    let seed_bytes = compile_native(
        include_str!("../../../../shaders/common/depth_hierarchy_seed_cs.hlsl"),
        s!("CSDepthHierarchySeed"),
        s!("cs_5_0"),
    );
    let mut seed = None;
    unsafe {
        d.CreateComputeShader(&seed_bytes, None::<&ID3D11ClassLinkage>, Some(&mut seed))
            .unwrap();
    }
    let seed = seed.unwrap();
    let gather = compute(
        &d,
        GATHER,
        s!("CSAoReconstruct"),
        &["DeviceDepth", "WorldNormal"],
        &["FreshAo", "ViewPosition"],
        Some(48),
    );
    let reduced = compute(
        &d,
        &expand(REDUCED_GATHER),
        s!("CSAoReducedGather"),
        &["DeviceDepth", "WorldNormal", "DepthRange"],
        &["ReducedAo"],
        Some(48),
    );
    let upsample = compute(
        &d,
        &expand(UPSAMPLE),
        s!("CSAoEdgeUpsample"),
        &["DeviceDepth", "WorldNormal", "DepthRange", "ReducedAo"],
        &["FreshAo", "ViewPosition"],
        Some(48),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSAoTemporal"),
        &[
            "FreshAo",
            "CurrentPosition",
            "CurrentNormal",
            "MotionStatus",
            "PreviousAo",
            "PreviousDepth",
            "PreviousNormal",
        ],
        &["ResolvedAo", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSAoAmbientComposite"),
        &["OriginalColor", "OwnedAmbient", "ResolvedAo"],
        &["Composite"],
        None,
    );
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let mut high = gather_wire();
    high[11] = 4;
    let gather_cb = [Some(constants(&d, &high))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
    let depth_control = unsafe { DepthHierarchyConstants::new(&c, ep, depth_layout()).unwrap() };
    let controls = unsafe { ReducedAoConstants::new(&c, ep, [W, H]).unwrap() };
    let graphics = |p, shader| {
        PassRecipe::Fullscreen(GraphicsRecipe {
            plan: p,
            pass: PassId(10),
            vertex: &vs,
            vertex_classes: &[],
            vertex_constants: &[],
            vertex_samplers: &[],
            vertex_reads: 0,
            pixel: shader,
            pixel_classes: &[],
            pixel_constants: &geometry_cb,
            pixel_samplers: &[],
        })
    };
    let recipe = |p, pass, shader, constants| ComputeRecipe {
        plan: p,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    };
    let mut recipes = vec![
        graphics(COLD, &geo),
        PassRecipe::AmbientOcclusionGather(recipe(COLD, 20, &gather, &gather_cb)),
        PassRecipe::AmbientOcclusionResolve(recipe(COLD, 30, &resolve, &resolve_cb)),
        PassRecipe::AmbientOcclusionComposite(recipe(COLD, 40, &compose, &[])),
    ];
    for (p, quality) in [
        (PERF, ReducedAoQuality::Performance),
        (BALANCED, ReducedAoQuality::Balanced),
    ] {
        recipes.extend([
            graphics(p, &edge_geo),
            PassRecipe::DepthHierarchySeed(DepthHierarchyRecipe {
                plan: p,
                pass: PassId(15),
                shader: &seed,
                controls: &depth_control,
                level: 1,
            }),
            PassRecipe::AmbientOcclusionReducedGather(ReducedAoRecipe {
                plan: p,
                pass: PassId(20),
                shader: &reduced,
                controls: &controls,
                quality,
            }),
            PassRecipe::AmbientOcclusionUpsample(ReducedAoRecipe {
                plan: p,
                pass: PassId(25),
                shader: &upsample,
                controls: &controls,
                quality,
            }),
            PassRecipe::AmbientOcclusionResolve(recipe(p, 30, &resolve, &resolve_cb)),
            PassRecipe::AmbientOcclusionComposite(recipe(p, 40, &compose, &[])),
        ]);
    }
    // A reduced cold factor cannot feed the old full warm history key. Neither
    // native graph retargeting nor timing partial labels are silently accepted.
    let mut incompatible = recipes[4..10].to_vec();
    incompatible.extend([
        graphics(WARM, &geo),
        PassRecipe::AmbientOcclusionGather(recipe(WARM, 20, &gather, &gather_cb)),
        PassRecipe::AmbientOcclusionResolve(recipe(WARM, 31, &resolve, &resolve_cb)),
        PassRecipe::AmbientOcclusionComposite(recipe(WARM, 40, &compose, &[])),
    ]);
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                vec![reduced_plan(PERF), super::plan(WARM)],
                &incompatible,
            )
        },
        Err(GraphError::InvalidRecipe(WARM, PassId(31)))
    ));
    // A real reduced cold resolve cannot silently authorize the separately
    // qualified full-resolution spatial presentation filter. Same current
    // positions/normal, valid logical graph, real native recipe and shader.
    let spatial = compute(
        &d,
        include_str!("../../../../shaders/ao/ao_spatial_cs.hlsl"),
        s!("CSAoSpatial"),
        &["ResolvedAo", "CurrentPosition", "CurrentNormal"],
        &["SpatialAo"],
        None,
    );
    let mut mixed_spatial = recipes[4..10].to_vec();
    mixed_spatial.push(PassRecipe::AmbientOcclusionSpatial(recipe(
        PERF,
        35,
        &spatial,
        &[],
    )));
    let before_spatial = state(&c);
    assert!(matches!(
        unsafe {
            GraphExecutor::attach_mixed(
                &c,
                ep,
                vec![reduced_plan_with_spatial(PERF, true)],
                &mixed_spatial,
            )
        },
        Err(GraphError::InvalidRecipe(PERF, PassId(35)))
    ));
    assert_eq!(state(&c), before_spatial);
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            ep,
            vec![
                super::plan(OFF),
                super::plan(COLD),
                reduced_plan(PERF),
                reduced_plan(BALANCED),
            ],
            &recipes,
        )
        .unwrap()
    };
    assert!(matches!(
        unsafe { graph.create_profiler(&[PERF], 2) },
        Err(ProfileError::UnsupportedRecipe(..))
    ));
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 7] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let state_before = state(&c);
    let pristine = four(&d, &c, &base.texture);
    let host_pristine = four(&d, &c, &host.texture);
    let mut count = 0;
    let mut draws = 0;
    let mut previous_half = None;
    for (submission, tier, active) in [
        (1, QualityTier::Performance, true),
        (2, QualityTier::Balanced, true),
        (3, QualityTier::Quality, true),
        (4, QualityTier::Balanced, false),
    ] {
        let config = preset(tier, active);
        let (which, quality) = selection(&config);
        let rows = reduced_bindings(
            graph.plan(which).unwrap(),
            ep,
            submission,
            &base,
            &ambient,
            ts,
            ht,
        );
        if let Some(q) = quality.filter(|_| which == PERF || which == BALANCED) {
            let wire = wire(ep, submission, &config, q);
            assert!(matches!(
                unsafe {
                    graph.prepare_depth_hierarchy(
                        which,
                        ep,
                        submission,
                        gge_core::frame_graph::depth_hierarchy::DepthProjection::new(NEAR, FAR)
                            .unwrap(),
                    )
                },
                Err(DepthHierarchyControlError::PairedPreparationRequired)
            ));
            assert!(matches!(
                unsafe { graph.execute_frame(which, ep, submission, Some(&arena), &rows) },
                Err(GraphError::InvalidDepthHierarchyControls(..))
            ));
            let mut bad = wire;
            bad[40..44].copy_from_slice(&0u32.to_le_bytes());
            assert_eq!(
                unsafe { graph.prepare_reduced_ao(which, ep, submission, &bad) },
                Err(ReducedAoControlError::InvalidWork)
            );
            assert_eq!(graph.issued_dispatches(), count);
            unsafe {
                graph
                    .prepare_reduced_ao(which, ep, submission, &wire)
                    .unwrap();
            }
            count += 5;
            draws += 1;
        } else if quality.is_some() {
            count += 3;
            draws += 1;
        }
        let before_consumer = four(&d, &c, &consumer.texture);
        let receipt = unsafe {
            graph
                .execute_frame(
                    which,
                    ep,
                    submission,
                    (which != OFF).then_some(&arena),
                    &rows,
                )
                .unwrap()
        };
        assert_eq!(
            (receipt.logical().submission(), receipt.logical().bypass()),
            (submission, which == OFF)
        );
        let export = receipt.exports().next().unwrap();
        assert_ne!(id(export.texture()), id(&consumer.texture));
        assert_eq!(
            id(export.texture()),
            if which == OFF {
                id(&base.texture)
            } else {
                id(texture(&arena, ts[10]))
            }
        );
        // Independent actual owner consumer boundary, not a RuntimeOwner or Present ACK.
        unsafe {
            c.CopyResource(&consumer.texture, export.texture());
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        let output = four(&d, &c, &consumer.texture);
        if which == OFF {
            assert_eq!(output, pristine);
            assert_ne!(before_consumer, output);
        } else {
            let depth = read_floats(&d, &c, texture(&arena, ts[0]), 1);
            let normal = four(&d, &c, texture(&arena, ts[2]));
            let fresh = four(&d, &c, texture(&arena, ts[7]));
            let metric = four(&d, &c, texture(&arena, ts[8]));
            let resolved = four(&d, &c, texture(&arena, ts[4]));
            assert_eq!(fresh, resolved);
            let kernel = quality.unwrap().kernel();
            let reduced = which != COLD;
            let half_oracle = if reduced {
                let (expected, depth_reject, normal_reject) = oracle_half(&depth, &normal, kernel);
                assert!(depth_reject > 0 && normal_reject > 0);
                let actual_half = half_pixels(&d, &c, &arena, ht[1]);
                assert_eq!(actual_half.len(), expected.len());
                for (&actual, want) in actual_half.iter().zip(&expected) {
                    close(actual, *want, 3e-4);
                }
                previous_half = Some(actual_half);
                let same_wire = wire(ep, submission, &config, quality.unwrap());
                assert_eq!(
                    unsafe { graph.prepare_reduced_ao(which, ep, submission, &same_wire) },
                    Err(ReducedAoControlError::Logical(
                        ExecutionError::NonMonotonicSubmission
                    ))
                );
                expected
            } else {
                vec![]
            };
            let (mut dark, mut no_support, mut invalid) = (0, 0, 0);
            for i in 0..PIXELS {
                let (x, y) = (i % W as usize, i / W as usize);
                let sky = y < 3;
                let hole =
                    reduced && (1..=8).contains(&x) && (10..=17).contains(&y) && (x, y) != (4, 14);
                assert_eq!(
                    normal[i],
                    if sky || hole {
                        [0.; 4]
                    } else if reduced && x >= 23 {
                        [-0.6, 0., -0.8, 1.]
                    } else {
                        [0., 0., -1., 1.]
                    }
                );
                let caster = (12..=17).contains(&x) && (8..=18).contains(&y);
                if sky {
                    assert_eq!(depth[i], 1.);
                } else {
                    assert!((z64(depth[i]) - if caster { 3.45 } else { 4. }).abs() < 2e-4);
                }
                let (want, pos, contributors) = if reduced {
                    oracle_full(i, &depth, &normal, &half_oracle)
                } else {
                    let (f, p) = expected_kernel(i, &depth, None, kernel, STRENGTH);
                    (f, p, true)
                };
                close(fresh[i], want, 3e-4);
                close(metric[i], pos, 3e-4);
                if sky || hole {
                    invalid += 1;
                    assert_eq!(output[i].map(f32::to_bits), COLOR.map(f32::to_bits));
                } else if reduced && !contributors {
                    no_support += 1;
                    assert_eq!(output[i].map(f32::to_bits), COLOR.map(f32::to_bits));
                }
                if want[0] < 0.995 {
                    dark += 1;
                }
                let expected = std::array::from_fn(|k| {
                    if k == 3 {
                        f64::from(COLOR[k])
                    } else {
                        f64::from(COLOR[k]) - f64::from(LIGHT[k]) * (1. - want[0])
                    }
                });
                close(output[i], expected, 3e-4);
                assert_eq!(output[i][3].to_bits(), COLOR[3].to_bits());
            }
            assert!(dark > 0 && invalid > 0);
            if reduced {
                assert!(
                    no_support > 0,
                    "isolated valid receiver must not borrow incompatible AO"
                );
            }
        }
        if which == COLD || which == OFF {
            assert_eq!(
                half_pixels(&d, &c, &arena, ht[1]),
                *previous_half.as_ref().unwrap()
            );
        }
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (count, draws)
        );
        assert_eq!(state(&c), state_before);
        assert_eq!(arena.stats(), alloc);
        assert_eq!(four(&d, &c, &base.texture), pristine);
        assert_eq!(four(&d, &c, &host.texture), host_pristine);
    }
    assert_eq!(
        selection(&preset(QualityTier::Ultra, true)),
        (COLD, Some(Quality::High))
    );
    assert_eq!((count, draws), (13, 3));
}
