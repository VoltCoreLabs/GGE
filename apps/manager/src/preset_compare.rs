//! Read-only typed comparisons. Immutable original→saved uses only the
//! confirmed local receipt; a separate draft preview uses an exact bound
//! saved/runtime baseline. Neither applies, exports or writes anything.
use crate::{
    parameter_controls::Scope,
    preset_files::{CatalogBinding, PresetFiles, Status as FileStatus},
    preset_store::ProfileRow,
    state::{DraftBase, ManagerState},
};
use gge_ipc::protocol::ConfigDocument;
use gge_presets::{
    BudgetMode, DayPhase, EffectId, EffectQuality, Look, Preset, QualityTier, ToneMapping,
    WeatherKind,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Field {
    Schema,
    Name,
    Look,
    Master,
    Tier,
    BudgetMode,
    GpuBudget,
    VramLimit,
    Effect(EffectId),
    ToneMapping,
    AoIntensity,
    SsgiQuality,
    ReflectionQuality,
    CloudCoverage,
    DayPhase,
    Weather,
}
const COMMON: [Field; 8] = [
    Field::Schema,
    Field::Name,
    Field::Look,
    Field::Master,
    Field::Tier,
    Field::BudgetMode,
    Field::GpuBudget,
    Field::VramLimit,
];
const V2_PARAMETERS: [Field; 7] = [
    Field::ToneMapping,
    Field::AoIntensity,
    Field::SsgiQuality,
    Field::ReflectionQuality,
    Field::CloudCoverage,
    Field::DayPhase,
    Field::Weather,
];
fn fields() -> impl Iterator<Item = Field> {
    COMMON
        .into_iter()
        .chain(EffectId::ALL.into_iter().map(Field::Effect))
        .chain(V2_PARAMETERS)
}

/// The numeric fields retain exact represented bits (including signed zero).
/// All values are obtained from the validated codec, not arbitrary JSON paths.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Value {
    Schema(u32),
    Name(String),
    Look(Look),
    Requested(bool),
    Tier(QualityTier),
    BudgetMode(BudgetMode),
    GpuMs(u64),
    VramMib(u32),
    ToneMapping(ToneMapping),
    Fraction(u64),
    Quality(EffectQuality),
    DayPhase(DayPhase),
    Weather(WeatherKind),
}
impl Field {
    fn value(self, preset: &Preset) -> Option<Value> {
        Some(match self {
            Self::Schema => Value::Schema(preset.schema_version()),
            Self::Name => Value::Name(preset.name().into()),
            Self::Look => Value::Look(preset.look()),
            Self::Master => Value::Requested(preset.master_requested()),
            Self::Tier => Value::Tier(preset.tier()),
            Self::BudgetMode => Value::BudgetMode(preset.budget_mode()),
            Self::GpuBudget => Value::GpuMs(preset.target_extra_gpu_ms().to_bits()),
            Self::VramLimit => Value::VramMib(preset.max_vram_mib()),
            // V1 has no effect fields. Never use effect_intent's intentional
            // false fallback for absent fields in this comparison.
            Self::Effect(effect) => Value::Requested(preset.effects()?.requested(effect)),
            Self::ToneMapping => Value::ToneMapping(preset.effects()?.post.tone_mapping),
            Self::AoIntensity => Value::Fraction(preset.effects()?.ao.intensity.to_bits()),
            Self::SsgiQuality => Value::Quality(preset.effects()?.ssgi.quality),
            Self::ReflectionQuality => Value::Quality(preset.effects()?.reflections.quality),
            Self::CloudCoverage => Value::Fraction(preset.effects()?.clouds.coverage.to_bits()),
            Self::DayPhase => Value::DayPhase(preset.effects()?.weather.phase),
            Self::Weather => Value::Weather(preset.effects()?.weather.weather),
        })
    }
    fn id(self) -> &'static str {
        match self {
            Self::Schema => "preset-compare-schema",
            Self::Name => "preset-compare-name",
            Self::Look => "preset-compare-look",
            Self::Master => "preset-compare-master",
            Self::Tier => "preset-compare-tier",
            Self::BudgetMode => "preset-compare-budget-mode",
            Self::GpuBudget => "preset-compare-gpu-ms",
            Self::VramLimit => "preset-compare-vram-mib",
            Self::Effect(effect) => match effect {
                EffectId::G01 => "preset-compare-G01-requested",
                EffectId::G02 => "preset-compare-G02-requested",
                EffectId::G03 => "preset-compare-G03-requested",
                EffectId::G04 => "preset-compare-G04-requested",
                EffectId::G05 => "preset-compare-G05-requested",
                EffectId::G06 => "preset-compare-G06-requested",
                EffectId::G07 => "preset-compare-G07-requested",
                EffectId::G08 => "preset-compare-G08-requested",
                EffectId::G09 => "preset-compare-G09-requested",
                EffectId::G10 => "preset-compare-G10-requested",
                EffectId::G11 => "preset-compare-G11-requested",
            },
            Self::ToneMapping => "preset-compare-G01-tone-mapping",
            Self::AoIntensity => "preset-compare-G02-intensity",
            Self::SsgiQuality => "preset-compare-G03-quality",
            Self::ReflectionQuality => "preset-compare-G05-quality",
            Self::CloudCoverage => "preset-compare-G08-coverage",
            Self::DayPhase => "preset-compare-G11-phase",
            Self::Weather => "preset-compare-G11-weather",
        }
    }
    fn label(self, en: bool) -> String {
        if let Self::Effect(effect) = self {
            let name = match effect {
                EffectId::G01 => l(en, "Постобработка", "Post processing"),
                EffectId::G02 => l(en, "AO", "AO"),
                EffectId::G03 => l(en, "SSGI", "SSGI"),
                EffectId::G04 => l(en, "Небесный свет", "Skylight"),
                EffectId::G05 => l(en, "Отражения", "Reflections"),
                EffectId::G06 => l(en, "Контактные тени", "Contact shadows"),
                EffectId::G07 => l(en, "Туман", "Fog"),
                EffectId::G08 => l(en, "Облака", "Clouds"),
                EffectId::G09 => l(en, "Вода и влажность", "Water and wetness"),
                EffectId::G10 => l(en, "Материалы", "Materials"),
                EffectId::G11 => l(en, "Погода", "Weather"),
            };
            return format!(
                "{} · {} · {}",
                effect.as_str(),
                name,
                l(en, "запрос", "request")
            );
        }
        match self {
            Self::Schema => l(en, "Версия схемы", "Schema version"),
            Self::Name => l(en, "Имя пресета", "Preset name"),
            Self::Look => l(en, "Облик", "Look"),
            Self::Master => l(en, "Master · запрос", "Master request"),
            Self::Tier => l(en, "Уровень качества", "Quality tier"),
            Self::BudgetMode => l(en, "Режим бюджета", "Budget mode"),
            Self::GpuBudget => l(en, "Запрошенный бюджет GPU", "Requested extra GPU budget"),
            Self::VramLimit => l(en, "Запрошенный лимит VRAM", "Requested VRAM limit"),
            Self::ToneMapping => l(en, "G01 · Тональное отображение", "G01 · Tone mapping"),
            Self::AoIntensity => l(
                en,
                "G02 · Интенсивность AO (0–1)",
                "G02 · AO intensity (0–1)",
            ),
            Self::SsgiQuality => l(en, "G03 · Качество SSGI", "G03 · SSGI quality"),
            Self::ReflectionQuality => {
                l(en, "G05 · Качество отражений", "G05 · Reflection quality")
            }
            Self::CloudCoverage => l(en, "G08 · Облачность (0–1)", "G08 · Cloud coverage (0–1)"),
            Self::DayPhase => l(en, "G11 · Время суток", "G11 · Day phase"),
            Self::Weather => l(en, "G11 · Тип погоды", "G11 · Weather kind"),
            Self::Effect(_) => unreachable!("handled above"),
        }
        .into()
    }
}
fn l(en: bool, ru: &'static str, english: &'static str) -> &'static str {
    if en { english } else { ru }
}
fn decimal(bits: u64) -> String {
    let number = f64::from_bits(bits);
    // Short, round-trip representation even for a legal very small value.
    if number != 0.0 && number.abs() < 1e-6 {
        format!("{number:e}")
    } else {
        number.to_string()
    }
}
impl Value {
    fn label(&self, en: bool) -> String {
        match self {
            Self::Schema(v) => return format!("v{v}"),
            Self::Name(name) => return name.clone(),
            Self::GpuMs(bits) => return format!("{} {}", decimal(*bits), l(en, "мс", "ms")),
            Self::VramMib(v) => return format!("{v} {}", l(en, "МиБ", "MiB")),
            Self::Fraction(bits) => return decimal(*bits),
            Self::Requested(true) => l(en, "Вкл. (запрос)", "On (requested)"),
            Self::Requested(false) => l(en, "Выкл. (запрос)", "Off (requested)"),
            Self::Look(v) => match v {
                Look::Natural => l(en, "Естественный", "Natural"),
                Look::Cinematic => l(en, "Кинематографический", "Cinematic"),
                Look::Performance => l(en, "Производительный", "Performance"),
            },
            Self::Tier(v) => match v {
                QualityTier::Performance => l(en, "Производительность", "Performance"),
                QualityTier::Balanced => l(en, "Баланс", "Balanced"),
                QualityTier::Quality => l(en, "Качество", "Quality"),
                QualityTier::Ultra => l(en, "Ультра", "Ultra"),
            },
            Self::BudgetMode(v) => match v {
                BudgetMode::Adaptive => l(en, "Адаптивный", "Adaptive"),
                BudgetMode::Manual => l(en, "Ручной", "Manual"),
            },
            Self::ToneMapping(v) => match v {
                ToneMapping::Auto => l(en, "Авто", "Auto"),
                ToneMapping::Neutral => l(en, "Нейтральное", "Neutral"),
            },
            Self::Quality(v) => match v {
                EffectQuality::Low => l(en, "Низкое", "Low"),
                EffectQuality::Medium => l(en, "Среднее", "Medium"),
                EffectQuality::High => l(en, "Высокое", "High"),
            },
            Self::DayPhase(v) => match v {
                DayPhase::Dawn => l(en, "Рассвет", "Dawn"),
                DayPhase::Morning => l(en, "Утро", "Morning"),
                DayPhase::Day => l(en, "День", "Day"),
                DayPhase::Sunset => l(en, "Закат", "Sunset"),
                DayPhase::Evening => l(en, "Вечер", "Evening"),
                DayPhase::Night => l(en, "Ночь", "Night"),
            },
            Self::Weather(v) => match v {
                WeatherKind::Clear => l(en, "Ясно", "Clear"),
                WeatherKind::Overcast => l(en, "Пасмурно", "Overcast"),
                WeatherKind::Rain => l(en, "Дождь", "Rain"),
                WeatherKind::Storm => l(en, "Гроза", "Storm"),
                WeatherKind::Fog => l(en, "Туман", "Fog"),
                WeatherKind::Snow => l(en, "Снег", "Snow"),
            },
        }
        .into()
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Difference {
    field: Field,
    original: Option<Value>,
    saved: Option<Value>,
}
impl Difference {
    fn availability_changed(&self) -> bool {
        self.original.is_some() != self.saved.is_some()
    }
    fn title(&self, en: bool) -> String {
        let show = |value: &Option<Value>| {
            value
                .as_ref()
                .map(|value| value.label(en))
                .unwrap_or_else(|| l(en, "Нет поля в v1", "Not present in v1").into())
        };
        format!(
            "{}: {} → {}",
            self.field.label(en),
            show(&self.original),
            show(&self.saved)
        )
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Comparison {
    revision: u16,
    differences: Vec<Difference>,
    absent_both: usize,
}
fn decode_canonical(text: &str) -> Option<Preset> {
    let preset = Preset::from_json(text.as_bytes()).ok()?;
    (preset.to_json().ok()?.as_slice() == text.as_bytes()).then_some(preset)
}
impl Comparison {
    pub(crate) fn current(state: &ManagerState) -> Option<Self> {
        let receipt = state.confirmed_saved_comparison_snapshot()?;
        let original = decode_canonical(receipt.original_json.as_deref()?)?;
        let saved = decode_canonical(receipt.current_json.as_deref()?)?;
        Some(Self::pair(receipt.revision, &original, &saved))
    }
    fn pair(revision: u16, original: &Preset, saved: &Preset) -> Self {
        let (differences, absent_both) = compare_fields(original, saved);
        Self {
            revision,
            differences,
            absent_both,
        }
    }
    pub(crate) fn status(&self, en: bool) -> String {
        let availability = self
            .differences
            .iter()
            .filter(|row| row.availability_changed())
            .count();
        format!(
            "{}: {} · {}: {} · {}: {} · {}: {}",
            l(en, "Сохранённая ревизия", "Saved revision"),
            self.revision,
            l(en, "Различий полей", "Field differences"),
            self.differences.len(),
            l(
                en,
                "Из них изменение наличия поля",
                "Of those, field presence changes"
            ),
            availability,
            l(
                en,
                "Нет в обоих документах v1",
                "Absent in both v1 documents"
            ),
            self.absent_both
        )
    }
    pub(crate) fn rows(&self, en: bool) -> impl Iterator<Item = (&'static str, String)> + '_ {
        self.differences
            .iter()
            .map(move |row| (row.field.id(), row.title(en)))
    }
}

fn compare_fields(baseline: &Preset, candidate: &Preset) -> (Vec<Difference>, usize) {
    let mut differences = Vec::new();
    let mut absent_both = 0;
    for field in fields() {
        let before = field.value(baseline);
        let after = field.value(candidate);
        if before.is_none() && after.is_none() {
            absent_both += 1;
        } else if before != after {
            differences.push(Difference {
                field,
                original: before,
                saved: after,
            });
        }
    }
    (differences, absent_both)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DraftComparison {
    base: DraftBase,
    differences: Vec<Difference>,
    absent_both: usize,
}
impl DraftComparison {
    pub(crate) fn current(state: &ManagerState, scope: Scope) -> Option<Self> {
        let source = state.draft_comparison_source(scope)?;
        let (differences, absent_both) = match &source.base {
            DraftBase::Local(_) => {
                let baseline = decode_canonical(source.baseline)?;
                let draft = Preset::from_json(source.draft.as_bytes()).ok()?;
                compare_fields(&baseline, &draft)
            }
            DraftBase::RuntimeSnapshot(_) | DraftBase::RuntimeAck(_) => {
                let baseline = ConfigDocument::from_json(source.baseline.as_bytes()).ok()?;
                let draft = ConfigDocument::from_json(source.draft.as_bytes()).ok()?;
                compare_fields(baseline.preset(), draft.preset())
            }
        };
        Some(Self {
            base: source.base,
            differences,
            absent_both,
        })
    }
    pub(crate) fn status(&self, en: bool) -> String {
        let baseline = match &self.base {
            DraftBase::Local(rev) => {
                format!("{}: {rev}", l(en, "Сохранённая ревизия", "Saved revision"))
            }
            DraftBase::RuntimeSnapshot(rev) => format!(
                "{}: {rev}",
                l(
                    en,
                    "Прочитанная ревизия стенда",
                    "Runtime snapshot revision"
                )
            ),
            DraftBase::RuntimeAck(rev) => format!(
                "{}: {rev}",
                l(en, "Ревизия подтверждения стенда", "Runtime ACK revision")
            ),
        };
        let presence = self
            .differences
            .iter()
            .filter(|row| row.availability_changed())
            .count();
        format!(
            "{baseline} · {}: {} · {}: {presence} · {}: {}",
            l(en, "Различий полей черновика", "Draft field differences"),
            self.differences.len(),
            l(en, "Изменения наличия поля", "Field presence changes"),
            l(
                en,
                "Нет в обоих документах v1",
                "Absent in both v1 documents"
            ),
            self.absent_both
        )
    }
    pub(crate) fn rows(&self, en: bool) -> impl Iterator<Item = (String, String)> + '_ {
        let prefix = match &self.base {
            DraftBase::Local(_) => "preset-draft",
            DraftBase::RuntimeSnapshot(_) | DraftBase::RuntimeAck(_) => "runtime-draft",
        };
        self.differences.iter().map(move |row| {
            let suffix = row
                .field
                .id()
                .strip_prefix("preset-compare-")
                .expect("fixed comparison field");
            (format!("{prefix}-{suffix}"), row.title(en))
        })
    }
}

/// One exact rendered, validated file and successful current catalogue
/// receipt. The raw candidate and selected saved document are local-only;
/// no path, draft, inactive profile content or inferred disk identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ImportBinding {
    catalogue: CatalogBinding,
    file: (u64, FileStatus, bool),
    rows: Vec<ProfileRow>,
    selected_saved: String,
    candidate: String,
}
impl ImportBinding {
    pub(crate) fn catalogue(&self) -> &CatalogBinding {
        &self.catalogue
    }
    pub(crate) fn matches(&self, current: &Self) -> bool {
        self.catalogue == current.catalogue
            && self.file == current.file
            && self.rows == current.rows
            && self.selected_saved == current.selected_saved
            && self.candidate == current.candidate
    }
}

pub(crate) struct ImportComparison {
    binding: ImportBinding,
    selected_name: String,
    selected_schema: u32,
    file_name: String,
    file_schema: u32,
    name_matches: usize,
    free_profiles: usize,
    free_revisions: u16,
    differences: Vec<Difference>,
    absent_both: usize,
}
impl ImportComparison {
    pub(crate) fn current(state: &ManagerState, files: &PresetFiles) -> Option<Self> {
        if state.runtime_busy() || files.busy() {
            return None;
        }
        let receipt = state.confirmed_saved_comparison_snapshot()?;
        let catalogue = state.preset_file_binding()?;
        if receipt.mode != "catalog"
            || receipt.store_id != catalogue.store
            || receipt.revision != catalogue.revision
            || receipt.active_profile.as_ref() != Some(&catalogue.profile)
        {
            return None;
        }
        let row = receipt
            .profiles
            .iter()
            .find(|row| row.id == catalogue.profile)?;
        let current = receipt.current_json.as_deref()?;
        let saved = decode_canonical(current)?;
        if saved.name() != row.name || saved.schema_version() != row.schema_version {
            return None;
        }
        let file = files.candidate(Some(&catalogue))?;
        let preset = file.preset();
        let (differences, absent_both) = compare_fields(&saved, preset);
        let name_matches = receipt
            .profiles
            .iter()
            .filter(|row| row.name == preset.name())
            .count();
        let custom_count = receipt.profiles.iter().filter(|row| !row.builtin).count();
        let free_profiles = gge_presets::catalog::MAX_CUSTOM_PROFILES.saturating_sub(custom_count);
        let free_revisions = gge_presets::storage::MAX_REVISIONS.saturating_sub(receipt.revision);
        Some(Self {
            binding: ImportBinding {
                catalogue,
                file: files.binding(),
                rows: receipt.profiles.clone(),
                selected_saved: current.to_owned(),
                candidate: file.text().to_owned(),
            },
            selected_name: row.name.clone(),
            selected_schema: saved.schema_version(),
            file_name: preset.name().to_owned(),
            file_schema: preset.schema_version(),
            name_matches,
            free_profiles,
            free_revisions,
            differences,
            absent_both,
        })
    }

    pub(crate) fn admission(&self) -> Option<&ImportBinding> {
        (self.free_profiles > 0
            && self.free_revisions > 0
            && self
                .binding
                .catalogue
                .request_sequence
                .checked_add(1)
                .is_some())
        .then_some(&self.binding)
    }

    pub(crate) fn status(&self, en: bool) -> String {
        let presence = self
            .differences
            .iter()
            .filter(|row| row.availability_changed())
            .count();
        format!(
            "{}: {} · {} {} v{} → {} {} v{} · {}: {} · {}: {presence} · {}: {}",
            l(en, "Сохранённая ревизия", "Saved revision"),
            self.binding.catalogue.revision,
            l(en, "Выбранный", "Selected"),
            self.selected_name,
            self.selected_schema,
            l(en, "Файл", "File"),
            self.file_name,
            self.file_schema,
            l(en, "Различий полей", "Field differences"),
            self.differences.len(),
            l(en, "Изменения наличия поля", "Field presence changes"),
            l(
                en,
                "Нет в обоих документах v1",
                "Absent in both v1 documents"
            ),
            self.absent_both
        )
    }

    pub(crate) fn schema_label(&self, en: bool) -> &'static str {
        if self.file_schema == 1 {
            l(
                en,
                "Файл v1: отсутствующие поля не означают выключенный эффект. Автоматической миграции нет.",
                "File v1: absent fields do not mean effects are off. No automatic migration.",
            )
        } else {
            l(
                en,
                "Файл v2: только заявленные настройки, не применённые эффекты.",
                "File v2: requested settings only, not applied effects.",
            )
        }
    }

    pub(crate) fn name_label(&self, en: bool) -> String {
        format!(
            "{}: {}. {}",
            l(
                en,
                "Точные совпадения имени (с учётом регистра)",
                "Exact display-name matches (case-sensitive)"
            ),
            self.name_matches,
            l(
                en,
                "Новый профиль получит отдельный ID; существующие не перезаписываются.",
                "New profile receives a separate ID; no existing profile is overwritten."
            )
        )
    }

    pub(crate) fn capacity_label(&self, en: bool) -> String {
        format!(
            "{}: {} · {}: {}",
            l(en, "Свободных мест для профилей", "Custom slots available"),
            self.free_profiles,
            l(en, "Осталось ревизий", "Revisions remaining"),
            self.free_revisions
        )
    }

    pub(crate) fn rows(&self, en: bool) -> impl Iterator<Item = (String, String)> + '_ {
        self.differences.iter().map(move |row| {
            let suffix = row
                .field
                .id()
                .strip_prefix("preset-compare-")
                .expect("fixed comparison field");
            (format!("preset-file-compare-{suffix}"), row.title(en))
        })
    }
}

#[cfg(test)]
pub(crate) fn assert_pair_fixture() {
    use gge_presets::BuiltinProfile;
    let original = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let mut doc: serde_json::Value = serde_json::from_slice(&original.to_json().unwrap()).unwrap();
    doc["preset_name"] = serde_json::json!("Compared");
    let master = doc["master_enabled"].as_bool().unwrap();
    doc["master_enabled"] = serde_json::json!(!master);
    let gpu = doc["quality"]["target_extra_gpu_ms"].as_f64().unwrap();
    doc["quality"]["target_extra_gpu_ms"] = serde_json::json!(if gpu == 1.25 { 1.5 } else { 1.25 });
    let ao = doc["effects"]["ao"]["intensity"].as_f64().unwrap();
    doc["effects"]["ao"]["intensity"] = serde_json::json!(if ao == 0.25 { 0.75 } else { 0.25 });
    for key in [
        "post",
        "ao",
        "ssgi",
        "skylight",
        "reflections",
        "contact_shadows",
        "fog",
        "clouds",
        "water_wetness",
        "materials",
        "weather",
    ] {
        let old = doc["effects"][key]["enabled"].as_bool().unwrap();
        doc["effects"][key]["enabled"] = serde_json::json!(!old);
    }
    // One dense actual codec fixture covers every remaining existing field.
    use serde_json::json;
    for (pointer, alternative, other) in [
        ("/look", json!("cinematic"), json!("natural")),
        ("/quality/tier", json!("ultra"), json!("balanced")),
        ("/quality/mode", json!("manual"), json!("adaptive")),
        ("/quality/max_vram_mib", json!(512), json!(513)),
        (
            "/effects/post/tone_mapping",
            json!("neutral"),
            json!("auto"),
        ),
        ("/effects/ssgi/quality", json!("low"), json!("high")),
        ("/effects/reflections/quality", json!("low"), json!("high")),
        ("/effects/clouds/coverage", json!(0.25), json!(0.75)),
        ("/effects/weather/phase", json!("night"), json!("day")),
        ("/effects/weather/weather", json!("rain"), json!("clear")),
    ] {
        let value = doc.pointer_mut(pointer).unwrap();
        *value = if *value == alternative {
            other
        } else {
            alternative
        };
    }
    let saved = Preset::from_json(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let comparison = Comparison::pair(7, &original, &saved);
    let changed: Vec<_> = comparison.differences.iter().map(|row| row.field).collect();
    assert_eq!(
        changed,
        fields()
            .filter(|field| *field != Field::Schema)
            .collect::<Vec<_>>()
    );
    assert_eq!(comparison.absent_both, 0);
    assert!(
        comparison
            .rows(true)
            .any(|(id, text)| id == "preset-compare-G02-intensity" && text.contains("0.25"))
    );
    let legacy=Preset::from_json(br#"{"schema_version":1,"preset_name":"Imported","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#).unwrap();
    let equal = Comparison::pair(7, &legacy, &legacy);
    assert!(equal.differences.is_empty());
    assert_eq!(equal.absent_both, 18);
    let migrated = Comparison::pair(8, &legacy, &legacy.migrate_v2());
    assert_eq!(migrated.differences.len(), 19);
    assert_eq!(
        migrated
            .differences
            .iter()
            .filter(|row| row.availability_changed())
            .count(),
        18
    );
    assert!(
        migrated
            .differences
            .iter()
            .skip(1)
            .all(|row| row.original.is_none() && row.saved.is_some())
    );
    assert!(
        migrated
            .rows(true)
            .any(|(id, text)| id == "preset-compare-G01-requested"
                && text.contains("Not present in v1 → Off (requested)"))
    );
}
