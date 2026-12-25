#[path = "g01_support/policy.rs"]
mod policy;
use gge_shader_pack::preview::{FrameKey, ProducerStage, View, ViewFormat};
use policy::*;
use std::num::NonZeroU64;
fn id(i: u64) -> NonZeroU64 {
    NonZeroU64::new(i).unwrap()
}
fn stamp(frame: u64, submission: u64) -> Stamp {
    Stamp {
        frame: FrameKey {
            device_generation: id(1),
            frame_id: id(frame),
        },
        submission: id(submission),
    }
}
fn view(id_value: u64, format: ViewFormat) -> View {
    View {
        resource: id(id_value),
        format,
        extent: EXTENT,
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    }
}
fn fixture() -> (Stamp, View, SourceProof, View, HudProof, Targets) {
    let s = stamp(6, 11);
    let src = view(1, ViewFormat::Rgba32Float);
    let hud = view(2, ViewFormat::Rgba8Unorm);
    (
        s,
        src,
        SourceProof {
            stamp: s,
            view: src,
            stage: ProducerStage::OwnedPreUiSceneLinearRec709,
        },
        hud,
        HudProof {
            stamp: s,
            view: hud,
            stage: HudStage::OwnedEncodedDisplay,
        },
        Targets {
            scene_sdr: view(3, ViewFormat::Rgba8Unorm),
            display: view(4, ViewFormat::Rgba8Unorm),
        },
    )
}
#[test]
fn exact_stage_frame_submission_and_distinct_output_gate() {
    let (s, src, p, h, hp, t) = fixture();
    let select = |src, p, h, hp, t| policy::select(true, s, src, Some(p), Some((h, hp)), Some(t));
    assert_eq!(select(src, p, h, hp, t), Ok(Action::ExposureThenHud));
    assert_eq!(
        policy::select(false, s, src, None, None, None),
        Ok(Action::Original)
    );
    assert_eq!(
        policy::select(true, s, src, None, None, Some(t)),
        Err(Refusal::MissingSource)
    );
    assert_eq!(
        policy::select(true, s, src, Some(p), None, Some(t)),
        Err(Refusal::MissingHud)
    );
    assert_eq!(
        policy::select(true, s, src, Some(p), Some((h, hp)), None),
        Err(Refusal::MissingTargets)
    );
    assert_eq!(
        select(
            src,
            SourceProof {
                stamp: stamp(6, 10),
                ..p
            },
            h,
            hp,
            t
        ),
        Err(Refusal::StaleSource)
    );
    assert_eq!(
        select(
            src,
            SourceProof {
                stamp: stamp(7, 11),
                ..p
            },
            h,
            hp,
            t
        ),
        Err(Refusal::StaleSource)
    );
    assert!(matches!(
        select(
            src,
            SourceProof {
                stage: ProducerStage::PostUiOrUnknown,
                ..p
            },
            h,
            hp,
            t
        ),
        Err(Refusal::Source(_))
    ));
    assert!(matches!(
        select(
            src,
            SourceProof {
                view: View {
                    resource: id(99),
                    ..src
                },
                ..p
            },
            h,
            hp,
            t
        ),
        Err(Refusal::Source(_))
    ));
    assert_eq!(
        select(
            src,
            p,
            h,
            HudProof {
                stamp: stamp(6, 10),
                ..hp
            },
            t
        ),
        Err(Refusal::StaleHud)
    );
    assert_eq!(
        select(
            src,
            p,
            h,
            HudProof {
                stamp: Stamp {
                    frame: FrameKey {
                        device_generation: id(2),
                        ..s.frame
                    },
                    ..s
                },
                ..hp
            },
            t
        ),
        Err(Refusal::StaleHud)
    );
    assert_eq!(
        select(
            src,
            p,
            h,
            HudProof {
                view: View {
                    resource: id(9),
                    ..h
                },
                ..hp
            },
            t
        ),
        Err(Refusal::StaleHud)
    );
    assert_eq!(
        select(
            src,
            p,
            h,
            HudProof {
                stage: HudStage::UnknownOrSceneLinear,
                ..hp
            },
            t
        ),
        Err(Refusal::UnknownHud)
    );
    for wrong in [
        View {
            format: ViewFormat::Rgba8Srgb,
            ..h
        },
        View {
            format: ViewFormat::Rgba32Float,
            ..h
        },
        View {
            extent: [9, 3],
            ..h
        },
        View { samples: 4, ..h },
        View { mip_level: 1, ..h },
        View {
            array_slice: 1,
            ..h
        },
    ] {
        assert_eq!(
            select(src, p, wrong, HudProof { view: wrong, ..hp }, t),
            Err(Refusal::InvalidViews)
        );
    }
    for alias in [
        h,
        t.scene_sdr,
        View {
            resource: src.resource,
            ..t.display
        },
    ] {
        assert_eq!(
            select(
                src,
                p,
                h,
                hp,
                Targets {
                    display: alias,
                    ..t
                }
            ),
            Err(Refusal::AliasedViews)
        );
    }
    let ldr = view(10, ViewFormat::Rgba8Unorm);
    let ldrp = SourceProof {
        stamp: s,
        view: ldr,
        stage: ProducerStage::OwnedAlreadyEncodedSrgb,
    };
    assert_eq!(
        policy::select(true, s, ldr, Some(ldrp), None, None),
        Ok(Action::Original)
    );
    assert!(
        policy::select(
            true,
            s,
            ldr,
            Some(SourceProof {
                stage: ProducerStage::OwnedPreUiSceneLinearRec709,
                ..ldrp
            }),
            None,
            Some(t)
        )
        .is_err()
    );
}
#[test]
fn stale_attempt_never_retargets_next_submission() {
    let mut gate = Attempt::default();
    assert!(gate.admit(stamp(1, 2)).is_ok());
    assert!(gate.admit(stamp(1, 2)).is_err());
    assert!(gate.admit(stamp(1, 1)).is_err());
    assert!(gate.admit(stamp(2, 3)).is_ok());
    assert!(gate.admit(stamp(1, 4)).is_err());
    assert!(gate.admit(stamp(2, 4)).is_ok());
    let old = Stamp {
        frame: FrameKey {
            device_generation: id(2),
            frame_id: id(1),
        },
        submission: id(5),
    };
    assert!(gate.admit(old).is_ok());
    assert!(gate.admit(stamp(100, 6)).is_err());
}
#[test]
fn exact_source_over_endpoints_and_linear_light_not_encoded_average() {
    for alpha in 0..=255u8 {
        let scene = [10, 200, 25, alpha];
        let hud = [9, 7, 5, 0];
        assert_eq!(blend_reference(scene, hud), scene);
        let opaque = [3, 47, 251, 255];
        assert_eq!(blend_reference(scene, opaque), opaque);
        if alpha > 0 {
            let empty = [255, 100, 42, 0];
            let hud = [11, 222, 128, alpha];
            assert_eq!(blend_reference(empty, hud), hud);
        }
    }
    assert_eq!(
        blend_reference([0, 0, 0, 255], [255, 255, 255, 128]),
        [188, 188, 188, 255]
    );
    assert_eq!(
        blend_reference([255, 0, 0, 128], [0, 255, 0, 128]),
        [156, 213, 0, 192]
    );
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            let got = blend_reference([20, 34, 50, a], [250, 200, 75, b]);
            let expected = (u32::from(b) * 255 + u32::from(a) * (255 - u32::from(b)) + 127) / 255;
            assert_eq!(u32::from(got[3]), expected);
        }
    }
}
#[test]
fn moving_hdr_fixture_is_bounded_straight_alpha_and_hud_independent() {
    let a = SceneParams {
        shift: 0,
        intensity: 0.03125,
    };
    let b = SceneParams {
        shift: 3,
        intensity: 8.,
    };
    let same = a.reference().unwrap();
    let next = b.reference().unwrap();
    assert_eq!(same.len(), 24);
    assert_ne!(same, next);
    assert!(same.iter().any(|p| p[3] == 0.));
    assert!(same.iter().any(|p| p[3] == 0.5));
    assert!(same.iter().any(|p| p[3] == 1.));
    assert!(next.iter().any(|p| p[0] > 4.));
    let hud_a = hud_chart(false);
    let hud_b = hud_chart(true);
    assert_ne!(hud_a, hud_b);
    assert_eq!(hud_a.len(), same.len());
    assert!(hud_a.iter().any(|p| p[3] == 0));
    assert!(hud_a.iter().any(|p| p[3] == 255));
    assert!(hud_a.iter().any(|p| p[3] > 0 && p[3] < 255));
    assert_eq!(a.reference().unwrap(), same);
    assert!(SceneParams { shift: 8, ..a }.wire().is_err());
    assert!(
        SceneParams {
            intensity: f32::NAN,
            ..a
        }
        .wire()
        .is_err()
    );
    assert!(
        SceneParams {
            intensity: 64.1,
            ..a
        }
        .wire()
        .is_err()
    );
}
