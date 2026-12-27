//! Offline preset codec for GTA V Legacy. A preset describes intent, not runtime state.
//! The codec never opens files, executes a preset, connects to a runtime, or applies it.
//! The separate storage module operates only inside the caller-owned application-data parent.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::fmt;

mod builtin;
mod effects;
pub use builtin::BuiltinProfile;
pub use effects::{
    AoIntent, CloudIntent, DayPhase, EffectId, EffectQuality, Effects, PostIntent, QualityIntent,
    ToggleIntent, ToneMapping, WeatherIntent, WeatherKind,
};
pub mod capability;
pub mod catalog;
pub mod frametime;
pub mod owned_intent;
pub mod parameter_edit;
pub mod quality_profiles;

pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024;
pub const MAX_NAME_BYTES: usize = 96;
pub const LEGACY_SCHEMA_VERSION: u32 = 1;
pub const SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    Natural,
    Cinematic,
    Performance,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityTier {
    Performance,
    Balanced,
    Quality,
    Ultra,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetMode {
    Adaptive,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Quality {
    #[serde(deserialize_with = "enum_string")]
    tier: QualityTier,
    #[serde(deserialize_with = "enum_string")]
    mode: BudgetMode,
    target_extra_gpu_ms: f64,
    max_vram_mib: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DocumentV1 {
    schema_version: u32,
    preset_name: String,
    #[serde(deserialize_with = "enum_string")]
    look: Look,
    master_enabled: bool,
    #[serde(deserialize_with = "map_only")]
    quality: Quality,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DocumentV2 {
    schema_version: u32,
    preset_name: String,
    #[serde(deserialize_with = "enum_string")]
    look: Look,
    master_enabled: bool,
    #[serde(deserialize_with = "map_only")]
    quality: Quality,
    #[serde(deserialize_with = "map_only")]
    effects: Effects,
}

#[derive(Clone, PartialEq)]
enum Document {
    V1(DocumentV1),
    V2(DocumentV2),
}

// Do not accept the externally tagged object form (e.g. {"balanced": null}).
fn enum_string<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = String::deserialize(d)?;
    T::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&value))
}

// Serde structs also accept positional arrays by default. The preset's schema does not.
fn map_only<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct MapOnly<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for MapOnly<T> {
        type Value = T;
        fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("a settings object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(MapOnly(std::marker::PhantomData))
}

#[derive(Deserialize)]
struct Header {
    schema_version: u32,
}

/// Validated local editing intent. No public deserialization or mutable unvalidated fields.
#[derive(Clone, PartialEq)]
pub struct Preset(Document);

/// Public errors contain no pasted JSON, filesystem path or user-provided field name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    TooLarge,
    InvalidDocument,
    UnsupportedVersion,
    InvalidName,
    InvalidBudget,
    InvalidMemoryLimit,
    InvalidEffectParameter,
    BundledProfile,
    Encode,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::TooLarge => "preset exceeds the input limit",
            Self::InvalidDocument => "invalid preset document",
            Self::UnsupportedVersion => "unsupported preset schema version",
            Self::InvalidName => "invalid preset display name",
            Self::InvalidBudget => "GPU budget is outside the supported range",
            Self::InvalidMemoryLimit => "VRAM limit must be positive",
            Self::InvalidEffectParameter => "effect parameter outside the supported range",
            Self::BundledProfile => "bundled preset could not be verified",
            Self::Encode => "could not encode preset",
        })
    }
}
impl std::error::Error for Error {}

// A display label, never a filename or identifier. Deliberately allow international letters.
fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_NAME_BYTES && s.trim() == s && s != "." && s != ".."
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*' |
                '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

fn validate_common(name: &str, quality: &Quality) -> Result<(), Error> {
    if !valid_name(name) {
        return Err(Error::InvalidName);
    }
    // Codec envelope only, never a measured frame-time or an automatic budget.
    let target = quality.target_extra_gpu_ms;
    if !target.is_finite() || target <= 0.0 || target > 1_000.0 {
        return Err(Error::InvalidBudget);
    }
    if quality.max_vram_mib == 0 {
        return Err(Error::InvalidMemoryLimit);
    }
    Ok(())
}

impl Preset {
    /// Reject excessive bytes before decoding any JSON. Loading old data never migrates it.
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::TooLarge);
        }
        if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
            return Err(Error::InvalidDocument);
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
        match header.schema_version {
            LEGACY_SCHEMA_VERSION => {
                let doc: DocumentV1 =
                    serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
                validate_common(&doc.preset_name, &doc.quality)?;
                Ok(Self(Document::V1(doc)))
            }
            SCHEMA_VERSION => {
                let doc: DocumentV2 =
                    serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
                validate_common(&doc.preset_name, &doc.quality)?;
                doc.effects.validate()?;
                Ok(Self(Document::V2(doc)))
            }
            _ => Err(Error::UnsupportedVersion),
        }
    }
    /// Compact deterministic encoding of the actual loaded version, not a signing format.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        let bytes = match &self.0 {
            Document::V1(v) => serde_json::to_vec(v),
            Document::V2(v) => serde_json::to_vec(v),
        }
        .map_err(|_| Error::Encode)?;
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(bytes)
    }
    pub fn schema_version(&self) -> u32 {
        match &self.0 {
            Document::V1(_) => LEGACY_SCHEMA_VERSION,
            Document::V2(_) => SCHEMA_VERSION,
        }
    }
    /// Explicit pure N−1→N migration, preserving all old typed fields. Persist as a new copy.
    /// All newly introduced effect requests are disabled, regardless of the old master flag.
    pub fn migrate_v2(&self) -> Self {
        match &self.0 {
            Document::V1(v) => Self(Document::V2(DocumentV2 {
                schema_version: SCHEMA_VERSION,
                preset_name: v.preset_name.clone(),
                look: v.look,
                master_enabled: v.master_enabled,
                quality: v.quality.clone(),
                effects: Effects::disabled(),
            })),
            Document::V2(_) => self.clone(),
        }
    }
    pub fn with_name(&self, name: &str) -> Result<Self, Error> {
        if !valid_name(name) {
            return Err(Error::InvalidName);
        }
        let mut copy = self.clone();
        match &mut copy.0 {
            Document::V1(v) => v.preset_name = name.to_owned(),
            Document::V2(v) => v.preset_name = name.to_owned(),
        }
        Ok(copy)
    }
    pub fn builtin(profile: BuiltinProfile) -> Result<Self, Error> {
        builtin::load(profile)
    }
    pub fn effects(&self) -> Option<&Effects> {
        match &self.0 {
            Document::V1(_) => None,
            Document::V2(v) => Some(&v.effects),
        }
    }
    /// Raw request independent of the master switch and runtime availability.
    pub fn effect_intent(&self, effect: EffectId) -> bool {
        self.effects().is_some_and(|e| e.requested(effect))
    }
    /// Copy one effect's settings from the baseline without affecting other requested fields.
    /// A v1 target has no effects; migrate it explicitly first. A v1 baseline contributes
    /// only the safe defaults for its absent effects, without modifying that baseline.
    pub fn reset_effect(&self, effect: EffectId, original: &Preset) -> Result<Self, Error> {
        let Document::V2(mut current) = self.0.clone() else {
            return Err(Error::UnsupportedVersion);
        };
        let baseline = original.migrate_v2();
        if let Document::V2(baseline) = &baseline.0 {
            current.effects.reset_from(effect, &baseline.effects);
        }
        Ok(Self(Document::V2(current)))
    }
    pub fn name(&self) -> &str {
        match &self.0 {
            Document::V1(v) => &v.preset_name,
            Document::V2(v) => &v.preset_name,
        }
    }
    pub fn look(&self) -> Look {
        match &self.0 {
            Document::V1(v) => v.look,
            Document::V2(v) => v.look,
        }
    }
    pub fn master_requested(&self) -> bool {
        match &self.0 {
            Document::V1(v) => v.master_enabled,
            Document::V2(v) => v.master_enabled,
        }
    }
    fn quality(&self) -> &Quality {
        match &self.0 {
            Document::V1(v) => &v.quality,
            Document::V2(v) => &v.quality,
        }
    }
    pub fn tier(&self) -> QualityTier {
        self.quality().tier
    }
    pub fn budget_mode(&self) -> BudgetMode {
        self.quality().mode
    }
    pub fn target_extra_gpu_ms(&self) -> f64 {
        self.quality().target_extra_gpu_ms
    }
    pub fn max_vram_mib(&self) -> u32 {
        self.quality().max_vram_mib
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub mod storage;
