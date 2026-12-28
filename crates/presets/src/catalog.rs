//! Bounded offline profiles. Identity is independent of the display label; only custom
//! profiles can be edited. The original snapshot is kept separately from current intent.
use crate::{BuiltinProfile, EffectId, MAX_DOCUMENT_BYTES, Preset};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const MAX_CUSTOM_PROFILES: usize = 32;
const CATALOG_MAGIC: &[u8] = b"GGE catalog record 1\n";
const BUNDLE_DIGEST_BYTES: usize = 32;
const BUNDLE_DOMAIN: &[u8] = b"GGE catalog v1 builtin intent\0";
const MAX_TOKEN_BYTES: usize = 39; // "custom:" + 32 hexadecimal characters
pub(crate) const MAX_CATALOG_BYTES: usize = CATALOG_MAGIC.len()
    + BUNDLE_DIGEST_BYTES
    + 1
    + MAX_TOKEN_BYTES
    + 2
    + MAX_CUSTOM_PROFILES * (16 + 8 + 2 * MAX_DOCUMENT_BYTES);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileId {
    Builtin(BuiltinProfile),
    Custom(Uuid),
}
impl ProfileId {
    pub fn as_token(self) -> String {
        match self {
            Self::Builtin(profile) => format!("builtin:{}", profile.as_str()),
            Self::Custom(id) => format!("custom:{}", id.simple()),
        }
    }
    pub fn parse(token: &str) -> Option<Self> {
        if token.len() > MAX_TOKEN_BYTES {
            return None;
        }
        if let Some(raw) = token.strip_prefix("builtin:") {
            let profile = Self::Builtin(BuiltinProfile::parse(raw)?);
            return (profile.as_token() == token).then_some(profile);
        }
        let raw = token.strip_prefix("custom:")?;
        let id = Uuid::parse_str(raw).ok()?;
        let profile = Self::Custom(id);
        (valid_id(id) && profile.as_token() == token).then_some(profile)
    }
}
fn valid_id(id: Uuid) -> bool {
    let raw = id.as_bytes();
    raw[6] >> 4 == 4 && raw[8] & 0xc0 == 0x80
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogError {
    MissingProfile,
    ImmutableBuiltin,
    Capacity,
    InvalidPreset(crate::Error),
    CorruptRecord,
}
impl From<crate::Error> for CatalogError {
    fn from(error: crate::Error) -> Self {
        Self::InvalidPreset(error)
    }
}
impl std::fmt::Display for CatalogError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingProfile => out.write_str("unknown profile identity"),
            Self::ImmutableBuiltin => out.write_str("built-in profiles are immutable"),
            Self::Capacity => out.write_str("custom profile capacity exhausted"),
            Self::InvalidPreset(error) => std::fmt::Display::fmt(error, out),
            Self::CorruptRecord => out.write_str("invalid internal profile record"),
        }
    }
}
impl std::error::Error for CatalogError {}

#[derive(Clone, PartialEq)]
struct Custom {
    id: Uuid,
    original: Preset,
    current: Preset,
}

/// A read-only profile comparison. Built-ins have the same original and current snapshot.
#[derive(Clone, Copy)]
pub struct Profile<'a> {
    pub id: ProfileId,
    pub original: &'a Preset,
    pub current: &'a Preset,
}

#[derive(Clone, PartialEq)]
pub struct Catalog {
    builtins: Box<[Preset; 3]>,
    customs: Vec<Custom>,
    active: ProfileId,
}

fn index(builtin: BuiltinProfile) -> usize {
    match builtin {
        BuiltinProfile::Natural => 0,
        BuiltinProfile::Cinematic => 1,
        BuiltinProfile::Performance => 2,
    }
}
impl Catalog {
    /// Verified bundled defaults, not a fallback for corrupt or missing history.
    pub fn default_verified() -> Result<Self, CatalogError> {
        Ok(Self {
            builtins: Box::new([
                Preset::builtin(BuiltinProfile::Natural)?,
                Preset::builtin(BuiltinProfile::Cinematic)?,
                Preset::builtin(BuiltinProfile::Performance)?,
            ]),
            customs: Vec::new(),
            active: ProfileId::Builtin(BuiltinProfile::Natural),
        })
    }
    /// Explicit conversion of the current single-preset record. Retain the source snapshot
    /// as original for compare/reset; the selected custom's current intent becomes v2.
    pub fn from_legacy(preset: &Preset) -> Result<Self, CatalogError> {
        let mut catalog = Self::default_verified()?;
        let id = catalog.insert(preset.clone(), preset.migrate_v2())?;
        catalog.active = id;
        Ok(catalog)
    }
    pub fn active(&self) -> ProfileId {
        self.active
    }
    pub fn active_preset(&self) -> &Preset {
        self.profile(self.active)
            .expect("validated selection")
            .current
    }
    pub fn profile(&self, id: ProfileId) -> Option<Profile<'_>> {
        match id {
            ProfileId::Builtin(builtin) => {
                let preset = &self.builtins[index(builtin)];
                Some(Profile {
                    id,
                    original: preset,
                    current: preset,
                })
            }
            ProfileId::Custom(id) => self.customs.iter().find(|c| c.id == id).map(|c| Profile {
                id: ProfileId::Custom(id),
                original: &c.original,
                current: &c.current,
            }),
        }
    }
    pub fn profiles(&self) -> Vec<Profile<'_>> {
        BuiltinProfile::ALL
            .into_iter()
            .map(|b| {
                self.profile(ProfileId::Builtin(b))
                    .expect("verified builtin")
            })
            .chain(self.customs.iter().map(|c| Profile {
                id: ProfileId::Custom(c.id),
                original: &c.original,
                current: &c.current,
            }))
            .collect()
    }
    pub fn select(&mut self, id: ProfileId) -> Result<(), CatalogError> {
        self.profile(id).ok_or(CatalogError::MissingProfile)?;
        self.active = id;
        Ok(())
    }
    fn insert(&mut self, original: Preset, current: Preset) -> Result<ProfileId, CatalogError> {
        if self.customs.len() >= MAX_CUSTOM_PROFILES {
            return Err(CatalogError::Capacity);
        }
        // Bound retries even in the astronomically unlikely event of UUID collisions.
        for _ in 0..8 {
            let id = Uuid::new_v4();
            if self.customs.iter().all(|c| c.id != id) {
                self.customs.push(Custom {
                    id,
                    original,
                    current,
                });
                return Ok(ProfileId::Custom(id));
            }
        }
        Err(CatalogError::Capacity)
    }
    fn custom_mut(&mut self, id: ProfileId) -> Result<&mut Custom, CatalogError> {
        let ProfileId::Custom(id) = id else {
            return Err(CatalogError::ImmutableBuiltin);
        };
        self.customs
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or(CatalogError::MissingProfile)
    }
    /// Move only between two adjacent custom identities in the requested direction.
    /// The immutable built-in prefix, active identity and both documents stay unchanged.
    pub fn move_custom(
        &mut self,
        profile: ProfileId,
        adjacent: ProfileId,
        up: bool,
    ) -> Result<(), CatalogError> {
        let (ProfileId::Custom(id), ProfileId::Custom(neighbor)) = (profile, adjacent) else {
            return Err(CatalogError::ImmutableBuiltin);
        };
        let position = self
            .customs
            .iter()
            .position(|c| c.id == id)
            .ok_or(CatalogError::MissingProfile)?;
        let other = if up {
            position.checked_sub(1)
        } else {
            position.checked_add(1)
        }
        .ok_or(CatalogError::MissingProfile)?;
        if self.customs.get(other).is_none_or(|c| c.id != neighbor) {
            return Err(CatalogError::MissingProfile);
        }
        self.customs.swap(position, other);
        Ok(())
    }

    /// New custom from Natural. Explicitly select it separately if desired.
    pub fn create(&mut self, name: &str) -> Result<ProfileId, CatalogError> {
        self.duplicate(ProfileId::Builtin(BuiltinProfile::Natural), name)
    }
    /// Copy the source's current intent; the duplicate has its own new original snapshot.
    pub fn duplicate(&mut self, id: ProfileId, name: &str) -> Result<ProfileId, CatalogError> {
        let preset = self
            .profile(id)
            .ok_or(CatalogError::MissingProfile)?
            .current
            .with_name(name)?;
        self.insert(preset.clone(), preset)
    }
    /// Import validated external JSON as a new custom profile, retaining its source schema.
    pub fn import(&mut self, bytes: &[u8]) -> Result<ProfileId, CatalogError> {
        let preset = Preset::from_json(bytes)?;
        self.insert(preset.clone(), preset)
    }
    pub fn rename(&mut self, id: ProfileId, name: &str) -> Result<(), CatalogError> {
        let custom = self.custom_mut(id)?;
        custom.current = custom.current.with_name(name)?;
        Ok(())
    }
    /// Update intent without changing identity, display label, or original baseline.
    pub fn save(&mut self, id: ProfileId, preset: &Preset) -> Result<(), CatalogError> {
        let custom = self.custom_mut(id)?;
        if preset.schema_version() != custom.current.schema_version() {
            return Err(CatalogError::InvalidPreset(
                crate::Error::UnsupportedVersion,
            ));
        }
        custom.current = preset.with_name(custom.current.name())?;
        Ok(())
    }
    /// Only explicit migration changes imported current intent from v1 to v2.
    pub fn migrate(&mut self, id: ProfileId) -> Result<(), CatalogError> {
        let custom = self.custom_mut(id)?;
        custom.current = custom.current.migrate_v2();
        Ok(())
    }
    /// Restore the original intent and retain the current display label; if already migrated,
    /// stay on v2 while retaining the original source snapshot for comparison.
    pub fn reset(&mut self, id: ProfileId) -> Result<(), CatalogError> {
        let custom = self.custom_mut(id)?;
        let preset = if custom.current.schema_version() > custom.original.schema_version() {
            custom.original.migrate_v2()
        } else {
            custom.original.clone()
        };
        custom.current = preset.with_name(custom.current.name())?;
        Ok(())
    }
    pub fn reset_effect(&mut self, id: ProfileId, effect: EffectId) -> Result<(), CatalogError> {
        let custom = self.custom_mut(id)?;
        custom.current = custom.current.reset_effect(effect, &custom.original)?;
        Ok(())
    }
    pub fn export(&self, id: ProfileId) -> Result<Vec<u8>, CatalogError> {
        Ok(self
            .profile(id)
            .ok_or(CatalogError::MissingProfile)?
            .current
            .to_json()?)
    }
    pub fn compare(&self, id: ProfileId) -> Result<Profile<'_>, CatalogError> {
        self.profile(id).ok_or(CatalogError::MissingProfile)
    }

    /// Construct the one permitted removal: an inactive custom only. The
    /// active selection, builtins and all other original/current records are
    /// cloned unchanged. Ordinary catalogue saves still reject erasure.
    pub(crate) fn without_inactive_custom(&self, profile: ProfileId) -> Option<Self> {
        let ProfileId::Custom(id) = profile else {
            return None;
        };
        if self.active == profile {
            return None;
        }
        let position = self.customs.iter().position(|custom| custom.id == id)?;
        let mut next = self.clone();
        next.customs.remove(position);
        Some(next)
    }

    /// Ordinary updates may add or edit profiles but cannot erase existing IDs, replace their
    /// original baseline, or downgrade their current schema. Full historical replacement is
    /// intentionally available only through the store's explicit rollback operation;
    /// single inactive-custom removal has its own separate, narrow CAS.
    pub(crate) fn preserves_profiles(&self, previous: &Self) -> bool {
        self.builtins == previous.builtins
            && previous.customs.iter().all(|before| {
                self.customs.iter().any(|after| {
                    after.id == before.id
                        && after.original == before.original
                        && after.current.schema_version() >= before.current.schema_version()
                })
            })
    }

    /// Bind the record to the exact ordered validated builtin intent (all three profiles,
    /// including those not selected). Canonical JSON length framing prevents ambiguous
    /// concatenation; this generation digest is not authentication against local tampering.
    /// Keep version 1's verified bundle available for its decoder, or introduce explicit
    /// versioned migration; never reinterpret an old record using a new template bundle.
    fn bundle_digest(&self) -> Result<[u8; BUNDLE_DIGEST_BYTES], CatalogError> {
        let mut digest = Sha256::new();
        digest.update(BUNDLE_DOMAIN);
        for profile in BuiltinProfile::ALL {
            let name = profile.as_str().as_bytes();
            let json = self.builtins[index(profile)].to_json()?;
            if json.len() > MAX_DOCUMENT_BYTES {
                return Err(CatalogError::CorruptRecord);
            }
            digest.update((name.len() as u32).to_le_bytes());
            digest.update(name);
            digest.update((json.len() as u32).to_le_bytes());
            digest.update(json);
        }
        Ok(digest.finalize().into())
    }

    /// Separate internal record, never accepted as an external preset. Version 1 binds
    /// immutable verified templates by content generation and stores only mutable profiles.
    pub(crate) fn is_record(raw: &[u8]) -> bool {
        raw.starts_with(CATALOG_MAGIC)
    }
    pub(crate) fn encode_record(&self) -> Result<Vec<u8>, CatalogError> {
        let mut raw = CATALOG_MAGIC.to_vec();
        raw.extend(self.bundle_digest()?);
        let token = self.active.as_token();
        raw.push(token.len() as u8);
        raw.extend(token.as_bytes());
        raw.extend((self.customs.len() as u16).to_le_bytes());
        for custom in &self.customs {
            raw.extend(custom.id.as_bytes());
            for preset in [&custom.original, &custom.current] {
                let json = preset.to_json()?;
                if json.len() > MAX_DOCUMENT_BYTES {
                    return Err(CatalogError::CorruptRecord);
                }
                raw.extend((json.len() as u32).to_le_bytes());
                raw.extend(json);
            }
        }
        if raw.len() > MAX_CATALOG_BYTES {
            return Err(CatalogError::CorruptRecord);
        }
        Ok(raw)
    }
    pub(crate) fn decode_record(raw: &[u8]) -> Result<Self, CatalogError> {
        if raw.len() > MAX_CATALOG_BYTES {
            return Err(CatalogError::CorruptRecord);
        }
        let mut raw = raw
            .strip_prefix(CATALOG_MAGIC)
            .ok_or(CatalogError::CorruptRecord)?;
        let expected_bundle = take_array::<BUNDLE_DIGEST_BYTES>(&mut raw)?;
        let mut catalog = Self::default_verified()?;
        if catalog.bundle_digest()? != expected_bundle {
            return Err(CatalogError::CorruptRecord);
        }
        let [token_len] = take_array::<1>(&mut raw)?;
        let token = std::str::from_utf8(take(&mut raw, token_len as usize)?)
            .map_err(|_| CatalogError::CorruptRecord)?;
        let id = ProfileId::parse(token).ok_or(CatalogError::CorruptRecord)?;
        let count = u16::from_le_bytes(take_array::<2>(&mut raw)?) as usize;
        if count > MAX_CUSTOM_PROFILES {
            return Err(CatalogError::CorruptRecord);
        }
        for _ in 0..count {
            let uuid = Uuid::from_bytes(take_array::<16>(&mut raw)?);
            if !valid_id(uuid) || catalog.customs.iter().any(|c| c.id == uuid) {
                return Err(CatalogError::CorruptRecord);
            }
            let original = take_preset(&mut raw)?;
            let current = take_preset(&mut raw)?;
            if current.schema_version() < original.schema_version() {
                return Err(CatalogError::CorruptRecord);
            }
            catalog.customs.push(Custom {
                id: uuid,
                original,
                current,
            });
        }
        if !raw.is_empty() || catalog.profile(id).is_none() {
            return Err(CatalogError::CorruptRecord);
        }
        catalog.active = id;
        Ok(catalog)
    }
}
fn take<'a>(raw: &mut &'a [u8], len: usize) -> Result<&'a [u8], CatalogError> {
    let (front, remaining) = raw
        .split_at_checked(len)
        .ok_or(CatalogError::CorruptRecord)?;
    *raw = remaining;
    Ok(front)
}
fn take_array<const N: usize>(raw: &mut &[u8]) -> Result<[u8; N], CatalogError> {
    take(raw, N)?
        .try_into()
        .map_err(|_| CatalogError::CorruptRecord)
}
fn take_preset(raw: &mut &[u8]) -> Result<Preset, CatalogError> {
    let len = u32::from_le_bytes(take_array::<4>(raw)?) as usize;
    if len > MAX_DOCUMENT_BYTES {
        return Err(CatalogError::CorruptRecord);
    }
    Ok(Preset::from_json(take(raw, len)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &[u8] = br#"{"schema_version":1,"preset_name":"Imported","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#;

    #[test]
    fn immutable_templates_stable_custom_ids_and_current_original_snapshots() {
        let mut catalog = Catalog::default_verified().unwrap();
        let natural = ProfileId::Builtin(BuiltinProfile::Natural);
        assert_eq!(catalog.active(), natural);
        let template = catalog.active_preset().clone();
        assert_eq!(catalog.profiles().len(), 3);
        for builtin in BuiltinProfile::ALL {
            let id = ProfileId::Builtin(builtin);
            let bytes = catalog.export(id).unwrap();
            assert_eq!(
                catalog.rename(id, "No"),
                Err(CatalogError::ImmutableBuiltin)
            );
            assert_eq!(
                catalog.save(id, &template),
                Err(CatalogError::ImmutableBuiltin)
            );
            assert_eq!(catalog.reset(id), Err(CatalogError::ImmutableBuiltin));
            assert_eq!(
                catalog.reset_effect(id, EffectId::G01),
                Err(CatalogError::ImmutableBuiltin)
            );
            assert_eq!(catalog.migrate(id), Err(CatalogError::ImmutableBuiltin));
            assert_eq!(catalog.export(id).unwrap(), bytes);
        }
        let a = catalog.create("Same").unwrap();
        let b = catalog.duplicate(a, "Same").unwrap();
        assert_ne!(a, b);
        assert_eq!(catalog.profile(a).unwrap().current.name(), "Same");
        assert_eq!(catalog.active(), natural);
        for id in [natural, a, b] {
            assert_eq!(ProfileId::parse(&id.as_token()), Some(id));
        }
        assert!(ProfileId::parse("custom:00000000000000000000000000000000").is_none());
        assert!(ProfileId::parse("builtin:Natural").is_none());
        assert!(ProfileId::parse("../foreign").is_none());
        let before = catalog.compare(a).unwrap().original.clone();
        catalog.select(a).unwrap();
        catalog.rename(a, "Новое").unwrap();
        let cinematic = Preset::builtin(BuiltinProfile::Cinematic).unwrap();
        catalog.save(a, &cinematic).unwrap();
        let changed = catalog.compare(a).unwrap();
        assert_eq!(changed.current.name(), "Новое");
        assert_eq!(changed.current.look(), cinematic.look());
        assert!(changed.original == &before);
        assert_eq!(catalog.active(), a);
        assert_eq!(catalog.profile(b).unwrap().current.name(), "Same");
        catalog.reset(a).unwrap();
        assert!(catalog.active_preset() == &before.with_name("Новое").unwrap());
        assert!(catalog.profile(natural).unwrap().current == &template);
        let raw = catalog.encode_record().unwrap();
        assert!(Preset::from_json(&raw).is_err());
        assert!(Catalog::decode_record(&raw).unwrap() == catalog);
        let mut reordered = catalog.clone();
        assert_eq!(
            reordered.move_custom(a, natural, true),
            Err(CatalogError::ImmutableBuiltin)
        );
        assert_eq!(
            reordered.move_custom(a, b, true),
            Err(CatalogError::MissingProfile)
        );
        reordered.move_custom(a, b, false).unwrap();
        assert_eq!(reordered.active(), a);
        assert!(reordered.preserves_profiles(&catalog));
        assert_eq!(reordered.profiles()[3].id, b);
        assert_eq!(reordered.profiles()[4].id, a);
        assert!(Catalog::decode_record(&reordered.encode_record().unwrap()).unwrap() == reordered);
        reordered.move_custom(a, b, true).unwrap();
        assert_eq!(reordered.encode_record().unwrap(), raw);
        assert!(catalog.without_inactive_custom(a).is_none());
        assert!(catalog.without_inactive_custom(natural).is_none());
        let removed = catalog.without_inactive_custom(b).unwrap();
        assert_eq!(removed.active(), a);
        assert!(removed.profile(b).is_none());
        assert!(removed.without_inactive_custom(b).is_none());
        assert!(!removed.preserves_profiles(&catalog));
        for profile in catalog
            .profiles()
            .into_iter()
            .filter(|profile| profile.id != b)
        {
            let retained = removed.profile(profile.id).unwrap();
            assert!(retained.original == profile.original && retained.current == profile.current);
        }
        assert!(catalog.encode_record().unwrap() == raw);
    }

    #[test]
    fn source_version_changes_only_on_explicit_migration_and_effect_reset_is_local() {
        let mut catalog = Catalog::default_verified().unwrap();
        let id = catalog.import(V1).unwrap();
        let old = catalog.export(id).unwrap();
        assert_eq!(
            catalog.compare(id).unwrap().current.schema_version(),
            crate::LEGACY_SCHEMA_VERSION
        );
        assert_eq!(
            catalog.reset_effect(id, EffectId::G01),
            Err(CatalogError::InvalidPreset(
                crate::Error::UnsupportedVersion
            ))
        );
        assert_eq!(
            catalog.save(id, &Preset::from_json(&old).unwrap().migrate_v2()),
            Err(CatalogError::InvalidPreset(
                crate::Error::UnsupportedVersion
            ))
        );
        assert_eq!(catalog.export(id).unwrap(), old);
        catalog.migrate(id).unwrap();
        let migrated = catalog.compare(id).unwrap();
        assert_eq!(
            migrated.original.schema_version(),
            crate::LEGACY_SCHEMA_VERSION
        );
        assert_eq!(migrated.current.schema_version(), crate::SCHEMA_VERSION);
        assert!(migrated.current.master_requested());
        let mut json: serde_json::Value =
            serde_json::from_slice(&catalog.export(id).unwrap()).unwrap();
        json["effects"]["post"]["enabled"] = true.into();
        json["effects"]["ao"]["enabled"] = true.into();
        json["effects"]["ao"]["intensity"] = 0.25.into();
        catalog
            .save(
                id,
                &Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap(),
            )
            .unwrap();
        catalog.reset_effect(id, EffectId::G01).unwrap();
        let current = catalog.compare(id).unwrap().current;
        assert!(!current.effect_intent(EffectId::G01));
        assert!(current.effect_intent(EffectId::G02));
        assert_eq!(current.effects().unwrap().ao.intensity, 0.25);
        assert_eq!(
            catalog.compare(id).unwrap().original.to_json().unwrap(),
            old
        );
        catalog.reset(id).unwrap();
        let current = catalog.compare(id).unwrap().current;
        assert_eq!(current.schema_version(), crate::SCHEMA_VERSION);
        assert!(!current.effect_intent(EffectId::G02));
    }

    #[test]
    fn stored_generation_rejects_tampering_or_a_different_valid_bundle() {
        let original = Catalog::default_verified().unwrap();
        let original_record = original.encode_record().unwrap();
        let original_intent = original.active_preset().to_json().unwrap();
        let digest_start = CATALOG_MAGIC.len();
        let digest_end = digest_start + BUNDLE_DIGEST_BYTES;
        assert_eq!(
            &original_record[digest_start..digest_end],
            &original.bundle_digest().unwrap()
        );
        assert_eq!(
            Catalog::decode_record(&original_record)
                .unwrap()
                .active_preset()
                .to_json()
                .unwrap(),
            original_intent
        );

        let mut tampered = original_record.clone();
        tampered[digest_start] ^= 0x80;
        assert!(matches!(
            Catalog::decode_record(&tampered),
            Err(CatalogError::CorruptRecord)
        ));
        // Prepublication/unbound records must not accidentally decode as the versioned format.
        let mut unbound = original_record.clone();
        unbound.drain(digest_start..digest_end);
        assert!(matches!(
            Catalog::decode_record(&unbound),
            Err(CatalogError::CorruptRecord)
        ));

        // Model a future legitimate bundle with a different validated Natural intent. This
        // record has a well-formed generation and selected builtin token, but the currently
        // verified v1 decoder must not reinterpret it using its own current Natural contents.
        let mut different = original.clone();
        different.builtins[index(BuiltinProfile::Natural)] =
            Preset::builtin(BuiltinProfile::Cinematic)
                .unwrap()
                .with_name("Natural")
                .unwrap();
        assert!(different.active_preset() != original.active_preset());
        assert!(!different.preserves_profiles(&original));
        assert_ne!(
            different.bundle_digest().unwrap(),
            original.bundle_digest().unwrap()
        );
        let other_record = different.encode_record().unwrap();
        assert!(matches!(
            Catalog::decode_record(&other_record),
            Err(CatalogError::CorruptRecord)
        ));

        // A nonselected template is part of the same bundle generation as well.
        let mut nonselected = original.clone();
        nonselected.builtins[index(BuiltinProfile::Performance)] =
            Preset::builtin(BuiltinProfile::Cinematic)
                .unwrap()
                .with_name("Performance")
                .unwrap();
        assert!(nonselected.active_preset() == original.active_preset());
        assert_ne!(
            nonselected.bundle_digest().unwrap(),
            original.bundle_digest().unwrap()
        );
        assert!(matches!(
            Catalog::decode_record(&nonselected.encode_record().unwrap()),
            Err(CatalogError::CorruptRecord)
        ));
        assert!(Catalog::decode_record(&original_record).unwrap() == original);
    }

    #[test]
    fn private_record_bounds_uniqueness_selection_and_payload_validation() {
        let mut catalog = Catalog::default_verified().unwrap();
        let a = catalog.import(V1).unwrap();
        let b = catalog.import(V1).unwrap();
        catalog.select(a).unwrap();
        let raw = catalog.encode_record().unwrap();
        let prefix = CATALOG_MAGIC.len() + BUNDLE_DIGEST_BYTES;
        let count = prefix + 1 + a.as_token().len();
        let first = count + 2;
        let second = first
            + 16
            + 4
            + catalog.export(a).unwrap().len()
            + 4
            + catalog.export(a).unwrap().len();
        for index in 0..raw.len() {
            assert!(Catalog::decode_record(&raw[..index]).is_err());
        }
        let mut bad = raw.clone();
        bad.push(0);
        assert!(Catalog::decode_record(&bad).is_err());
        let mut bad = raw.clone();
        bad[count..count + 2].copy_from_slice(&((MAX_CUSTOM_PROFILES + 1) as u16).to_le_bytes());
        assert!(Catalog::decode_record(&bad).is_err());
        let mut bad = raw.clone();
        bad[second..second + 16].copy_from_slice(&raw[first..first + 16]);
        assert!(Catalog::decode_record(&bad).is_err());
        let mut bad = raw.clone();
        bad[first + 16..first + 20]
            .copy_from_slice(&((MAX_DOCUMENT_BYTES + 1) as u32).to_le_bytes());
        assert!(Catalog::decode_record(&bad).is_err());
        let mut bad = raw.clone();
        let absent = ProfileId::Custom(Uuid::new_v4());
        assert_ne!(absent, a);
        assert_ne!(absent, b);
        bad[prefix + 1..count].copy_from_slice(absent.as_token().as_bytes());
        assert!(Catalog::decode_record(&bad).is_err());
        for _ in 2..MAX_CUSTOM_PROFILES {
            catalog.create("Repeated").unwrap();
        }
        let before = catalog.encode_record().unwrap();
        assert!(before.len() <= MAX_CATALOG_BYTES);
        assert_eq!(catalog.import(V1), Err(CatalogError::Capacity));
        assert_eq!(catalog.encode_record().unwrap(), before);
        assert!(Catalog::decode_record(&before).unwrap() == catalog);
    }
}
