//! Labels and choices for the actual v2 preset fields, not runtime availability.
use gge_presets::{
    BudgetMode, DayPhase, EffectId, EffectQuality, Look, QualityTier, ToneMapping, WeatherKind,
    parameter_edit::{Setting, Value},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scope {
    Local,
    Runtime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Reason {
    Busy,
    NoSource,
    Builtin,
    Legacy,
    Stale,
    Invalid,
}
impl Reason {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Busy => (
                "Ожидание завершения операции.",
                "Waiting for operation settlement.",
            ),
            Self::NoSource => ("Нет подтверждённого источника.", "No confirmed source."),
            Self::Builtin => (
                "Встроенный профиль: только чтение.",
                "Built-in profile: read only.",
            ),
            Self::Legacy => (
                "Версия 1: нужна явная миграция.",
                "Version 1: explicit migration required.",
            ),
            Self::Stale => (
                "Черновик относится к другому источнику. Загрузите текущий JSON.",
                "Draft belongs to another source. Load current JSON.",
            ),
            Self::Invalid => (
                "Некорректный JSON или версия черновика. Текст сохранён.",
                "Invalid JSON or draft version. Text is preserved.",
            ),
        };
        if en { english } else { ru }
    }
}
pub(crate) struct Field {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
}
pub(crate) fn field(setting: Setting, en: bool) -> Field {
    let (id, ru, english, desc_ru, desc_en) = match setting {
        Setting::Master => (
            "master",
            "Master",
            "Master",
            "Общий запрос эффектов; не подтверждение применения.",
            "Global effect request; not confirmation of application.",
        ),
        Setting::Tier => (
            "tier",
            "Уровень качества",
            "Quality tier",
            "Performance / Balanced / Quality / Ultra; изменяет только запрос уровня, не другие поля.",
            "Performance / Balanced / Quality / Ultra; changes only the requested tier, not other fields.",
        ),
        Setting::Look => (
            "look",
            "Визуальный стиль",
            "Visual look",
            "Natural / Cinematic / Performance — запрос стиля, не уровень качества или замер производительности.",
            "Natural / Cinematic / Performance — requested look, not the quality tier or a measured performance result.",
        ),
        Setting::BudgetMode => (
            "budget-mode",
            "Режим бюджета",
            "Budget mode",
            "Adaptive — запрос адаптивного управления; Manual — запрос ручного бюджета. Автоподстройка и фактическая производительность не подтверждены.",
            "Adaptive requests adaptive control; Manual requests a manual budget. Automatic adjustment and actual performance are not established.",
        ),
        Setting::TargetExtraGpuMs => (
            "gpu-budget",
            "Дополнительный бюджет GPU, мс",
            "Extra GPU budget, ms",
            "Запрошенная цель >0–1000 мс, с десятичной точкой или экспонентой. Не измеренное GPU-время и не обещание FPS.",
            "Requested target >0 through 1000 ms, with a decimal point or exponent. Not measured GPU time or a promised FPS.",
        ),
        Setting::MaxVramMib => (
            "vram-budget",
            "Лимит VRAM, МиБ",
            "VRAM limit, MiB",
            "Запрошенный целый лимит 1–4294967295 МиБ. Не измеренная память, не проверка наличия VRAM.",
            "Requested integer limit 1–4294967295 MiB. Not measured memory or proven available VRAM.",
        ),
        Setting::Enabled(e) => {
            let (id, ru, english) = match e {
                EffectId::G01 => ("G01", "Постобработка", "Post-processing"),
                EffectId::G02 => ("G02", "Объёмное затенение (AO)", "Ambient occlusion (AO)"),
                EffectId::G03 => (
                    "G03",
                    "Экранное непрямое освещение",
                    "Screen-space indirect lighting",
                ),
                EffectId::G04 => ("G04", "Небесное освещение", "Skylight"),
                EffectId::G05 => ("G05", "Отражения", "Reflections"),
                EffectId::G06 => ("G06", "Контактные тени", "Contact shadows"),
                EffectId::G07 => ("G07", "Туман", "Fog"),
                EffectId::G08 => ("G08", "Облака", "Clouds"),
                EffectId::G09 => ("G09", "Вода и влажность", "Water and wetness"),
                EffectId::G10 => ("G10", "Материалы", "Materials"),
                EffectId::G11 => ("G11", "Время и погода", "Time and weather"),
            };
            (
                id,
                ru,
                english,
                "Запрос включения этого эффекта, независимо от Master и доступности.",
                "Request this effect independently of Master and availability.",
            )
        }
        Setting::ToneMapping => (
            "tone",
            "Тональная компрессия",
            "Tone mapping",
            "Auto или Neutral; режим запроса постобработки.",
            "Auto or Neutral; requested post-processing mode.",
        ),
        Setting::AoIntensity => (
            "ao-intensity",
            "Интенсивность AO",
            "AO intensity",
            "0–1, безразмерная доля силы затенения.",
            "0–1, unitless fraction of occlusion strength.",
        ),
        Setting::SsgiQuality => (
            "ssgi-quality",
            "Качество SSGI",
            "SSGI quality",
            "Low / Medium / High; запрос качества непрямого освещения.",
            "Low / Medium / High; requested indirect-lighting quality.",
        ),
        Setting::ReflectionQuality => (
            "reflection-quality",
            "Качество отражений",
            "Reflection quality",
            "Low / Medium / High; запрос качества отражений.",
            "Low / Medium / High; requested reflection quality.",
        ),
        Setting::CloudCoverage => (
            "cloud-coverage",
            "Покрытие облаками",
            "Cloud coverage",
            "0–1, безразмерная доля облачного покрытия.",
            "0–1, unitless fraction of cloud coverage.",
        ),
        Setting::DayPhase => (
            "day-phase",
            "Фаза суток",
            "Day phase",
            "Один из шести запросов фазы суток, не часы игры.",
            "One of six requested day phases, not the game clock.",
        ),
        Setting::Weather => (
            "weather",
            "Погода",
            "Weather",
            "Один из шести типов запрошенной погоды, не наблюдение игры.",
            "One of six requested weather types, not a game observation.",
        ),
    };
    Field {
        id,
        name: if en { english } else { ru },
        description: if en { desc_en } else { desc_ru },
    }
}
pub(crate) fn value_label(value: Value, en: bool) -> String {
    let (ru, english) = match value {
        Value::Fraction(value) => return value.to_string(),
        Value::GpuMs(_) => {
            return format!(
                "{} {}",
                numeric_text(value).unwrap_or_default(),
                if en { "ms" } else { "мс" }
            );
        }
        Value::VramMib(_) => {
            return format!(
                "{} {}",
                numeric_text(value).unwrap_or_default(),
                if en { "MiB" } else { "МиБ" }
            );
        }
        Value::Look(Look::Natural) => ("Естественный", "Natural"),
        Value::Look(Look::Cinematic) => ("Кинематографический", "Cinematic"),
        Value::Look(Look::Performance) => ("Производительность", "Performance"),
        Value::BudgetMode(BudgetMode::Adaptive) => ("Адаптивный", "Adaptive"),
        Value::BudgetMode(BudgetMode::Manual) => ("Ручной", "Manual"),
        Value::Bool(true) => ("Вкл.", "On"),
        Value::Bool(false) => ("Выкл.", "Off"),
        Value::Tier(QualityTier::Performance) => ("Производительность", "Performance"),
        Value::Tier(QualityTier::Balanced) => ("Баланс", "Balanced"),
        Value::Tier(QualityTier::Quality) => ("Качество", "Quality"),
        Value::Tier(QualityTier::Ultra) => ("Ультра", "Ultra"),
        Value::ToneMapping(ToneMapping::Auto) => ("Авто", "Auto"),
        Value::ToneMapping(ToneMapping::Neutral) => ("Нейтральный", "Neutral"),
        Value::Quality(EffectQuality::Low) => ("Низкое", "Low"),
        Value::Quality(EffectQuality::Medium) => ("Среднее", "Medium"),
        Value::Quality(EffectQuality::High) => ("Высокое", "High"),
        Value::DayPhase(DayPhase::Dawn) => ("Рассвет", "Dawn"),
        Value::DayPhase(DayPhase::Morning) => ("Утро", "Morning"),
        Value::DayPhase(DayPhase::Day) => ("День", "Day"),
        Value::DayPhase(DayPhase::Sunset) => ("Закат", "Sunset"),
        Value::DayPhase(DayPhase::Evening) => ("Вечер", "Evening"),
        Value::DayPhase(DayPhase::Night) => ("Ночь", "Night"),
        Value::Weather(WeatherKind::Clear) => ("Ясно", "Clear"),
        Value::Weather(WeatherKind::Overcast) => ("Пасмурно", "Overcast"),
        Value::Weather(WeatherKind::Rain) => ("Дождь", "Rain"),
        Value::Weather(WeatherKind::Storm) => ("Гроза", "Storm"),
        Value::Weather(WeatherKind::Fog) => ("Туман", "Fog"),
        Value::Weather(WeatherKind::Snow) => ("Снег", "Snow"),
    };
    if en { english } else { ru }.to_owned()
}
pub(crate) fn choices(value: Value) -> &'static [Value] {
    match value {
        Value::Bool(_) => &[Value::Bool(false), Value::Bool(true)],
        Value::Tier(_) => &[
            Value::Tier(QualityTier::Performance),
            Value::Tier(QualityTier::Balanced),
            Value::Tier(QualityTier::Quality),
            Value::Tier(QualityTier::Ultra),
        ],
        Value::Look(_) => &[
            Value::Look(Look::Natural),
            Value::Look(Look::Cinematic),
            Value::Look(Look::Performance),
        ],
        Value::BudgetMode(_) => &[
            Value::BudgetMode(BudgetMode::Adaptive),
            Value::BudgetMode(BudgetMode::Manual),
        ],
        Value::GpuMs(_) | Value::VramMib(_) => &[],
        Value::ToneMapping(_) => &[
            Value::ToneMapping(ToneMapping::Auto),
            Value::ToneMapping(ToneMapping::Neutral),
        ],
        Value::Fraction(_) => &[
            Value::Fraction(0.0),
            Value::Fraction(0.25),
            Value::Fraction(0.5),
            Value::Fraction(0.75),
            Value::Fraction(1.0),
        ],
        Value::Quality(_) => &[
            Value::Quality(EffectQuality::Low),
            Value::Quality(EffectQuality::Medium),
            Value::Quality(EffectQuality::High),
        ],
        Value::DayPhase(_) => &[
            Value::DayPhase(DayPhase::Dawn),
            Value::DayPhase(DayPhase::Morning),
            Value::DayPhase(DayPhase::Day),
            Value::DayPhase(DayPhase::Sunset),
            Value::DayPhase(DayPhase::Evening),
            Value::DayPhase(DayPhase::Night),
        ],
        Value::Weather(_) => &[
            Value::Weather(WeatherKind::Clear),
            Value::Weather(WeatherKind::Overcast),
            Value::Weather(WeatherKind::Rain),
            Value::Weather(WeatherKind::Storm),
            Value::Weather(WeatherKind::Fog),
            Value::Weather(WeatherKind::Snow),
        ],
    }
}

/// Round-trip the exact f64/u32 requested value. Very small positive values
/// need an exponent to remain within the bounded text editor.
pub(crate) fn numeric_text(value: Value) -> Option<String> {
    match value {
        Value::GpuMs(v) => Some(if v < 1e-6 {
            format!("{v:e}")
        } else {
            v.to_string()
        }),
        Value::VramMib(v) => Some(v.to_string()),
        _ => None,
    }
}
