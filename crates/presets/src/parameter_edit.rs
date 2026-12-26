//! Typed editing of existing v2 intent only. Neither compatibility nor application is inferred.
use super::{
    BudgetMode, DayPhase, Document, EffectId, EffectQuality, Error, Look, Preset, QualityTier,
    ToneMapping, WeatherKind, validate_common,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setting {
    Master,
    Tier,
    Look,
    BudgetMode,
    TargetExtraGpuMs,
    MaxVramMib,
    Enabled(EffectId),
    ToneMapping,
    AoIntensity,
    SsgiQuality,
    ReflectionQuality,
    CloudCoverage,
    DayPhase,
    Weather,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Tier(QualityTier),
    Look(Look),
    BudgetMode(BudgetMode),
    GpuMs(f64),
    VramMib(u32),
    ToneMapping(ToneMapping),
    Fraction(f64),
    Quality(EffectQuality),
    DayPhase(DayPhase),
    Weather(WeatherKind),
}

impl Setting {
    /// Bounded ASCII numeric input for the existing two budget fields. A
    /// decimal point or exponent is allowed for GPU milliseconds; VRAM is
    /// integral MiB. The same document validator still checks every edit.
    pub fn parse_numeric_text(self, text: &str) -> Option<Value> {
        if text.is_empty() || text.len() > 64 {
            return None;
        }
        match self {
            Self::TargetExtraGpuMs
                if text.bytes().all(|b| {
                    b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')
                }) =>
            {
                let v: f64 = text.parse().ok()?;
                (v.is_finite() && v > 0.0 && v <= 1_000.0).then_some(Value::GpuMs(v))
            }
            Self::MaxVramMib if text.len() <= 10 && text.bytes().all(|b| b.is_ascii_digit()) => {
                let v: u32 = text.parse().ok()?;
                (v > 0).then_some(Value::VramMib(v))
            }
            _ => None,
        }
    }

    pub const fn parameters(effect: EffectId) -> &'static [Self] {
        match effect {
            EffectId::G01 => &[Self::ToneMapping],
            EffectId::G02 => &[Self::AoIntensity],
            EffectId::G03 => &[Self::SsgiQuality],
            EffectId::G05 => &[Self::ReflectionQuality],
            EffectId::G08 => &[Self::CloudCoverage],
            EffectId::G11 => &[Self::DayPhase, Self::Weather],
            _ => &[],
        }
    }
}

impl Preset {
    /// Read one v2 field. An old document is not migrated by reading or editing.
    pub fn setting(&self, setting: Setting) -> Option<Value> {
        let Document::V2(doc) = &self.0 else {
            return None;
        };
        let e = &doc.effects;
        Some(match setting {
            Setting::Master => Value::Bool(doc.master_enabled),
            Setting::Tier => Value::Tier(doc.quality.tier),
            Setting::Look => Value::Look(doc.look),
            Setting::BudgetMode => Value::BudgetMode(doc.quality.mode),
            Setting::TargetExtraGpuMs => Value::GpuMs(doc.quality.target_extra_gpu_ms),
            Setting::MaxVramMib => Value::VramMib(doc.quality.max_vram_mib),
            Setting::Enabled(effect) => Value::Bool(e.requested(effect)),
            Setting::ToneMapping => Value::ToneMapping(e.post.tone_mapping),
            Setting::AoIntensity => Value::Fraction(e.ao.intensity),
            Setting::SsgiQuality => Value::Quality(e.ssgi.quality),
            Setting::ReflectionQuality => Value::Quality(e.reflections.quality),
            Setting::CloudCoverage => Value::Fraction(e.clouds.coverage),
            Setting::DayPhase => Value::DayPhase(e.weather.phase),
            Setting::Weather => Value::Weather(e.weather.weather),
        })
    }

    /// Return a new validated v2 document with exactly one requested field changed.
    /// No implicit master/effect changes, preset tier reset, or schema migration.
    pub fn with_setting(&self, setting: Setting, value: Value) -> Result<Self, Error> {
        let Document::V2(mut doc) = self.0.clone() else {
            return Err(Error::UnsupportedVersion);
        };
        let e = &mut doc.effects;
        match (setting, value) {
            (Setting::Master, Value::Bool(v)) => doc.master_enabled = v,
            (Setting::Tier, Value::Tier(v)) => doc.quality.tier = v,
            (Setting::Look, Value::Look(v)) => doc.look = v,
            (Setting::BudgetMode, Value::BudgetMode(v)) => doc.quality.mode = v,
            (Setting::TargetExtraGpuMs, Value::GpuMs(v)) => doc.quality.target_extra_gpu_ms = v,
            (Setting::MaxVramMib, Value::VramMib(v)) => doc.quality.max_vram_mib = v,
            (Setting::Enabled(effect), Value::Bool(v)) => match effect {
                EffectId::G01 => e.post.enabled = v,
                EffectId::G02 => e.ao.enabled = v,
                EffectId::G03 => e.ssgi.enabled = v,
                EffectId::G04 => e.skylight.enabled = v,
                EffectId::G05 => e.reflections.enabled = v,
                EffectId::G06 => e.contact_shadows.enabled = v,
                EffectId::G07 => e.fog.enabled = v,
                EffectId::G08 => e.clouds.enabled = v,
                EffectId::G09 => e.water_wetness.enabled = v,
                EffectId::G10 => e.materials.enabled = v,
                EffectId::G11 => e.weather.enabled = v,
            },
            (Setting::ToneMapping, Value::ToneMapping(v)) => e.post.tone_mapping = v,
            (Setting::AoIntensity, Value::Fraction(v)) => e.ao.intensity = v,
            (Setting::SsgiQuality, Value::Quality(v)) => e.ssgi.quality = v,
            (Setting::ReflectionQuality, Value::Quality(v)) => e.reflections.quality = v,
            (Setting::CloudCoverage, Value::Fraction(v)) => e.clouds.coverage = v,
            (Setting::DayPhase, Value::DayPhase(v)) => e.weather.phase = v,
            (Setting::Weather, Value::Weather(v)) => e.weather.weather = v,
            _ => return Err(Error::InvalidEffectParameter),
        }
        validate_common(&doc.preset_name, &doc.quality)?;
        doc.effects.validate()?;
        Ok(Self(Document::V2(doc)))
    }

    /// A valid explicit baseline contributes only this field. V1 baseline
    /// contributes the same disabled effect defaults as reset_effect.
    pub fn reset_setting(&self, setting: Setting, original: &Self) -> Result<Self, Error> {
        let baseline = original.migrate_v2();
        self.with_setting(
            setting,
            baseline.setting(setting).ok_or(Error::UnsupportedVersion)?,
        )
    }
}
