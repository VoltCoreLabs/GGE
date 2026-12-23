use gge_shader_pack::{
    exposure::{self, HistoryStamp, Mode, Refusal, Settings, Tick},
    preview::{self, Evidence, FrameKey, ProducerStage, View, ViewFormat},
    verify_exposure_slices,
};
use std::num::NonZeroU64;
fn nz(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}
fn origin() -> (Tick, View) {
    (
        Tick {
            frame: FrameKey {
                device_generation: nz(2),
                frame_id: nz(9),
            },
            camera_epoch: nz(3),
            submission: nz(20),
            clock_ns: 100_000_000,
            camera_cut: false,
        },
        View {
            resource: nz(1),
            format: ViewFormat::Rgba32Float,
            extent: [33, 19],
            samples: 1,
            mip_level: 0,
            array_slice: 0,
        },
    )
}
fn proof(t: Tick, v: View) -> Evidence {
    Evidence {
        frame: t.frame,
        proven_view: v,
        stage: ProducerStage::OwnedPreUiSceneLinearRec709,
    }
}
fn run(t: Tick, v: View, s: Settings, p: Option<HistoryStamp>) -> Result<exposure::Work, Refusal> {
    Ok(exposure::plan(true, t, v, Some(proof(t, v)), s, p)?.unwrap())
}
#[test]
fn metering_requires_matching_bounded_pre_ui_hdr() {
    let (t, v) = origin();
    let s = Settings::default();
    let choose = |v, p| exposure::plan(true, t, v, p, s, None).unwrap_err();
    assert!(
        exposure::plan(false, t, v, None, s, None)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        choose(v, None),
        Refusal::Source(preview::Refusal::NoEvidence)
    );
    let bad = Evidence {
        stage: ProducerStage::PostUiOrUnknown,
        ..proof(t, v)
    };
    assert_eq!(
        choose(v, Some(bad)),
        Refusal::Source(preview::Refusal::UnknownOrPostUi)
    );
    let ldr = View {
        format: ViewFormat::Rgba8Unorm,
        ..v
    };
    let encoded = Evidence {
        stage: ProducerStage::OwnedAlreadyEncodedSrgb,
        ..proof(t, ldr)
    };
    assert_eq!(choose(ldr, Some(encoded)), Refusal::NotSceneLinear);
    for different in [
        View { mip_level: 1, ..v },
        View { samples: 4, ..v },
        View {
            extent: [1, 0],
            ..v
        },
        View {
            array_slice: 1,
            ..v
        },
        View {
            format: ViewFormat::Rgba8Srgb,
            ..v
        },
    ] {
        assert_eq!(
            choose(different, Some(proof(t, different))),
            Refusal::Source(preview::Refusal::UnsupportedSource)
        );
    }
    assert_eq!(
        choose(
            v,
            Some(proof(
                t,
                View {
                    resource: nz(21),
                    ..v
                }
            ))
        ),
        Refusal::Source(preview::Refusal::WrongResource)
    );
    let wide = View {
        extent: [4097, 1],
        ..v
    };
    assert_eq!(choose(wide, Some(proof(t, wide))), Refusal::ExtentLimit);
    let max = View {
        extent: [4096, 4096],
        ..v
    };
    assert_eq!(run(t, max, s, None).unwrap().groups, [256, 256]);
    for invalid in [
        Settings {
            middle_gray: f32::NAN,
            ..s
        },
        Settings {
            max_ev: f32::INFINITY,
            ..s
        },
        Settings { min_ev: 0.1, ..s },
        Settings {
            brighten_half_life_s: 0.,
            ..s
        },
        Settings {
            darken_half_life_s: 16.1,
            ..s
        },
    ] {
        assert_eq!(
            run(t, v, invalid, None).unwrap_err(),
            Refusal::InvalidSettings
        );
    }
}
#[test]
fn stamps_are_ordered_per_device_and_never_advance_same_tick_twice() {
    let (t, v) = origin();
    let s = Settings::default();
    let first = run(t, v, s, None).unwrap();
    assert_eq!(first.mode, Mode::Reset);
    assert_eq!(first.groups, [3, 2]);
    assert_eq!(first.constants(), [0.18, -6., 6., 0., 0., 1., 0.25, 0.]);
    let p = Some(first.submitted());
    assert_eq!(run(t, v, s, p).unwrap_err(), Refusal::StaleSubmission);
    let same = Tick {
        submission: nz(21),
        ..t
    };
    assert_eq!(
        run(same, v, s, p).unwrap().mode,
        Mode::Adapt { delta_seconds: 0. }
    );
    for clock in [t.clock_ns - 1, t.clock_ns + 1] {
        let e = run(
            Tick {
                clock_ns: clock,
                ..same
            },
            v,
            s,
            p,
        )
        .unwrap_err();
        assert_eq!(
            e,
            if clock < t.clock_ns {
                Refusal::StaleTime
            } else {
                Refusal::InconsistentFrameClock
            }
        );
    }
    let next = Tick {
        frame: FrameKey {
            frame_id: nz(10),
            ..t.frame
        },
        clock_ns: t.clock_ns + 250_000_000,
        ..same
    };
    let w = run(next, v, s, p).unwrap();
    assert_eq!(
        w.mode,
        Mode::Adapt {
            delta_seconds: 0.25
        }
    );
    assert_eq!(w.constants()[4], 0.25);
    for stale in [
        Tick {
            frame: FrameKey {
                device_generation: nz(1),
                ..t.frame
            },
            ..next
        },
        Tick {
            camera_epoch: nz(2),
            ..next
        },
        Tick {
            frame: FrameKey {
                frame_id: nz(8),
                ..t.frame
            },
            ..next
        },
    ] {
        assert_eq!(run(stale, v, s, p).unwrap_err(), Refusal::StaleSubmission);
    }
    for reset in [
        Tick {
            camera_cut: true,
            ..next
        },
        Tick {
            camera_epoch: nz(4),
            ..next
        },
        Tick {
            clock_ns: t.clock_ns + 500_000_001,
            ..next
        },
        Tick {
            frame: FrameKey {
                device_generation: nz(3),
                frame_id: nz(1),
            },
            submission: nz(1),
            clock_ns: 0,
            ..next
        },
    ] {
        assert_eq!(run(reset, v, s, p).unwrap().mode, Mode::Reset);
    }
    assert_eq!(
        run(
            next,
            View {
                resource: nz(2),
                ..v
            },
            s,
            p
        )
        .unwrap()
        .mode,
        Mode::Reset
    );
    assert_eq!(
        run(
            next,
            View {
                extent: [32, 19],
                ..v
            },
            s,
            p
        )
        .unwrap()
        .mode,
        Mode::Reset
    );
    assert_eq!(
        run(next, v, Settings { min_ev: -4., ..s }, p).unwrap().mode,
        Mode::Reset
    );
}
#[test]
fn four_distinct_programs_and_exact_closed_contract_are_required() {
    macro_rules! asset {
        ($file:literal) => {
            include_bytes!(concat!("../../../shaders/post/exposure-sm5/", $file)).as_slice()
        };
    }
    let (m, h, r, a, p) = (
        asset!("manifest.json"),
        asset!("exposure_histogram_cs.dxbc"),
        asset!("exposure_reset_cs.dxbc"),
        asset!("exposure_adapt_cs.dxbc"),
        asset!("exposure_preview_ps.dxbc"),
    );
    let ok = verify_exposure_slices(m, h, r, a, p).unwrap();
    assert_eq!(ok.histogram_cs, h);
    assert_eq!(ok.adapt_cs, a);
    assert!(verify_exposure_slices(m, h, a, r, p).is_err());
    assert!(verify_exposure_slices(m, p, r, a, h).is_err());
    let mut broken = p.to_vec();
    let n = broken.len() - 1;
    broken[n] ^= 1;
    assert!(verify_exposure_slices(m, h, r, a, &broken).is_err());
    for (key, replacement) in [
        ("/effect/effect_id", serde_json::json!("unknown exposure")),
        ("/effect/tunable_params/0/default", serde_json::json!(0.9)),
        ("/effect/outputs/0/binding/slot", serde_json::json!(1)),
        (
            "/effect/inputs/1/binding/program",
            serde_json::json!("exposure_reset_cs"),
        ),
    ] {
        let mut j: serde_json::Value = serde_json::from_slice(m).unwrap();
        *j.pointer_mut(key).unwrap() = replacement;
        assert!(
            verify_exposure_slices(&serde_json::to_vec(&j).unwrap(), h, r, a, p).is_err(),
            "{key}"
        );
    }
}

#[test]
fn cut_resets_filter_but_cannot_rewind_received_clock_or_retime_same_frame() {
    let (t, v) = origin();
    let s = Settings::default();
    let history = Some(run(t, v, s, None).unwrap().submitted());
    let cut = Tick {
        camera_cut: true,
        submission: nz(21),
        ..t
    };
    let next = FrameKey {
        frame_id: nz(10),
        ..t.frame
    };
    let backwards = run(
        Tick {
            frame: next,
            clock_ns: t.clock_ns - 1,
            ..cut
        },
        v,
        s,
        history,
    );
    let retimed = run(
        Tick {
            clock_ns: t.clock_ns + 1,
            ..cut
        },
        v,
        s,
        history,
    );
    assert!(
        matches!(backwards, Err(Refusal::StaleTime))
            && matches!(retimed, Err(Refusal::InconsistentFrameClock)),
        "backward-cut={backwards:?}; retimed-same-frame-cut={retimed:?}"
    );
    assert_eq!(run(cut, v, s, history).unwrap().mode, Mode::Reset);
    assert_eq!(
        run(
            Tick {
                frame: next,
                clock_ns: t.clock_ns + 1,
                ..cut
            },
            v,
            s,
            history
        )
        .unwrap()
        .mode,
        Mode::Reset
    );
    assert_eq!(
        run(
            Tick {
                frame: next,
                camera_epoch: nz(4),
                clock_ns: 0,
                ..cut
            },
            v,
            s,
            history
        )
        .unwrap()
        .mode,
        Mode::Reset
    );
}
