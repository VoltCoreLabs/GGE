//! Local preset storage commands. No runtime IPC, arbitrary path or game access.
use gge_presets::capability::production_gate;
use gge_presets::catalog::{Catalog, CatalogError, ProfileId};
use gge_presets::storage::{
    CatalogSnapshot, CatalogState, Durability, Error as StorageError, MAX_REVISIONS, Receipt,
    RecoveryReader, Store,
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
#[derive(Clone, Debug, Serialize)]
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
    Select { profile: String },
    Create { name: String },
    Duplicate { profile: String, name: String },
    Rename { profile: String, name: String },
    Save { profile: String, json: String },
    Import { json: String },
    Reset { profile: String },
    ResetEffect { profile: String, effect: String },
    Migrate { profile: String },
    Rollback { revision: u16 },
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
    let mut result = RecoveryExport {
        schema_version: PROTOCOL_VERSION,
        revision: snapshot.version.revision(),
        selected_profile: None,
        profiles: Vec::new(),
        current_json: None,
        original_json: None,
        read_only: true,
    };
    match snapshot.state {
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

#[cfg(test)]
mod tests;
