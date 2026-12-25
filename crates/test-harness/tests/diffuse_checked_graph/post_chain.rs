//! Joint actual G03/G04 HDR feeds actual G01 histogram/SDR/HUD in one
//! checked graph. Selected G01 attribution includes the joint work only
//! within the whole native aggregate; no per-effect split or physical claim.
use super::*;
use gge_profiler::frame_query::{PassKey, d3d11::FramePoll};
#[path = "../common/g01_display.rs"]
mod g01_display;
use g01_display::*;

#[derive(Clone, Copy, PartialEq)]
enum Cross {
    None,
    Histogram,
    Preview,
    Hud,
}
fn connected_plan(which: PlanId, cross: Cross) -> CheckedExecutionPlan {
    let v = |n| Variant::new(n).unwrap();
    let active = Variants::only(v(1)).union(Variants::only(v(2)));
    let mut decl = DECL.to_vec();
    decl.extend([
        resource(19, HIST, Storage::Retained),
        resource(20, METER, Storage::PreviousHistory { backing: 109 }),
        resource(21, METER, Storage::NextHistory),
        resource(22, PRE, Storage::Retained),
        resource(23, HUD, Storage::Input { backing: 123 }),
        resource(24, SDR, Storage::Retained),
    ]);
    let mut history = HISTORY.to_vec();
    history.push(HistoryLink {
        key: HistoryKey(6),
        previous: ResourceId(20),
        next: ResourceId(21),
    });
    let geometry = [
        port(4, NORMAL),
        port(5, MOTION),
        port(6, ALBEDO),
        port(3, DEPTH),
    ];
    let gather_r = [
        port(3, DEPTH),
        port(4, NORMAL),
        port(1, DIRECT),
        port(6, ALBEDO),
        port(2, APERTURE),
    ];
    let gather_w = [port(7, BOUNCE), port(8, SKY), port(9, GATHER_DIAG)];
    let cold = [
        port(7, BOUNCE),
        port(8, SKY),
        port(3, DEPTH),
        port(4, NORMAL),
        port(6, ALBEDO),
    ];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        cold[3],
        cold[4],
        port(5, MOTION),
        port(14, BOUNCE),
        port(15, SKY),
        port(16, DEPTH),
        port(17, NORMAL),
        port(18, ALBEDO),
    ];
    let resolve_w = [port(10, BOUNCE), port(11, SKY), port(12, TEMP_DIAG)];
    let composite_r = [port(0, HDR), port(10, BOUNCE), port(11, SKY)];
    let composite_w = [port(13, HDR)];
    let hist_r = [port(if cross == Cross::Histogram { 0 } else { 13 }, HDR)];
    let hist_w = [port(19, HIST)];
    let meter_cold = [port(19, HIST)];
    let meter_warm = [port(19, HIST), port(20, METER)];
    let meter_w = [port(21, METER)];
    let preview_r = [
        port(if cross == Cross::Preview { 0 } else { 13 }, HDR),
        port(21, METER),
    ];
    let preview_w = [port(22, PRE)];
    let hud_r = [
        port(22, PRE),
        port(23, HUD),
        port(21, METER),
        port(if cross == Cross::Hud { 0 } else { 13 }, HDR),
    ];
    let hud_w = [port(24, SDR)];
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual owned joint diffuse D32/MRT geometry",
            reads: &[],
            writes: &geometry,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "actual joint G03/G04 gather",
            reads: &gather_r,
            writes: &gather_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "actual joint G03/G04 cold resolve",
            reads: &cold,
            writes: &resolve_w,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(31),
            name: "actual joint G03/G04 warm resolve",
            reads: &warm,
            writes: &resolve_w,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(40),
            name: "actual joint G03/G04 HDR composition",
            reads: &composite_r,
            writes: &composite_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(50),
            name: "G01 exact joint diffuse HDR histogram",
            reads: &hist_r,
            writes: &hist_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(60),
            name: "G01 initial current meter",
            reads: &meter_cold,
            writes: &meter_w,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(61),
            name: "G01 actual paired meter adaptation",
            reads: &meter_warm,
            writes: &meter_w,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(70),
            name: "G01 exact diffuse HDR and current EV preview",
            reads: &preview_r,
            writes: &preview_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(80),
            name: "G01 separately supplied display HUD",
            reads: &hud_r,
            writes: &hud_w,
            after: &[],
            variants: active,
        },
    ];
    let (mode, exports): (_, &[_]) = if which == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (
            Mode::Execute,
            &[
                ResourceId(24),
                ResourceId(13),
                ResourceId(22),
                ResourceId(21),
            ],
        )
    };
    let compiled = compile(&decl, &passes, exports, v(which.0)).unwrap();
    if which != OFF && cross == Cross::None {
        assert_eq!(
            compiled.order,
            [
                PassId(10),
                PassId(20),
                if which == COLD {
                    PassId(30)
                } else {
                    PassId(31)
                },
                PassId(40),
                PassId(50),
                if which == COLD {
                    PassId(60)
                } else {
                    PassId(61)
                },
                PassId(70),
                PassId(80)
            ]
        );
    }
    CheckedExecutionPlan::new(
        which,
        mode,
        PlanSpec {
            resources: &decl,
            passes: &passes,
            exports,
            history: &history,
            variant: v(which.0),
        },
        &compiled,
    )
    .unwrap()
}
fn connected_plans() -> Vec<CheckedExecutionPlan> {
    [OFF, COLD, WARM]
        .into_iter()
        .map(|p| connected_plan(p, Cross::None))
        .collect()
}
fn connected_bindings<'a>(
    graph_plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 3],
    hud: &'a Input,
    ts: [Ticket; 23],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    // Reuse every exact native diffuse role/ping-pong mapping; extend only
    // the six extra G01 ports. Never relabel a previous surface or HUD.
    let original = bindings(
        &plan(graph_plan.id(), false),
        epoch,
        submission,
        inputs,
        ts[..16].try_into().unwrap(),
        current,
    );
    graph_plan
        .resources()
        .iter()
        .map(|p| {
            if let Some(b) = original.iter().find(|b| b.id == p.resource.id) {
                return *b;
            }
            let (declared_backing, source) = match p.resource.id.0 {
                19 => (None, Source::Arena { ticket: ts[16] }),
                20 => (
                    Some(109),
                    Source::Arena {
                        ticket: ts[17 + 1 - current],
                    },
                ),
                21 => (
                    None,
                    Source::Arena {
                        ticket: ts[17 + current],
                    },
                ),
                22 => (None, Source::Arena { ticket: ts[19] }),
                23 => (
                    Some(123),
                    Source::Input {
                        texture: &hud.texture,
                        srv: &hud.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                ),
                24 => (None, Source::Arena { ticket: ts[20] }),
                _ => panic!("closed G01 port"),
            };
            NativeBinding {
                id: p.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn keys() -> [PassKey; 4] {
    [0, 1, 2, 3].map(|ordinal| PassKey::new(1, ordinal).unwrap())
}
fn check_coverage(c: SelectedCoverage, plan: PlanId) {
    let off = plan == OFF;
    assert_eq!((c.plan(), c.bypass()), (plan, off));
    for e in SelectedEffect::ALL {
        assert_eq!(c.requested(e), e == SelectedEffect::G01);
        assert_eq!(c.measured(e), !off && e == SelectedEffect::G01);
        assert!(!c.omitted(e));
    }
    assert_eq!(
        (
            c.measured_stages(),
            c.omitted_stages(),
            c.joint_stages(),
            c.geometry_passes(),
            c.generic_passes(),
            c.total_passes()
        ),
        if off {
            (0, 0, 0, 0, 0, 0)
        } else {
            (4, 0, 3, 1, 0, 8)
        }
    );
}
fn collect_selected(
    p: &mut SelectedGraphProfiler<'_>,
    t: ProfileSubmission,
    coverage: SelectedCoverage,
) -> bool {
    assert_eq!(t.admission(), Admission::Recorded);
    assert_eq!(t.status(), FrameStatus::Complete);
    assert_eq!(t.owner(), p.owner());
    check_coverage(coverage, coverage.plan());
    assert!(!coverage.bypass());
    let deadline = Instant::now() + Duration::from_secs(10);
    let r = loop {
        match p.poll_oldest() {
            FramePoll::Completed(r) => break r,
            FramePoll::Pending { frame } => {
                assert_eq!(frame, t.frame());
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("actual selected diffuse/G01 native marker poll {other:?}"),
        }
    };
    assert_eq!((r.owner(), r.frame()), (t.owner(), t.frame()));
    assert_eq!(r.passes().map(|row| row.key).collect::<Vec<_>>(), keys());
    let mut out = std::io::stdout().lock();
    match r.aggregate() {
        Aggregate::Interval(a) => {
            let valid = |m: gge_profiler::Sample| {
                assert_eq!((m.frame, m.frequency_hz), (t.frame().get(), a.frequency_hz));
                assert!(m.frequency_hz > 0 && m.start_tick <= m.end_tick);
                assert_eq!(
                    m.elapsed_ns(),
                    Some(
                        u128::from(m.end_tick - m.start_tick) * 1_000_000_000
                            / u128::from(m.frequency_hz)
                    )
                );
            };
            valid(a);
            let mut last = a.start_tick;
            for row in r.passes() {
                let PassTiming::Interval(m) = row.timing else {
                    panic!("partial selected marker")
                };
                valid(m);
                assert!(last <= m.start_tick && m.end_tick <= a.end_tick);
                last = m.end_tick;
            }
            writeln!(out,"OWNED_DIFFUSE_G01_SELECTED WARP owner={:?} frame={} plan={:?} scope=whole_graph_aggregate_g01_only_markers joint_aggregate_only=3 geometry=1 measured=4 aggregate_start={} aggregate_end={} hz={} status=actual_distinct_consumer_verified_no_present",r.owner(),r.frame(),coverage.plan(),a.start_tick,a.end_tick,a.frequency_hz).unwrap();
            for row in r.passes() {
                let PassTiming::Interval(m) = row.timing else {
                    unreachable!()
                };
                writeln!(out,"OWNED_DIFFUSE_G01_SELECTED WARP owner={:?} frame={} effect={} ordinal={} start={} end={} hz={}",r.owner(),r.frame(),row.key.effect(),row.key.ordinal(),m.start_tick,m.end_tick,m.frequency_hz).unwrap();
            }
            out.flush().unwrap();
            true
        }
        Aggregate::Discarded(reason) => {
            assert!(matches!(
                reason,
                Reject::ClockDisjoint
                    | Reject::ZeroFrequency
                    | Reject::ReversedAggregate
                    | Reject::MissingOrUnexpectedMarker
                    | Reject::MarkerOrderOrContainment
            ));
            assert!(
                r.passes()
                    .all(|row| row.timing == PassTiming::Discarded(reason))
            );
            writeln!(out,"OWNED_DIFFUSE_G01_SELECTED WARP owner={:?} frame={} scope=whole_graph_aggregate_g01_only_markers status=discarded reason={reason:?} numeric=unavailable",r.owner(),r.frame()).unwrap();
            out.flush().unwrap();
            false
        }
    }
}
fn collect_failed_selected(p: &mut SelectedGraphProfiler<'_>, t: ProfileSubmission) {
    assert_eq!(
        (t.owner(), t.admission(), t.status()),
        (p.owner(), Admission::Recorded, FrameStatus::PassFailed)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let r = loop {
        match p.poll_oldest() {
            FramePoll::Completed(r) => break r,
            FramePoll::Pending { frame } => {
                assert_eq!(frame, t.frame());
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("actual failed selected raw poll {other:?}"),
        }
    };
    assert_eq!((r.owner(), r.frame()), (t.owner(), t.frame()));
    let reason = Reject::Frame(FrameStatus::PassFailed);
    assert_eq!(r.aggregate(), Aggregate::Discarded(reason));
    assert_eq!(r.passes().map(|row| row.key).collect::<Vec<_>>(), keys());
    assert!(
        r.passes()
            .all(|row| row.timing == PassTiming::Discarded(reason))
    );
    let mut out = std::io::stdout().lock();
    writeln!(out,"OWNED_DIFFUSE_G01_SELECTED WARP owner={:?} frame={} status=discarded reason=PassFailed numeric=unavailable consumer_verified=false",r.owner(),r.frame()).unwrap();
    out.flush().unwrap();
}
fn report_none(
    t: ProfileSubmission,
    c: SelectedCoverage,
    admission: Admission,
    status: FrameStatus,
) {
    check_coverage(c, c.plan());
    assert_eq!((t.admission(), t.status()), (admission, status));
    let mut out = std::io::stdout().lock();
    writeln!(out,"OWNED_DIFFUSE_G01_SELECTED WARP owner={:?} frame={} plan={:?} measured={} joint_aggregate_only={} geometry={} status={admission:?} numeric=unavailable consumer_verified=true",t.owner(),t.frame(),c.plan(),c.measured_stages(),c.joint_stages(),c.geometry_passes()).unwrap();
    out.flush().unwrap();
}

#[test]
fn actual_selected_g01_includes_joint_diffuse_work_only_in_whole_aggregate() {
    use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice};
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    gge_shader_pack::verify_exposure_slices(EMETA, HIST_CS, RESET, ADAPT, PREVIEW).unwrap();
    let (d, c) = device();
    let dxgi: IDXGIDevice = d.cast().unwrap();
    let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter().unwrap().cast().unwrap() };
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    let initial = chart(false);
    let raised = chart(true);
    let base = input(&d, &initial.base);
    let direct = input(&d, &initial.direct);
    let aperture = input(&d, &initial.aperture);
    let inputs = [&base, &direct, &aperture];
    let huds = [hud_pixels(false), hud_pixels(true)];
    let hud_inputs = huds.each_ref().map(|pixels| hud_input(&d, pixels));
    let host_pixels = vec![[0.25, 0.5, 0.75, 1.]; PIXELS];
    let host = input(&d, &host_pixels);
    let mut arena =
        unsafe { OwnedResources::new(&d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let depth = ResourceDesc::Depth {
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
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let meter = ResourceDesc::Texture {
        width: 1,
        height: 1,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let display = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba8Unorm,
        role: TextureRole::Color,
    };
    let Configured::Allocated(set) = arena
        .configure(&[
            depth,
            depth,
            color,
            color,
            color,
            color,
            storage,
            storage,
            storage,
            storage,
            color,
            storage,
            storage,
            storage,
            storage,
            storage,
            ResourceDesc::LuminanceHistogram,
            meter,
            meter,
            display,
            display,
            meter,
            storage,
        ])
        .unwrap()
    else {
        panic!("actual connected resource arena")
    };
    let ts: [Ticket; 23] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let diffuse_ts: [Ticket; 16] = ts[..16].try_into().unwrap();
    let epoch = GraphEpoch {
        device_owner: 51,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let mut vertex = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vertex))
            .unwrap();
    }
    let vertex = vertex.unwrap();
    let geo = geo_shader(&d);
    let gather = compute(
        &d,
        GATHER,
        s!("CSDiffuseGather"),
        &[
            "DeviceDepth",
            "WorldNormal",
            "DirectRadiance",
            "DiffuseAlbedo",
            "ExplicitSky",
        ],
        &["FreshBounce", "FreshSky", "GatherDiagnostic"],
        Some(48),
    );
    let resolve = compute(
        &d,
        RESOLVE,
        s!("CSDiffuseTemporal"),
        &[
            "FreshBounce",
            "FreshSky",
            "CurrentDepth",
            "CurrentNormal",
            "CurrentAlbedo",
            "MotionStatus",
            "PreviousBounce",
            "PreviousSky",
            "PreviousDepth",
            "PreviousNormal",
            "PreviousAlbedo",
        ],
        &["ResolvedBounce", "ResolvedSky", "Diagnostic"],
        Some(64),
    );
    let compose = compute(
        &d,
        COMPOSE,
        s!("CSDiffuseComposite"),
        &["LinearBase", "ResolvedBounce", "ResolvedSky"],
        &["Composite"],
        None,
    );
    let mut cs = [None, None, None];
    for (dst, bytes) in cs.iter_mut().zip([HIST_CS, RESET, ADAPT]) {
        unsafe {
            d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(dst))
                .unwrap();
        }
    }
    let [hist, reset, adapt] = cs.map(Option::unwrap);
    let mut preview = None;
    unsafe {
        d.CreatePixelShader(PREVIEW, None::<&ID3D11ClassLinkage>, Some(&mut preview))
            .unwrap();
    }
    let preview = preview.unwrap();
    let hud = hud_shader(&d);
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let gather_cb = [Some(constants(&d, &gather_wire(3)))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false, 3)))];
    let meter_cb = [Some(constants(
        &d,
        &[0.18f32, -6., 6., 0., 0.25, 1., 0.25, 0.].map(f32::to_bits),
    ))];
    let graphics = |p, pass, pixel, cb| GraphicsRecipe {
        plan: p,
        pass: PassId(pass),
        vertex: &vertex,
        vertex_classes: &[],
        vertex_constants: &[],
        vertex_samplers: &[],
        vertex_reads: 0,
        pixel,
        pixel_classes: &[],
        pixel_constants: cb,
        pixel_samplers: &[],
    };
    let compute = |p, pass, shader, cb, threads| ComputeRecipe {
        plan: p,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants: cb,
        samplers: &[],
        threads,
    };
    let group = |p, resolve_pass, meter_pass, meter_shader| {
        [
            PassRecipe::DiffuseGeometry(graphics(p, 10, &geo, &geometry_cb)),
            PassRecipe::DiffuseGather(compute(p, 20, &gather, &gather_cb, [8, 8])),
            PassRecipe::DiffuseResolve(compute(p, resolve_pass, &resolve, &resolve_cb, [8, 8])),
            PassRecipe::DiffuseComposite(compute(p, 40, &compose, &[], [8, 8])),
            PassRecipe::LuminanceHistogram(compute(p, 50, &hist, &[], [16, 16])),
            PassRecipe::ExposureResolve(compute(p, meter_pass, meter_shader, &meter_cb, [1, 1])),
            PassRecipe::ExposurePreview(graphics(p, 70, &preview, &[])),
            PassRecipe::HudComposite(graphics(p, 80, &hud, &[])),
        ]
    };
    let mut recipes = Vec::new();
    recipes.extend(group(COLD, 30, 60, &reset));
    recipes.extend(group(WARM, 31, 61, &adapt));
    let NativeView::LuminanceHistogram {
        buffer,
        srv: _,
        uav,
    } = arena.view(ts[16]).unwrap().native
    else {
        panic!("actual G01 bins")
    };
    for t in [ts[0], ts[1]] {
        let NativeView::Depth { dsv, .. } = arena.view(t).unwrap().native else {
            panic!("actual depth sentinel");
        };
        unsafe {
            c.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 1., 0);
        }
    }
    for t in [ts[2], ts[3], ts[4], ts[5], ts[10], ts[19], ts[20]] {
        let NativeView::Texture { rtv: Some(rtv), .. } = arena.view(t).unwrap().native else {
            panic!("actual display target")
        };
        unsafe {
            c.ClearRenderTargetView(rtv, &[0.1, 0.2, 0.3, 1.]);
        }
    }
    for t in [
        ts[6], ts[7], ts[8], ts[9], ts[11], ts[12], ts[13], ts[14], ts[15], ts[17], ts[18], ts[21],
        ts[22],
    ] {
        let NativeView::Texture { uav: Some(uav), .. } = arena.view(t).unwrap().native else {
            panic!("actual HDR/meter target")
        };
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
        }
    }
    unsafe {
        c.ClearUnorderedAccessViewUint(uav, &[97; 4]);
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        c.CSSetShaderResources(
            0,
            Some(&std::array::from_fn::<_, 11, _>(|_| Some(host.srv.clone()))),
        );
        c.PSSetShaderResources(
            0,
            Some(&std::array::from_fn::<_, 4, _>(|_| Some(host.srv.clone()))),
        );
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    let before = state(&c);
    let verify_state = || {
        assert_eq!(state(&c), before);
        let (mut ps, mut high) = ([None, None, None, None], [None]);
        unsafe {
            c.PSGetShaderResources(0, Some(&mut ps));
            c.PSGetShaderResources(127, Some(&mut high));
        }
        assert!(
            ps.iter()
                .chain(&high)
                .all(|p| p.as_ref().map(id) == Some(id(&host.srv)))
        );
    };
    let snapshot = || {
        // Every connected HDR/meter/display target is independent actual raw
        // readback, not a copied CPU oracle. Also preserve both histories.
        let layers = ts
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 16)
            .map(|(i, t)| {
                read_bytes(
                    &d,
                    &c,
                    texture(&arena, *t),
                    if matches!(i, 0 | 1 | 19 | 20) { 4 } else { 16 },
                )
            })
            .collect::<Vec<_>>();
        (read_hist(&d, &c, buffer), layers)
    };
    let sentinel = snapshot();
    assert_eq!(sentinel.0, [97; 256]);
    for (cross, denied) in [
        (Cross::Histogram, 70),
        (Cross::Preview, 70),
        (Cross::Hud, 80),
    ] {
        assert!(
            matches!(unsafe{GraphExecutor::attach_mixed(&c,epoch,vec![connected_plan(COLD,cross)],&recipes[..8])},Err(GraphError::InvalidRecipe(COLD,p))if p==PassId(denied))
        );
        assert_eq!(snapshot(), sentinel);
        verify_state();
    }
    let mut graph =
        unsafe { GraphExecutor::attach_mixed(&c, epoch, connected_plans(), &recipes).unwrap() };
    // No all-single or joint-only scope may relabel the other family's work.
    assert!(matches!(
        unsafe { graph.create_profiler(&[OFF, COLD, WARM], 1) },
        Err(ProfileError::UnsupportedRecipe(COLD, PassId(10)))
    ));
    assert!(matches!(
        unsafe { graph.create_joint_diffuse_profiler(&[OFF, COLD, WARM], 1) },
        Err(ProfileError::UnsupportedRecipe(COLD, PassId(50)))
    ));
    assert!(matches!(
        unsafe { graph.create_selected_profiler(&[OFF, COLD, WARM], 1, &[SelectedEffect::G02]) },
        Err(ProfileError::SelectionUnavailable(COLD))
    ));
    let mut profiler = unsafe {
        graph
            .create_selected_profiler(&[OFF, COLD, WARM], 1, &[SelectedEffect::G01])
            .unwrap()
    };
    assert_eq!(profiler.plan().keys().collect::<Vec<_>>(), keys());
    for id in [OFF, COLD, WARM] {
        check_coverage(profiler.coverage(id).unwrap(), id);
    }
    let display_consumer = hud_input(&d, &vec![[0; 4]; PIXELS]);
    let hdr_consumer = input(&d, &vec![[0.; 4]; PIXELS]);
    let original_huds = hud_inputs
        .each_ref()
        .map(|p| read_bytes(&d, &c, &p.texture, 4));
    let mut first_timing = None;
    let mut calibrated = 0usize;
    let mut previous_diffuse = None;
    let mut previous_ev = None;
    let mut first = None;
    for (submission, which, current, variant, mask, hud_index) in [
        (1, COLD, 0, 0, 3, 0),
        (2, WARM, 1, 0, 3, 0),
        (3, WARM, 0, 1, 1, 1),
        (4, WARM, 1, 0, 2, 1),
        // Second independent cold frame deliberately changes only HUD. Source
        // is restored to the exact first chart and both histories aren't read.
        (5, COLD, 0, 0, 3, 1),
    ] {
        let source = if matches!(submission, 1 | 5) {
            &initial
        } else {
            &raised
        };
        if matches!(submission, 2 | 5) {
            for (input, pixels) in
                inputs
                    .into_iter()
                    .zip([&source.base, &source.direct, &source.aperture])
            {
                upload(&c, &input.texture, pixels);
            }
        }
        update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, variant, 0]);
        update(&c, gather_cb[0].as_ref().unwrap(), &gather_wire(mask));
        update(
            &c,
            resolve_cb[0].as_ref().unwrap(),
            &resolve_wire(which == WARM, mask),
        );
        let b = connected_bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            inputs,
            &hud_inputs[hud_index],
            ts,
            current,
        );
        if submission == 1 {
            let mut rival = unsafe {
                GraphExecutor::attach_mixed(&c, epoch, connected_plans(), &recipes).unwrap()
            };
            assert!(matches!(
                unsafe {
                    rival.execute_selected_profiled_frame(
                        which,
                        epoch,
                        submission,
                        Some(&arena),
                        &b,
                        &mut profiler,
                    )
                },
                Err(ProfileError::ForeignGraph)
            ));
            assert!(matches!(
                unsafe {
                    graph.execute_selected_profiled_frame(
                        which,
                        epoch,
                        0,
                        Some(&arena),
                        &b,
                        &mut profiler,
                    )
                },
                Err(ProfileError::ZeroSubmission)
            ));
            assert_eq!(
                (
                    rival.issued_dispatches(),
                    rival.issued_draws(),
                    profiler.pending_count()
                ),
                (0, 0, 0)
            );
            assert_eq!(snapshot(), sentinel);
            verify_state();
        }
        if submission == 2 {
            let old = snapshot();
            let mut wrong = b.clone();
            wrong
                .iter_mut()
                .find(|r| r.id == ResourceId(20))
                .unwrap()
                .source = Source::Arena { ticket: ts[21] };
            assert!(matches!(
                unsafe {
                    graph.execute_selected_profiled_frame(
                        which,
                        epoch,
                        submission,
                        Some(&arena),
                        &wrong,
                        &mut profiler,
                    )
                },
                Err(ProfileError::Graph {
                    error: GraphError::Logical(ExecutionError::HistoryMismatch(HistoryKey(6))),
                    timing: None
                })
            ));
            assert_eq!(profiler.pending_count(), 1);
            let mut wrong = b.clone();
            wrong
                .iter_mut()
                .find(|r| r.id == ResourceId(15))
                .unwrap()
                .source = Source::Arena { ticket: ts[22] };
            assert!(matches!(
                unsafe {
                    graph.execute_selected_profiled_frame(
                        which,
                        epoch,
                        submission,
                        Some(&arena),
                        &wrong,
                        &mut profiler,
                    )
                },
                Err(ProfileError::Graph {
                    error: GraphError::Logical(ExecutionError::HistoryMismatch(HistoryKey(2))),
                    timing: None
                })
            ));
            assert_eq!(profiler.pending_count(), 1);
            assert_eq!(snapshot(), old);
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (5, 3));
            verify_state();
        }
        let receipt = unsafe {
            graph
                .execute_selected_profiled_frame(
                    which,
                    epoch,
                    submission,
                    Some(&arena),
                    &b,
                    &mut profiler,
                )
                .unwrap()
        };
        let t = receipt.timing();
        let coverage = receipt.coverage();
        check_coverage(coverage, which);
        assert_eq!(Some(coverage), profiler.coverage(which));
        assert_eq!(
            (t.owner(), t.frame().get(), t.status()),
            (profiler.owner(), submission, FrameStatus::Complete)
        );
        assert_eq!(
            t.admission(),
            if submission == 2 {
                Admission::Full
            } else {
                Admission::Recorded
            }
        );
        let native = receipt.native();
        assert_eq!(
            (
                native.logical().epoch(),
                native.logical().plan(),
                native.logical().submission(),
                native.logical().bypass()
            ),
            (epoch, which, submission, false)
        );
        let exports = native
            .exports()
            .map(|e| {
                assert_eq!(e.receipt().origin(), ExportOrigin::DeclaredWrite);
                e.texture()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            exports.iter().map(|t| id(*t)).collect::<Vec<_>>(),
            [
                id(texture(&arena, ts[20])),
                id(texture(&arena, ts[15])),
                id(texture(&arena, ts[19])),
                id(texture(&arena, ts[17 + current]))
            ]
        );
        assert_ne!(id(exports[0]), id(&display_consumer.texture));
        verify_state();
        // Entire aggregate and marker window have ended. Separate actual
        // offscreen consumer, not a game Present or native RuntimeOwner ACK.
        unsafe {
            c.CopyResource(&display_consumer.texture, exports[0]);
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        let final_color = read_bytes(&d, &c, texture(&arena, ts[20]), 4);
        assert_eq!(
            read_bytes(&d, &c, &display_consumer.texture, 4),
            final_color
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (submission * 5, submission * 3)
        );
        let o = check_frame(
            &d,
            &c,
            &arena,
            diffuse_ts,
            current,
            variant,
            mask,
            source,
            if which == WARM {
                previous_diffuse.as_ref()
            } else {
                None
            },
        );
        let hdr = four(&d, &c, texture(&arena, ts[15]));
        assert_ne!(
            hdr, source.base,
            "actual diffuse output changes actual scene radiance"
        );
        let bins = hist_reference(&hdr);
        assert_eq!(
            read_hist(&d, &c, buffer),
            bins,
            "G01 exact bins must follow current diffuse HDR"
        );
        if submission == 1 {
            assert_ne!(
                bins,
                hist_reference(&source.base),
                "nonvacuous diffuse HDR crosses histogram bin"
            );
        }
        let want = meter_reference(bins, if which == WARM { previous_ev } else { None });
        let raw_meter = read_bytes(&d, &c, texture(&arena, ts[17 + current]), 16);
        let actual_meter = std::array::from_fn(|k| {
            f32::from_le_bytes(raw_meter[k * 4..(k + 1) * 4].try_into().unwrap())
        });
        close(actual_meter, want, 2e-5);
        let pre = read_bytes(&d, &c, texture(&arena, ts[19]), 4);
        for (i, pixel) in hdr.iter().enumerate() {
            let actual_pre: [u8; 4] = pre[i * 4..(i + 1) * 4].try_into().unwrap();
            let expected = preview_reference(*pixel, want[0]);
            for k in 0..3 {
                assert!(
                    actual_pre[k].abs_diff(expected[k]) <= 1,
                    "actual connected SDR {i}:{k}"
                );
            }
            assert_eq!(actual_pre[3], expected[3]);
            let expected = hud_reference(actual_pre, huds[hud_index][i]);
            let actual: [u8; 4] = final_color[i * 4..(i + 1) * 4].try_into().unwrap();
            for k in 0..4 {
                if matches!(huds[hud_index][i][3], 0 | 255) {
                    assert_eq!(actual[k], expected[k]);
                } else {
                    assert!(
                        actual[k].abs_diff(expected[k]) <= 1,
                        "actual connected HUD {i}:{k}"
                    );
                }
            }
        }
        if submission == 1 {
            first = Some((
                read_bytes(&d, &c, texture(&arena, ts[15]), 16),
                bins,
                raw_meter.clone(),
                pre.clone(),
                final_color.clone(),
            ));
        }
        if submission == 5 {
            let (old_hdr, old_bins, old_meter, old_pre, old_final) = first.as_ref().unwrap();
            assert_eq!(
                (
                    &read_bytes(&d, &c, texture(&arena, ts[15]), 16),
                    &bins,
                    &raw_meter,
                    &pre
                ),
                (old_hdr, old_bins, old_meter, old_pre)
            );
            assert_ne!(
                &final_color, old_final,
                "actual HUD-only cold pair changed final display"
            );
        }
        for (input, pixels) in
            inputs
                .into_iter()
                .zip([&source.base, &source.direct, &source.aperture])
        {
            assert_eq!(
                four(&d, &c, &input.texture)
                    .iter()
                    .map(|p| p.map(f32::to_bits))
                    .collect::<Vec<_>>(),
                pixels
                    .iter()
                    .map(|p| p.map(f32::to_bits))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(four(&d, &c, &host.texture), host_pixels);
        for (input, old) in hud_inputs.iter().zip(&original_huds) {
            assert_eq!(&read_bytes(&d, &c, &input.texture, 4), old);
        }
        verify_state();
        if submission == 1 {
            first_timing = Some((t, coverage));
        } else if submission == 2 {
            report_none(t, coverage, Admission::Full, FrameStatus::Complete);
            let (first, first_coverage) = first_timing.take().unwrap();
            calibrated += usize::from(collect_selected(&mut profiler, first, first_coverage));
        } else {
            calibrated += usize::from(collect_selected(&mut profiler, t, coverage));
        }
        assert_eq!(profiler.pending_count(), usize::from(submission == 1));
        previous_diffuse = Some(o);
        previous_ev = Some(want[0]);
    }
    assert!(
        calibrated > 0,
        "actual WARP must supply a calibrated complete selected bracket"
    );
    let stored = snapshot();
    let b = connected_bindings(
        graph.plan(OFF).unwrap(),
        epoch,
        6,
        inputs,
        &hud_inputs[0],
        ts,
        0,
    );
    let r = unsafe {
        graph
            .execute_selected_profiled_frame(OFF, epoch, 6, None, &b, &mut profiler)
            .unwrap()
    };
    let coverage = r.coverage();
    check_coverage(coverage, OFF);
    assert!(r.native().logical().bypass());
    assert_eq!(r.native().exports().len(), 1);
    let out = r.native().exports().next().unwrap();
    assert_eq!(id(out.texture()), id(&base.texture));
    assert_ne!(id(out.texture()), id(&hdr_consumer.texture));
    unsafe {
        c.CopyResource(&hdr_consumer.texture, out.texture());
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
    assert_eq!(four(&d, &c, &hdr_consumer.texture), initial.base);
    let t = r.timing();
    assert_eq!((t.owner(), t.frame().get()), (profiler.owner(), 6));
    report_none(t, coverage, Admission::NoDispatch, FrameStatus::NoDispatch);
    assert_eq!(snapshot(), stored);
    verify_state();
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (25, 15));
    assert_eq!(profiler.pending_count(), 0);
    assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
    let b = connected_bindings(
        graph.plan(WARM).unwrap(),
        epoch,
        7,
        inputs,
        &hud_inputs[0],
        ts,
        1,
    );
    assert!(matches!(
        unsafe {
            graph.execute_selected_profiled_frame(WARM, epoch, 7, Some(&arena), &b, &mut profiler)
        },
        Err(ProfileError::Graph {
            error: GraphError::Logical(ExecutionError::HistoryUnavailable(_)),
            timing: None
        })
    ));
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (25, 15));
    assert_eq!(profiler.pending_count(), 0);
    assert_eq!(snapshot(), stored);
    verify_state();

    let saved_final = read_bytes(&d, &c, texture(&arena, ts[20]), 4);
    let saved_consumer = read_bytes(&d, &c, &display_consumer.texture, 4);
    let NativeView::Texture { srv, .. } = arena.view(ts[20]).unwrap().native else {
        panic!("actual final display target")
    };
    // An actual high unowned SRV aliases the final RTV. The native guard
    // refuses only the final HUD pass, after real geometry+joint GI+meter
    // and preview work. No consumer submission or numeric partial receipt.
    unsafe {
        c.PSSetShaderResources(127, Some(&[Some(srv.clone())]));
    }
    let before_failure = state(&c);
    update(&c, geometry_cb[0].as_ref().unwrap(), &[W, H, 0, 0]);
    update(&c, gather_cb[0].as_ref().unwrap(), &gather_wire(3));
    update(&c, resolve_cb[0].as_ref().unwrap(), &resolve_wire(false, 3));
    let b = connected_bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        8,
        inputs,
        &hud_inputs[0],
        ts,
        1,
    );
    let Err(ProfileError::Graph {
        error: GraphError::Guard(gge_gfx_d3d11::pass_state::PassError::Aliased),
        timing: Some(t),
    }) = (unsafe {
        graph.execute_selected_profiled_frame(COLD, epoch, 8, Some(&arena), &b, &mut profiler)
    })
    else {
        panic!("actual final HUD alias guard must refuse");
    };
    assert_eq!(t.frame().get(), 8);
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (30, 17));
    assert_eq!(state(&c), before_failure);
    let mut high = [None];
    unsafe {
        c.PSGetShaderResources(127, Some(&mut high));
    }
    assert_eq!(high[0].as_ref().map(id), Some(id(srv)));
    assert_eq!(read_bytes(&d, &c, texture(&arena, ts[20]), 4), saved_final);
    assert_eq!(
        read_bytes(&d, &c, &display_consumer.texture, 4),
        saved_consumer
    );
    unsafe {
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
    collect_failed_selected(&mut profiler, t);
    assert_eq!(profiler.pending_count(), 0);
    assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
    let retry = connected_bindings(
        graph.plan(COLD).unwrap(),
        epoch,
        9,
        inputs,
        &hud_inputs[0],
        ts,
        1,
    );
    assert!(matches!(
        unsafe {
            graph.execute_selected_profiled_frame(
                COLD,
                epoch,
                9,
                Some(&arena),
                &retry,
                &mut profiler,
            )
        },
        Err(ProfileError::Graph {
            error: GraphError::Logical(ExecutionError::Poisoned),
            timing: None
        })
    ));
    assert_eq!(
        (
            graph.issued_dispatches(),
            graph.issued_draws(),
            profiler.pending_count()
        ),
        (30, 17, 0)
    );
    unsafe {
        c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
    }
    verify_state();
}
