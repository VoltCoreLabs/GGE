//! Explicit owned synthetic environment bridge from validated v2 intent to
//! actual native typed G11 graph. No game clock/source inference. Existing
//! native chart, checked recipe, oracle and renderer remain unchanged.
use super::*;
use gge_core::execution_plan::ExportOrigin;
use gge_presets::{BuiltinProfile, DayPhase, Preset, SCHEMA_VERSION, WeatherKind};
use gge_shader_pack::{
    ao,
    weather_light::{
        self as wl, Action, Lighting, Planner, Role, SECOND_NS, SolarPhase, Weather, Work,
    },
};
use std::io::Write;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Intent {
    enabled: bool,
    weather: Weather,
    phase: SolarPhase,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refusal {
    Schema,
    Plan(wl::Error),
    BeforeConsumer,
    Poisoned,
}
fn map_weather(value: WeatherKind) -> Weather {
    match value {
        WeatherKind::Clear => Weather::Clear,
        WeatherKind::Overcast => Weather::Overcast,
        WeatherKind::Rain => Weather::Rain,
        WeatherKind::Storm => Weather::Storm,
        WeatherKind::Fog => Weather::Fog,
        WeatherKind::Snow => Weather::Snow,
    }
}
fn map_phase(value: DayPhase) -> SolarPhase {
    match value {
        DayPhase::Dawn => SolarPhase::Dawn,
        DayPhase::Morning => SolarPhase::Morning,
        DayPhase::Day => SolarPhase::Day,
        DayPhase::Sunset => SolarPhase::Sunset,
        DayPhase::Evening => SolarPhase::Evening,
        DayPhase::Night => SolarPhase::Night,
    }
}
fn intent(preset: &Preset) -> Result<Intent, Refusal> {
    if preset.schema_version() != SCHEMA_VERSION {
        return Err(Refusal::Schema);
    }
    let weather = &preset.effects().ok_or(Refusal::Schema)?.weather;
    Ok(Intent {
        enabled: preset.master_requested() && weather.enabled,
        weather: map_weather(weather.weather),
        phase: map_phase(weather.phase),
    })
}
fn preset(master: bool, enabled: bool, phase: DayPhase, weather: WeatherKind) -> Preset {
    let base = Preset::builtin(BuiltinProfile::Natural)
        .unwrap()
        .migrate_v2();
    let mut json: serde_json::Value = serde_json::from_slice(&base.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["weather"]["enabled"] = serde_json::json!(enabled);
    json["effects"]["weather"]["phase"] = serde_json::json!(phase);
    json["effects"]["weather"]["weather"] = serde_json::json!(weather);
    Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
fn stamp(ep: GraphEpoch, submission: u64) -> ao::Stamp {
    ao::Stamp {
        generation: NonZeroU64::new(ep.resource_generation).unwrap(),
        frame: NonZeroU64::new(submission).unwrap(),
        submission: NonZeroU64::new(submission).unwrap(),
    }
}
fn frame(ep: GraphEpoch, submission: u64, clock_seconds: u64, intent: Intent) -> wl::Frame {
    // The operator's preset selects an explicit synthetic owner solar anchor.
    // This is NOT a claimed GTA/game clock and not measured wallclock/FPS.
    wl::Frame {
        geometry: ao::Frame {
            stamp: stamp(ep, submission),
            extent: EXTENT,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: clock_seconds.checked_mul(SECOND_NS).unwrap(),
            camera_cut: false,
            projection: ao::Projection {
                near: 1.,
                far: 64.,
                tan_half_fov: [0.8, 0.6],
            },
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.1,
                strength: 1.,
                quality: ao::Quality::Low,
            },
        },
        solar_ns: intent.phase.anchor_seconds() * SECOND_NS,
        target: Some(intent.weather),
        duration_ns: 2 * SECOND_NS,
    }
}
fn native_view(
    d: &ID3D11Device,
    t: &ID3D11Texture2D,
    srv: &ID3D11ShaderResourceView,
    depth: bool,
) -> ao::View {
    assert_eq!(identity(&unsafe { t.GetDevice() }.unwrap()), identity(d));
    assert_eq!(identity(&unsafe { srv.GetDevice() }.unwrap()), identity(d));
    assert_eq!(
        identity(&unsafe { srv.GetResource() }.unwrap()),
        identity(t)
    );
    let mut td = D3D11_TEXTURE2D_DESC::default();
    let mut vd = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    unsafe {
        t.GetDesc(&mut td);
        srv.GetDesc(&mut vd);
    }
    assert_eq!(
        (
            [td.Width, td.Height],
            td.MipLevels,
            td.ArraySize,
            td.SampleDesc.Count,
            td.SampleDesc.Quality,
            td.MiscFlags
        ),
        (EXTENT, 1, 1, 1, 0, 0)
    );
    let (tf, sf, format) = if depth {
        (
            DXGI_FORMAT_R32_TYPELESS,
            DXGI_FORMAT_R32_FLOAT,
            ao::Format::DepthR32Float,
        )
    } else {
        (
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            ao::Format::Float4,
        )
    };
    assert_eq!(
        (td.Format, vd.Format, vd.ViewDimension),
        (tf, sf, D3D11_SRV_DIMENSION_TEXTURE2D)
    );
    let mip = unsafe { vd.Anonymous.Texture2D };
    assert_eq!((mip.MostDetailedMip, mip.MipLevels), (0, 1));
    // Actual canonical native whole-resource identity, never an arbitrary
    // external numeric token. This private fixture retains the native loan.
    ao::View {
        resource: NonZeroU64::new(identity(t) as u64).unwrap(),
        format,
        extent: EXTENT,
        samples: 1,
        mip: 0,
        slice: 0,
    }
}
fn evidence(
    d: &ID3D11Device,
    source: &Sources,
    arena: &OwnedResources,
    set: ResourceSet,
    stamp: ao::Stamp,
) -> wl::Inputs {
    let roles = [
        Role::Base,
        Role::Direct,
        Role::Ambient,
        Role::ExplicitSky,
        Role::Mask,
        Role::Depth,
    ];
    let inputs: [wl::Proven; 6] = std::array::from_fn(|i| {
        let v = &source.inputs[i];
        wl::Proven {
            stamp,
            role: roles[i],
            view: native_view(d, &v.texture, &v.srv, i == 5),
        }
    });
    let extra: [ao::View; 2] = std::array::from_fn(|i| {
        let NativeView::Texture { texture, srv, .. } =
            arena.view(arena.ticket(set, i).unwrap()).unwrap().native
        else {
            panic!()
        };
        native_view(d, texture, srv, false)
    });
    let [base, direct, ambient, sky, mask, depth] = inputs;
    wl::validate_views(
        EXTENT,
        &[
            base.view,
            direct.view,
            ambient.view,
            sky.view,
            mask.view,
            depth.view,
            extra[0],
            extra[1],
        ],
    )
    .unwrap();
    wl::Inputs {
        base,
        direct,
        ambient,
        sky,
        mask,
        depth,
    }
}
fn gains(l: Lighting) -> Gains {
    [l.direct, l.ambient, l.sky]
}
fn same_gains(actual: Gains, expected: Gains) {
    for (a, e) in actual.into_iter().zip(expected) {
        assert_eq!(a.map(f32::to_bits), e.map(f32::to_bits));
    }
}
// Independent selected fixture values from the explicit profile contract.
// The planner's interpolation/product implementation is NOT used as oracle.
const CLEAR: Gains = [[1.; 3]; 3];
const RAIN: Gains = [[0.38, 0.44, 0.53], [0.74, 0.82, 0.95], [0.61, 0.70, 0.85]];
const DAY: Gains = [[1.08, 1.02, 0.92], [1.0, 1.02, 1.08], [1.0, 1.05, 1.15]];
const SUNSET: Gains = [[0.85, 0.45, 0.22], [0.62, 0.48, 0.42], [0.90, 0.48, 0.28]];
const DAWN: Gains = [[0.80, 0.45, 0.25], [0.55, 0.50, 0.50], [0.70, 0.50, 0.40]];
const NIGHT: Gains = [[0.05, 0.07, 0.12], [0.12, 0.18, 0.30], [0.09, 0.14, 0.30]];
fn blend(a: Gains, b: Gains, t: f64) -> Gains {
    let u = t * t * (3. - 2. * t);
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            (f64::from(a[i][j]) + (f64::from(b[i][j]) - f64::from(a[i][j])) * u) as f32
        })
    })
}
fn product(solar: Gains, weather: Gains) -> Gains {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| (f64::from(solar[i][j]) * f64::from(weather[i][j])) as f32)
    })
}
fn check_work(work: Work, solar: Gains, weather: Gains, progress: f64) {
    same_gains(gains(work.solar()), solar);
    same_gains(gains(work.weather()), weather);
    same_gains(gains(work.lighting()), product(solar, weather));
    assert_eq!(work.progress(), progress);
}

/// Test-only local config owner. No fake IPC/runtime session. Planner work is
/// committed only after exact checked native selected output plus a separate
/// actual CopyResource/Flush/device-health consumer boundary. Failure is
/// explicit and poisons continued use; no speculative config adoption.
struct Lab<'a> {
    d: &'a ID3D11Device,
    c: &'a ID3D11DeviceContext,
    arena: &'a OwnedResources,
    set: ResourceSet,
    source: &'a Sources,
    control: &'a WeatherConstants,
    graph: GraphExecutor<'a>,
    epoch: GraphEpoch,
    consumer: ID3D11Texture2D,
    state: State,
    planner: Planner,
    accepted: u64,
    revision: u64,
    preset: Option<Preset>,
    poisoned: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EvidenceMode {
    Current,
    Missing,
    Stale,
}
impl Lab<'_> {
    fn attempt(
        &mut self,
        p: &Preset,
        submission: u64,
        clock: u64,
        mode: EvidenceMode,
        inject_before_consumer: bool,
    ) -> Result<Option<Work>, Refusal> {
        if self.poisoned {
            return Err(Refusal::Poisoned);
        }
        let requested = intent(p)?;
        let authored = frame(self.epoch, submission, clock, requested);
        let input = if requested.enabled && mode != EvidenceMode::Missing {
            let mut input = evidence(
                self.d,
                self.source,
                self.arena,
                self.set,
                authored.geometry.stamp,
            );
            if mode == EvidenceMode::Stale {
                input.base.stamp.submission = NonZeroU64::new(submission - 1).unwrap();
            }
            Some(input)
        } else {
            None
        };
        let action = self
            .planner
            .plan(requested.enabled, authored, input)
            .map_err(Refusal::Plan)?;
        let before = (self.graph.issued_dispatches(), self.graph.issued_draws());
        let (which, work) = match action {
            Action::Apply(work) => {
                assert_eq!(work.frame(), authored);
                unsafe {
                    self.control
                        .update(self.c, self.epoch, submission, &work.constants().unwrap())
                        .unwrap();
                }
                (ON, Some(work))
            }
            Action::Original => (OFF, None),
        };
        let inputs = if work.is_some() {
            self.source
                .bindings(self.arena, self.set, self.epoch, submission)
        } else {
            vec![self.source.input(0, self.epoch, submission)]
        };
        let native = unsafe {
            self.graph.execute_frame(
                which,
                self.epoch,
                submission,
                work.is_some().then_some(self.arena),
                &inputs,
            )
        }
        .unwrap();
        assert_eq!(
            (
                native.logical().epoch(),
                native.logical().plan(),
                native.logical().submission(),
                native.logical().bypass()
            ),
            (self.epoch, which, submission, work.is_none())
        );
        assert_eq!(native.exports().len(), 1);
        let export = native.exports().next().unwrap();
        let expected = if work.is_some() {
            outputs(self.arena, self.set)[0].0
        } else {
            &self.source.inputs[0].texture
        };
        assert_eq!(identity(export.texture()), identity(expected));
        assert_eq!(export.receipt().submission(), submission);
        assert_eq!(
            export.receipt().origin(),
            if work.is_some() {
                ExportOrigin::DeclaredWrite
            } else {
                ExportOrigin::OriginalInput
            }
        );
        assert_ne!(identity(export.texture()), identity(&self.consumer));
        if inject_before_consumer {
            assert!(work.is_some());
            self.poisoned = true;
            assert_eq!(snapshot(self.c), self.state);
            return Err(Refusal::BeforeConsumer);
        }
        unsafe {
            self.c.CopyResource(&self.consumer, export.texture());
            self.c.Flush();
            self.d.GetDeviceRemovedReason().unwrap();
        }
        assert_eq!(
            (self.graph.issued_dispatches(), self.graph.issued_draws()),
            (before.0 + u64::from(work.is_some()), before.1)
        );
        assert_eq!(snapshot(self.c), self.state);
        // Independent fixture-only native source and selected consumer readbacks
        // are outside the actual pass/consumer boundary. No host read in shader.
        exact(
            &read_color(self.d, self.c, &self.consumer),
            &read_color(self.d, self.c, expected),
        );
        self.source.verify(self.d, self.c);
        if let Some(work) = work {
            self.planner.commit(work).unwrap();
        } else {
            assert!(self.planner.committed().is_none());
        }
        self.accepted += 1;
        if self.preset.as_ref().is_some_and(|prior| prior != p) {
            self.revision += 1;
        }
        self.preset = Some(p.clone());
        Ok(work)
    }
    fn verify(&self, expected: Gains) {
        let actual = observed(self.d, self.c, self.arena, self.set);
        oracle(&self.source.values, &actual, expected);
        exact(&read_color(self.d, self.c, &self.consumer), &actual[0]);
    }
    fn verify_off(&self) {
        exact(
            &read_color(self.d, self.c, &self.consumer),
            &self.source.values.map(|p| p.base),
        );
    }
}

#[test]
fn validated_weather_intent_actual_native_transition_original_and_failure() {
    use DayPhase::{Day, Night, Sunset};
    use WeatherKind::{Clear, Rain};
    // All supported preset enums map explicitly to exactly the existing typed
    // planner settings; the actual native sequence exercises selected profiles.
    for (p, s) in [
        (DayPhase::Dawn, SolarPhase::Dawn),
        (DayPhase::Morning, SolarPhase::Morning),
        (DayPhase::Day, SolarPhase::Day),
        (DayPhase::Sunset, SolarPhase::Sunset),
        (DayPhase::Evening, SolarPhase::Evening),
        (DayPhase::Night, SolarPhase::Night),
    ] {
        for (w, typed) in [
            (WeatherKind::Clear, Weather::Clear),
            (WeatherKind::Overcast, Weather::Overcast),
            (WeatherKind::Rain, Weather::Rain),
            (WeatherKind::Storm, Weather::Storm),
            (WeatherKind::Fog, Weather::Fog),
            (WeatherKind::Snow, Weather::Snow),
        ] {
            assert_eq!(
                intent(&preset(true, true, p, w)),
                Ok(Intent {
                    enabled: true,
                    weather: typed,
                    phase: s
                })
            );
        }
    }
    let off = preset(false, true, Day, Clear);
    let clear = preset(true, true, Day, Clear);
    let rain = preset(true, true, Day, Rain);
    let sunset = preset(true, true, Sunset, Rain);
    let night = preset(true, true, Night, Rain);
    let disabled = preset(true, false, Night, Rain);
    let mut legacy: serde_json::Value = serde_json::from_slice(&off.to_json().unwrap()).unwrap();
    legacy["schema_version"] = serde_json::json!(1);
    legacy.as_object_mut().unwrap().remove("effects");
    let legacy = Preset::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert_eq!(intent(&legacy), Err(Refusal::Schema));
    let (d, c) = device();
    let source = Sources::new(&d);
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 2]).unwrap() else {
        panic!()
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { WeatherConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::WeatherLight(WeatherRecipe {
        plan: ON,
        pass: PASS,
        shader: &shader,
        constants: &control,
    });
    let graph = unsafe { GraphExecutor::attach_mixed(&c, ep, plans(), &[recipe]).unwrap() };
    let state = sentinel(&d, &c, &shader);
    let consumer = profiled_single::consumer(&d, EXTENT);
    for (_, uav) in outputs(&arena, set) {
        unsafe {
            c.ClearUnorderedAccessViewFloat(uav, &[-1.; 4]);
        }
    }
    let poison = observed(&d, &c, &arena, set);
    let mut lab = Lab {
        d: &d,
        c: &c,
        arena: &arena,
        set,
        source: &source,
        control: &control,
        graph,
        epoch: ep,
        consumer,
        state,
        planner: Planner::default(),
        accepted: 0,
        revision: 0,
        preset: None,
        poisoned: false,
    };
    assert_eq!(
        lab.attempt(&legacy, 1, 0, EvidenceMode::Missing, false),
        Err(Refusal::Schema)
    );
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (0, 0, 0)
    );
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    assert_eq!(
        lab.attempt(&off, 1, 0, EvidenceMode::Missing, false),
        Ok(None)
    );
    lab.verify_off();
    exact_outputs(&observed(&d, &c, &arena, set), &poison);
    assert_eq!((lab.accepted, lab.revision), (1, 0));
    let work = lab
        .attempt(&clear, 2, 1, EvidenceMode::Current, false)
        .unwrap()
        .unwrap();
    check_work(work, DAY, CLEAR, 1.);
    lab.verify(product(DAY, CLEAR));
    assert_eq!((lab.accepted, lab.revision), (2, 1));
    let initial = read_color(&d, &c, &lab.consumer);
    let work = lab
        .attempt(&rain, 3, 2, EvidenceMode::Current, false)
        .unwrap()
        .unwrap();
    check_work(work, DAY, CLEAR, 0.);
    lab.verify(product(DAY, CLEAR));
    exact(&read_color(&d, &c, &lab.consumer), &initial);
    assert_eq!((lab.accepted, lab.revision), (3, 2));
    let work = lab
        .attempt(&rain, 4, 3, EvidenceMode::Current, false)
        .unwrap()
        .unwrap();
    let halfway = blend(CLEAR, RAIN, 0.5);
    check_work(work, DAY, halfway, 0.5);
    lab.verify(product(DAY, halfway));
    let mid = read_color(&d, &c, &lab.consumer);
    assert_ne!(mid[0], initial[0]);
    let work = lab
        .attempt(&rain, 5, 4, EvidenceMode::Current, false)
        .unwrap()
        .unwrap();
    check_work(work, DAY, RAIN, 1.);
    lab.verify(product(DAY, RAIN));
    assert_ne!(read_color(&d, &c, &lab.consumer)[0], mid[0]);
    assert_eq!((lab.accepted, lab.revision), (5, 2));
    // Explicit synthetic elapsed 200 s permits the 6 h anchor change at <=128x.
    // It is not a real elapsed wallclock observation or a guessed game phase.
    let work = lab
        .attempt(&sunset, 6, 204, EvidenceMode::Current, false)
        .unwrap()
        .unwrap();
    check_work(work, SUNSET, RAIN, 1.);
    lab.verify(product(SUNSET, RAIN));
    assert_eq!((lab.accepted, lab.revision), (6, 3));
    let retained = observed(&d, &c, &arena, set);
    let consumer_before = read_color(&d, &c, &lab.consumer);
    let dispatches = lab.graph.issued_dispatches();
    // A one-second lab clock jump across six hours is invalid, regardless
    // of desired preset phase. No CB update, shader, consumer or config ACK.
    assert_eq!(
        lab.attempt(&night, 7, 205, EvidenceMode::Current, false),
        Err(Refusal::Plan(wl::Error::InvalidTime))
    );
    assert!(lab.planner.committed().is_none());
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (6, 3, dispatches)
    );
    exact_outputs(&observed(&d, &c, &arena, set), &retained);
    exact(&read_color(&d, &c, &lab.consumer), &consumer_before);
    assert_eq!(snapshot(&c), lab.state);
    assert_eq!(
        lab.attempt(&disabled, 8, 206, EvidenceMode::Missing, false),
        Ok(None)
    );
    lab.verify_off();
    exact_outputs(&observed(&d, &c, &arena, set), &retained);
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (7, 4, dispatches)
    );
    // Explicit fresh enabled endpoint after OFF; missing and stale actual
    // producer evidence is not substituted with a global colour filter.
    assert_eq!(
        lab.attempt(&night, 9, 207, EvidenceMode::Missing, false),
        Err(Refusal::Plan(wl::Error::MissingInputs))
    );
    assert_eq!(
        lab.attempt(&night, 10, 208, EvidenceMode::Stale, false),
        Err(Refusal::Plan(wl::Error::StaleEvidence))
    );
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (7, 4, dispatches)
    );
    lab.verify_off();
    exact_outputs(&observed(&d, &c, &arena, set), &retained);
    let work = lab
        .attempt(&night, 11, 209, EvidenceMode::Current, false)
        .unwrap()
        .unwrap();
    check_work(work, NIGHT, RAIN, 1.);
    lab.verify(product(NIGHT, RAIN));
    assert_eq!((lab.accepted, lab.revision), (8, 5));
    let before = read_color(&d, &c, &lab.consumer);
    let before_issued = lab.graph.issued_dispatches();
    // Actual native graph work completes, but the explicit consumer is omitted.
    // Planner pending work and new config are not committed; owner poisons.
    let next = preset(true, true, DayPhase::Dawn, WeatherKind::Storm);
    assert_eq!(
        lab.attempt(&next, 12, 409, EvidenceMode::Current, true),
        Err(Refusal::BeforeConsumer)
    );
    assert!(lab.planner.committed().is_none());
    assert!(lab.preset.as_ref() == Some(&night));
    assert!(lab.poisoned);
    // Independently prove the unconsumed optional output really changed:
    // qualified 200 s synthetic advance to Dawn and new Storm transition at
    // its Rain start. Actual old Night consumer remains distinct/unchanged.
    let failed_output = observed(&d, &c, &arena, set);
    oracle(&source.values, &failed_output, product(DAWN, RAIN));
    assert_ne!(failed_output[0][0], before[0]);
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (8, 5, before_issued + 1)
    );
    exact(&read_color(&d, &c, &lab.consumer), &before);
    assert_eq!(snapshot(&c), lab.state);
    assert_eq!(
        lab.attempt(&next, 13, 410, EvidenceMode::Current, false),
        Err(Refusal::Poisoned)
    );
    assert_eq!(lab.graph.issued_dispatches(), before_issued + 1);
    let mut out = std::io::stdout().lock();
    out.write_all(b"OWNED_G11_VALIDATED_INTENT_OK actual_consumer_accepted=8 config_revision=5 weather_clear_to_rain=continuous_explicit_synthetic_clock solar_day_to_sunset=qualified master_or_effect_off=2 schema_refused=1 missing_stale_time_refused=3 failed_consumer_no_ack=1 scope=owned_WARP_no_game\n").unwrap();
    out.flush().unwrap();
}
