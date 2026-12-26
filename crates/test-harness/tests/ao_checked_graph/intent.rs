//! Validated v2 AO strength -> exact existing checked G02 on an owned D3D11
//! chart. No game input, effect availability, IPC ACK or physical timing.
use super::*;
use gge_presets::{Preset, QualityTier};
use gge_shader_pack::ao;
use std::io::Write;
use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice};

#[path = "intent_policy.rs"]
mod policy;
use policy::{Route, legacy, preset, route};

const EXTENT: [u32; 2] = [W, H];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refusal {
    Intent(policy::Refusal),
    StaleSubmission,
    MissingGeometry,
    ForeignGeometry,
    StaleGeometry,
    InvalidGeometry,
    BeforeConsumer,
    Poisoned,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct NativeOwner {
    device: usize,
    context: usize,
    original: [usize; 2],
    ambient: [usize; 2],
}
/// Explicit trusted owned chart-producer admission, not a DTO claiming that
/// native D32 already exists before the actual checked producer pass.
#[derive(Clone, Copy)]
struct Geometry {
    owner: NativeOwner,
    epoch: GraphEpoch,
    submission: u64,
    projection: ao::Projection,
    radius_m: f32,
    angular_bias: f32,
    quality: ao::Quality,
}
fn projection() -> ao::Projection {
    ao::Projection {
        near: NEAR,
        far: FAR,
        tan_half_fov: TAN,
    }
}
fn qualified_input(d: &ID3D11Device, t: &Input) -> [usize; 2] {
    assert_eq!(id(&unsafe { t.texture.GetDevice() }.unwrap()), id(d));
    assert_eq!(id(&unsafe { t.srv.GetDevice() }.unwrap()), id(d));
    assert_eq!(id(&unsafe { t.srv.GetResource() }.unwrap()), id(&t.texture),);
    qualify_f4(d, &t.texture);
    let mut desc = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    unsafe { t.srv.GetDesc(&mut desc) };
    assert_eq!(
        (desc.Format, desc.ViewDimension),
        (
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            D3D11_SRV_DIMENSION_TEXTURE2D
        ),
    );
    let mip = unsafe { desc.Anonymous.Texture2D };
    assert_eq!((mip.MostDetailedMip, mip.MipLevels), (0, 1));
    [id(&t.texture), id(&t.srv)]
}
fn qualify_f4(d: &ID3D11Device, texture: &ID3D11Texture2D) {
    assert_eq!(id(&unsafe { texture.GetDevice() }.unwrap()), id(d));
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    assert_eq!(
        (
            desc.Width,
            desc.Height,
            desc.MipLevels,
            desc.ArraySize,
            desc.Format,
            desc.SampleDesc.Count,
            desc.SampleDesc.Quality,
        ),
        (W, H, 1, 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0)
    );
}
fn raw_pixels(values: &[[f32; 4]]) -> Vec<[u32; 4]> {
    values.iter().map(|p| p.map(f32::to_bits)).collect()
}
fn solid_bits(color: [f32; 4]) -> Vec<[u32; 4]> {
    vec![color.map(f32::to_bits); PIXELS]
}
fn optional_bits(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    ts: [Ticket; 11],
) -> Vec<Vec<u32>> {
    ts.iter()
        .map(|&ticket| {
            let view = arena.view(ticket).unwrap();
            let (texture, channels) = match view.native {
                NativeView::Texture { texture, .. } => (texture, 4),
                NativeView::Depth { texture, .. } => (texture, 1),
                _ => panic!("exact fixture texture"),
            };
            read_floats(d, c, texture, channels)
                .into_iter()
                .map(f32::to_bits)
                .collect()
        })
        .collect()
}
fn seed_optional(c: &ID3D11DeviceContext, arena: &OwnedResources, ts: [Ticket; 11]) {
    for ticket in ts {
        // Explicit fixture-only initialization outside graph timing/admission.
        unsafe {
            match arena.view(ticket).unwrap().native {
                NativeView::Depth { dsv, .. } => {
                    c.ClearDepthStencilView(dsv, D3D11_CLEAR_DEPTH.0, 0.875, 0)
                }
                NativeView::Texture { rtv: Some(rtv), .. } => {
                    c.ClearRenderTargetView(rtv, &[7., 8., 9., 10.])
                }
                NativeView::Texture { uav: Some(uav), .. } => {
                    c.ClearUnorderedAccessViewFloat(uav, &[7., 8., 9., 10.])
                }
                _ => panic!("actual writable fixture texture"),
            }
        }
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Boundary {
    Submit,
    FailBeforeConsumer,
}
#[derive(Debug, Eq, PartialEq)]
struct Snapshot {
    optional: Vec<Vec<u32>>,
    consumer: Vec<[u32; 4]>,
    counts: (u64, u64, u64),
    accepted: u64,
    revision: u64,
    last_sub: u64,
    preset: Option<Vec<u8>>,
    state: ([usize; 7], usize, usize),
}
#[derive(Debug)]
struct Witness {
    route: Route,
    chosen: Vec<[f32; 4]>,
    ao: Option<Vec<[f32; 4]>>,
    diagnostic: Option<Vec<[u32; 4]>>,
}
struct Lab<'a> {
    d: &'a ID3D11Device,
    c: &'a ID3D11DeviceContext,
    arena: &'a OwnedResources,
    ts: [Ticket; 11],
    epoch: GraphEpoch,
    graph: GraphExecutor<'a>,
    gather_cb: &'a ID3D11Buffer,
    base: &'a Input,
    ambient: &'a Input,
    host: &'a Input,
    consumer: &'a Input,
    host_state: ([usize; 7], usize, usize),
    owner: Option<SessionTicket>,
    accepted: u64,
    revision: u64,
    last_sub: u64,
    uploads: u64,
    preset: Option<Preset>,
    poisoned: bool,
}
impl Lab<'_> {
    fn native_owner(&self) -> NativeOwner {
        assert_eq!(id(&unsafe { self.c.GetDevice() }.unwrap()), id(self.d));
        NativeOwner {
            device: id(self.d),
            context: id(self.c),
            original: qualified_input(self.d, self.base),
            ambient: qualified_input(self.d, self.ambient),
        }
    }
    fn geometry(&self, submission: u64) -> Geometry {
        Geometry {
            owner: self.native_owner(),
            epoch: self.epoch,
            submission,
            projection: projection(),
            // These are independently authored chart controls, not v2 tier,
            // weather, other effect quality or inferred GTA settings.
            radius_m: RADIUS,
            angular_bias: BIAS,
            quality: ao::Quality::Balanced,
        }
    }
    fn current_frame(
        &self,
        geometry: Geometry,
        submission: u64,
        strength: f32,
    ) -> Result<ao::Frame, Refusal> {
        if geometry.owner != self.native_owner() || geometry.epoch != self.epoch {
            return Err(Refusal::ForeignGeometry);
        }
        if geometry.submission != submission {
            return Err(Refusal::StaleGeometry);
        }
        // This deterministic native producer uses the fixed chart projection
        // and the independent reference oracle uses the explicitly owned
        // radius/bias/8x2 kernel. Unknown chart settings do not forge evidence.
        if geometry.projection != projection()
            || geometry.radius_m.to_bits() != RADIUS.to_bits()
            || geometry.angular_bias.to_bits() != BIAS.to_bits()
            || geometry.quality != ao::Quality::Balanced
        {
            return Err(Refusal::InvalidGeometry);
        }
        let stamp = NonZeroU64::new(submission).ok_or(Refusal::StaleSubmission)?;
        let frame = ao::Frame {
            stamp: ao::Stamp {
                generation: NonZeroU64::new(self.epoch.resource_generation)
                    .ok_or(Refusal::InvalidGeometry)?,
                frame: stamp,
                submission: stamp,
            },
            extent: EXTENT,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            // Explicit synthetic owner chart, not measured frame time.
            clock_ns: submission
                .checked_mul(16_000_000)
                .ok_or(Refusal::InvalidGeometry)?,
            // Every changed intent is deliberately observed on a cold chart;
            // previous-strength history must never hide the requested response.
            camera_cut: true,
            projection: geometry.projection,
            settings: ao::Settings {
                strength,
                radius_m: geometry.radius_m,
                angular_bias: geometry.angular_bias,
                quality: geometry.quality,
            },
        };
        frame.validate().map_err(|_| Refusal::InvalidGeometry)?;
        Ok(frame)
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            optional: optional_bits(self.d, self.c, self.arena, self.ts),
            consumer: raw_pixels(&four(self.d, self.c, &self.consumer.texture)),
            counts: (
                self.graph.issued_dispatches(),
                self.graph.issued_draws(),
                self.uploads,
            ),
            accepted: self.accepted,
            revision: self.revision,
            last_sub: self.last_sub,
            preset: self.preset.as_ref().map(|p| p.to_json().unwrap()),
            state: state(self.c),
        }
    }
    fn verify_untouched_inputs(&self) {
        assert_eq!(
            raw_pixels(&four(self.d, self.c, &self.base.texture)),
            solid_bits(COLOR)
        );
        assert_eq!(
            raw_pixels(&four(self.d, self.c, &self.ambient.texture)),
            solid_bits(LIGHT)
        );
        assert_eq!(
            raw_pixels(&four(self.d, self.c, &self.host.texture)),
            solid_bits([0.25, 0.5, 0.75, 1.]),
        );
        assert_eq!(state(self.c), self.host_state);
    }
    fn attempt(
        &mut self,
        configuration: &Preset,
        submission: u64,
        geometry: Option<Geometry>,
        boundary: Boundary,
    ) -> Result<Witness, Refusal> {
        if self.poisoned {
            return Err(Refusal::Poisoned);
        }
        if submission <= self.last_sub {
            return Err(Refusal::StaleSubmission);
        }
        let route = route(configuration).map_err(Refusal::Intent)?;
        let frame = match route {
            Route::Original => None,
            Route::Active { strength } => Some(self.current_frame(
                geometry.ok_or(Refusal::MissingGeometry)?,
                submission,
                strength,
            )?),
        };
        let before = self.snapshot();
        let which = if let Some(frame) = frame {
            // Use existing typed AO Frame::march_constants, not invented
            // pre-producer Inputs/Work receipts. The checked native graph
            // itself produces the actual D32, normal and motion resources.
            let wire = frame
                .march_constants()
                .map_err(|_| Refusal::InvalidGeometry)?;
            let words: [u32; 12] = std::array::from_fn(|i| {
                u32::from_le_bytes(wire[i * 4..i * 4 + 4].try_into().unwrap())
            });
            let mut independent = gather_wire();
            independent[6] = frame.settings.strength.to_bits();
            assert_eq!(
                words, independent,
                "only exact typed strength changes known b0"
            );
            self.graph.invalidate_history().unwrap();
            update(self.c, self.gather_cb, &words);
            unsafe { self.d.GetDeviceRemovedReason().unwrap() };
            self.uploads += 1;
            COLD
        } else {
            // No optional geometry, CB upload, draw, compute or arena loan.
            OFF
        };
        let expected = if which == OFF {
            &self.base.texture
        } else {
            texture(self.arena, self.ts[10])
        };
        let rows = bindings(
            self.graph.plan(which).unwrap(),
            self.epoch,
            submission,
            self.base,
            self.ambient,
            self.ts,
            0,
        );
        let (native_owner, chosen) = {
            let receipt = unsafe {
                self.graph.execute_frame(
                    which,
                    self.epoch,
                    submission,
                    (which != OFF).then_some(self.arena),
                    &rows,
                )
            }
            .unwrap();
            let logical = receipt.logical();
            assert_eq!(
                (
                    logical.epoch(),
                    logical.plan(),
                    logical.submission(),
                    logical.bypass()
                ),
                (self.epoch, which, submission, which == OFF),
            );
            let owner = logical.session();
            assert_eq!(owner.epoch(), self.epoch);
            if let Some(prior) = self.owner {
                assert_eq!(prior, owner, "actual graph session, no retarget");
            }
            assert_eq!(receipt.exports().len(), 1);
            let export = receipt.exports().next().unwrap();
            assert_eq!(export.receipt().submission(), submission);
            assert_eq!(
                export.receipt().origin(),
                if which == OFF {
                    ExportOrigin::OriginalInput
                } else {
                    ExportOrigin::DeclaredWrite
                },
            );
            assert_eq!(id(export.texture()), id(expected));
            assert_ne!(id(export.texture()), id(&self.consumer.texture));
            if which != OFF {
                assert_ne!(id(export.texture()), id(&self.base.texture));
                assert_ne!(id(export.texture()), id(&self.ambient.texture));
            }
            assert_eq!(
                id(&unsafe { export.srv().GetResource() }.unwrap()),
                id(export.texture())
            );
            qualify_f4(self.d, export.texture());
            qualify_f4(self.d, &self.consumer.texture);
            assert_eq!(state(self.c), self.host_state);
            let chosen = four(self.d, self.c, export.texture());
            if boundary == Boundary::Submit {
                // Sealed graph receipt alone is not local config adoption.
                // Actual distinct consumer copy, Flush and device health.
                unsafe {
                    self.c
                        .CopyResource(&self.consumer.texture, export.texture());
                    self.c.Flush();
                    self.d.GetDeviceRemovedReason().unwrap();
                }
            }
            (owner, chosen)
        };
        let (ao, diagnostic) = if let Some(frame) = frame {
            // Independent existing f64 all-pixel geometry/gather/resolve/
            // ambient oracle, now using the exact typed strength.
            let actual = check_frame_strength(
                self.d,
                self.c,
                self.arena,
                self.ts,
                0,
                (0, COLOR, LIGHT, frame.settings.strength),
                None,
            );
            assert_eq!(
                raw_pixels(&chosen),
                raw_pixels(&four(self.d, self.c, texture(self.arena, self.ts[10]))),
            );
            assert_eq!(self.graph.issued_dispatches(), before.counts.0 + 3);
            assert_eq!(self.graph.issued_draws(), before.counts.1 + 1);
            assert_eq!(self.uploads, before.counts.2 + 1);
            let diagnostic = raw_pixels(&four(self.d, self.c, texture(self.arena, self.ts[9])));
            (Some(actual.ao), Some(diagnostic))
        } else {
            assert_eq!(raw_pixels(&chosen), solid_bits(COLOR));
            assert_eq!(
                optional_bits(self.d, self.c, self.arena, self.ts),
                before.optional
            );
            assert_eq!(
                (
                    self.graph.issued_dispatches(),
                    self.graph.issued_draws(),
                    self.uploads
                ),
                before.counts,
            );
            (None, None)
        };
        self.verify_untouched_inputs();
        if boundary != Boundary::Submit {
            assert_ne!(
                raw_pixels(&chosen),
                before.consumer,
                "actual rejected candidate changed optional output"
            );
            assert_eq!(
                raw_pixels(&four(self.d, self.c, &self.consumer.texture)),
                before.consumer
            );
            self.graph.invalidate_history().unwrap();
            self.poisoned = true;
            return Err(Refusal::BeforeConsumer);
        }
        assert_eq!(
            raw_pixels(&four(self.d, self.c, &self.consumer.texture)),
            raw_pixels(&chosen)
        );
        // Owner-local requested config settlement only after actual consumer and
        // independent full pixel checks. No IPC/game effect capability claim.
        self.owner = Some(native_owner);
        self.accepted += 1;
        self.last_sub = submission;
        if self.preset.as_ref() != Some(configuration) {
            self.revision += 1;
            self.preset = Some(configuration.clone());
        }
        Ok(Witness {
            route,
            chosen,
            ao,
            diagnostic,
        })
    }
}
fn compare_strength(a: &Witness, b: &Witness, stronger: bool) {
    let a_ao = a.ao.as_ref().unwrap();
    let b_ao = b.ao.as_ref().unwrap();
    assert_eq!(
        a.diagnostic, b.diagnostic,
        "cold resolve validity/coverage independent of strength"
    );
    if !stronger {
        assert_eq!(raw_pixels(a_ao), raw_pixels(b_ao));
        assert_eq!(raw_pixels(&a.chosen), raw_pixels(&b.chosen));
        return;
    }
    let mut changed = 0;
    for (i, (&x, &y)) in a_ao.iter().zip(b_ao).enumerate() {
        assert_eq!(x[1..], y[1..], "sample support/validity unchanged");
        assert!(y[0] <= x[0] + 1e-6);
        for k in 0..3 {
            assert!(b.chosen[i][k] <= a.chosen[i][k] + 1e-6);
        }
        assert_eq!(a.chosen[i][3].to_bits(), b.chosen[i][3].to_bits());
        if x[0] - y[0] > 0.001 {
            changed += 1;
            assert!(a.chosen[i][0] > b.chosen[i][0]);
        }
    }
    assert!(changed > 0, "actual ambient-only intensity response");
}
#[test]
fn actual_validated_v2_strength_gates_checked_native_ao_owner() {
    gge_shader_pack::verify_fullscreen_slices(META, VS, PS).unwrap();
    let (d, c) = device();
    let adapter: IDXGIAdapter1 = unsafe { d.cast::<IDXGIDevice>().unwrap().GetAdapter() }
        .unwrap()
        .cast()
        .unwrap();
    assert_ne!(
        unsafe { adapter.GetDesc1().unwrap() }.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32,
        0
    );
    let base = input(&d, COLOR);
    let ambient = input(&d, LIGHT);
    let host = input(&d, [0.25, 0.5, 0.75, 1.]);
    let consumer = input(&d, [-7.; 4]);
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
    let Configured::Allocated(set) = arena
        .configure(&[
            depth, depth, color, color, storage, storage, color, storage, storage, storage, storage,
        ])
        .unwrap()
    else {
        panic!("native arena")
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    seed_optional(&c, &arena, ts);
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let mut vs = None;
    unsafe {
        d.CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
            .unwrap()
    };
    let vs = vs.unwrap();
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
    let geometry_cb = [Some(constants(&d, &[W, H, 0, 0]))];
    let gather_cb = [Some(constants(&d, &gather_wire()))];
    let resolve_cb = [Some(constants(&d, &resolve_wire(false)))];
    let r = |pass, shader, constants| ComputeRecipe {
        plan: COLD,
        pass: PassId(pass),
        shader,
        classes: &[],
        constants,
        samplers: &[],
        threads: [8, 8],
    };
    let recipes = [
        PassRecipe::Fullscreen(GraphicsRecipe {
            plan: COLD,
            pass: PassId(10),
            vertex: &vs,
            vertex_classes: &[],
            vertex_constants: &[],
            vertex_samplers: &[],
            vertex_reads: 0,
            pixel: &geo,
            pixel_classes: &[],
            pixel_constants: &geometry_cb,
            pixel_samplers: &[],
        }),
        PassRecipe::AmbientOcclusionGather(r(20, &gather, &gather_cb)),
        PassRecipe::AmbientOcclusionResolve(r(30, &resolve, &resolve_cb)),
        PassRecipe::AmbientOcclusionComposite(r(40, &compose, &[])),
    ];
    let graph =
        unsafe { GraphExecutor::attach_mixed(&c, epoch, vec![plan(OFF), plan(COLD)], &recipes) }
            .unwrap();
    unsafe {
        c.CSSetShader(&compose, None);
        c.PSSetShader(&geo, None);
        let old: [Option<ID3D11ShaderResourceView>; 7] =
            std::array::from_fn(|_| Some(host.srv.clone()));
        c.CSSetShaderResources(0, Some(&old));
    }
    let mut lab = Lab {
        d: &d,
        c: &c,
        arena: &arena,
        ts,
        epoch,
        graph,
        gather_cb: gather_cb[0].as_ref().unwrap(),
        base: &base,
        ambient: &ambient,
        host: &host,
        consumer: &consumer,
        host_state: state(&c),
        owner: None,
        accepted: 0,
        revision: 0,
        last_sub: 0,
        uploads: 0,
        preset: None,
        poisoned: false,
    };
    let cfg = |master, on, strength| preset(master, on, strength, QualityTier::Balanced);
    let master_off = cfg(false, true, 0.75);
    let effect_off = cfg(true, false, 1.0);
    let zero = cfg(true, true, 0.0);
    let start = lab.snapshot();
    for (submission, off) in [(1, &master_off), (2, &effect_off), (3, &zero)] {
        let w = lab
            .attempt(off, submission, None, Boundary::Submit)
            .unwrap();
        assert_eq!(w.route, Route::Original);
        assert!(w.ao.is_none());
        assert_eq!(raw_pixels(&w.chosen), solid_bits(COLOR));
        assert_eq!(lab.snapshot().optional, start.optional);
        assert_eq!(lab.snapshot().counts, (0, 0, 0));
    }
    let quarter = preset(true, true, 0.25, QualityTier::Performance);
    let quarter_other_tier = preset(true, true, 0.25, QualityTier::Ultra);
    let three_quarters = cfg(true, true, 0.75);
    let full = cfg(true, true, 1.0);
    let stable = lab.snapshot();
    let proof4 = lab.geometry(4);
    let mut wrong = proof4;
    wrong.projection.near = f32::NAN;
    let mut wrong_radius = proof4;
    wrong_radius.radius_m = 0.;
    let mut wrong_quality = proof4;
    wrong_quality.quality = ao::Quality::High;
    let stale = lab.geometry(3);
    let mut foreign_epoch = proof4;
    foreign_epoch.epoch.resource_generation += 1;
    let (other_device, other_context) = device();
    let mut foreign = proof4;
    foreign.owner.device = id(&other_device);
    foreign.owner.context = id(&other_context);
    assert_ne!(foreign.owner.device, proof4.owner.device);
    let tiny = cfg(true, true, f64::MIN_POSITIVE);
    let legacy = legacy();
    for (p, sub, evidence, refusal) in [
        (
            &legacy,
            4,
            Some(proof4),
            Refusal::Intent(policy::Refusal::Schema),
        ),
        (
            &tiny,
            4,
            Some(proof4),
            Refusal::Intent(policy::Refusal::UnrepresentableStrength),
        ),
        (&quarter, 4, None, Refusal::MissingGeometry),
        (&quarter, 4, Some(stale), Refusal::StaleGeometry),
        (&quarter, 4, Some(foreign_epoch), Refusal::ForeignGeometry),
        (&quarter, 4, Some(foreign), Refusal::ForeignGeometry),
        (&quarter, 4, Some(wrong), Refusal::InvalidGeometry),
        (&quarter, 4, Some(wrong_radius), Refusal::InvalidGeometry),
        (&quarter, 4, Some(wrong_quality), Refusal::InvalidGeometry),
        (&quarter, 3, Some(stale), Refusal::StaleSubmission),
    ] {
        assert!(matches!(lab.attempt(p, sub, evidence, Boundary::Submit), Err(e) if e == refusal));
        assert_eq!(
            lab.snapshot(),
            stable,
            "refusal before CB upload or native pass"
        );
    }
    let a = lab
        .attempt(&quarter, 4, Some(proof4), Boundary::Submit)
        .unwrap();
    assert_eq!(a.route, Route::Active { strength: 0.25 });
    let b = lab
        .attempt(
            &quarter_other_tier,
            5,
            Some(lab.geometry(5)),
            Boundary::Submit,
        )
        .unwrap();
    assert_eq!(b.route, a.route);
    compare_strength(&a, &b, false);
    let c75 = lab
        .attempt(&three_quarters, 6, Some(lab.geometry(6)), Boundary::Submit)
        .unwrap();
    assert_eq!(c75.route, Route::Active { strength: 0.75 });
    compare_strength(&a, &c75, true);
    let d100 = lab
        .attempt(&full, 7, Some(lab.geometry(7)), Boundary::Submit)
        .unwrap();
    assert_eq!(d100.route, Route::Active { strength: 1.0 });
    compare_strength(&c75, &d100, true);
    assert!(lab.owner.is_some());
    let latest = lab.snapshot();
    assert!(matches!(
        lab.attempt(&quarter, 7, Some(lab.geometry(7)), Boundary::Submit),
        Err(Refusal::StaleSubmission)
    ));
    assert_eq!(lab.snapshot(), latest);
    let off = lab.attempt(&zero, 8, None, Boundary::Submit).unwrap();
    assert_eq!(off.route, Route::Original);
    assert_eq!(lab.snapshot().optional, latest.optional);
    assert_eq!(lab.snapshot().counts, (12, 4, 4));
    let accepted = lab.snapshot();
    assert_eq!(
        (accepted.accepted, accepted.revision, accepted.last_sub),
        (8, 8, 8)
    );
    // Real changed native output after graph success, but an explicitly failed
    // consumer boundary cannot adopt the candidate or expose a new owner ACK.
    let proof9 = lab.geometry(9);
    assert!(matches!(
        lab.attempt(&full, 9, Some(proof9), Boundary::FailBeforeConsumer),
        Err(Refusal::BeforeConsumer)
    ));
    let failed = lab.snapshot();
    assert_eq!(
        (failed.accepted, failed.revision, failed.last_sub),
        (8, 8, 8)
    );
    assert_eq!(failed.preset, accepted.preset);
    assert_eq!(failed.consumer, accepted.consumer);
    assert_eq!(failed.counts, (15, 5, 5));
    assert!(matches!(
        lab.attempt(&full, 10, Some(lab.geometry(10)), Boundary::Submit),
        Err(Refusal::Poisoned)
    ));
    assert_eq!(lab.snapshot(), failed);
    lab.verify_untouched_inputs();
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "OWNED_G02_VALIDATED_INTENT_OK accepted=8 revision=8 cold_native_consumers=4 original_consumers=4 strength=.25,.75,1 unrelated_global_quality_same_raw=1 refusals_pre_native=11 failed_consumer_no_adoption=1 scope=owned_WARP_no_game").unwrap();
    stdout.flush().unwrap();
}
