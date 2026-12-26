//! Genuine connected owned G02 -> G01 HDR/SDR/HUD dependency. No game inputs,
//! physical GPU/timing, production capability or release-shader compiler claim.
use super::*;
use gge_gfx_d3d11::graph_executor::{
    GraphProfiler, NativeFrameReceipt, ProfileError, ProfileSubmission, ProfiledFrame,
    SelectedCoverage, SelectedEffect, SelectedGraphProfiler, SelectedProfiledFrame,
};
use gge_profiler::frame_query::{
    Aggregate, FrameStatus, PassKey, PassTiming, Reject,
    d3d11::{Admission, FramePoll},
};
use std::{
    io::Write,
    time::{Duration, Instant},
};

#[path = "../common/g01_display.rs"]
mod g01_display;
use g01_display::*;
// Just above a histogram-bin boundary: a genuine AO shadow on its explicit
// ambient component puts some pixels in a lower bin than the raw original.
const BASE: [f32; 4] = [0.52847, 0.52847, 0.52847, 0.7];
const AMBIENT_TERM: [f32; 4] = [0.3, 0.3, 0.3, 0.];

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
        resource(13, HIST, Storage::Retained),
        resource(14, METER, Storage::PreviousHistory { backing: 114 }),
        resource(15, METER, Storage::NextHistory),
        resource(16, PRE, Storage::Retained),
        resource(17, HUD, Storage::Input { backing: 117 }),
        resource(18, SDR, Storage::Retained),
    ]);
    let mut history = HISTORY.to_vec();
    history.push(HistoryLink {
        key: HistoryKey(4),
        previous: ResourceId(14),
        next: ResourceId(15),
    });
    let geometry = [port(3, NORMAL), port(4, MOTION), port(2, DEPTH)];
    let gather_reads = [port(2, DEPTH), port(3, NORMAL)];
    let gather_writes = [port(5, AO), port(6, POSITION)];
    let cold = [port(5, AO), port(6, POSITION), port(3, NORMAL)];
    let warm = [
        cold[0],
        cold[1],
        cold[2],
        port(4, MOTION),
        port(12, AO),
        port(10, DEPTH),
        port(11, NORMAL),
    ];
    let resolve_w = [port(7, AO), port(8, DIAG)];
    let compose_r = [port(0, HDR), port(1, AMBIENT), port(7, AO)];
    let compose_w = [port(9, HDR)];
    let hist_r = [port(if cross == Cross::Histogram { 0 } else { 9 }, HDR)];
    let hist_w = [port(13, HIST)];
    let meter_cold = [port(13, HIST)];
    let meter_warm = [port(13, HIST), port(14, METER)];
    let meter_w = [port(15, METER)];
    let preview_r = [
        port(if cross == Cross::Preview { 0 } else { 9 }, HDR),
        port(15, METER),
    ];
    let preview_w = [port(16, PRE)];
    let hud_r = [
        port(16, PRE),
        port(17, HUD),
        port(15, METER),
        port(if cross == Cross::Hud { 0 } else { 9 }, HDR),
    ];
    let hud_w = [port(18, SDR)];
    let passes = [
        Pass {
            id: PassId(10),
            name: "actual owned D32/MRT geometry",
            reads: &[],
            writes: &geometry,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(20),
            name: "owned AO gather",
            reads: &gather_reads,
            writes: &gather_writes,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(30),
            name: "owned AO cold",
            reads: &cold,
            writes: &resolve_w,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(31),
            name: "owned AO warm",
            reads: &warm,
            writes: &resolve_w,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(40),
            name: "owned AO ambient-only actual HDR",
            reads: &compose_r,
            writes: &compose_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(50),
            name: "histogram of actual AO HDR",
            reads: &hist_r,
            writes: &hist_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(60),
            name: "current G01 meter cold",
            reads: &meter_cold,
            writes: &meter_w,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(61),
            name: "current G01 meter adapt",
            reads: &meter_warm,
            writes: &meter_w,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(70),
            name: "G01 exact AO HDR and current meter preview",
            reads: &preview_r,
            writes: &preview_w,
            after: &[],
            variants: active,
        },
        Pass {
            id: PassId(80),
            name: "separate current display HUD",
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
                ResourceId(18),
                ResourceId(9),
                ResourceId(16),
                ResourceId(15),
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
fn connected_bindings<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 3],
    ts: [Ticket; 17],
    current: usize,
) -> Vec<NativeBinding<'a>> {
    let prev = 1 - current;
    let [base, ambient, hud] = inputs;
    plan.resources()
        .iter()
        .map(|p| {
            let loan = |i: &'a Input| Source::Input {
                texture: &i.texture,
                srv: &i.srv,
                producer_epoch: epoch,
                producer_submission: submission,
            };
            let arena = |i| Source::Arena { ticket: ts[i] };
            let (declared_backing, source) = match p.resource.id.0 {
                0 => (Some(100), loan(base)),
                1 => (Some(101), loan(ambient)),
                2 => (None, arena(current)),
                3 => (None, arena(2 + current)),
                4 => (None, arena(6)),
                5 => (None, arena(7)),
                6 => (None, arena(8)),
                7 => (None, arena(4 + current)),
                8 => (None, arena(9)),
                9 => (None, arena(10)),
                10 => (Some(102), arena(prev)),
                11 => (Some(103), arena(2 + prev)),
                12 => (Some(104), arena(4 + prev)),
                13 => (None, arena(11)),
                14 => (Some(114), arena(12 + prev)),
                15 => (None, arena(12 + current)),
                16 => (None, arena(14)),
                17 => (Some(117), loan(hud)),
                18 => (None, arena(15)),
                _ => panic!(),
            };
            NativeBinding {
                id: p.resource.id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn profile_keys(selected: bool) -> Vec<PassKey> {
    [(2, 0), (2, 1), (2, 2), (1, 0), (1, 1), (1, 2), (1, 3)]
        .into_iter()
        .filter(|(effect, _)| !selected || *effect == 1)
        .map(|(effect, ordinal)| PassKey::new(effect, ordinal).unwrap())
        .collect()
}
fn check_coverage(coverage: SelectedCoverage, id: PlanId) {
    let bypass = id == OFF;
    assert_eq!((coverage.plan(), coverage.bypass()), (id, bypass));
    assert!(coverage.requested(SelectedEffect::G01));
    assert!(!coverage.requested(SelectedEffect::G02));
    assert_eq!(coverage.measured(SelectedEffect::G01), !bypass);
    assert!(!coverage.measured(SelectedEffect::G02));
    assert_eq!(coverage.omitted(SelectedEffect::G02), !bypass);
    assert!(!coverage.omitted(SelectedEffect::G01));
    assert_eq!(
        (
            coverage.measured_stages(),
            coverage.omitted_stages(),
            coverage.joint_stages(),
            coverage.generic_passes(),
            coverage.geometry_passes(),
            coverage.total_passes()
        ),
        if bypass {
            (0, 0, 0, 0, 0, 0)
        } else {
            (4, 3, 0, 1, 0, 8)
        }
    );
}
enum ProbeRing<'ctx> {
    All(GraphProfiler<'ctx>),
    Selected(SelectedGraphProfiler<'ctx>),
}
enum ProbeFrame<'frame> {
    All(ProfiledFrame<'frame>),
    Selected(SelectedProfiledFrame<'frame>),
}
impl ProbeFrame<'_> {
    fn native(&self) -> &NativeFrameReceipt<'_> {
        match self {
            Self::All(f) => f.native(),
            Self::Selected(f) => f.native(),
        }
    }
    fn timing(&self) -> ProfileSubmission {
        match self {
            Self::All(f) => f.timing(),
            Self::Selected(f) => f.timing(),
        }
    }
}
impl<'ctx> ProbeRing<'ctx> {
    fn selected(&self) -> bool {
        matches!(self, Self::Selected(_))
    }
    fn owner(&self) -> gge_profiler::frame_query::FrameOwner {
        match self {
            Self::All(p) => p.owner(),
            Self::Selected(p) => p.owner(),
        }
    }
    fn pending_count(&self) -> usize {
        match self {
            Self::All(p) => p.pending_count(),
            Self::Selected(p) => p.pending_count(),
        }
    }
    fn poll_oldest(&mut self) -> FramePoll {
        match self {
            Self::All(p) => p.poll_oldest(),
            Self::Selected(p) => p.poll_oldest(),
        }
    }
    unsafe fn execute<'frame>(
        &mut self,
        graph: &'frame mut GraphExecutor<'ctx>,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&'frame OwnedResources>,
        resources: &'frame [NativeBinding<'frame>],
    ) -> Result<ProbeFrame<'frame>, ProfileError> {
        match self {
            Self::All(p) => {
                unsafe { graph.execute_profiled_frame(id, epoch, submission, arena, resources, p) }
                    .map(ProbeFrame::All)
            }
            Self::Selected(p) => unsafe {
                graph.execute_selected_profiled_frame(id, epoch, submission, arena, resources, p)
            }
            .map(|f| {
                check_coverage(f.coverage(), id);
                ProbeFrame::Selected(f)
            }),
        }
    }
}
fn collect_marker(
    profiler: &mut ProbeRing<'_>,
    submitted: ProfileSubmission,
    failure: bool,
) -> bool {
    assert_eq!(submitted.admission(), Admission::Recorded);
    assert_eq!(submitted.owner(), profiler.owner());
    let deadline = Instant::now() + Duration::from_secs(10);
    let receipt = loop {
        match profiler.poll_oldest() {
            FramePoll::Completed(receipt) => break receipt,
            FramePoll::Pending { frame } => {
                assert_eq!(frame, submitted.frame());
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("unexpected actual graph marker poll: {other:?}"),
        }
    };
    assert_eq!(receipt.owner(), submitted.owner());
    assert_eq!(receipt.frame(), submitted.frame());
    assert_eq!(
        receipt.passes().map(|p| p.key).collect::<Vec<_>>(),
        profile_keys(profiler.selected())
    );
    let mut out = std::io::stdout().lock();
    let scope = if profiler.selected() {
        "selected_g01_aggregate_includes_unlabelled_g02"
    } else {
        "all_registered_g01_g02"
    };
    match receipt.aggregate() {
        Aggregate::Interval(a) if !failure => {
            writeln!(out,"OWNED_CONNECTED_PROFILE WARP scope={scope} frame={} aggregate_start={} aggregate_end={} hz={} status=actual_consumer_submitted_no_present",a.frame,a.start_tick,a.end_tick,a.frequency_hz).unwrap();
            assert_eq!(submitted.status(), FrameStatus::Complete);
            let valid = |m: gge_profiler::Sample| {
                assert_eq!(m.frame, submitted.frame().get());
                assert_eq!(m.frequency_hz, a.frequency_hz);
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
            for row in receipt.passes() {
                let PassTiming::Interval(m) = row.timing else {
                    panic!("partial numeric receipt")
                };
                valid(m);
                assert!(last <= m.start_tick && m.end_tick <= a.end_tick);
                last = m.end_tick;
                writeln!(out,"OWNED_CONNECTED_PROFILE WARP scope={scope} frame={} effect={} ordinal={} start={} end={} hz={}",m.frame,row.key.effect(),row.key.ordinal(),m.start_tick,m.end_tick,m.frequency_hz).unwrap();
            }
            out.flush().unwrap();
            true
        }
        Aggregate::Discarded(reason) => {
            if failure {
                assert_eq!(reason, Reject::Frame(FrameStatus::PassFailed));
            } else {
                assert!(matches!(
                    reason,
                    Reject::ClockDisjoint
                        | Reject::ZeroFrequency
                        | Reject::ReversedAggregate
                        | Reject::MissingOrUnexpectedMarker
                        | Reject::MarkerOrderOrContainment
                ));
            }
            assert!(
                receipt
                    .passes()
                    .all(|p| p.timing == PassTiming::Discarded(reason))
            );
            writeln!(out,"OWNED_CONNECTED_PROFILE WARP scope={scope} frame={} status=discarded reason={reason:?}",submitted.frame()).unwrap();
            out.flush().unwrap();
            false
        }
        other => panic!("failed frame returned a numeric receipt: {other:?}"),
    }
}
#[test]
fn actual_ao_hdr_feeds_g01_meter_and_separate_hud_in_one_checked_graph() {
    run_connected(false, false);
}
#[test]
fn actual_profiled_ao_g01_graph_keeps_pixels_and_reports_one_clock() {
    run_connected(true, false);
}
#[test]
fn actual_selected_g01_markers_include_unlabelled_actual_ao_work_in_whole_graph() {
    run_connected(true, true);
}
fn run_connected(profiled: bool, selected: bool) {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    gge_shader_pack::verify_exposure_slices(EMETA, HIST_CS, RESET, ADAPT, PREVIEW).unwrap();
    let (d, c) = device();
    let base = input(&d, BASE);
    let ambient = input(&d, AMBIENT_TERM);
    let host = input(&d, [0.25, 0.5, 0.75, 1.]);
    let huds = [hud_pixels(false), hud_pixels(true)];
    let hud_inputs = huds.each_ref().map(|pixels| hud_input(&d, pixels));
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
            storage,
            storage,
            color,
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
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts: [Ticket; 17] = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 36,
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
        s!("CSAoReconstruct"),
        &["DeviceDepth", "WorldNormal"],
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
    let mut cs = [None, None, None];
    for (dst, b) in cs.iter_mut().zip([HIST_CS, RESET, ADAPT]) {
        unsafe {
            d.CreateComputeShader(b, None::<&ID3D11ClassLinkage>, Some(dst))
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
    let geo_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let gather_cb = [Some(constants(&d, &gather_wire()))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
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
    let recipe = |p, pass, shader, cb, threads| ComputeRecipe {
        plan: p,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants: cb,
        samplers: &[],
        threads,
    };
    let group = |p, ao_pass, meter_pass, meter_shader| {
        [
            PassRecipe::Fullscreen(graphics(p, 10, &geo, &geo_cb)),
            PassRecipe::AmbientOcclusionGather(recipe(p, 20, &gather, &gather_cb, [8, 8])),
            PassRecipe::AmbientOcclusionResolve(recipe(p, ao_pass, &resolve, &resolve_cb, [8, 8])),
            PassRecipe::AmbientOcclusionComposite(recipe(p, 40, &compose, &[], [8, 8])),
            PassRecipe::LuminanceHistogram(recipe(p, 50, &hist, &[], [16, 16])),
            PassRecipe::ExposureResolve(recipe(p, meter_pass, meter_shader, &meter_cb, [1, 1])),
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
    } = arena.view(ts[11]).unwrap().native
    else {
        panic!()
    };
    for t in [ts[14], ts[15]] {
        let NativeView::Texture { rtv: Some(rtv), .. } = arena.view(t).unwrap().native else {
            panic!()
        };
        unsafe {
            c.ClearRenderTargetView(rtv, &[0.1, 0.2, 0.3, 1.]);
        }
    }
    unsafe {
        c.ClearUnorderedAccessViewUint(uav, &[97; 4]);
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        c.CSSetShaderResources(
            0,
            Some(&std::array::from_fn::<_, 7, _>(|_| Some(host.srv.clone()))),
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
    let before_pre = read_bytes(&d, &c, texture(&arena, ts[14]), 4);
    let before_final = read_bytes(&d, &c, texture(&arena, ts[15]), 4);
    for (cross, denied) in [
        (Cross::Histogram, 70),
        (Cross::Preview, 70),
        (Cross::Hud, 80),
    ] {
        assert!(
            matches!(unsafe{GraphExecutor::attach_mixed(&c,epoch,vec![connected_plan(COLD,cross)],&recipes[..8])},Err(GraphError::InvalidRecipe(COLD,p))if p==PassId(denied))
        );
        assert_eq!(read_hist(&d, &c, buffer), [97; 256]);
        assert_eq!(read_bytes(&d, &c, texture(&arena, ts[14]), 4), before_pre);
        assert_eq!(read_bytes(&d, &c, texture(&arena, ts[15]), 4), before_final);
        verify_state();
    }
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            epoch,
            [OFF, COLD, WARM]
                .into_iter()
                .map(|p| connected_plan(p, Cross::None))
                .collect(),
            &recipes,
        )
    }
    .unwrap();
    let mut profiler = profiled.then(|| {
        assert!(matches!(
            unsafe { graph.create_joint_diffuse_profiler(&[OFF, COLD, WARM], 1) },
            Err(ProfileError::UnsupportedRecipe(COLD, PassId(20)))
        ));
        assert!(matches!(
            unsafe { graph.create_profiler(&[OFF], 1) },
            Err(ProfileError::InvalidVariants)
        ));
        assert!(matches!(
            unsafe { graph.create_profiler(&[COLD, COLD], 1) },
            Err(ProfileError::InvalidVariants)
        ));
        if selected {
            for effects in [&[][..], &[SelectedEffect::G01, SelectedEffect::G01][..]] {
                assert!(matches!(
                    unsafe { graph.create_selected_profiler(&[OFF, COLD, WARM], 1, effects) },
                    Err(ProfileError::InvalidSelection)
                ));
            }
            assert!(matches!(
                unsafe {
                    graph.create_selected_profiler(
                        &[OFF, COLD, WARM],
                        1,
                        &[SelectedEffect::G01, SelectedEffect::G08],
                    )
                },
                Err(ProfileError::SelectionUnavailable(COLD))
            ));
            let p = unsafe {
                graph.create_selected_profiler(&[OFF, COLD, WARM], 1, &[SelectedEffect::G01])
            }
            .unwrap();
            assert_eq!(p.plan().keys().collect::<Vec<_>>(), profile_keys(true));
            for id in [OFF, COLD, WARM] {
                check_coverage(p.coverage(id).unwrap(), id);
            }
            ProbeRing::Selected(p)
        } else {
            let p = unsafe { graph.create_profiler(&[OFF, COLD, WARM], 1) }.unwrap();
            assert_eq!(p.plan().keys().collect::<Vec<_>>(), profile_keys(false));
            ProbeRing::All(p)
        }
    });
    let display_consumer = profiled.then(|| hud_input(&d, &vec![[0, 0, 0, 0]; PIXELS]));
    let hdr_consumer = profiled.then(|| input(&d, [0.; 4]));
    let mut first_timing = None;
    let mut valid = 0;
    let original = four(&d, &c, &base.texture);
    let ambient_original = four(&d, &c, &ambient.texture);
    let original_bins = hist_reference(&original);
    let original_huds = hud_inputs
        .each_ref()
        .map(|h| read_bytes(&d, &c, &h.texture, 4));
    let mut previous_ao = None;
    let mut previous_ev = None;
    let mut first = None;
    for (submission, which, current, variant, hud_index) in
        [(1, COLD, 0, 0, 0), (2, WARM, 1, 0, 1), (3, WARM, 0, 1, 0)]
    {
        update(&c, geo_cb[0].as_ref().unwrap(), &[W, H, variant, 0]);
        update(
            &c,
            resolve_cb[0].as_ref().unwrap(),
            &resolve_wire(which == WARM),
        );
        let inputs = [&base, &ambient, &hud_inputs[hud_index]];
        let b = connected_bindings(
            graph.plan(which).unwrap(),
            epoch,
            submission,
            inputs,
            ts,
            current,
        );
        if submission == 1
            && let Some(p) = profiler.as_mut()
        {
            let mut rival = unsafe {
                GraphExecutor::attach_mixed(
                    &c,
                    epoch,
                    [OFF, COLD, WARM]
                        .into_iter()
                        .map(|p| connected_plan(p, Cross::None))
                        .collect(),
                    &recipes,
                )
            }
            .unwrap();
            assert!(matches!(
                unsafe { p.execute(&mut rival, which, epoch, submission, Some(&arena), &b) },
                Err(ProfileError::ForeignGraph)
            ));
            assert!(matches!(
                unsafe { p.execute(&mut graph, which, epoch, 0, Some(&arena), &b) },
                Err(ProfileError::ZeroSubmission)
            ));
            assert_eq!(
                (
                    rival.issued_dispatches(),
                    rival.issued_draws(),
                    p.pending_count()
                ),
                (0, 0, 0)
            );
            assert_eq!(read_hist(&d, &c, buffer), [97; 256]);
            verify_state();
        }
        if submission == 2 {
            let preserved_hist = read_hist(&d, &c, buffer);
            let preserved_pre = read_bytes(&d, &c, texture(&arena, ts[14]), 4);
            let preserved_final = read_bytes(&d, &c, texture(&arena, ts[15]), 4);
            let mut bad = b.clone();
            bad.iter_mut()
                .find(|r| r.id == ResourceId(14))
                .unwrap()
                .source = Source::Arena { ticket: ts[16] };
            if let Some(p) = profiler.as_mut() {
                assert_eq!(p.pending_count(), 1);
                assert!(matches!(
                    unsafe { p.execute(&mut graph, which, epoch, submission, Some(&arena), &bad) },
                    Err(ProfileError::Graph {
                        error: GraphError::Logical(ExecutionError::HistoryMismatch(HistoryKey(4))),
                        timing: None
                    })
                ));
                assert_eq!(p.pending_count(), 1);
            } else {
                assert!(matches!(
                    unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &bad) },
                    Err(GraphError::Logical(ExecutionError::HistoryMismatch(
                        HistoryKey(4)
                    )))
                ));
            }
            assert_eq!(read_hist(&d, &c, buffer), preserved_hist);
            assert_eq!(
                read_bytes(&d, &c, texture(&arena, ts[14]), 4),
                preserved_pre
            );
            assert_eq!(
                read_bytes(&d, &c, texture(&arena, ts[15]), 4),
                preserved_final
            );
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (5, 3));
            verify_state();
        }
        let inspect = |r: &NativeFrameReceipt<'_>| {
            assert_eq!(r.logical().submission(), submission);
            assert!(!r.logical().bypass());
            r.exports().map(|e| id(e.texture())).collect::<Vec<_>>()
        };
        let exports = if let Some(p) = profiler.as_mut() {
            let r = unsafe { p.execute(&mut graph, which, epoch, submission, Some(&arena), &b) }
                .unwrap();
            let timing = r.timing();
            assert_eq!(timing.owner(), p.owner());
            assert_eq!(timing.frame().get(), submission);
            assert_eq!(timing.status(), FrameStatus::Complete);
            assert_eq!(
                timing.admission(),
                if submission == 2 {
                    Admission::Full
                } else {
                    Admission::Recorded
                }
            );
            let exports = inspect(r.native());
            let out = r.native().exports().next().unwrap();
            let consumer = display_consumer.as_ref().unwrap();
            assert_ne!(id(out.texture()), id(&consumer.texture));
            // Actual consumer is independent of the graph-only marker scope.
            unsafe {
                c.CopyResource(&consumer.texture, out.texture());
                c.Flush();
                d.GetDeviceRemovedReason().unwrap();
            }
            assert_eq!(
                read_bytes(&d, &c, &consumer.texture, 4),
                read_bytes(&d, &c, out.texture(), 4)
            );
            if submission == 1 {
                first_timing = Some(timing);
            } else if submission == 2 {
                valid += usize::from(collect_marker(p, first_timing.take().unwrap(), false));
            } else {
                valid += usize::from(collect_marker(p, timing, false));
            }
            assert_eq!(p.pending_count(), usize::from(submission == 1));
            exports
        } else {
            inspect(
                &unsafe { graph.execute_frame(which, epoch, submission, Some(&arena), &b) }
                    .unwrap(),
            )
        };
        assert_eq!(
            exports,
            [
                id(texture(&arena, ts[15])),
                id(texture(&arena, ts[10])),
                id(texture(&arena, ts[14])),
                id(texture(&arena, ts[12 + current]))
            ]
        );
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (submission * 5, submission * 3)
        );
        let o = check_frame_palette(
            &d,
            &c,
            &arena,
            ts[..11].try_into().unwrap(),
            current,
            (variant, BASE, AMBIENT_TERM),
            previous_ao.as_ref(),
        );
        let hdr = four(&d, &c, texture(&arena, ts[10]));
        assert_ne!(
            hdr, original,
            "actual AO composed HDR differs from original"
        );
        let bins = hist_reference(&hdr);
        let actual_bins = read_hist(&d, &c, buffer);
        assert_eq!(
            actual_bins, bins,
            "actual G01 metering follows AO-produced HDR"
        );
        assert_ne!(
            actual_bins, original_bins,
            "nonvacuous AO change crosses an actual histogram bin"
        );
        let want = meter_reference(bins, previous_ev);
        let raw_meter = read_bytes(&d, &c, texture(&arena, ts[12 + current]), 16);
        let meter_actual = std::array::from_fn(|k| {
            f32::from_le_bytes(raw_meter[k * 4..k * 4 + 4].try_into().unwrap())
        });
        close(meter_actual, want, 2e-5);
        let pre = read_bytes(&d, &c, texture(&arena, ts[14]), 4);
        let final_color = read_bytes(&d, &c, texture(&arena, ts[15]), 4);
        for (i, pixel) in hdr.iter().enumerate() {
            let actual_pre: [u8; 4] = pre[i * 4..i * 4 + 4].try_into().unwrap();
            let expected = preview_reference(*pixel, want[0]);
            for k in 0..3 {
                assert!(
                    actual_pre[k].abs_diff(expected[k]) <= 1,
                    "actual G01 preview code {i}:{k}"
                );
            }
            assert_eq!(actual_pre[3], expected[3]);
            let expected = hud_reference(actual_pre, huds[hud_index][i]);
            let actual: [u8; 4] = final_color[i * 4..i * 4 + 4].try_into().unwrap();
            for k in 0..4 {
                if matches!(huds[hud_index][i][3], 0 | 255) {
                    assert_eq!(actual[k], expected[k]);
                } else {
                    assert!(
                        actual[k].abs_diff(expected[k]) <= 1,
                        "actual HUD composite code {i}:{k}"
                    );
                }
            }
        }
        if submission == 1 {
            first = Some((
                hdr.clone(),
                bins,
                raw_meter.clone(),
                pre.clone(),
                final_color.clone(),
            ));
        }
        if submission == 2 {
            let (first_hdr, first_bins, first_meter, first_pre, first_final) =
                first.as_ref().unwrap();
            assert_eq!(&hdr, first_hdr);
            assert_eq!(&bins, first_bins);
            assert_eq!(&raw_meter, first_meter);
            assert_eq!(&pre, first_pre);
            assert_ne!(&final_color, first_final);
        }
        if submission == 3 {
            let (first_hdr, first_bins, first_meter, _, _) = first.as_ref().unwrap();
            assert_ne!(&hdr, first_hdr, "actual changed receiver changes AO HDR");
            assert_ne!(
                &bins, first_bins,
                "actual changed AO HDR changes binned population"
            );
            assert_ne!(
                &raw_meter, first_meter,
                "actual new metered scene changes exposure state"
            );
        }
        assert_eq!(four(&d, &c, &base.texture), original);
        assert_eq!(four(&d, &c, &ambient.texture), ambient_original);
        assert_eq!(
            read_bytes(&d, &c, &hud_inputs[hud_index].texture, 4),
            original_huds[hud_index]
        );
        verify_state();
        previous_ao = Some(o);
        previous_ev = Some(want[0]);
    }
    let saved_hist = read_hist(&d, &c, buffer);
    let saved_hdr = four(&d, &c, texture(&arena, ts[10]));
    let saved_pre = read_bytes(&d, &c, texture(&arena, ts[14]), 4);
    let saved_final = read_bytes(&d, &c, texture(&arena, ts[15]), 4);
    let inputs = [&base, &ambient, &hud_inputs[0]];
    let off = connected_bindings(graph.plan(OFF).unwrap(), epoch, 4, inputs, ts, 1);
    let check_off = |r: &NativeFrameReceipt<'_>| {
        assert!(r.logical().bypass());
        assert_eq!(id(r.exports().next().unwrap().texture()), id(&base.texture));
    };
    if let Some(p) = profiler.as_mut() {
        let r = unsafe { p.execute(&mut graph, OFF, epoch, 4, None, &off) }.unwrap();
        check_off(r.native());
        assert_eq!(r.timing().admission(), Admission::NoDispatch);
        assert_eq!(r.timing().status(), FrameStatus::NoDispatch);
        let consumer = hdr_consumer.as_ref().unwrap();
        unsafe {
            c.CopyResource(
                &consumer.texture,
                r.native().exports().next().unwrap().texture(),
            );
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert_eq!(four(&d, &c, &consumer.texture), original);
        assert_eq!(p.poll_oldest(), FramePoll::Empty);
    } else {
        check_off(&unsafe { graph.execute_frame(OFF, epoch, 4, None, &off) }.unwrap());
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (15, 9));
    assert_eq!(read_hist(&d, &c, buffer), saved_hist);
    assert_eq!(four(&d, &c, texture(&arena, ts[10])), saved_hdr);
    assert_eq!(read_bytes(&d, &c, texture(&arena, ts[14]), 4), saved_pre);
    assert_eq!(read_bytes(&d, &c, texture(&arena, ts[15]), 4), saved_final);
    assert_eq!(four(&d, &c, &base.texture), original);
    verify_state();
    let warm = connected_bindings(graph.plan(WARM).unwrap(), epoch, 5, inputs, ts, 1);
    if let Some(p) = profiler.as_mut() {
        assert!(matches!(
            unsafe { p.execute(&mut graph, WARM, epoch, 5, Some(&arena), &warm) },
            Err(ProfileError::Graph {
                error: GraphError::Logical(ExecutionError::HistoryUnavailable(_)),
                timing: None
            })
        ));
        assert_eq!(p.pending_count(), 0);
        assert!(
            valid > 0,
            "actual WARP must produce at least one calibrated complete bracket"
        );
    } else {
        assert!(matches!(
            unsafe { graph.execute_frame(WARM, epoch, 5, Some(&arena), &warm) },
            Err(GraphError::Logical(ExecutionError::HistoryUnavailable(_)))
        ));
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (15, 9));
    if let Some(p) = profiler.as_mut() {
        // Actual later guard refusal reaches the final HUD target only, after
        // earlier real native work; every numeric marker is discarded.
        let consumer = display_consumer.as_ref().unwrap();
        let prior_consumer = read_bytes(&d, &c, &consumer.texture, 4);
        let prior_output = read_bytes(&d, &c, texture(&arena, ts[15]), 4);
        let NativeView::Texture { srv, .. } = arena.view(ts[15]).unwrap().native else {
            panic!()
        };
        unsafe {
            c.PSSetShaderResources(127, Some(&[Some(srv.clone())]));
        }
        let before_failure = state(&c);
        update(&c, resolve_cb[0].as_ref().unwrap(), &resolve_wire(false));
        let cold = connected_bindings(graph.plan(COLD).unwrap(), epoch, 6, inputs, ts, 1);
        let result = unsafe { p.execute(&mut graph, COLD, epoch, 6, Some(&arena), &cold) };
        let Err(ProfileError::Graph {
            error: GraphError::Guard(gge_gfx_d3d11::pass_state::PassError::Aliased),
            timing: Some(timing),
        }) = result
        else {
            panic!("expected actual final HUD guard refusal")
        };
        assert_eq!(timing.status(), FrameStatus::PassFailed);
        assert_eq!(timing.frame().get(), 6);
        assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (20, 11));
        assert_eq!(state(&c), before_failure);
        let mut high = [None];
        unsafe {
            c.PSGetShaderResources(127, Some(&mut high));
        }
        assert_eq!(high[0].as_ref().map(id), Some(id(srv)));
        assert_eq!(read_bytes(&d, &c, texture(&arena, ts[15]), 4), prior_output);
        assert_eq!(read_bytes(&d, &c, &consumer.texture, 4), prior_consumer);
        // Fixture drains the failed raw ring only, not a successful owner ACK.
        unsafe {
            c.Flush();
            d.GetDeviceRemovedReason().unwrap();
        }
        assert!(!collect_marker(p, timing, true));
        assert_eq!(p.poll_oldest(), FramePoll::Empty);
        let retry = connected_bindings(graph.plan(COLD).unwrap(), epoch, 7, inputs, ts, 1);
        assert!(matches!(
            unsafe { p.execute(&mut graph, COLD, epoch, 7, Some(&arena), &retry) },
            Err(ProfileError::Graph {
                error: GraphError::Logical(ExecutionError::Poisoned),
                timing: None
            })
        ));
        assert_eq!(
            (
                graph.issued_dispatches(),
                graph.issued_draws(),
                p.pending_count()
            ),
            (20, 11, 0)
        );
        unsafe {
            c.PSSetShaderResources(127, Some(&[Some(host.srv.clone())]));
        }
        verify_state();
    }
}

#[path = "linear_post.rs"]
mod linear_post;
