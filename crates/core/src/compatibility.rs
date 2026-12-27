//! Policy for the single-player Legacy adapter. Only use observations established by
//! a separately reviewed, permitted adapter. Folder names, network connectivity and
//! user preferences alone are not proof of edition, game mode or render capabilities.

mod review;
pub use review::{
    EvidenceRef, EvidenceRole, EvidenceScope, InputEvidence, InputReview, LdrStage,
    REVIEW_RECORD_VERSION, ReviewDigest, ReviewIssue, ReviewRecordV1,
    check_review_record_structure,
};

/// Four numeric components from trusted file/version metadata, not a path or glob.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GameBuild(pub [u16; 4]);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storefront {
    Steam,
    Epic,
    Rockstar,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edition {
    Legacy,
    /// Recognized only to explain refusal; there is no Enhanced adapter.
    Enhanced,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Session {
    OfflineStory,
    OnlineOrProtected,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    WindowsX64,
    OtherOrUnknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Device {
    D3d11Fl11OrHigher,
    D3d11BelowFl11,
    OtherOrUnknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observations {
    pub edition: Edition,
    pub session: Session,
    pub platform: Platform,
    pub device: Device,
    pub build: Option<GameBuild>,
    pub storefront: Option<Storefront>,
}

/// R03 input classes, not proof that the engine currently exposes a specific resource.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    ColorLdr,
    ColorHdr,
    Depth,
    Normals,
    Materials,
    Motion,
    Camera,
    Environment,
    PreUi,
    TransparentComposition,
    LightingIntegration,
}

pub const INPUTS: [Input; 11] = [
    Input::ColorLdr,
    Input::ColorHdr,
    Input::Depth,
    Input::Normals,
    Input::Materials,
    Input::Motion,
    Input::Camera,
    Input::Environment,
    Input::PreUi,
    Input::TransparentComposition,
    Input::LightingIntegration,
];
const _: () = assert!((Input::LightingIntegration as u32) < u16::BITS);

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct Inputs(u16);

impl Inputs {
    pub const NONE: Self = Self(0);

    pub const fn with(self, input: Input) -> Self {
        Self(self.0 | (1 << input as u8))
    }
    pub const fn contains(self, input: Input) -> bool {
        self.0 & (1 << input as u8) != 0
    }
    pub fn iter(self) -> impl Iterator<Item = Input> {
        INPUTS.into_iter().filter(move |&i| self.contains(i))
    }
}

/// No runtime handles or game access. A catalog match would at most establish a
/// *ceiling*. Effective capabilities must also exist in the current frame; future
/// R03 resource validation must check generation, formats and conventions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputCeiling(Inputs);

impl InputCeiling {
    /// Deliberately drops all previously observed inputs absent in this observation.
    pub const fn current(self, observed_now: Inputs) -> Inputs {
        Inputs(self.0.0 & observed_now.0)
    }
}

/// The first reason that prevents use. These do not imply the remaining fields passed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    OnlineOrProtected,
    EnhancedUnsupported,
    UnknownEdition,
    StoryModeNotConfirmed,
    UnsupportedPlatform,
    D3d11NotConfirmed,
    FeatureLevelTooLow,
    BuildNotIdentified,
    StorefrontNotIdentified,
    NoReviewedAdapter,
}

impl Refusal {
    /// Stable nonlocalized reason key for the manager/diagnostics.
    pub const fn code(self) -> &'static str {
        match self {
            Self::OnlineOrProtected => "online_or_protected",
            Self::EnhancedUnsupported => "enhanced_unsupported",
            Self::UnknownEdition => "unknown_edition",
            Self::StoryModeNotConfirmed => "story_mode_not_confirmed",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::D3d11NotConfirmed => "d3d11_not_confirmed",
            Self::FeatureLevelTooLow => "feature_level_too_low",
            Self::BuildNotIdentified => "build_not_identified",
            Self::StorefrontNotIdentified => "storefront_not_identified",
            Self::NoReviewedAdapter => "no_reviewed_adapter",
        }
    }
}

/// Exact compiled-in reviewed case. Keep the whole record in the key so
/// source version/artifact, permission, environment, mode, current-source
/// review, lifecycle, teardown, input rows and stage cannot be omitted from
/// comparison or replaced by a build/storefront-only shortcut.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ReviewedKey(ReviewRecordV1);

/// Reserved private context for a separately authenticated actual runtime
/// owner. No production constructor exists; syntactic candidate validation
/// alone cannot construct this or adopt a reviewed key.
#[derive(Clone, Copy)]
struct VerifiedRuntimeContext<'a> {
    key: &'a ReviewedKey,
}

struct ReviewedEntry {
    key: ReviewedKey,
    ceiling: Inputs,
}

// A reviewed adapter for a precise game build and storefront is required before
// any entry is added. A physical installation or standalone GPU test is not one.
const REVIEWED: &[ReviewedEntry] = &[];

/// Decide whether a reviewed Legacy adapter can even consider these observations.
/// Today no game build has an approved adapter. This is intentionally not an
/// installer, gameplay/anti-cheat check, or substitute for live frame validation.
///
/// ```
/// use gge_core::compatibility::*;
/// let candidate = Observations { edition: Edition::Legacy, session: Session::OfflineStory,
///     platform: Platform::WindowsX64, device: Device::D3d11Fl11OrHigher,
///     build: Some(GameBuild([9, 8, 7, 6])), storefront: Some(Storefront::Epic) };
/// assert_eq!(assess(candidate).unwrap_err().code(), "no_reviewed_adapter");
/// ```
pub fn assess(env: Observations) -> Result<InputCeiling, Refusal> {
    // Build/storefront and self-described observations cannot substitute
    // for the absent actual verified runtime/source context.
    assess_with(env, REVIEWED, None)
}

fn assess_environment(env: Observations) -> Result<(GameBuild, Storefront), Refusal> {
    if env.session == Session::OnlineOrProtected {
        return Err(Refusal::OnlineOrProtected);
    }
    match env.edition {
        Edition::Enhanced => return Err(Refusal::EnhancedUnsupported),
        Edition::Unknown => return Err(Refusal::UnknownEdition),
        Edition::Legacy => {}
    }
    if env.session != Session::OfflineStory {
        return Err(Refusal::StoryModeNotConfirmed);
    }
    if env.platform != Platform::WindowsX64 {
        return Err(Refusal::UnsupportedPlatform);
    }
    match env.device {
        Device::D3d11BelowFl11 => return Err(Refusal::FeatureLevelTooLow),
        Device::OtherOrUnknown => return Err(Refusal::D3d11NotConfirmed),
        Device::D3d11Fl11OrHigher => {}
    }
    let build = env.build.ok_or(Refusal::BuildNotIdentified)?;
    let storefront = env.storefront.ok_or(Refusal::StorefrontNotIdentified)?;
    Ok((build, storefront))
}

fn assess_with(
    env: Observations,
    catalog: &[ReviewedEntry],
    verified: Option<VerifiedRuntimeContext<'_>>,
) -> Result<InputCeiling, Refusal> {
    // Preserve all existing environment refusal precedence and reason keys.
    assess_environment(env)?;
    let verified = verified.ok_or(Refusal::NoReviewedAdapter)?;
    catalog
        .iter()
        .find(|entry| {
            let record = &entry.key.0;
            &entry.key == verified.key
                && record.observations == env
                && check_review_record_structure(record).is_ok()
                && entry.ceiling == record.proposed_inputs()
        })
        .map(|entry| InputCeiling(entry.ceiling))
        .ok_or(Refusal::NoReviewedAdapter)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: Observations = Observations {
        edition: Edition::Legacy,
        session: Session::OfflineStory,
        platform: Platform::WindowsX64,
        device: Device::D3d11Fl11OrHigher,
        build: Some(GameBuild([9, 8, 7, 6])),
        storefront: Some(Storefront::Epic),
    };
    // Entirely synthetic private policy fixture, NOT actual Legacy
    // evidence, an approved source or an externally usable entry.
    const fn digest(n: u8) -> ReviewDigest {
        match ReviewDigest::new([n; 32]) {
            Some(value) => value,
            None => panic!("fixture digest must be nonzero"),
        }
    }
    const fn evidence(scope: EvidenceScope, n: u8) -> EvidenceRef {
        EvidenceRef {
            scope,
            digest: digest(n),
        }
    }
    const ACTUAL: EvidenceScope = EvidenceScope::ActualLegacyStory;
    const DOC: EvidenceScope = EvidenceScope::DocumentaryReview;
    const fn proposed(contract: u8, witness: u8) -> InputEvidence {
        InputEvidence::Proposed {
            source_contract: digest(contract),
            native_witness: evidence(ACTUAL, witness),
        }
    }
    const fn fixture_rows() -> [InputReview; INPUTS.len()] {
        let mut rows = [InputReview {
            input: Input::ColorLdr,
            evidence: InputEvidence::Unavailable,
        }; INPUTS.len()];
        let mut i = 0;
        while i < INPUTS.len() {
            let input = INPUTS[i];
            rows[i] = InputReview {
                input,
                evidence: match input {
                    Input::ColorLdr => proposed(9, 10),
                    Input::Depth => proposed(11, 12),
                    _ => InputEvidence::Unavailable,
                },
            };
            i += 1;
        }
        rows
    }
    const RECORD: ReviewRecordV1 = ReviewRecordV1 {
        schema_version: REVIEW_RECORD_VERSION,
        observations: BASE,
        adapter_source_contract: Some(evidence(DOC, 1)),
        artifact_digest: Some(digest(2)),
        permission_scope: Some(evidence(DOC, 3)),
        environment: Some(evidence(ACTUAL, 4)),
        story_mode: Some(evidence(ACTUAL, 5)),
        current_frame: Some(evidence(ACTUAL, 6)),
        lifecycle: Some(evidence(ACTUAL, 7)),
        teardown: Some(evidence(ACTUAL, 8)),
        ldr_stage: Some(LdrStage::PostUiFinalEncodedSrgb),
        inputs: fixture_rows(),
    };
    const FIXTURE_KEY: ReviewedKey = ReviewedKey(RECORD);
    const FIXTURE_CONTEXT: VerifiedRuntimeContext<'static> =
        VerifiedRuntimeContext { key: &FIXTURE_KEY };
    const FIXTURE: &[ReviewedEntry] = &[ReviewedEntry {
        key: FIXTURE_KEY,
        ceiling: Inputs::NONE.with(Input::ColorLdr).with(Input::Depth),
    }];

    #[test]
    fn exact_build_on_disk_does_not_authorize_real_game() {
        for storefront in [Storefront::Steam, Storefront::Epic, Storefront::Rockstar] {
            assert_eq!(
                assess(Observations {
                    storefront: Some(storefront),
                    ..BASE
                }),
                Err(Refusal::NoReviewedAdapter)
            );
        }
        assert_eq!(
            assess_with(BASE, FIXTURE, None),
            Err(Refusal::NoReviewedAdapter)
        );
    }
    #[test]
    fn unsupported_modes_and_environments_refuse_even_with_a_matching_test_catalog() {
        for (env, why) in [
            (
                Observations {
                    session: Session::OnlineOrProtected,
                    ..BASE
                },
                Refusal::OnlineOrProtected,
            ),
            (
                Observations {
                    edition: Edition::Enhanced,
                    ..BASE
                },
                Refusal::EnhancedUnsupported,
            ),
            (
                Observations {
                    edition: Edition::Unknown,
                    ..BASE
                },
                Refusal::UnknownEdition,
            ),
            (
                Observations {
                    session: Session::Unknown,
                    ..BASE
                },
                Refusal::StoryModeNotConfirmed,
            ),
            (
                Observations {
                    platform: Platform::OtherOrUnknown,
                    ..BASE
                },
                Refusal::UnsupportedPlatform,
            ),
            (
                Observations {
                    device: Device::D3d11BelowFl11,
                    ..BASE
                },
                Refusal::FeatureLevelTooLow,
            ),
            (
                Observations {
                    device: Device::OtherOrUnknown,
                    ..BASE
                },
                Refusal::D3d11NotConfirmed,
            ),
            (
                Observations {
                    build: None,
                    ..BASE
                },
                Refusal::BuildNotIdentified,
            ),
            (
                Observations {
                    storefront: None,
                    ..BASE
                },
                Refusal::StorefrontNotIdentified,
            ),
        ] {
            assert_eq!(assess_with(env, FIXTURE, Some(FIXTURE_CONTEXT)), Err(why));
        }
    }
    #[test]
    fn catalog_is_exact_and_never_acts_as_live_frame_evidence() {
        for env in [
            Observations {
                storefront: Some(Storefront::Steam),
                ..BASE
            },
            Observations {
                build: Some(GameBuild([9, 8, 7, 7])),
                ..BASE
            },
        ] {
            assert_eq!(
                assess_with(env, FIXTURE, Some(FIXTURE_CONTEXT)),
                Err(Refusal::NoReviewedAdapter)
            );
        }
        assert_eq!(check_review_record_structure(&RECORD), Ok(()));
        // A structurally complete but different exact source/permission/
        // environment or lifecycle review cannot match the private key.
        for record in [
            ReviewRecordV1 {
                adapter_source_contract: Some(evidence(DOC, 21)),
                ..RECORD
            },
            ReviewRecordV1 {
                artifact_digest: Some(digest(22)),
                ..RECORD
            },
            ReviewRecordV1 {
                permission_scope: Some(evidence(DOC, 23)),
                ..RECORD
            },
            ReviewRecordV1 {
                environment: Some(evidence(ACTUAL, 24)),
                ..RECORD
            },
            ReviewRecordV1 {
                story_mode: Some(evidence(ACTUAL, 25)),
                ..RECORD
            },
            ReviewRecordV1 {
                current_frame: Some(evidence(ACTUAL, 26)),
                ..RECORD
            },
            ReviewRecordV1 {
                lifecycle: Some(evidence(ACTUAL, 27)),
                ..RECORD
            },
            ReviewRecordV1 {
                teardown: Some(evidence(ACTUAL, 28)),
                ..RECORD
            },
        ] {
            assert_eq!(check_review_record_structure(&record), Ok(()));
            let other = ReviewedKey(record);
            assert_eq!(
                assess_with(BASE, FIXTURE, Some(VerifiedRuntimeContext { key: &other })),
                Err(Refusal::NoReviewedAdapter)
            );
        }
        assert_eq!(
            check_review_record_structure(&ReviewRecordV1 {
                permission_scope: None,
                ..RECORD
            }),
            Err(ReviewIssue::Missing(EvidenceRole::PermissionScope))
        );
        assert_eq!(
            check_review_record_structure(&ReviewRecordV1 {
                current_frame: Some(evidence(EvidenceScope::OwnedSyntheticWarp, 6)),
                ..RECORD
            }),
            Err(ReviewIssue::WrongScope(EvidenceRole::CurrentFrame))
        );
        let mut lab = RECORD;
        lab.inputs[Input::Depth as usize].evidence = InputEvidence::Proposed {
            source_contract: digest(11),
            native_witness: evidence(EvidenceScope::OwnedSyntheticHardware, 12),
        };
        assert_eq!(
            check_review_record_structure(&lab),
            Err(ReviewIssue::WrongScope(EvidenceRole::Input(Input::Depth)))
        );
        // A pre-UI stage requires its own separate actual Legacy HUD proof.
        let mut pre_ui = ReviewRecordV1 {
            ldr_stage: Some(LdrStage::PreUiWorldEncodedSrgb),
            ..RECORD
        };
        assert_eq!(
            check_review_record_structure(&pre_ui),
            Err(ReviewIssue::PreUiProofRequired)
        );
        pre_ui.inputs[Input::PreUi as usize].evidence = proposed(13, 10);
        assert_eq!(
            check_review_record_structure(&pre_ui),
            Err(ReviewIssue::HudProofNotDistinct)
        );
        pre_ui.inputs[Input::PreUi as usize].evidence = proposed(13, 14);
        assert_eq!(check_review_record_structure(&pre_ui), Ok(()));
        pre_ui.ldr_stage = Some(LdrStage::PostUiFinalEncodedSrgb);
        assert_eq!(
            check_review_record_structure(&pre_ui),
            Err(ReviewIssue::PostUiCannotClaimPreUi)
        );
        let inconsistent = [ReviewedEntry {
            key: FIXTURE_KEY,
            ceiling: Inputs::NONE
                .with(Input::ColorLdr)
                .with(Input::Depth)
                .with(Input::PreUi),
        }];
        assert_eq!(
            assess_with(BASE, &inconsistent, Some(FIXTURE_CONTEXT)),
            Err(Refusal::NoReviewedAdapter)
        );
        let ceiling = assess_with(BASE, FIXTURE, Some(FIXTURE_CONTEXT)).unwrap();
        let now = Inputs::NONE.with(Input::Depth).with(Input::Motion);
        assert_eq!(ceiling.current(now), Inputs::NONE.with(Input::Depth));
        assert_eq!(ceiling.current(Inputs::NONE), Inputs::NONE);
    }
    #[test]
    fn typed_sets_have_distinct_bits_and_stable_order() {
        assert_eq!(ReviewDigest::new([0; 32]), None);
        let mut wrong_order = RECORD;
        wrong_order.inputs.swap(0, 1);
        assert_eq!(
            check_review_record_structure(&wrong_order),
            Err(ReviewIssue::InputOrder {
                index: 0,
                expected: Input::ColorLdr,
                observed: Input::ColorHdr,
            })
        );
        let all = INPUTS.into_iter().fold(Inputs::NONE, Inputs::with);
        assert_eq!(all.iter().collect::<Vec<_>>(), INPUTS);
        for one in INPUTS {
            assert_eq!(
                Inputs::NONE.with(one).with(one).iter().collect::<Vec<_>>(),
                [one]
            );
        }
    }
}
