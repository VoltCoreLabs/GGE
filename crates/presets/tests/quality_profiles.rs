use gge_presets::{BuiltinProfile, Look, Preset, QualityTier, quality_profiles::*};

fn id(n: u32) -> Digest {
    let mut b = [0; 32];
    b[..4].copy_from_slice(&n.to_le_bytes());
    Digest::new(b).unwrap()
}
fn context() -> Context {
    Context {
        scope: Scope::ReportedLegacyStory,
        gpu: Gpu::Rtx3060TwelveGb,
        backend: Backend::D3d11,
        feature_level: FeatureLevel::Fl11_0,
        game_build: [1, 0, 1, 1],
        storefront: Storefront::Steam,
        code: CodeId::new([1; 20]).unwrap(),
        artifact: id(1),
        system_and_driver: id(2),
        scene: id(3),
        settings: id(4),
        conditions: id(5),
        output: [1920, 1080],
        render: [1920, 1080],
        gpu_bound: true,
        release: true,
        debug_layer: false,
        repeatable: true,
        frame_generation: false,
        look: Look::Natural,
        comparison: ComparisonKind::FullProfile,
    }
}
fn intent(mode: Mode) -> Option<Intent> {
    if mode == Mode::Vanilla {
        return None;
    }
    let p = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&p.to_json().unwrap()).unwrap();
    let active = mode != Mode::GgeOff;
    value["master_enabled"] = active.into();
    value["effects"]["post"]["enabled"] = active.into();
    value["quality"]["tier"] = match mode {
        Mode::Performance => "performance",
        Mode::Quality => "quality",
        _ => "balanced",
    }
    .into();
    Some(
        Intent::from_preset(&Preset::from_json(&serde_json::to_vec(&value).unwrap()).unwrap())
            .unwrap(),
    )
}
fn attempts(c: Context, rounds: usize) -> Vec<Attempt> {
    let mut out = Vec::new();
    for round in 0..rounds {
        for position in 0..5 {
            let mode = Mode::ALL[(round + position) % 5];
            let number = 100 + (round * 5 + position) as u32;
            let is_vanilla = mode == Mode::Vanilla;
            let is_active = mode != Mode::Vanilla && mode != Mode::GgeOff;
            let raw = id(number + 1000);
            let (n, gpu, mem) = match mode {
                Mode::Vanilla => (6000, 0, 0),
                Mode::GgeOff => (5900, 150_000, 20),
                Mode::Performance => (5400, 750_000, 200),
                Mode::Balanced => (4800, 1_500_000, 400),
                Mode::Quality => (4200, 3_000_000, 600),
            };
            out.push(Attempt {
                context: c,
                round: round as u8,
                position: position as u8,
                mode,
                receipt: id(number),
                loader_count: Some(u8::from(!is_vanilla)),
                gge_loaded: Some(!is_vanilla),
                ui_closed: Some(true),
                intent: intent(mode),
                realization: (!is_vanilla).then_some(Realization {
                    effective_mask: u16::from(is_active),
                    applied_mask: u16::from(is_active),
                    unavailable_mask: 0,
                    actual_quality: is_active.then_some(id(9)),
                }),
                outcome: Outcome::Measured(Box::new(Measurement {
                    warmup_ns: MIN_WARMUP_NS,
                    window_ns: MIN_WINDOW_NS,
                    present_intervals: n,
                    continuous: true,
                    frames_trace: raw,
                    gpu_extra: (!is_vanilla).then_some(GpuExtra {
                        median_ns: gpu,
                        aggregate_query_trace: raw,
                    }),
                    cpu: (!is_vanilla).then_some(CpuOverhead {
                        median_ns: 200_000,
                        p95_ns: 500_000,
                        trace: raw,
                    }),
                    memory: (!is_vanilla).then_some(MemoryPeak {
                        bytes: mem * 1024 * 1024,
                        scope: MemoryScope::GgeOwnedPeak,
                        trace: raw,
                    }),
                })),
            });
        }
    }
    out
}
fn measurement(a: &mut Attempt) -> &mut Measurement {
    match &mut a.outcome {
        Outcome::Measured(m) => m,
        Outcome::Failed(_) => panic!("synthetic measured fixture"),
    }
}
fn find(r: &mut [Attempt], mode: Mode) -> &mut Attempt {
    r.iter_mut().find(|a| a.mode == mode).unwrap()
}

#[test]
fn existing_look_and_tiers_are_orthogonal_intents_not_capability_or_new_builtins() {
    let original = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let natural = Intent::from_preset(&original).unwrap();
    assert_eq!(natural.look(), Look::Natural);
    assert_eq!(natural.tier(), QualityTier::Balanced);
    assert_eq!(natural.target_extra_gpu_ms(), 1.5);
    assert_eq!(natural.max_vram_mib(), 400);
    assert!(!natural.master_requested() && natural.requested_mask() == 0);
    assert_eq!(BuiltinProfile::ALL.len(), 3);
    for mode in [Mode::Performance, Mode::Balanced, Mode::Quality] {
        let i = intent(mode).unwrap();
        assert_eq!(i.look(), Look::Natural);
        assert!(i.master_requested());
        assert_ne!(i.digest(), natural.digest());
    }
    let renamed = Intent::from_preset(&original.with_name("Другой").unwrap()).unwrap();
    assert_ne!(renamed.digest(), natural.digest());
    let v1=Preset::from_json(br#"{"schema_version":1,"preset_name":"Natural","look":"natural","master_enabled":false,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#).unwrap();
    assert_eq!(Intent::from_preset(&v1), Err(Error::InvalidPreset));
}
#[test]
fn synthetic_reference_targets_exact_boundaries_have_no_acceptance_authority() {
    let c = context();
    let r = evaluate(c, &attempts(c, 5)).unwrap();
    assert_eq!(r.qualification, Qualification::ReportedReferenceComparison);
    assert_eq!(r.complete_rounds, 5);
    assert_eq!(r.summaries[0].fps_median.unwrap().numerator(), 50);
    assert_eq!(r.summaries[0].fps_median.unwrap().denominator(), 1);
    assert_eq!(r.summaries[0].gpu_target, Criterion::NotSpecified);
    for m in &r.summaries[1..] {
        assert_eq!(m.gpu_target, Criterion::WithinTarget);
        assert_eq!(m.cpu_target, Criterion::WithinTarget);
        assert_eq!(m.measured_attempts, 5);
    }
    for m in &r.summaries[2..] {
        assert_eq!(m.fps_target, Criterion::WithinTarget);
    }
    assert_eq!(r.summaries[2].memory_orientation, Criterion::WithinTarget);
    assert_eq!(r.summaries[3].memory_orientation, Criterion::WithinTarget);
    assert_eq!(r.summaries[4].memory_orientation, Criterion::NotSpecified);
    // Exact half-nanosecond over the documented 0.75ms boundary is not rounded down.
    let mut v = attempts(c, 10);
    for a in v
        .iter_mut()
        .filter(|a| a.mode == Mode::Performance && a.round >= 5)
    {
        measurement(a).gpu_extra.as_mut().unwrap().median_ns += 1;
        measurement(a).present_intervals -= 1;
        measurement(a).cpu.as_mut().unwrap().p95_ns += 1;
    }
    let r = evaluate(c, &v).unwrap();
    assert_eq!(r.summaries[2].extra_gpu_median_x2_ns, Some(1_500_001));
    assert_eq!(r.summaries[2].gpu_target, Criterion::ExceedsTarget);
    assert_eq!(r.summaries[2].fps_target, Criterion::ExceedsTarget);
    assert_eq!(r.summaries[2].cpu_target, Criterion::ExceedsTarget);
}
#[test]
fn caps_unknown_nonreference_missing_metrics_and_effects_are_not_numeric_passes() {
    for scope in [Scope::OwnedWarp, Scope::OwnedHardwareLab, Scope::Unknown] {
        let mut c = context();
        c.scope = scope;
        let r = evaluate(c, &attempts(c, 5)).unwrap();
        assert_eq!(r.qualification, Qualification::NonReference);
        assert_eq!(r.summaries[2].gpu_target, Criterion::Unavailable);
        assert!(r.summaries.iter().all(|m| m.fps_min.is_none()
            && m.fps_median.is_none()
            && m.fps_max.is_none()
            && matches!(
                m.fps_target,
                Criterion::Unavailable | Criterion::NotSpecified
            )));
    }
    let mut c = context();
    c.gpu = Gpu::Other;
    let r = evaluate(c, &attempts(c, 5)).unwrap();
    assert_eq!(r.qualification, Qualification::NonReference);
    assert_eq!(r.context.scope, Scope::ReportedLegacyStory);
    assert_eq!(r.summaries[0].fps_median.unwrap().numerator(), 50);
    assert_eq!(r.summaries[2].fps_target, Criterion::Unavailable);
    let mut c = context();
    c.backend = Backend::Other;
    assert_eq!(
        evaluate(c, &attempts(c, 5)).unwrap().qualification,
        Qualification::NonReference
    );
    let mut c = context();
    c.feature_level = FeatureLevel::Unknown;
    assert_eq!(
        evaluate(c, &attempts(c, 5)).unwrap().qualification,
        Qualification::NonReference
    );
    let c = context();
    let mut v = attempts(c, 5);
    let m = measurement(find(&mut v, Mode::Balanced));
    m.gpu_extra = None;
    m.cpu = None;
    m.memory.as_mut().unwrap().scope = MemoryScope::ProcessPeak;
    let r = evaluate(c, &v).unwrap();
    let b = &r.summaries[3];
    assert_eq!(b.extra_gpu_median_x2_ns, None);
    assert_eq!(b.gpu_target, Criterion::Unavailable);
    assert_eq!(b.cpu_target, Criterion::Unavailable);
    assert_eq!(b.memory_orientation, Criterion::Unavailable);
    let mut v = attempts(c, 5);
    let r = find(&mut v, Mode::Quality).realization.as_mut().unwrap();
    r.applied_mask = 0;
    r.unavailable_mask = 1;
    let r = evaluate(c, &v).unwrap();
    assert_eq!(r.qualification, Qualification::UnavailableEffects);
    assert_eq!(r.summaries[4].fps_target, Criterion::Unavailable);
}
#[test]
fn matched_table_separate_from_full_profile_and_wrong_intents_refuse() {
    let mut c = context();
    c.comparison = ComparisonKind::MatchedEffectsAndQuality;
    let mut v = attempts(c, 5);
    find(&mut v, Mode::Balanced)
        .realization
        .as_mut()
        .unwrap()
        .actual_quality = Some(id(8));
    assert_eq!(
        evaluate(c, &v).unwrap().qualification,
        Qualification::UnmatchedEffectsOrQuality
    );
    let mut c = context();
    c.comparison = ComparisonKind::FullProfile;
    let mut v = attempts(c, 5);
    find(&mut v, Mode::Balanced)
        .realization
        .as_mut()
        .unwrap()
        .actual_quality = Some(id(8));
    assert_eq!(
        evaluate(c, &v).unwrap().qualification,
        Qualification::ReportedReferenceComparison
    );
    let mut v = attempts(c, 5);
    find(&mut v, Mode::Performance).intent = intent(Mode::Balanced);
    assert_eq!(evaluate(c, &v), Err(Error::WrongMode));
    let mut v = attempts(c, 5);
    find(&mut v, Mode::Quality)
        .realization
        .as_mut()
        .unwrap()
        .applied_mask = 3;
    assert_eq!(evaluate(c, &v), Err(Error::InvalidEffects));
}
#[test]
fn preserves_failed_attempt_without_invented_realization_and_requires_balanced_independent_rounds()
{
    let c = context();
    let mut v = attempts(c, 5);
    let a = find(&mut v, Mode::Performance);
    let receipt = a.receipt;
    a.realization = None;
    a.gge_loaded = None;
    a.loader_count = None;
    a.ui_closed = None;
    a.outcome = Outcome::Failed(Failure::Unavailable);
    let r = evaluate(c, &v).unwrap();
    assert_eq!(r.qualification, Qualification::IncompleteOrUnbalanced);
    assert_eq!(r.complete_rounds, 4);
    assert_eq!(r.summaries[2].failed_attempts, 1);
    assert_eq!(r.failures[0].receipt, receipt);
    assert_eq!(r.failures[0].reason, Failure::Unavailable);
    assert_eq!(r.summaries[2].gpu_target, Criterion::Unavailable);
    let mut v = attempts(c, 5);
    for group in v.chunks_mut(5) {
        group.sort_by_key(|a| Mode::ALL.iter().position(|m| *m == a.mode).unwrap());
        for (p, a) in group.iter_mut().enumerate() {
            a.position = p as u8;
        }
    }
    assert_eq!(
        evaluate(c, &v).unwrap().qualification,
        Qualification::IncompleteOrUnbalanced
    );
    let v = attempts(c, MAX_ROUNDS + 1);
    assert_eq!(evaluate(c, &v), Err(Error::Capacity));
}
#[test]
fn exact_identity_mode_bounds_and_reused_raw_receipts_fail_closed() {
    let c = context();
    assert_eq!(Digest::new([0; 32]), Err(Error::Identity));
    let mut v = attempts(c, 5);
    v[0].context.settings = id(99);
    assert_eq!(evaluate(c, &v), Err(Error::MismatchedContext));
    let mut v = attempts(c, 5);
    v[1].receipt = v[0].receipt;
    assert_eq!(evaluate(c, &v), Err(Error::ReusedReceipt));
    let mut v = attempts(c, 5);
    let raw = measurement(&mut v[0]).frames_trace;
    measurement(&mut v[1])
        .gpu_extra
        .as_mut()
        .unwrap()
        .aggregate_query_trace = raw;
    assert_eq!(evaluate(c, &v), Err(Error::ReusedReceipt));
    let mut v = attempts(c, 5);
    let previous_receipt = v[0].receipt;
    measurement(&mut v[1]).frames_trace = previous_receipt;
    assert_eq!(evaluate(c, &v), Err(Error::ReusedReceipt));
    let mut v = attempts(c, 5);
    measurement(&mut v[0]).continuous = false;
    assert_eq!(evaluate(c, &v), Err(Error::InvalidWindow));
    let mut v = attempts(c, 5);
    measurement(&mut v[0]).window_ns = MIN_WINDOW_NS - 1;
    assert_eq!(evaluate(c, &v), Err(Error::InvalidWindow));
    let mut v = attempts(c, 5);
    v[0].loader_count = Some(1);
    assert_eq!(evaluate(c, &v), Err(Error::WrongMode));
}
