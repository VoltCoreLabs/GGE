//! Offline preset codec for GTA V Legacy. A preset describes intent, not runtime state.
//! This crate never opens files, connects to a runtime, executes a preset, or applies it.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024;
pub const MAX_NAME_BYTES: usize = 96;
pub const SCHEMA_VERSION: u32 = 1;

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
struct Document {
    schema_version: u32,
    preset_name: String,
    #[serde(deserialize_with = "enum_string")]
    look: Look,
    master_enabled: bool,
    #[serde(deserialize_with = "quality_map")]
    quality: Quality,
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
fn quality_map<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Quality, D::Error> {
    struct MapOnly;
    impl<'de> serde::de::Visitor<'de> for MapOnly {
        type Value = Quality;
        fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            out.write_str("a quality settings object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Quality, A::Error> {
            Quality::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(MapOnly)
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

impl Preset {
    /// Reject excessive bytes before decoding any JSON. Version is checked before decoding
    /// v1-specific settings, so a newer schema is not silently downgraded.
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::TooLarge);
        }
        if bytes.iter().find(|c| !c.is_ascii_whitespace()) != Some(&b'{') {
            return Err(Error::InvalidDocument);
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
        if header.schema_version != SCHEMA_VERSION {
            return Err(Error::UnsupportedVersion);
        }
        let doc: Document = serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
        if !valid_name(&doc.preset_name) {
            return Err(Error::InvalidName);
        }
        // Format envelope in milliseconds, not a measured frame-time or an automatic budget.
        let target = doc.quality.target_extra_gpu_ms;
        if !target.is_finite() || target <= 0.0 || target > 1_000.0 {
            return Err(Error::InvalidBudget);
        }
        if doc.quality.max_vram_mib == 0 {
            return Err(Error::InvalidMemoryLimit);
        }
        Ok(Self(doc))
    }

    /// Compact, deterministic for a validated v1 preset. This is not a signing format.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&self.0).map_err(|_| Error::Encode)
    }

    pub fn name(&self) -> &str {
        &self.0.preset_name
    }
    pub fn look(&self) -> Look {
        self.0.look
    }
    pub fn master_requested(&self) -> bool {
        self.0.master_enabled
    }
    pub fn tier(&self) -> QualityTier {
        self.0.quality.tier
    }
    pub fn budget_mode(&self) -> BudgetMode {
        self.0.quality.mode
    }
    pub fn target_extra_gpu_ms(&self) -> f64 {
        self.0.quality.target_extra_gpu_ms
    }
    pub fn max_vram_mib(&self) -> u32 {
        self.0.quality.max_vram_mib
    }
}

#[cfg(any(windows, target_os = "linux"))]
pub mod storage;
