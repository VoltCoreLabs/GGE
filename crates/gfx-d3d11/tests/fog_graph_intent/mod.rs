//! Explicit owned G07 test-only preset gate. A validated master/fog toggle is
//! permission to consider an independently authored lab medium, not an actual
//! game weather observation or a physical density/quality setting.
use super::*;
use gge_core::execution_plan::ExportOrigin;
use gge_presets::{BuiltinProfile, DayPhase, Preset, QualityTier, SCHEMA_VERSION, WeatherKind};
use std::io::Write;
#[derive(Clone, Copy, Debug)]
struct Medium {
    sigma: f32,
    steps: u32,
}
const A: Medium = Medium {
    sigma: 0.05,
    steps: 16,
};
const B: Medium = Medium {
    sigma: 0.08,
    steps: 32,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refusal {
    Schema,
    MissingMedium,
    InvalidMedium,
}
fn route(p: &Preset, medium: Option<Medium>) -> Result<Option<Medium>, Refusal> {
    if p.schema_version() != SCHEMA_VERSION {
        return Err(Refusal::Schema);
    }
    let fog = &p.effects().ok_or(Refusal::Schema)?.fog;
    if !p.master_requested() || !fog.enabled {
        return Ok(None);
    }
    let m = medium.ok_or(Refusal::MissingMedium)?;
    let bits = m.sigma.to_bits();
    let magnitude = bits & 0x7fff_ffff;
    // Raw-sign/classification before numeric comparisons, including on an FTZ
    // host: negative nonzero, NaN/Inf, excessive density or invalid step count
    // is not a valid explicit medium. Positive subnormal effective density
    // belongs to the original bypass, not a fog dispatch with invalid CB.
    if (bits >> 31 != 0 && magnitude != 0)
        || !m.sigma.is_finite()
        || m.sigma > 0.15
        || !matches!(m.steps, 16 | 32 | 64)
    {
        return Err(Refusal::InvalidMedium);
    }
    if magnitude < 0x0080_0000 {
        return Ok(None);
    }
    Ok(Some(m))
}
fn preset(
    master: bool,
    fog: bool,
    weather: WeatherKind,
    phase: DayPhase,
    tier: QualityTier,
) -> Preset {
    let base = Preset::builtin(BuiltinProfile::Natural)
        .unwrap()
        .migrate_v2();
    let mut json: serde_json::Value = serde_json::from_slice(&base.to_json().unwrap()).unwrap();
    json["master_enabled"] = serde_json::json!(master);
    json["effects"]["fog"]["enabled"] = serde_json::json!(fog);
    json["effects"]["weather"]["enabled"] = serde_json::json!(true);
    json["effects"]["weather"]["weather"] = serde_json::json!(weather);
    json["effects"]["weather"]["phase"] = serde_json::json!(phase);
    json["quality"]["tier"] = serde_json::json!(tier);
    Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
}
struct Lab<'a> {
    d: &'a ID3D11Device,
    c: &'a ID3D11DeviceContext,
    arena: &'a OwnedResources,
    set: ResourceSet,
    control: &'a FogConstants,
    graph: GraphExecutor<'a>,
    epoch: GraphEpoch,
    consumer: ID3D11Texture2D,
    state: State,
    accepted: u64,
    revision: u64,
    preset: Option<Preset>,
}
impl Lab<'_> {
    fn attempt(
        &mut self,
        configuration: &Preset,
        submission: u64,
        medium: Option<Medium>,
    ) -> Result<(), Refusal> {
        let selected = route(configuration, medium)?;
        let before = (self.graph.issued_dispatches(), self.graph.issued_draws());
        if let Some(m) = selected {
            let source = Sources::new(self.d, self.epoch, submission);
            let inputs = source.bindings(self.arena, self.set);
            source.verify(self.d, self.c);
            // Fixed explicitly authored lab camera/light/chart plus independently
            // supplied effective density/steps. Never derive them from preset or
            // another effect's quality/weather/phase fields.
            unsafe {
                self.control
                    .update(self.c, self.epoch, submission, &controls(m.sigma, m.steps))
                    .unwrap();
            }
            let receipt = unsafe {
                self.graph
                    .execute_frame(ON, self.epoch, submission, Some(self.arena), &inputs)
            }
            .unwrap();
            verify_and_copy(
                self.c,
                &receipt,
                profiled_single::Expected {
                    epoch: self.epoch,
                    plan: ON,
                    submission,
                    texture: outputs(self.arena, self.set)[0].0,
                    bypass: false,
                },
                &self.consumer,
            );
            let result = observed(self.d, self.c, self.arena, self.set);
            oracle(&source.values, &result, m.sigma, m.steps);
            exact(&read_color(self.d, self.c, &self.consumer), &result[0]);
            source.verify(self.d, self.c);
        } else {
            // Only the current owned original source is required on OFF, even
            // when the optional environment is unavailable or effectively zero.
            let values = chart().map(|p| p.original);
            let original = color(self.d, &values, 0);
            let input = [NativeBinding {
                id: ResourceId(0),
                declared_backing: Some(11),
                source: Source::Input {
                    texture: &original.texture,
                    srv: &original.srv,
                    producer_epoch: self.epoch,
                    producer_submission: submission,
                },
            }];
            let receipt = unsafe {
                self.graph
                    .execute_frame(OFF, self.epoch, submission, None, &input)
            }
            .unwrap();
            verify_and_copy(
                self.c,
                &receipt,
                profiled_single::Expected {
                    epoch: self.epoch,
                    plan: OFF,
                    submission,
                    texture: &original.texture,
                    bypass: true,
                },
                &self.consumer,
            );
            exact(&read_color(self.d, self.c, &self.consumer), &values);
            exact(&read_color(self.d, self.c, &original.texture), &values);
        }
        assert_eq!(
            (self.graph.issued_dispatches(), self.graph.issued_draws()),
            (before.0 + u64::from(selected.is_some()), before.1)
        );
        assert_eq!(snapshot(self.c), self.state);
        // Independent local config owner commits only following actual native
        // selected+consumer boundary, not a fabricated IPC/runtime session.
        self.accepted += 1;
        if self.preset.as_ref().is_some_and(|p| p != configuration) {
            self.revision += 1;
        }
        self.preset = Some(configuration.clone());
        Ok(())
    }
}
// Finite test-only explicit receipt qualification, no arbitrary path/consumer.
fn verify_and_copy(
    c: &ID3D11DeviceContext,
    receipt: &gge_gfx_d3d11::graph_executor::NativeFrameReceipt<'_>,
    expected: profiled_single::Expected<'_>,
    consumer: &ID3D11Texture2D,
) {
    let profiled_single::Expected {
        epoch,
        plan,
        submission,
        texture,
        bypass,
    } = expected;
    assert_eq!(
        (
            receipt.logical().epoch(),
            receipt.logical().plan(),
            receipt.logical().submission(),
            receipt.logical().bypass()
        ),
        (epoch, plan, submission, bypass)
    );
    assert_eq!(receipt.exports().len(), 1);
    let export = receipt.exports().next().unwrap();
    assert_eq!(export.receipt().submission(), submission);
    assert_eq!(
        export.receipt().origin(),
        if bypass {
            ExportOrigin::OriginalInput
        } else {
            ExportOrigin::DeclaredWrite
        }
    );
    assert_eq!(identity(export.texture()), identity(texture));
    assert_ne!(identity(export.texture()), identity(consumer));
    let d = unsafe { c.GetDevice() }.unwrap();
    for texture in [export.texture(), consumer] {
        assert_eq!(
            identity(&unsafe { texture.GetDevice() }.unwrap()),
            identity(&d)
        );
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
                desc.SampleDesc.Quality
            ),
            (W, H, 1, 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0)
        );
    }
    unsafe {
        c.CopyResource(consumer, export.texture());
        c.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
}

#[test]
fn validated_fog_gate_actual_authored_medium_only_and_original_bypass() {
    let master_off = preset(
        false,
        true,
        WeatherKind::Clear,
        DayPhase::Day,
        QualityTier::Balanced,
    );
    let fog_off = preset(
        true,
        false,
        WeatherKind::Clear,
        DayPhase::Day,
        QualityTier::Balanced,
    );
    let on = preset(
        true,
        true,
        WeatherKind::Clear,
        DayPhase::Day,
        QualityTier::Balanced,
    );
    let unrelated = preset(
        true,
        true,
        WeatherKind::Storm,
        DayPhase::Night,
        QualityTier::Ultra,
    );
    let mut legacy: serde_json::Value = serde_json::from_slice(&on.to_json().unwrap()).unwrap();
    legacy["schema_version"] = serde_json::json!(1);
    legacy.as_object_mut().unwrap().remove("effects");
    let legacy = Preset::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();
    let (d, c) = device();
    let mut arena = unsafe { OwnedResources::new(&d, NonZeroU64::new(65536).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena.configure(&[desc(); 3]).unwrap() else {
        panic!()
    };
    let ep = epoch(set.generation());
    let shader = shader(&d);
    let control = unsafe { FogConstants::new(&c, ep, EXTENT).unwrap() };
    let recipe = PassRecipe::FogVolume(FogRecipe {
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
        control: &control,
        graph,
        epoch: ep,
        consumer,
        state,
        accepted: 0,
        revision: 0,
        preset: None,
    };
    assert_eq!(lab.attempt(&legacy, 1, Some(A)), Err(Refusal::Schema));
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (0, 0, 0)
    );
    // Missing medium under either disabled gate never authorizes extra work.
    lab.attempt(&master_off, 1, None).unwrap();
    lab.attempt(&fog_off, 2, None).unwrap();
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (2, 1, 0)
    );
    assert_eq!(observed(&d, &c, &arena, set), poison);
    lab.attempt(&on, 3, Some(A)).unwrap();
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (3, 2, 1)
    );
    let first = observed(&d, &c, &arena, set);
    let consumer = read_color(&d, &c, &lab.consumer);
    // Unrelated validated requested weather/phase/tier fields change; the known
    // authored medium is identical and actual complete native output remains
    // identical, including both diagnostics. Never infer a different density.
    lab.attempt(&unrelated, 4, Some(A)).unwrap();
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (4, 3, 2)
    );
    for (a, b) in observed(&d, &c, &arena, set).iter().zip(&first) {
        exact(a, b);
    }
    exact(&read_color(&d, &c, &lab.consumer), &consumer);
    // Conversely independently authored density/steps change with the exact
    // same preset, so actual fog output changes, not preset revision.
    lab.attempt(&unrelated, 5, Some(B)).unwrap();
    assert_eq!(
        (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
        (5, 3, 3)
    );
    let output_b = observed(&d, &c, &arena, set);
    let consumer_b = read_color(&d, &c, &lab.consumer);
    assert_ne!(consumer_b[0], consumer[0]);
    for (i, medium) in [
        None,
        Some(Medium {
            sigma: f32::from_bits(0x80000001),
            steps: 16,
        }),
        Some(Medium {
            sigma: f32::NAN,
            steps: 16,
        }),
        Some(Medium {
            sigma: 0.05,
            steps: 7,
        }),
        Some(Medium {
            sigma: 0.151,
            steps: 16,
        }),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            lab.attempt(&unrelated, 6 + i as u64, medium),
            Err(if medium.is_none() {
                Refusal::MissingMedium
            } else {
                Refusal::InvalidMedium
            })
        );
        assert_eq!(
            (lab.accepted, lab.revision, lab.graph.issued_dispatches()),
            (5, 3, 3)
        );
        for (a, b) in observed(&d, &c, &arena, set).iter().zip(&output_b) {
            exact(a, b);
        }
        exact(&read_color(&d, &c, &lab.consumer), &consumer_b);
        assert_eq!(snapshot(&c), lab.state);
    }
    // Zero and positive subnormal effective density bypass without CB upload,
    // not an optional dispatch masquerading as disabled runtime work.
    lab.attempt(
        &unrelated,
        11,
        Some(Medium {
            sigma: 0.,
            steps: 16,
        }),
    )
    .unwrap();
    lab.attempt(
        &unrelated,
        12,
        Some(Medium {
            sigma: f32::from_bits(1),
            steps: 16,
        }),
    )
    .unwrap();
    assert_eq!(
        (
            lab.accepted,
            lab.revision,
            lab.graph.issued_dispatches(),
            lab.graph.issued_draws()
        ),
        (7, 3, 3, 0)
    );
    for (a, b) in observed(&d, &c, &arena, set).iter().zip(&output_b) {
        exact(a, b);
    }
    exact(
        &read_color(&d, &c, &lab.consumer),
        &chart().map(|p| p.original),
    );
    assert!(lab.preset.as_ref() == Some(&unrelated));
    assert_eq!(snapshot(&c), lab.state);
    let mut out = std::io::stdout().lock();
    out.write_all(b"OWNED_G07_VALIDATED_GATE_OK actual_consumer_accepted=7 config_revision=3 actual_fog_dispatches=3 gate_off=2 explicit_zero_or_FTZ_off=2 unchanged_medium_despite_unrelated_preset=1 actual_changed_independent_medium=1 schema_missing_invalid_refused=6 scope=owned_WARP_no_game\n").unwrap();
    out.flush().unwrap();
}
