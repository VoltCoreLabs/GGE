//! Explicit, bounded local effect intent. Names map to G01–G11, not runtime capability IDs.
use super::{Error, enum_string, map_only};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EffectId {
    G01,
    G02,
    G03,
    G04,
    G05,
    G06,
    G07,
    G08,
    G09,
    G10,
    G11,
}
impl EffectId {
    pub const ALL: [Self; 11] = [
        Self::G01,
        Self::G02,
        Self::G03,
        Self::G04,
        Self::G05,
        Self::G06,
        Self::G07,
        Self::G08,
        Self::G09,
        Self::G10,
        Self::G11,
    ];
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::G01 => "G01",
            Self::G02 => "G02",
            Self::G03 => "G03",
            Self::G04 => "G04",
            Self::G05 => "G05",
            Self::G06 => "G06",
            Self::G07 => "G07",
            Self::G08 => "G08",
            Self::G09 => "G09",
            Self::G10 => "G10",
            Self::G11 => "G11",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToneMapping {
    Auto,
    Neutral,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectQuality {
    Low,
    Medium,
    High,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DayPhase {
    Dawn,
    Morning,
    Day,
    Sunset,
    Evening,
    Night,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeatherKind {
    Clear,
    Overcast,
    Rain,
    Storm,
    Fog,
    Snow,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToggleIntent {
    pub enabled: bool,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PostIntent {
    pub enabled: bool,
    #[serde(deserialize_with = "enum_string")]
    pub tone_mapping: ToneMapping,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AoIntent {
    pub enabled: bool,
    pub intensity: f64,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QualityIntent {
    pub enabled: bool,
    #[serde(deserialize_with = "enum_string")]
    pub quality: EffectQuality,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloudIntent {
    pub enabled: bool,
    pub coverage: f64,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WeatherIntent {
    pub enabled: bool,
    #[serde(deserialize_with = "enum_string")]
    pub phase: DayPhase,
    #[serde(deserialize_with = "enum_string")]
    pub weather: WeatherKind,
}

/// The fields are data only. Callers can inspect a validated Preset's borrowed effects,
/// but cannot mutate that Preset or deserialize arbitrary effect fields into it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    #[serde(deserialize_with = "map_only")]
    pub post: PostIntent,
    #[serde(deserialize_with = "map_only")]
    pub ao: AoIntent,
    #[serde(deserialize_with = "map_only")]
    pub ssgi: QualityIntent,
    #[serde(deserialize_with = "map_only")]
    pub skylight: ToggleIntent,
    #[serde(deserialize_with = "map_only")]
    pub reflections: QualityIntent,
    #[serde(deserialize_with = "map_only")]
    pub contact_shadows: ToggleIntent,
    #[serde(deserialize_with = "map_only")]
    pub fog: ToggleIntent,
    #[serde(deserialize_with = "map_only")]
    pub clouds: CloudIntent,
    #[serde(deserialize_with = "map_only")]
    pub water_wetness: ToggleIntent,
    #[serde(deserialize_with = "map_only")]
    pub materials: ToggleIntent,
    #[serde(deserialize_with = "map_only")]
    pub weather: WeatherIntent,
}
impl Effects {
    pub(crate) fn disabled() -> Self {
        Self {
            post: PostIntent {
                enabled: false,
                tone_mapping: ToneMapping::Auto,
            },
            ao: AoIntent {
                enabled: false,
                intensity: 0.0,
            },
            ssgi: QualityIntent {
                enabled: false,
                quality: EffectQuality::Low,
            },
            skylight: ToggleIntent { enabled: false },
            reflections: QualityIntent {
                enabled: false,
                quality: EffectQuality::Low,
            },
            contact_shadows: ToggleIntent { enabled: false },
            fog: ToggleIntent { enabled: false },
            clouds: CloudIntent {
                enabled: false,
                coverage: 0.0,
            },
            water_wetness: ToggleIntent { enabled: false },
            materials: ToggleIntent { enabled: false },
            weather: WeatherIntent {
                enabled: false,
                phase: DayPhase::Day,
                weather: WeatherKind::Clear,
            },
        }
    }
    pub(crate) fn validate(&self) -> Result<(), Error> {
        for n in [self.ao.intensity, self.clouds.coverage] {
            if !n.is_finite() || !(0.0..=1.0).contains(&n) {
                return Err(Error::InvalidEffectParameter);
            }
        }
        Ok(())
    }
    pub fn requested(&self, effect: EffectId) -> bool {
        match effect {
            EffectId::G01 => self.post.enabled,
            EffectId::G02 => self.ao.enabled,
            EffectId::G03 => self.ssgi.enabled,
            EffectId::G04 => self.skylight.enabled,
            EffectId::G05 => self.reflections.enabled,
            EffectId::G06 => self.contact_shadows.enabled,
            EffectId::G07 => self.fog.enabled,
            EffectId::G08 => self.clouds.enabled,
            EffectId::G09 => self.water_wetness.enabled,
            EffectId::G10 => self.materials.enabled,
            EffectId::G11 => self.weather.enabled,
        }
    }
    pub(crate) fn reset_from(&mut self, effect: EffectId, original: &Self) {
        match effect {
            EffectId::G01 => self.post = original.post.clone(),
            EffectId::G02 => self.ao = original.ao.clone(),
            EffectId::G03 => self.ssgi = original.ssgi.clone(),
            EffectId::G04 => self.skylight = original.skylight.clone(),
            EffectId::G05 => self.reflections = original.reflections.clone(),
            EffectId::G06 => self.contact_shadows = original.contact_shadows.clone(),
            EffectId::G07 => self.fog = original.fog.clone(),
            EffectId::G08 => self.clouds = original.clouds.clone(),
            EffectId::G09 => self.water_wetness = original.water_wetness.clone(),
            EffectId::G10 => self.materials = original.materials.clone(),
            EffectId::G11 => self.weather = original.weather.clone(),
        }
    }
}
