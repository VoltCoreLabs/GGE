use gge_shader_pack::{Layout, offline_manifest, preview::*, verify_preview_sdr_slices};
use serde_json::{Value, json};
use std::{num::NonZeroU64, path::Path};
const MAN: &[u8] = include_bytes!("../../../shaders/post/preview-sdr-sm5/manifest.json");
const PS: &[u8] = include_bytes!("../../../shaders/post/preview-sdr-sm5/preview_sdr_ps.dxbc");
fn id(i: u64) -> NonZeroU64 {
    NonZeroU64::new(i).unwrap()
}
fn test_views() -> (FrameKey, View, Evidence, View) {
    let frame = FrameKey {
        device_generation: id(4),
        frame_id: id(7),
    };
    let src = View {
        resource: id(5),
        format: ViewFormat::Rgba32Float,
        extent: [8, 3],
        samples: 1,
        mip_level: 0,
        array_slice: 0,
    };
    let ev = Evidence {
        frame,
        proven_view: src,
        stage: ProducerStage::OwnedPreUiSceneLinearRec709,
    };
    (
        frame,
        src,
        ev,
        View {
            resource: id(6),
            format: ViewFormat::Rgba8Unorm,
            ..src
        },
    )
}
#[test]
fn unknown_stale_wrong_frame_wrong_view_or_wrong_generation_never_draw() {
    let (f, s, e, t) = test_views();
    assert_eq!(select(true, f, Some(e), s, t), Ok(Action::DrawNeutralSdr));
    assert_eq!(select(true, f, None, s, t), Err(Refusal::NoEvidence));
    for frame in [
        FrameKey {
            device_generation: id(5),
            ..f
        },
        FrameKey {
            frame_id: id(1),
            ..f
        },
    ] {
        assert_eq!(select(true, frame, Some(e), s, t), Err(Refusal::StaleFrame));
    }
    assert_eq!(
        select(
            true,
            f,
            Some(Evidence {
                stage: ProducerStage::PostUiOrUnknown,
                ..e
            }),
            s,
            t
        ),
        Err(Refusal::UnknownOrPostUi)
    );
    assert_eq!(
        select(
            true,
            f,
            Some(e),
            View {
                resource: id(8),
                ..s
            },
            t
        ),
        Err(Refusal::WrongResource)
    );
    assert_eq!(
        select(true, f, Some(e), View { mip_level: 1, ..s }, t),
        Err(Refusal::WrongView)
    );
    for bad in [
        View {
            format: ViewFormat::Rgba8Srgb,
            ..s
        },
        View { samples: 4, ..s },
        View {
            array_slice: 1,
            ..s
        },
        View { mip_level: 1, ..s },
        View {
            extent: [0, 1],
            ..s
        },
    ] {
        assert_eq!(
            select(
                true,
                f,
                Some(Evidence {
                    proven_view: bad,
                    ..e
                }),
                bad,
                t
            ),
            Err(Refusal::UnsupportedSource)
        );
    }
    assert_eq!(
        select(
            true,
            f,
            Some(e),
            s,
            View {
                resource: s.resource,
                ..t
            }
        ),
        Err(Refusal::SameResource)
    );
    for bad in [
        View {
            format: ViewFormat::Rgba8Srgb,
            ..t
        },
        View {
            format: ViewFormat::Other,
            ..t
        },
        View { samples: 4, ..t },
        View {
            array_slice: 1,
            ..t
        },
        View { mip_level: 1, ..t },
        View {
            extent: [3, 8],
            ..t
        },
    ] {
        assert_eq!(
            select(true, f, Some(e), s, bad),
            Err(Refusal::UnsupportedTarget)
        );
    }
}
#[test]
fn pass_through_even_without_a_preview_destination_but_not_by_format_guess() {
    let (f, s, e, t) = test_views();
    assert_eq!(select(false, f, None, s, s), Ok(Action::MasterOffOriginal));
    let already = View {
        format: ViewFormat::Rgba8Unorm,
        ..s
    };
    let evidence = Evidence {
        proven_view: already,
        stage: ProducerStage::OwnedAlreadyEncodedSrgb,
        ..e
    };
    assert_eq!(
        select(true, f, Some(evidence), already, already),
        Ok(Action::AlreadyEncodedOriginal)
    );
    assert_eq!(
        select(
            true,
            f,
            Some(Evidence {
                proven_view: already,
                ..e
            }),
            already,
            t
        ),
        Err(Refusal::UnsupportedSource)
    );
    assert_eq!(
        select(
            true,
            f,
            Some(Evidence {
                stage: ProducerStage::OwnedAlreadyEncodedSrgb,
                ..e
            }),
            s,
            t
        ),
        Err(Refusal::UnsupportedSource)
    );
}
#[test]
fn checked_manifest_binds_real_linear_only_domains_white_and_dependencies() {
    let checked = verify_preview_sdr_slices(MAN, PS).unwrap();
    assert!(std::ptr::eq(checked, PS));
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/post/preview-sdr-sm5");
    assert_eq!(offline_manifest(&base, Layout::PreviewSdr).unwrap(), MAN);
    let m: Value = serde_json::from_slice(MAN).unwrap();
    assert_eq!(m["effect"]["color_transform"]["white_point"], 4.);
    let mut twice = m.clone();
    twice["effect"]["outputs"][0]["format"] = json!("R8G8B8A8_UNORM_SRGB");
    let mut wrong_white = m.clone();
    wrong_white["effect"]["color_transform"]["white_point"] = json!(1.0);
    let mut missing = m.clone();
    missing["effect"]["dependencies"] = json!([]);
    for bad in [twice, wrong_white, missing] {
        assert!(verify_preview_sdr_slices(&serde_json::to_vec(&bad).unwrap(), PS).is_err());
    }
}
