//! Policy for the single-player Legacy adapter. Only use observations established by
//! a separately reviewed, permitted adapter. Folder names, network connectivity and
//! user preferences alone are not proof of edition, game mode or render capabilities.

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

struct ReviewedEntry {
    build: GameBuild,
    storefront: Storefront,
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
    assess_with(env, REVIEWED)
}

fn assess_with(env: Observations, catalog: &[ReviewedEntry]) -> Result<InputCeiling, Refusal> {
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
    catalog
        .iter()
        .find(|e| e.build == build && e.storefront == storefront)
        .map(|e| InputCeiling(e.ceiling))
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
    const FIXTURE: &[ReviewedEntry] = &[ReviewedEntry {
        build: GameBuild([9, 8, 7, 6]),
        storefront: Storefront::Epic,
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
            assert_eq!(assess_with(env, FIXTURE), Err(why));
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
            assert_eq!(assess_with(env, FIXTURE), Err(Refusal::NoReviewedAdapter));
        }
        let ceiling = assess_with(BASE, FIXTURE).unwrap();
        let now = Inputs::NONE.with(Input::Depth).with(Input::Motion);
        assert_eq!(ceiling.current(now), Inputs::NONE.with(Input::Depth));
        assert_eq!(ceiling.current(Inputs::NONE), Inputs::NONE);
    }
    #[test]
    fn typed_sets_have_distinct_bits_and_stable_order() {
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
