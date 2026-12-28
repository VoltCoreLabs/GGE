//! Local preset storage commands. No runtime IPC, arbitrary path or game access.
use gge_presets::capability::production_gate;
use gge_presets::catalog::{Catalog, CatalogError, ProfileId};
use gge_presets::storage::{
    CatalogSnapshot, CatalogState, Durability, Error as StorageError, HistoricalRestoreReceipt,
    InactiveRemovalReceipt, MAX_REVISIONS, Receipt, RecoveryReader, Store,
};
use gge_presets::{EffectId, MAX_DOCUMENT_BYTES, MAX_NAME_BYTES, Preset};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::path::Path;

const PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LocalError {
    Invalid,
    Unavailable,
    Conflict,
    Capacity,
    ImmutableBuiltin,
    Uncertain,
    Superseded,
}

fn storage_error(e: StorageError) -> LocalError {
    match e {
        StorageError::Conflict => LocalError::Conflict,
        StorageError::Capacity => LocalError::Capacity,
        StorageError::PublicationUncertain => LocalError::Uncertain,
        StorageError::InvalidRevision => LocalError::Invalid,
        _ => LocalError::Unavailable,
    }
}
fn catalog_error(e: CatalogError) -> LocalError {
    match e {
        CatalogError::Capacity => LocalError::Capacity,
        CatalogError::ImmutableBuiltin => LocalError::ImmutableBuiltin,
        CatalogError::CorruptRecord => LocalError::Unavailable,
        CatalogError::MissingProfile | CatalogError::InvalidPreset(_) => LocalError::Invalid,
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalSnapshot {
    pub(crate) schema_version: u32,
    pub(crate) store_id: String,
    pub(crate) revision: u16,
    pub(crate) mode: &'static str,
    pub(crate) persistence: &'static str,
    pub(crate) durability: Option<&'static str>,
    pub(crate) runtime_link: &'static str,
    pub(crate) applied: bool,
    pub(crate) active_profile: Option<String>,
    pub(crate) profiles: Vec<ProfileRow>,
    pub(crate) current_json: Option<String>,
    pub(crate) original_json: Option<String>,
    pub(crate) gates: Vec<GateRow>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) schema_version: u32,
    pub(crate) builtin: bool,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GateRow {
    pub(crate) id: &'static str,
    pub(crate) requested: bool,
    pub(crate) effective: bool,
    pub(crate) availability: &'static str,
    pub(crate) disposition: &'static str,
    pub(crate) evidence: &'static str,
    pub(crate) applied: bool,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecoveryExport {
    pub(crate) schema_version: u32,
    pub(crate) revision: u16,
    pub(crate) selected_profile: Option<String>,
    pub(crate) profiles: Vec<ProfileRow>,
    pub(crate) current_json: Option<String>,
    pub(crate) original_json: Option<String>,
    pub(crate) read_only: bool,
}

// Both the whole command and its tagged operation are JSON objects, never tuple arrays.
// A map visitor preserves serde's duplicate/unknown-field checks instead of normalizing a Value.
fn map_only<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct MapOnly<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for MapOnly<T> {
        type Value = T;
        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a local preset command object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(MapOnly(std::marker::PhantomData))
}

#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub(crate) struct EditRequest(#[serde(deserialize_with = "map_only")] EditRequestFields);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EditRequestFields {
    schema_version: u32,
    store_id: String,
    expected_revision: u16,
    #[serde(deserialize_with = "map_only")]
    operation: Operation,
}
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    InitializeCatalog,
    Select {
        profile: String,
    },
    Create {
        name: String,
    },
    Duplicate {
        profile: String,
        name: String,
    },
    Rename {
        profile: String,
        name: String,
    },
    Save {
        profile: String,
        json: String,
    },
    Import {
        json: String,
    },
    /// In-process explicit Manager action only. The existing external closed
    /// JSON command grammar cannot deserialize this operation.
    #[serde(skip_deserializing)]
    CreateSafetyProfileAndSelect,
    /// In-process only: exact displayed catalogue and adjacent pair, not
    /// an externally deserializable operation or a retargeted index.
    #[serde(skip_deserializing)]
    MoveCustom {
        expected: Box<LocalSnapshot>,
        profile: String,
        adjacent: String,
        up: bool,
    },
    Reset {
        profile: String,
    },
    ResetEffect {
        profile: String,
        effect: String,
    },
    Migrate {
        profile: String,
    },
    Rollback {
        revision: u16,
    },
}

impl EditRequest {
    pub(crate) fn for_snapshot(snapshot: &LocalSnapshot, operation: Operation) -> Self {
        Self(EditRequestFields {
            schema_version: PROTOCOL_VERSION,
            store_id: snapshot.store_id.clone(),
            expected_revision: snapshot.revision,
            operation,
        })
    }
}
impl RuntimeSaveTarget {
    pub(crate) fn for_snapshot(snapshot: &LocalSnapshot) -> Option<Self> {
        let active = snapshot.active_profile.as_ref()?;
        snapshot
            .profiles
            .iter()
            .find(|row| row.id == *active && !row.builtin && row.schema_version == 2)?;
        (snapshot.mode == "catalog" && snapshot.revision > 0).then(|| {
            Self(RuntimeSaveTargetFields {
                schema_version: PROTOCOL_VERSION,
                store_id: snapshot.store_id.clone(),
                expected_revision: snapshot.revision,
                profile_id: active.clone(),
            })
        })
    }
}

fn token(store: &Store) -> String {
    let mut value = String::with_capacity(32);
    for b in store.identity().as_bytes() {
        // Writing to a String is infallible.
        write!(value, "{b:02x}").expect("string formatting");
    }
    value
}
fn profile_id(raw: &str) -> Result<ProfileId, LocalError> {
    if raw.len() > 64 {
        return Err(LocalError::Invalid);
    }
    ProfileId::parse(raw).ok_or(LocalError::Invalid)
}
fn effect_id(raw: &str) -> Result<EffectId, LocalError> {
    EffectId::ALL
        .into_iter()
        .find(|e| e.as_str() == raw)
        .ok_or(LocalError::Invalid)
}
fn check_name(name: &str) -> Result<(), LocalError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(LocalError::Invalid);
    }
    Ok(())
}
fn check_bytes(raw: &str) -> Result<(), LocalError> {
    if raw.len() > MAX_DOCUMENT_BYTES {
        return Err(LocalError::Invalid);
    }
    Ok(())
}
fn text_bytes(raw: Vec<u8>) -> Result<String, LocalError> {
    String::from_utf8(raw).map_err(|_| LocalError::Invalid)
}
fn json(preset: &Preset) -> Result<String, LocalError> {
    text_bytes(preset.to_json().map_err(|_| LocalError::Invalid)?)
}
fn gates(preset: &Preset) -> Vec<GateRow> {
    production_gate(preset)
        .into_iter()
        .map(|g| GateRow {
            id: g.effect.as_str(),
            requested: g.requested,
            effective: g.effective,
            availability: g.availability.as_str(),
            disposition: g.disposition.as_str(),
            evidence: g.evidence.as_str(),
            applied: g.applied,
        })
        .collect()
}
fn durability(value: Durability) -> &'static str {
    match value {
        Durability::FileAndDirectorySynced => "file_and_directory_synced",
        Durability::FileSyncedAndVisible => "file_synced_and_visible",
    }
}
fn local_snapshot(
    store: &Store,
    snapshot: CatalogSnapshot,
    persistence: &'static str,
    published: Option<Durability>,
) -> Result<LocalSnapshot, LocalError> {
    let mut result = LocalSnapshot {
        schema_version: PROTOCOL_VERSION,
        store_id: token(store),
        revision: snapshot.version.revision(),
        mode: "empty",
        persistence,
        durability: published.map(durability),
        runtime_link: "not_connected",
        applied: false,
        active_profile: None,
        profiles: Vec::new(),
        current_json: None,
        original_json: None,
        gates: Vec::new(),
    };
    match snapshot.state {
        CatalogState::Empty => {}
        CatalogState::Legacy(preset) => {
            result.mode = "legacy";
            let raw = json(&preset)?;
            result.current_json = Some(raw.clone());
            result.original_json = Some(raw);
            result.gates = gates(&preset);
        }
        CatalogState::Catalog(catalog) => {
            result.mode = "catalog";
            let active = catalog.active();
            result.active_profile = Some(active.as_token());
            result.profiles = catalog
                .profiles()
                .into_iter()
                .map(|p| ProfileRow {
                    id: p.id.as_token(),
                    name: p.current.name().to_owned(),
                    schema_version: p.current.schema_version(),
                    builtin: matches!(p.id, ProfileId::Builtin(_)),
                })
                .collect();
            let compared = catalog.compare(active).map_err(catalog_error)?;
            result.current_json = Some(text_bytes(catalog.export(active).map_err(catalog_error)?)?);
            result.original_json = Some(json(compared.original)?);
            result.gates = gates(catalog.active_preset());
        }
    }
    Ok(result)
}
fn finish_saved(store: &Store, receipt: Receipt) -> Result<LocalSnapshot, LocalError> {
    // Never label a later writer's data as our own receipt. A successful write followed
    // by an inaccessible/newer snapshot requires an explicit reload, not another save.
    let after = store
        .catalog_snapshot()
        .map_err(|_| LocalError::Superseded)?;
    if after.version != receipt.version {
        return Err(LocalError::Superseded);
    }
    local_snapshot(store, after, "saved", Some(receipt.durability))
        .map_err(|_| LocalError::Superseded)
}

pub(crate) fn open_local(root: &Path) -> Result<LocalSnapshot, LocalError> {
    let store = Store::open_managed_in_app_data(root).map_err(storage_error)?;
    let current = store.catalog_snapshot().map_err(storage_error)?;
    if matches!(&current.state, CatalogState::Empty) {
        // Explicit open/initialize action. A verified bundled default is published only
        // to an empty store by CAS; existing legacy/user/catalog data is never replaced.
        let receipt = store
            .initialize_catalog(current.version)
            .map_err(storage_error)?;
        return finish_saved(&store, receipt);
    }
    local_snapshot(&store, current, "loaded", None)
}

pub(crate) fn edit_local(root: &Path, request: EditRequest) -> Result<LocalSnapshot, LocalError> {
    let EditRequest(request) = request;
    if request.schema_version != PROTOCOL_VERSION
        || request.store_id.len() != 32
        || !request
            .store_id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || request.expected_revision > MAX_REVISIONS
    {
        return Err(LocalError::Invalid);
    }
    // A stale request may not create a replacement store after data was removed.
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != request.store_id {
        return Err(LocalError::Conflict);
    }
    let current = store.catalog_snapshot().map_err(storage_error)?;
    if current.version.revision() != request.expected_revision {
        return Err(LocalError::Conflict);
    }
    match &request.operation {
        Operation::InitializeCatalog => {
            if !matches!(&current.state, CatalogState::Legacy(_)) {
                return Err(LocalError::Invalid);
            }
            return finish_saved(
                &store,
                store
                    .initialize_catalog(current.version)
                    .map_err(storage_error)?,
            );
        }
        Operation::Rollback { revision } => {
            return finish_saved(
                &store,
                store
                    .rollback(current.version, *revision)
                    .map_err(storage_error)?,
            );
        }
        _ => {}
    }
    if let Operation::MoveCustom { expected, .. } = &request.operation {
        let actual = local_snapshot(
            &store,
            CatalogSnapshot {
                version: current.version,
                state: current.state.clone(),
            },
            "loaded",
            None,
        )?;
        if expected.mode != "catalog" || !same_preview_receipt(expected, &actual) {
            return Err(LocalError::Conflict);
        }
    }
    let CatalogState::Catalog(mut catalog) = current.state else {
        return Err(LocalError::Unavailable);
    };
    let before = catalog.clone();
    change(&mut catalog, request.operation)?;
    if before == catalog {
        return local_snapshot(
            &store,
            CatalogSnapshot {
                version: current.version,
                state: CatalogState::Catalog(catalog),
            },
            "unchanged",
            None,
        );
    }
    finish_saved(
        &store,
        store
            .save_catalog(current.version, &catalog)
            .map_err(storage_error)?,
    )
}

// A live snapshot may be saved only into the exact existing active custom v2 profile.
// This is an independent local CAS: a runtime ACK never authorizes or confirms disk I/O.
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub(crate) struct RuntimeSaveTarget(
    #[serde(deserialize_with = "map_only")] RuntimeSaveTargetFields,
);
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RuntimeSaveTargetFields {
    schema_version: u32,
    store_id: String,
    expected_revision: u16,
    profile_id: String,
}
fn runtime_target(
    root: &Path,
    target: &RuntimeSaveTarget,
) -> Result<(Store, CatalogSnapshot, ProfileId), LocalError> {
    let target = &target.0;
    if target.schema_version != PROTOCOL_VERSION
        || target.store_id.len() != 32
        || !target
            .store_id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || target.expected_revision == 0
        || target.expected_revision > MAX_REVISIONS
    {
        return Err(LocalError::Invalid);
    }
    let id = profile_id(&target.profile_id)?;
    if !matches!(id, ProfileId::Custom(_)) {
        return Err(LocalError::ImmutableBuiltin);
    }
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != target.store_id {
        return Err(LocalError::Conflict);
    }
    let current = store.catalog_snapshot().map_err(storage_error)?;
    if current.version.revision() != target.expected_revision {
        return Err(LocalError::Conflict);
    }
    let CatalogState::Catalog(catalog) = &current.state else {
        return Err(LocalError::Unavailable);
    };
    if catalog.active() != id {
        return Err(LocalError::Conflict);
    }
    let profile = catalog.profile(id).ok_or(LocalError::Invalid)?;
    if profile.current.schema_version() != gge_presets::SCHEMA_VERSION {
        return Err(LocalError::Invalid);
    }
    Ok((store, current, id))
}
/// Entry precheck before asking the runtime for a snapshot. No store creation or write.
pub(crate) fn validate_runtime_target(
    root: &Path,
    target: &RuntimeSaveTarget,
) -> Result<(), LocalError> {
    runtime_target(root, target).map(|_| ())
}
/// Save the **acknowledged runtime snapshot**, not the editor draft or a retargeted local
/// profile. Recheck exact identity/revision/selection after IPC and publish via the same CAS.
pub(crate) fn save_runtime_preset(
    root: &Path,
    target: &RuntimeSaveTarget,
    preset: &Preset,
) -> Result<LocalSnapshot, LocalError> {
    if preset.schema_version() != gge_presets::SCHEMA_VERSION {
        return Err(LocalError::Invalid);
    }
    let (store, current, id) = runtime_target(root, target)?;
    let CatalogState::Catalog(mut catalog) = current.state else {
        return Err(LocalError::Unavailable);
    };
    let before = catalog.clone();
    catalog.save(id, preset).map_err(catalog_error)?;
    if before == catalog {
        // A no-op is still a receipt for the exact observed local revision, not
        // a claim about a newer writer. Re-read before returning unchanged.
        let after = store
            .catalog_snapshot()
            .map_err(|_| LocalError::Superseded)?;
        if after.version != current.version {
            return Err(LocalError::Conflict);
        }
        return local_snapshot(&store, after, "unchanged", None);
    }
    finish_saved(
        &store,
        store
            .save_catalog(current.version, &catalog)
            .map_err(storage_error)?,
    )
}

fn change(catalog: &mut Catalog, operation: Operation) -> Result<(), LocalError> {
    match operation {
        Operation::Select { profile } => {
            catalog.select(profile_id(&profile)?).map_err(catalog_error)
        }
        Operation::Create { name } => {
            check_name(&name)?;
            catalog.create(&name).map_err(catalog_error)?;
            Ok(())
        }
        Operation::Duplicate { profile, name } => {
            check_name(&name)?;
            catalog
                .duplicate(profile_id(&profile)?, &name)
                .map_err(catalog_error)?;
            Ok(())
        }
        Operation::Rename { profile, name } => {
            check_name(&name)?;
            catalog
                .rename(profile_id(&profile)?, &name)
                .map_err(catalog_error)
        }
        Operation::Save { profile, json } => {
            check_bytes(&json)?;
            let preset = Preset::from_json(json.as_bytes()).map_err(|_| LocalError::Invalid)?;
            catalog
                .save(profile_id(&profile)?, &preset)
                .map_err(catalog_error)
        }
        Operation::Import { json } => {
            check_bytes(&json)?;
            catalog.import(json.as_bytes()).map_err(catalog_error)?;
            Ok(())
        }
        Operation::CreateSafetyProfileAndSelect => {
            use gge_presets::{
                BuiltinProfile,
                parameter_edit::{Setting, Value},
            };
            // The catalogue's immutable Natural preset is verified and v2.
            // Construct a completely separate validated request, not a change
            // to any existing profile, original or the active user draft.
            let mut safety = catalog
                .profile(ProfileId::Builtin(BuiltinProfile::Natural))
                .ok_or(LocalError::Unavailable)?
                .current
                .with_name("GGE Local Safe Mode")
                .map_err(|_| LocalError::Invalid)?
                .with_setting(Setting::Master, Value::Bool(false))
                .map_err(|_| LocalError::Invalid)?;
            for effect in EffectId::ALL {
                safety = safety
                    .with_setting(Setting::Enabled(effect), Value::Bool(false))
                    .map_err(|_| LocalError::Invalid)?;
            }
            let bytes = safety.to_json().map_err(|_| LocalError::Invalid)?;
            let id = catalog.import(&bytes).map_err(catalog_error)?;
            // Both changes stay in this in-memory catalogue. edit_local
            // publishes them together in its single exact native CAS; any
            // error discards this local copy, never a partial new profile.
            catalog.select(id).map_err(catalog_error)
        }
        Operation::MoveCustom {
            profile,
            adjacent,
            up,
            ..
        } => catalog
            .move_custom(profile_id(&profile)?, profile_id(&adjacent)?, up)
            .map_err(catalog_error),
        Operation::Reset { profile } => catalog.reset(profile_id(&profile)?).map_err(catalog_error),
        Operation::ResetEffect { profile, effect } => catalog
            .reset_effect(profile_id(&profile)?, effect_id(&effect)?)
            .map_err(catalog_error),
        Operation::Migrate { profile } => catalog
            .migrate(profile_id(&profile)?)
            .map_err(catalog_error),
        Operation::InitializeCatalog | Operation::Rollback { .. } => Err(LocalError::Invalid),
    }
}

pub(crate) fn recover_local(
    root: &Path,
    profile: Option<&str>,
) -> Result<RecoveryExport, LocalError> {
    let reader = RecoveryReader::open_managed_in_app_data(root).map_err(storage_error)?;
    let snapshot = reader.last_good().map_err(storage_error)?;
    recovery_projection(snapshot.version.revision(), snapshot.state, profile)
}
fn recovery_projection(
    revision: u16,
    state: CatalogState,
    profile: Option<&str>,
) -> Result<RecoveryExport, LocalError> {
    let mut result = RecoveryExport {
        schema_version: PROTOCOL_VERSION,
        revision,
        selected_profile: None,
        profiles: Vec::new(),
        current_json: None,
        original_json: None,
        read_only: true,
    };
    match state {
        CatalogState::Empty => {
            if profile.is_some() {
                return Err(LocalError::Invalid);
            }
        }
        CatalogState::Legacy(preset) => {
            if profile.is_some() {
                return Err(LocalError::Invalid);
            }
            let raw = json(&preset)?;
            result.current_json = Some(raw.clone());
            result.original_json = Some(raw);
        }
        CatalogState::Catalog(catalog) => {
            let selected = match profile {
                Some(raw) => profile_id(raw)?,
                None => catalog.active(),
            };
            let compared = catalog.compare(selected).map_err(catalog_error)?;
            result.selected_profile = Some(selected.as_token());
            result.profiles = catalog
                .profiles()
                .into_iter()
                .map(|p| ProfileRow {
                    id: p.id.as_token(),
                    name: p.current.name().to_owned(),
                    schema_version: p.current.schema_version(),
                    builtin: matches!(p.id, ProfileId::Builtin(_)),
                })
                .collect();
            result.current_json = Some(text_bytes(
                catalog.export(selected).map_err(catalog_error)?,
            )?);
            result.original_json = Some(json(compared.original)?);
        }
    }
    Ok(result)
}

/// Internal read-only preview; never part of the external JSON edit grammar.
/// Store identity is retained for UI binding only, not displayed or exported.
#[derive(Clone, Debug)]
pub(crate) struct HistoryPreview {
    pub(crate) store: String,
    pub(crate) current_revision: u16,
    pub(crate) current_mode: &'static str,
    pub(crate) current_profile_count: usize,
    pub(crate) absent_profiles: Vec<String>,
    pub(crate) historical: RecoveryExport,
    restore: HistoricalRestoreReceipt,
}
fn same_preview_receipt(expected: &LocalSnapshot, actual: &LocalSnapshot) -> bool {
    expected.schema_version == actual.schema_version
        && expected.store_id == actual.store_id
        && expected.revision == actual.revision
        && expected.mode == actual.mode
        && expected.active_profile == actual.active_profile
        && expected.profiles == actual.profiles
        && expected.current_json == actual.current_json
        && expected.original_json == actual.original_json
}
/// Internal byte-exact full catalogue receipt. Keeping both canonical
/// documents for the ordered bounded rows avoids typed float equality
/// (notably signed zero) and logical Version alone collapsing a change.
#[derive(Eq, PartialEq)]
struct CanonicalSavedRow {
    row: ProfileRow,
    current: String,
    original: String,
}
pub(crate) struct InactiveSavedPreview {
    store: String,
    revision: u16,
    active: String,
    pub(crate) row: ProfileRow,
    canonical: Vec<CanonicalSavedRow>,
    current: crate::preset_files::PresetFile,
    original: crate::preset_files::PresetFile,
}
impl InactiveSavedPreview {
    pub(crate) fn file(
        &self,
        source: crate::preset_files::SavedSource,
    ) -> &crate::preset_files::PresetFile {
        match source {
            crate::preset_files::SavedSource::Current => &self.current,
            crate::preset_files::SavedSource::Original => &self.original,
        }
    }

    pub(crate) fn matches_binding(&self, binding: &crate::preset_files::InactiveBinding) -> bool {
        self.store == binding.catalogue.store
            && self.revision == binding.catalogue.revision
            && self.active == binding.catalogue.profile
            && self.row == binding.row
            && self
                .canonical
                .iter()
                .map(|r| &r.row)
                .eq(binding.rows.iter())
            && self
                .canonical
                .iter()
                .find(|r| r.row.id == self.active)
                .is_some_and(|active| {
                    active.current == binding.active_current
                        && active.original == binding.active_original
                })
    }

    fn same_source(&self, fresh: &Self) -> bool {
        self.store == fresh.store
            && self.revision == fresh.revision
            && self.active == fresh.active
            && self.row == fresh.row
            && self.canonical == fresh.canonical
            && self.current.bytes() == fresh.current.bytes()
            && self.original.bytes() == fresh.original.bytes()
    }
}

/// Read an existing healthy logical store only. The full actual current
/// catalogue is qualified against the displayed active receipt. Only the
/// requested inactive row's canonical pair is exposed to the UI/writer.
fn read_inactive_saved_once(
    root: &Path,
    expected: &LocalSnapshot,
    row: &ProfileRow,
) -> Result<InactiveSavedPreview, LocalError> {
    let active = expected
        .active_profile
        .as_ref()
        .ok_or(LocalError::Invalid)?;
    if expected.mode != "catalog"
        || active == &row.id
        || expected.profiles.iter().find(|r| r.id == row.id) != Some(row)
    {
        return Err(LocalError::Conflict);
    }
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != expected.store_id {
        return Err(LocalError::Conflict);
    }
    let snapshot = store.catalog_snapshot().map_err(storage_error)?;
    if snapshot.version.revision() != expected.revision {
        return Err(LocalError::Conflict);
    }
    let CatalogState::Catalog(catalog) = &snapshot.state else {
        return Err(LocalError::Conflict);
    };
    let mut canonical = Vec::new();
    for profile in catalog.profiles() {
        let observed = ProfileRow {
            id: profile.id.as_token(),
            name: profile.current.name().to_owned(),
            schema_version: profile.current.schema_version(),
            builtin: matches!(profile.id, ProfileId::Builtin(_)),
        };
        let current = text_bytes(catalog.export(profile.id).map_err(catalog_error)?)?;
        let original = json(profile.original)?;
        canonical.push(CanonicalSavedRow {
            row: observed,
            current,
            original,
        });
    }
    let actual = local_snapshot(&store, snapshot, "loaded", None)?;
    if !same_preview_receipt(expected, &actual) {
        return Err(LocalError::Conflict);
    }
    let target = canonical
        .iter()
        .find(|r| r.row == *row)
        .ok_or(LocalError::Conflict)?;
    let current = crate::preset_files::PresetFile::from_saved(&target.current)
        .ok_or(LocalError::Unavailable)?;
    let original = crate::preset_files::PresetFile::from_saved(&target.original)
        .ok_or(LocalError::Unavailable)?;
    Ok(InactiveSavedPreview {
        store: actual.store_id,
        revision: actual.revision,
        active: active.clone(),
        row: row.clone(),
        canonical,
        current,
        original,
    })
}

pub(crate) fn preview_inactive_saved_local(
    root: &Path,
    expected: &LocalSnapshot,
    row: &ProfileRow,
) -> Result<InactiveSavedPreview, LocalError> {
    let reviewed = read_inactive_saved_once(root, expected, row)?;
    requalify_inactive_saved_local(root, expected, &reviewed)?;
    Ok(reviewed)
}

/// Fresh actual existing-only reopen immediately before the existing
/// guarded Documents writer. It verifies logical canonical identity, not
/// physical store continuity or an atomic latest-at-write guarantee.
pub(crate) fn requalify_inactive_saved_local(
    root: &Path,
    expected: &LocalSnapshot,
    reviewed: &InactiveSavedPreview,
) -> Result<(), LocalError> {
    let fresh = read_inactive_saved_once(root, expected, &reviewed.row)?;
    if !reviewed.same_source(&fresh) {
        return Err(LocalError::Conflict);
    }
    Ok(())
}

/// A healthy, existing managed store is required. Recheck the retained store
/// version and exact displayed current receipt against the actual store, then
/// read one earlier validated record. Reopen current managed identity after
/// the read too; no `open_local` (which can initialize) or write command.
pub(crate) fn preview_local(
    root: &Path,
    expected: &LocalSnapshot,
    revision: u16,
) -> Result<HistoryPreview, LocalError> {
    if revision == 0 || revision >= expected.revision || expected.revision > MAX_REVISIONS {
        return Err(LocalError::Invalid);
    }
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != expected.store_id {
        return Err(LocalError::Conflict);
    }
    let snapshot = store.catalog_snapshot().map_err(storage_error)?;
    let version = snapshot.version;
    let actual = local_snapshot(&store, snapshot, "loaded", None)?;
    if !same_preview_receipt(expected, &actual) {
        return Err(LocalError::Conflict);
    }
    let (state, restore) = store
        .preview_revision_for_restore(version, revision)
        .map_err(storage_error)?;
    let historical = recovery_projection(revision, state, None)?;
    let reopened = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if reopened.identity() != store.identity() {
        return Err(LocalError::Conflict);
    }
    let snapshot = reopened.catalog_snapshot().map_err(storage_error)?;
    if snapshot.version != version
        || !same_preview_receipt(
            expected,
            &local_snapshot(&reopened, snapshot, "loaded", None)?,
        )
    {
        return Err(LocalError::Conflict);
    }
    let absent_profiles = actual
        .profiles
        .iter()
        .filter(|row| !historical.profiles.iter().any(|prior| prior.id == row.id))
        .map(|row| row.name.clone())
        .collect();
    Ok(HistoryPreview {
        store: actual.store_id,
        current_revision: actual.revision,
        current_mode: actual.mode,
        current_profile_count: actual.profiles.len(),
        absent_profiles,
        historical,
        restore,
    })
}

/// Desktop confirmation only. Reopen the existing managed identity and bind
/// the exact displayed current receipt before requalifying the full native
/// records and publishing exactly one new revision. No JSON edit command.
pub(crate) fn restore_local(
    root: &Path,
    expected: &LocalSnapshot,
    preview: &HistoryPreview,
) -> Result<LocalSnapshot, LocalError> {
    if preview.store != expected.store_id || preview.current_revision != expected.revision {
        return Err(LocalError::Conflict);
    }
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != expected.store_id {
        return Err(LocalError::Conflict);
    }
    let actual = local_snapshot(
        &store,
        store.catalog_snapshot().map_err(storage_error)?,
        "loaded",
        None,
    )?;
    if !same_preview_receipt(expected, &actual) {
        return Err(LocalError::Conflict);
    }
    finish_saved(
        &store,
        store
            .rollback_confirmed(&preview.restore)
            .map_err(storage_error)?,
    )
}

/// The local UI receives only the closed reviewed identity/name and an
/// opaque one-use physical-root receipt. No new JSON editing operation.
pub(crate) struct RemovalPreview {
    pub(crate) store: String,
    pub(crate) revision: u16,
    pub(crate) active_profile: String,
    pub(crate) profile: String,
    pub(crate) name: String,
    receipt: InactiveRemovalReceipt,
}
pub(crate) fn preview_removal_local(
    root: &Path,
    expected: &LocalSnapshot,
    profile: &str,
    name: &str,
) -> Result<RemovalPreview, LocalError> {
    let active = expected
        .active_profile
        .as_ref()
        .ok_or(LocalError::Invalid)?;
    if expected.mode != "catalog" || active == profile {
        return Err(LocalError::Invalid);
    }
    let row = expected
        .profiles
        .iter()
        .find(|row| row.id == profile)
        .ok_or(LocalError::Invalid)?;
    if row.builtin {
        return Err(LocalError::ImmutableBuiltin);
    }
    if row.name != name {
        return Err(LocalError::Conflict);
    }
    let id = profile_id(profile)?;
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != expected.store_id {
        return Err(LocalError::Conflict);
    }
    let version = store.catalog_snapshot().map_err(storage_error)?.version;
    if version.revision() != expected.revision {
        return Err(LocalError::Conflict);
    }
    let (state, receipt) = store
        .preview_inactive_custom_removal(version, id, name)
        .map_err(storage_error)?;
    let actual = local_snapshot(&store, CatalogSnapshot { version, state }, "loaded", None)?;
    if !same_preview_receipt(expected, &actual) {
        return Err(LocalError::Conflict);
    }
    Ok(RemovalPreview {
        store: actual.store_id,
        revision: actual.revision,
        active_profile: active.clone(),
        profile: profile.to_owned(),
        name: name.to_owned(),
        receipt,
    })
}

pub(crate) fn confirm_removal_local(
    root: &Path,
    expected: &LocalSnapshot,
    preview: RemovalPreview,
) -> Result<LocalSnapshot, LocalError> {
    if preview.store != expected.store_id
        || preview.revision != expected.revision
        || expected.active_profile.as_ref() != Some(&preview.active_profile)
    {
        return Err(LocalError::Conflict);
    }
    let store = Store::reopen_managed_in_app_data(root).map_err(storage_error)?;
    if token(&store) != expected.store_id {
        return Err(LocalError::Conflict);
    }
    let actual = local_snapshot(
        &store,
        store.catalog_snapshot().map_err(storage_error)?,
        "loaded",
        None,
    )?;
    if !same_preview_receipt(expected, &actual) {
        return Err(LocalError::Conflict);
    }
    finish_saved(
        &store,
        store
            .remove_inactive_custom_confirmed(preview.receipt)
            .map_err(storage_error)?,
    )
}

#[cfg(test)]
mod tests;
