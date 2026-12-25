//! Exact HKCU registration only. No shell, elevation, HKLM, recursive key deletion,
//! arbitrary registry paths or mutation of another product's values. Existing ancestor
//! keys are opened one segment at a time without following symbolic links. Only
//! the exact product leaf and, on authorized Install, the fixed terminal shared
//! Uninstall parent under an already existing verified prefix may be created.
//! Shared keys are never deleted. Same-user concurrent arbitrary Registry edits
//! are not an isolation boundary; exact own values/names are re-observed pre/post.
#![allow(unsafe_code)]
use super::native::{NativeError, Result};
use super::startup::{StartupFailure, StartupResult, StartupStage};
use std::collections::BTreeMap;
use std::path::Path;
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::System::Registry::{
    KeyNameInformation, NtCreateKey, NtDeleteKey, NtQueryKey,
};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, OBJ_CASE_INSENSITIVE,
    OBJ_DONT_REPARSE, OBJ_OPENLINK, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::DELETE;
use windows_sys::Win32::System::Registry::{
    HKEY, KEY_CREATE_SUB_KEY, KEY_READ, KEY_WRITE, REG_CREATED_NEW_KEY, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_OPTION_OPEN_LINK, REG_SZ, RegCloseKey, RegEnumKeyExW,
    RegEnumValueW, RegFlushKey, RegOpenCurrentUser, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW,
};
const ARP_PARENT: [&str; 5] = [
    "Software",
    "Microsoft",
    "Windows",
    "CurrentVersion",
    "Uninstall",
];
const ARP_LEAF: &str = "VoltCoreLabs.GGE.NativeManager";
const LEGACY: [&str; 2] = ["GGE Manager", "io.voltcorelabs.gge.manager"];
#[derive(Clone, Debug, Eq, PartialEq)]
struct Value {
    kind: u32,
    raw: Vec<u8>,
}
#[derive(Eq, PartialEq)]
pub(super) struct Values(BTreeMap<String, Value>);
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn string(s: &str) -> Value {
    Value {
        kind: REG_SZ,
        raw: wide(s).into_iter().flat_map(u16::to_le_bytes).collect(),
    }
}
fn dword(n: u32) -> Value {
    Value {
        kind: REG_DWORD,
        raw: n.to_le_bytes().to_vec(),
    }
}
fn quoted(path: &Path) -> Result<String> {
    let s = path.to_str().ok_or(NativeError::InvalidPath)?;
    if s.contains(['"', '\0']) || s.encode_utf16().count() > 1024 {
        return Err(NativeError::InvalidPath);
    }
    Ok(format!("\"{s}\""))
}
pub(super) fn values(
    owner: &str,
    version: &str,
    manager: &Path,
    maintenance: &Path,
) -> Result<Values> {
    let manager_path = manager.parent().ok_or(NativeError::InvalidPath)?;
    let launcher = quoted(maintenance)?;
    Ok(Values(BTreeMap::from([
        ("GgeOwner".to_owned(), string(owner)),
        ("DisplayName".to_owned(), string("GGE Manager")),
        ("DisplayVersion".to_owned(), string(version)),
        ("Publisher".to_owned(), string("VoltCoreLabs")),
        (
            "InstallLocation".to_owned(),
            string(manager_path.to_str().ok_or(NativeError::InvalidPath)?),
        ),
        ("DisplayIcon".to_owned(), string(&quoted(manager)?)),
        (
            "UninstallString".to_owned(),
            string(&format!("{launcher} --uninstall")),
        ),
        ("ModifyPath".to_owned(), string(&launcher)),
        ("NoModify".to_owned(), dword(0)),
        ("NoRepair".to_owned(), dword(1)),
    ])))
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: exactly one live RegOpen/CreateKey handle; never a predefined key.
        unsafe { RegCloseKey(self.0) };
    }
}
fn component(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 128 || !name.is_ascii() || name.contains(['\\', '/', '\0']) {
        return Err(NativeError::InvalidPath);
    }
    Ok(())
}
fn current_user() -> Result<Key> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: genuine current-user key handle, rather than a predefined pseudo-handle.
    let code = unsafe { RegOpenCurrentUser(KEY_READ, &mut raw) };
    if code != 0 || raw.is_null() {
        return Err(NativeError::from_code(code));
    }
    Ok(Key(raw))
}
fn open_relative(parent: &Key, name: &str, access: u32) -> Result<Option<Key>> {
    component(name)?;
    let name = wide(name);
    let mut key = std::ptr::null_mut();
    // SAFETY: one literal segment relative to the retained native parent; inspect
    // the link source itself, never follow or create an ancestor.
    let code = unsafe {
        RegOpenKeyExW(
            parent.0,
            name.as_ptr(),
            REG_OPTION_OPEN_LINK,
            access,
            &mut key,
        )
    };
    match code {
        0 if !key.is_null() => Ok(Some(Key(key))),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
        0 => Err(NativeError::Unavailable),
        n => Err(NativeError::from_code(n)),
    }
}
struct Parent {
    chain: Vec<(Key, String)>,
}
impl Parent {
    fn open(parts: &[String], access: u32) -> Result<Self> {
        let root = current_user()?;
        let root_name = root.name()?;
        let root_upper = root_name.to_ascii_uppercase();
        // Refuse the default/unloaded hive or other namespace: HKCU here must be
        // the actual current-user SID returned by RegOpenCurrentUser.
        if !root_upper
            .strip_prefix(r"\REGISTRY\USER\S-")
            .is_some_and(|sid| {
                !sid.is_empty() && sid.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            })
        {
            return Err(NativeError::NotLocal);
        }
        root.verify(&root_name)?;
        let mut chain = vec![(root, root_name)];
        if parts.is_empty() || parts.len() > 8 {
            return Err(NativeError::InvalidPath);
        }
        for (index, part) in parts.iter().enumerate() {
            let (parent, parent_name) = chain.last().ok_or(NativeError::Integrity)?;
            parent.verify(parent_name)?;
            let child = open_relative(
                parent,
                part,
                if index + 1 == parts.len() {
                    access
                } else {
                    KEY_READ
                },
            )?
            .ok_or(NativeError::Unavailable)?; // No implicit parent creation.
            let expected = format!("{parent_name}\\{part}");
            child.verify(&expected)?;
            chain.push((child, expected));
        }
        let parent = Self { chain };
        parent.verify()?;
        Ok(parent)
    }
    fn last(&self) -> Result<(&Key, &str)> {
        self.chain
            .last()
            .map(|(key, name)| (key, name.as_str()))
            .ok_or(NativeError::Integrity)
    }
    fn verify(&self) -> Result<()> {
        for (key, name) in &self.chain {
            key.verify(name)?;
        }
        Ok(())
    }
    fn expected(&self, leaf: &str) -> Result<String> {
        component(leaf)?;
        Ok(format!("{}\\{leaf}", self.last()?.1))
    }
    fn verify_leaf(&self, key: &Key, leaf: &str) -> Result<()> {
        self.verify()?;
        key.verify(&self.expected(leaf)?)
    }
    fn open_leaf(&self, leaf: &str, access: u32) -> Result<Option<Key>> {
        self.verify()?;
        let found = open_relative(self.last()?.0, leaf, access)?;
        if let Some(key) = &found {
            self.verify_leaf(key, leaf)?;
        } else {
            self.verify()?;
        }
        Ok(found)
    }
    fn create_leaf(&self, leaf: &str) -> Result<Key> {
        self.create_new(leaf, KEY_READ | KEY_WRITE)
    }
    fn create_new(&self, leaf: &str, access: u32) -> Result<Key> {
        self.verify()?;
        component(leaf)?;
        if self.open_leaf(leaf, KEY_READ)?.is_some() {
            return Err(NativeError::Conflict);
        }
        let key = create_relative(self.last()?.0, leaf, access, REG_OPTION_NON_VOLATILE)?;
        // Must be exactly the newly created child, before writing any value.
        self.verify_leaf(&key, leaf)?;
        Ok(key)
    }
    fn extend(mut self, name: &str, key: Key) -> Result<Self> {
        self.verify_leaf(&key, name)?;
        let expected = self.expected(name)?;
        self.chain.push((key, expected));
        self.verify()?;
        Ok(self)
    }
}
/// Native relative creation of one leaf only. OBJ_OPENLINK + OBJ_DONT_REPARSE
/// refuse following a replacement symbolic link; never retry with weaker options.
/// The disposition must be newly created, no adoption of any racing existing key.
fn create_relative(parent: &Key, name: &str, access: u32, options: u32) -> Result<Key> {
    component(name)?;
    let mut units = wide(name);
    let length = u16::try_from((units.len() - 1) * 2).map_err(|_| NativeError::Limit)?;
    let unicode = UNICODE_STRING {
        Length: length,
        MaximumLength: length + 2,
        Buffer: units.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.0.cast(),
        ObjectName: &unicode,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_OPENLINK | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut raw = std::ptr::null_mut();
    let mut disposition = 0;
    // SAFETY: actual retained parent handle, one initialized bounded relative name,
    // ordinary inherited key options only in production, no creation of ancestors.
    let status = unsafe {
        NtCreateKey(
            &mut raw,
            access,
            &attributes,
            0,
            std::ptr::null(),
            options,
            &mut disposition,
        )
    };
    if status != 0 {
        let code = unsafe { RtlNtStatusToDosError(status) };
        #[cfg(test)]
        eprintln!("NtCreateKey registry leaf status {status:#x} / Win32 {code}");
        return Err(NativeError::from_code(code));
    }
    if raw.is_null() {
        return Err(NativeError::Unavailable);
    }
    let key = Key(raw.cast());
    if disposition != REG_CREATED_NEW_KEY {
        return Err(NativeError::Conflict);
    }
    Ok(key)
}
impl Key {
    fn name(&self) -> Result<String> {
        let mut words = [0u32; 1024];
        let mut returned = 0u32;
        // SAFETY: initialized aligned bounded KeyNameInformation buffer (ULONG
        // byte count followed by UTF-16); no allocation from untrusted sizes.
        let status = unsafe {
            NtQueryKey(
                self.0.cast(),
                KeyNameInformation,
                words.as_mut_ptr().cast(),
                size_of_val(&words) as u32,
                &mut returned,
            )
        };
        if status != 0 {
            return Err(NativeError::from_code(unsafe {
                RtlNtStatusToDosError(status)
            }));
        }
        let bytes = words[0] as usize;
        if returned as usize > size_of_val(&words)
            || bytes == 0
            || !bytes.is_multiple_of(2)
            || bytes.checked_add(4).is_none_or(|n| n > returned as usize)
        {
            return Err(NativeError::Integrity);
        }
        // SAFETY: bounded UTF-16 lies completely inside the initialized aligned buffer.
        let units =
            unsafe { std::slice::from_raw_parts(words.as_ptr().add(1).cast::<u16>(), bytes / 2) };
        if units.contains(&0) {
            return Err(NativeError::Integrity);
        }
        String::from_utf16(units).map_err(|_| NativeError::Integrity)
    }
    fn verify(&self, expected: &str) -> Result<()> {
        if !self.name()?.eq_ignore_ascii_case(expected) {
            return Err(NativeError::LinkOrAlias);
        }
        // Query only the reserved marker metadata, never unrelated key values.
        // A real registry link has SymbolicLinkValue (REG_LINK); any result other
        // than definite absence refuses, including a malformed marker.
        let marker = wide("SymbolicLinkValue");
        let mut kind = 0;
        let mut size = 0;
        let code = unsafe {
            RegQueryValueExW(
                self.0,
                marker.as_ptr(),
                std::ptr::null(),
                &mut kind,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        match code {
            ERROR_FILE_NOT_FOUND => Ok(()),
            0 => Err(NativeError::LinkOrAlias),
            _ => Err(NativeError::from_code(code)),
        }
    }
    fn observe(&self) -> Result<Values> {
        let mut name = [0u16; 128];
        let mut len = name.len() as u32;
        // SAFETY: bounded output, inspect one index solely to refuse any subkey. No walk.
        match unsafe {
            RegEnumKeyExW(
                self.0,
                0,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } {
            ERROR_NO_MORE_ITEMS => {}
            0 => return Err(NativeError::Conflict),
            _ => return Err(NativeError::Unavailable),
        }
        let mut values = BTreeMap::new();
        for index in 0..=32u32 {
            let mut name = [0u16; 128];
            let mut n = name.len() as u32;
            let mut bytes = [0u8; 8192];
            let mut size = bytes.len() as u32;
            let mut kind = 0;
            // SAFETY: fixed writable arrays and lengths, no allocation based on external data.
            let code = unsafe {
                RegEnumValueW(
                    self.0,
                    index,
                    name.as_mut_ptr(),
                    &mut n,
                    std::ptr::null(),
                    &mut kind,
                    bytes.as_mut_ptr(),
                    &mut size,
                )
            };
            if code == ERROR_NO_MORE_ITEMS {
                return Ok(Values(values));
            }
            if code != 0 {
                return Err(NativeError::from_code(code));
            }
            if index == 32 || n as usize >= name.len() || size as usize > bytes.len() {
                return Err(NativeError::Limit);
            }
            let name =
                String::from_utf16(&name[..n as usize]).map_err(|_| NativeError::Integrity)?;
            if values
                .insert(
                    name,
                    Value {
                        kind,
                        raw: bytes[..size as usize].to_vec(),
                    },
                )
                .is_some()
            {
                return Err(NativeError::Integrity);
            }
        }
        Err(NativeError::Limit)
    }
    fn set(&self, name: &str, value: &Value) -> Result<()> {
        let name = wide(name);
        // SAFETY: caller-supplied values are closed own product fields, valid bytes.
        let code = unsafe {
            RegSetValueExW(
                self.0,
                name.as_ptr(),
                0,
                value.kind,
                value.raw.as_ptr(),
                value.raw.len() as u32,
            )
        };
        if code != 0 {
            return Err(NativeError::Interrupted);
        }
        Ok(())
    }
    fn flush(&self) -> Result<()> {
        // SAFETY: own exact key after verification; explicit visible metadata flush, not a
        // cross-filesystem atomic or power-loss claim.
        if unsafe { RegFlushKey(self.0) } != 0 {
            return Err(NativeError::Interrupted);
        }
        Ok(())
    }
}
// A missing terminal is a distinct, positive not-found observation, never
// inferred from a generic Unavailable/access/alias error.
enum Location {
    Present(Parent),
    MissingTerminal { anchor: Parent, terminal: String },
}

/// Retains the exact read-only mutation admission (including an absent-terminal
/// proof and create-subkey-capable existing anchor for explicit Install only).
/// No registry mutation occurs during this admission.
pub(super) struct MutationAdmission<'a> {
    registration: &'a Registration,
    location: Location,
}
/// Retained native chain after the durable prepared boundary. Only its exact
/// own product leaf can subsequently be written/deleted.
pub(super) struct PreparedRegistration<'a> {
    registration: &'a Registration,
    parent: Parent,
    before: Option<&'a Values>,
    desired: Option<&'a Values>,
}

pub(super) struct Registration {
    parents: Vec<String>,
    leaf: String,
    production: bool,
    permit_missing_terminal: bool,
}
impl Registration {
    pub fn current() -> Self {
        Self {
            parents: ARP_PARENT.map(str::to_owned).to_vec(),
            leaf: ARP_LEAF.to_owned(),
            production: true,
            permit_missing_terminal: true,
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture(nonce: uuid::Uuid) -> Self {
        Self {
            parents: vec!["Software".to_owned()],
            leaf: format!("GGE-Native-Setup-Fixture-{}", nonce.simple()),
            production: false,
            permit_missing_terminal: false,
        }
    }
    fn terminal_parts(&self) -> Result<(&str, &[String])> {
        let (terminal, prefix) = self.parents.split_last().ok_or(NativeError::Integrity)?;
        if !self.permit_missing_terminal || terminal != "Uninstall" || prefix.is_empty() {
            return Err(NativeError::Integrity);
        }
        Ok((terminal, prefix))
    }
    fn location(&self, access: u32) -> StartupResult<Location> {
        if !self.permit_missing_terminal {
            return StartupStage::RegistryParent
                .check(Parent::open(&self.parents, access))
                .map(Location::Present);
        }
        // The entire preceding literal chain must already exist and verify.
        // Never translate a missing ancestor, malformed link, or denial into
        // the clean-account absence of the terminal ARP key.
        let (terminal, prefix) = StartupStage::RegistryAncestor.check(self.terminal_parts())?;
        let anchor = StartupStage::RegistryAncestor.check(Parent::open(prefix, KEY_READ))?;
        let child = StartupStage::RegistryParent.check(anchor.open_leaf(terminal, access))?;
        match child {
            Some(key) => StartupStage::RegistryParent
                .check(anchor.extend(terminal, key))
                .map(Location::Present),
            None => Ok(Location::MissingTerminal {
                anchor,
                terminal: terminal.to_owned(),
            }),
        }
    }
    fn legacy_at(&self, parent: &Parent) -> Result<bool> {
        if self.production || self.permit_missing_terminal {
            for key in LEGACY {
                if parent.open_leaf(key, KEY_READ)?.is_some() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    pub fn legacy_present_diagnostic(&self) -> StartupResult<bool> {
        if self.production || self.permit_missing_terminal {
            match self.location(KEY_READ)? {
                Location::Present(parent) => {
                    StartupStage::LegacyRegistration.check(self.legacy_at(&parent))
                }
                Location::MissingTerminal { .. } => Ok(false),
            }
        } else {
            Ok(false)
        }
    }
    fn observe_at(&self, parent: &Parent) -> Result<Option<Values>> {
        parent
            .open_leaf(&self.leaf, KEY_READ)?
            .map(|key| {
                let values = key.observe()?;
                parent.verify_leaf(&key, &self.leaf)?;
                Ok(values)
            })
            .transpose()
    }
    pub fn observe(&self) -> Result<Option<Values>> {
        self.observe_diagnostic().map_err(StartupFailure::error)
    }
    pub fn observe_active(&self) -> Result<Option<Values>> {
        // Loss of the entire shared parent beneath an already-active Manager
        // is not the ordinary missing-own-leaf Repair state. Do not promise
        // an action that would recreate the shared parent outside Install.
        match self.location(KEY_READ).map_err(StartupFailure::error)? {
            Location::Present(parent) => self.observe_at(&parent),
            Location::MissingTerminal { .. } => Err(NativeError::Unavailable),
        }
    }
    pub fn observe_diagnostic(&self) -> StartupResult<Option<Values>> {
        match self.location(KEY_READ)? {
            Location::Present(parent) => {
                StartupStage::RegistryObservation.check(self.observe_at(&parent))
            }
            Location::MissingTerminal { .. } => Ok(None),
        }
    }
    /// Read-only permission/identity checks before any Setup writes. A missing
    /// terminal is permitted only for explicit Install; even this check does
    /// not create a key, write a value, or change the shared registry.
    pub fn check_mutation(
        &self,
        removing: bool,
        installing: bool,
    ) -> Result<MutationAdmission<'_>> {
        let location = self
            .location(KEY_READ | KEY_CREATE_SUB_KEY)
            .map_err(StartupFailure::error)?;
        match location {
            Location::Present(parent) => {
                let _ = parent.open_leaf(
                    &self.leaf,
                    KEY_READ | if removing { DELETE } else { KEY_WRITE },
                )?;
                parent.verify()?;
                Ok(MutationAdmission {
                    registration: self,
                    location: Location::Present(parent),
                })
            }
            Location::MissingTerminal { .. } if installing && !removing => {
                let (terminal, prefix) = self.terminal_parts()?;
                let anchor = Parent::open(prefix, KEY_READ | KEY_CREATE_SUB_KEY)?;
                // A concurrent appearance between observations is not absence
                // and is not adopted into this installation attempt.
                if anchor.open_leaf(terminal, KEY_READ)?.is_some() {
                    return Err(NativeError::Conflict);
                }
                Ok(MutationAdmission {
                    registration: self,
                    location: Location::MissingTerminal {
                        anchor,
                        terminal: terminal.to_owned(),
                    },
                })
            }
            Location::MissingTerminal { .. } => Err(NativeError::Unavailable),
        }
    }
    /// Called only after durable Intent + Prepared and the exact pre-live
    /// ownership/journal re-observation. A newly created shared terminal is
    /// never removed, even on interruption, uninstall or a failed later write.
    pub fn prepare_mutation<'a>(
        &'a self,
        admission: MutationAdmission<'a>,
        before: Option<&'a Values>,
        desired: Option<&'a Values>,
    ) -> Result<PreparedRegistration<'a>> {
        if !std::ptr::eq(admission.registration, self) {
            return Err(NativeError::Conflict);
        }
        let parent = match admission.location {
            Location::Present(parent) => parent,
            Location::MissingTerminal { anchor, terminal } => {
                let (expected, _) = self.terminal_parts()?;
                if terminal != expected || before.is_some() || desired.is_none() {
                    return Err(NativeError::Conflict);
                }
                // Relative native creation must report a genuinely NEW key.
                // No value is written to this shared key. No fallback or
                // adoption if a concurrent program created it first.
                let key = anchor.create_new(&terminal, KEY_READ | KEY_CREATE_SUB_KEY)?;
                let parent = anchor.extend(&terminal, key)?;
                parent.last()?.0.flush()?;
                parent
            }
        };
        self.verify_before(&parent, before)?;
        Ok(PreparedRegistration {
            registration: self,
            parent,
            before,
            desired,
        })
    }
    fn verify_before(&self, parent: &Parent, before: Option<&Values>) -> Result<()> {
        parent.verify()?;
        if self.legacy_at(parent)? {
            return Err(NativeError::Legacy);
        }
        if self.observe_at(parent)?.as_ref() != before {
            return Err(NativeError::Modified);
        }
        parent.verify()
    }
    /// Reobserve the exact retained chain and original own/legacy leaf state
    /// immediately before live payload publication, including after creating
    /// the shared terminal. Still not a lock against arbitrary same-user edits.
    pub fn reverify_prepared(&self, prepared: &PreparedRegistration<'_>) -> Result<()> {
        if !std::ptr::eq(prepared.registration, self) {
            return Err(NativeError::Conflict);
        }
        self.verify_before(&prepared.parent, prepared.before)
    }
    pub fn apply_prepared(&self, prepared: PreparedRegistration<'_>) -> Result<()> {
        self.reverify_prepared(&prepared)?;
        let PreparedRegistration {
            parent,
            before,
            desired,
            ..
        } = prepared;
        match (before, desired) {
            (None, None) => Ok(()),
            (None, Some(target)) => {
                let key = parent.create_leaf(&self.leaf)?;
                // Mark the own installation identity first; incomplete work still blocks on
                // durable intent, never silently treats a partially registered key as owned.
                key.set(
                    "GgeOwner",
                    target.0.get("GgeOwner").ok_or(NativeError::Integrity)?,
                )?;
                for (n, v) in &target.0 {
                    if n != "GgeOwner" {
                        key.set(n, v)?;
                    }
                }
                if key.observe().map_err(|_| NativeError::Interrupted)? != *target {
                    return Err(NativeError::Interrupted);
                }
                key.flush()?;
                parent
                    .verify_leaf(&key, &self.leaf)
                    .map_err(|_| NativeError::Interrupted)
            }
            (Some(old), Some(target)) => {
                let key = parent
                    .open_leaf(&self.leaf, KEY_READ | KEY_WRITE)?
                    .ok_or(NativeError::Modified)?;
                if key.observe()? != *old
                    || old.0.keys().ne(target.0.keys())
                    || old.0.get("GgeOwner") != target.0.get("GgeOwner")
                {
                    return Err(NativeError::Modified);
                }
                for (n, v) in &target.0 {
                    if old.0.get(n) != Some(v) {
                        key.set(n, v)?
                    }
                }
                if key.observe().map_err(|_| NativeError::Interrupted)? != *target {
                    return Err(NativeError::Interrupted);
                }
                key.flush()?;
                parent
                    .verify_leaf(&key, &self.leaf)
                    .map_err(|_| NativeError::Interrupted)
            }
            (Some(old), None) => {
                let key = parent
                    .open_leaf(&self.leaf, KEY_READ | DELETE)?
                    .ok_or(NativeError::Modified)?;
                if key.observe()? != *old {
                    return Err(NativeError::Modified);
                }
                parent.verify_leaf(&key, &self.leaf)?;
                // SAFETY: exact verified current-user key HANDLE, DELETE access, no
                // recursive registry tree deletion and no lookup-by-name substitution.
                let status = unsafe { NtDeleteKey(key.0.cast()) };
                if status != 0 {
                    // SAFETY: convert captured actual native failure.
                    return Err(NativeError::from_code(unsafe {
                        RtlNtStatusToDosError(status)
                    }));
                }
                drop(key);
                if parent
                    .open_leaf(&self.leaf, KEY_READ)
                    .map_err(|_| NativeError::Interrupted)?
                    .is_some()
                {
                    return Err(NativeError::Interrupted);
                }
                Ok(())
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn apply(&self, before: Option<&Values>, desired: Option<&Values>) -> Result<()> {
        let admission = self.check_mutation(desired.is_none(), false)?;
        let prepared = self.prepare_mutation(admission, before, desired)?;
        self.apply_prepared(prepared)
    }
    #[cfg(test)]
    pub(crate) fn fixture_foreign(&self) -> Result<Values> {
        assert!(!self.production);
        let value = Values(BTreeMap::from([
            ("GgeOwner".to_owned(), string("foreign-fixture")),
            ("Keep".to_owned(), string("untouched")),
        ]));
        self.apply(None, Some(&value))?;
        Ok(value)
    }
    #[cfg(test)]
    pub(crate) fn cleanup_fixture(&self) {
        assert!(!self.production);
        if let Some(value) = self.observe().expect("exact unique test key snapshot") {
            self.apply(Some(&value), None)
                .expect("remove only isolated fixture leaf");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{KEY_CREATE_LINK, REG_LINK, REG_OPTION_CREATE_LINK};

    struct FixtureKey(Option<Key>);
    impl FixtureKey {
        fn new(key: Key) -> Self {
            Self(Some(key))
        }
        fn key(&self) -> &Key {
            self.0.as_ref().unwrap()
        }
        fn delete(mut self) {
            let key = self.0.take().unwrap();
            // SAFETY: this test-owned exact native handle, never its parent/target.
            assert_eq!(unsafe { NtDeleteKey(key.0.cast()) }, 0);
        }
    }
    impl Drop for FixtureKey {
        fn drop(&mut self) {
            if let Some(key) = self.0.take() {
                // Best-effort exact nonrecursive cleanup of an isolated fixture on panic.
                let status = unsafe { NtDeleteKey(key.0.cast()) };
                if status != 0 {
                    eprintln!("fixture key cleanup status {status:#x}");
                }
            }
        }
    }
    fn unique() -> String {
        format!(
            "GGE-Registry-Parent-Fixture-{}",
            uuid::Uuid::new_v4().simple()
        )
    }
    fn sentinel() -> Values {
        Values(BTreeMap::from([
            ("GgeOwner".to_owned(), string("fixture-owner")),
            ("Keep".to_owned(), string("foreign data must survive")),
        ]))
    }
    #[test]
    fn absent_registry_parent_never_created_implicitly() {
        let parent = Parent::open(&["Software".to_owned()], KEY_READ).unwrap();
        let missing = unique();
        let registration = Registration {
            parents: vec!["Software".to_owned(), missing.clone()],
            leaf: "Owned".to_owned(),
            production: false,
            permit_missing_terminal: false,
        };
        assert!(parent.open_leaf(&missing, KEY_READ).unwrap().is_none());
        assert!(matches!(
            registration.observe(),
            Err(NativeError::Unavailable)
        ));
        let diagnostic = match registration.observe_diagnostic() {
            Err(failure) => failure,
            Ok(_) => panic!("missing registry parent was not refused"),
        };
        assert_eq!(diagnostic.stage(), StartupStage::RegistryParent);
        assert_eq!(diagnostic.code(), "unavailable");
        assert_eq!(diagnostic.error(), NativeError::Unavailable);
        assert!(parent.open_leaf(&missing, KEY_READ).unwrap().is_none());
        assert!(matches!(
            registration.check_mutation(false, false),
            Err(NativeError::Unavailable)
        ));
        assert!(matches!(
            registration.apply(None, Some(&sentinel())),
            Err(NativeError::Unavailable)
        ));
        // Even explicit Install cannot create an arbitrary missing parent.
        assert!(matches!(
            registration.check_mutation(false, true),
            Err(NativeError::Unavailable)
        ));
        assert!(parent.open_leaf(&missing, KEY_READ).unwrap().is_none());
    }
    fn terminal_fixture(anchor: &str) -> Registration {
        Registration {
            parents: vec![
                "Software".to_owned(),
                anchor.to_owned(),
                "Uninstall".to_owned(),
            ],
            leaf: ARP_LEAF.to_owned(),
            production: false,
            permit_missing_terminal: true,
        }
    }
    fn fixture_anchor() -> (String, FixtureKey, FixtureKey) {
        let software =
            Parent::open(&["Software".to_owned()], KEY_READ | KEY_CREATE_SUB_KEY).unwrap();
        let name = unique();
        let key = FixtureKey::new(
            software
                .create_new(&name, KEY_READ | KEY_WRITE | DELETE | KEY_CREATE_LINK)
                .unwrap(),
        );
        let neighbor = FixtureKey::new(
            create_relative(
                key.key(),
                "ExistingNeighbor",
                KEY_READ | KEY_WRITE | DELETE,
                REG_OPTION_NON_VOLATILE,
            )
            .unwrap(),
        );
        neighbor
            .key()
            .set("Keep", &string("existing neighboring data"))
            .unwrap();
        (name, key, neighbor)
    }
    fn assert_string(key: &Key, name: &str, expected: &str) {
        let name = wide(name);
        let mut bytes = [0u8; 256];
        let mut kind = 0;
        let mut len = bytes.len() as u32;
        // SAFETY: private exact fixture key and bounded native value output.
        assert_eq!(
            unsafe {
                RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    std::ptr::null(),
                    &mut kind,
                    bytes.as_mut_ptr(),
                    &mut len,
                )
            },
            0
        );
        let expected = string(expected);
        assert_eq!(kind, expected.kind);
        assert_eq!(&bytes[..len as usize], expected.raw);
    }
    #[test]
    fn actual_missing_ancestor_is_distinct_refusal_not_terminal_absence() {
        let software = Parent::open(&["Software".to_owned()], KEY_READ).unwrap();
        let missing = unique();
        let registration = terminal_fixture(&missing);
        let failure = match registration.observe_diagnostic() {
            Err(failure) => failure,
            Ok(_) => panic!("missing ancestor must not be a clean terminal"),
        };
        assert_eq!(failure.stage(), StartupStage::RegistryAncestor);
        assert_eq!(failure.code(), "unavailable");
        assert!(matches!(
            registration.check_mutation(false, true),
            Err(NativeError::Unavailable)
        ));
        assert!(software.open_leaf(&missing, KEY_READ).unwrap().is_none());
    }
    #[test]
    fn actual_missing_terminal_inspect_then_explicit_install_repair_uninstall_reinstall() {
        use super::super::{Action, Error, INSTALL_ROOT, SHORTCUT, tests::Fixture};
        use std::{cell::Cell, rc::Rc};

        let (name, anchor, neighbor) = fixture_anchor();
        let mut f = Fixture::new();
        f.roots.registration = terminal_fixture(&name);
        assert!(
            open_relative(anchor.key(), "Uninstall", KEY_READ)
                .unwrap()
                .is_none()
        );

        // Repeated startup/inspection and read-only permission preflight never
        // seed the shared ARP key (cancelling means no apply at all).
        let initial = f.inspect();
        assert_eq!(initial.startup_code(), "ready");
        assert!(initial.can_install);
        assert!(f.inspect().can_install);
        assert!(!f.roots.registration.legacy_present_diagnostic().unwrap());
        assert!(f.roots.registration.observe_diagnostic().unwrap().is_none());
        assert!(f.roots.registration.observe_active().is_err());
        drop(f.roots.registration.check_mutation(false, true).unwrap());
        let no_op = f.roots.registration.check_mutation(false, true).unwrap();
        assert!(matches!(
            f.roots.registration.prepare_mutation(no_op, None, None),
            Err(NativeError::Conflict)
        ));
        assert!(
            open_relative(anchor.key(), "Uninstall", KEY_READ)
                .unwrap()
                .is_none()
        );
        for action in [Action::Repair, Action::Update, Action::Uninstall] {
            assert!(matches!(
                f.session.apply_with(&f.roots, action, initial.token),
                Err(Error::Unavailable)
            ));
        }
        let mut stale = initial.token;
        stale.revision = Some(0);
        assert!(matches!(
            f.session.apply_with(&f.roots, Action::Install, stale),
            Err(Error::Conflict)
        ));
        assert!(
            open_relative(anchor.key(), "Uninstall", KEY_READ)
                .unwrap()
                .is_none()
        );
        assert!(!f.roots.local.dir.path().join(INSTALL_ROOT).exists());
        assert!(!f.roots.programs.dir.exact(SHORTCUT).unwrap());

        let cuts = Rc::new(Cell::new(0u8));
        let capture = Rc::clone(&cuts);
        let prefix = vec!["Software".to_owned(), name.clone()];
        let manager = initial.install_path.clone();
        let shortcut = f.roots.programs.dir.path().join(SHORTCUT);
        *f.roots.hook.borrow_mut() = Some(Box::new(move |point| {
            let prefix = Parent::open(&prefix, KEY_READ).unwrap();
            match point {
                "prepared" => {
                    assert!(prefix.open_leaf("Uninstall", KEY_READ).unwrap().is_none());
                    assert!(!manager.exists() && !shortcut.exists());
                    capture.set(capture.get() | 1);
                }
                "registry-parent-prepared" => {
                    let terminal = prefix.open_leaf("Uninstall", KEY_READ).unwrap().unwrap();
                    assert!(
                        open_relative(&terminal, ARP_LEAF, KEY_READ)
                            .unwrap()
                            .is_none()
                    );
                    assert!(!manager.exists() && !shortcut.exists());
                    capture.set(capture.get() | 2);
                }
                _ => {}
            }
        }));
        let installed = f
            .session
            .apply_with(&f.roots, Action::Install, initial.token)
            .unwrap();
        f.roots.hook.borrow_mut().take();
        assert_eq!(cuts.get(), 3);
        assert!(installed.can_launch && installed.can_uninstall);
        assert_eq!(installed.revision, Some(1));
        assert!(f.roots.registration.observe().unwrap().is_some());
        // The helper alone owns this UUID-scoped test parent, not production
        // Setup. Its deletion after the fixture is explicit test cleanup only.
        let terminal = FixtureKey::new(
            open_relative(anchor.key(), "Uninstall", KEY_READ | KEY_WRITE | DELETE)
                .unwrap()
                .unwrap(),
        );
        assert!(
            terminal.key().observe().is_err(),
            "own actual ARP subkey exists"
        );
        terminal
            .key()
            .set("OtherProductMetadata", &string("shared parent value"))
            .unwrap();
        let foreign = FixtureKey::new(
            create_relative(
                terminal.key(),
                "OtherProduct",
                KEY_READ | KEY_WRITE | DELETE,
                REG_OPTION_NON_VOLATILE,
            )
            .unwrap(),
        );
        foreign
            .key()
            .set("Keep", &string("unrelated registration"))
            .unwrap();
        let preserved = || {
            assert_string(
                terminal.key(),
                "OtherProductMetadata",
                "shared parent value",
            );
            assert_string(foreign.key(), "Keep", "unrelated registration");
            assert_string(neighbor.key(), "Keep", "existing neighboring data");
            f.preserve();
        };
        std::fs::remove_file(&installed.install_path).unwrap();
        let missing = f.inspect();
        assert!(missing.can_repair && missing.repair_needed);
        let repaired = f
            .session
            .apply_with(&f.roots, Action::Repair, missing.token)
            .unwrap();
        assert!(repaired.can_launch && !repaired.repair_needed);
        preserved();
        let removed = f
            .session
            .apply_with(&f.roots, Action::Uninstall, repaired.token)
            .unwrap();
        assert!(removed.maintenance_retained && !removed.install_path.exists());
        assert!(f.roots.registration.observe().unwrap().is_none());
        assert!(
            open_relative(anchor.key(), "Uninstall", KEY_READ)
                .unwrap()
                .is_some()
        );
        preserved();
        let installed_again = f
            .session
            .apply_with(&f.roots, Action::Install, removed.token)
            .unwrap();
        assert!(installed_again.can_launch);
        let final_state = f
            .session
            .apply_with(&f.roots, Action::Uninstall, installed_again.token)
            .unwrap();
        assert!(final_state.maintenance_retained && !final_state.install_path.exists());
        preserved();
        assert!(
            open_relative(terminal.key(), ARP_LEAF, KEY_READ)
                .unwrap()
                .is_none()
        );
        drop(f);
        foreign.delete();
        terminal.delete();
        neighbor.delete();
        anchor.delete();
    }
    #[test]
    fn actual_racing_terminal_after_prepared_refuses_before_live_payload_and_preserves_foreign() {
        use super::super::{Action, Error, SHORTCUT, tests::Fixture};
        use std::{cell::RefCell, rc::Rc};

        let (name, anchor, neighbor) = fixture_anchor();
        let mut f = Fixture::new();
        f.roots.registration = terminal_fixture(&name);
        let initial = f.inspect();
        let race = Rc::new(RefCell::new(None));
        let witness = Rc::clone(&race);
        let prefix = vec!["Software".to_owned(), name];
        *f.roots.hook.borrow_mut() = Some(Box::new(move |point| {
            if point == "prepared" {
                assert!(witness.borrow().is_none());
                let parent = Parent::open(&prefix, KEY_READ | KEY_CREATE_SUB_KEY).unwrap();
                // Another ordinary registry actor creates the terminal after
                // admission; it is not this Setup's newly-created key.
                let terminal = FixtureKey::new(
                    parent
                        .create_new("Uninstall", KEY_READ | KEY_WRITE | DELETE)
                        .unwrap(),
                );
                terminal
                    .key()
                    .set("OtherProductMetadata", &string("racing foreign parent"))
                    .unwrap();
                let foreign = FixtureKey::new(
                    create_relative(
                        terminal.key(),
                        "OtherProduct",
                        KEY_READ | KEY_WRITE | DELETE,
                        REG_OPTION_NON_VOLATILE,
                    )
                    .unwrap(),
                );
                foreign
                    .key()
                    .set("Keep", &string("racing foreign registration"))
                    .unwrap();
                witness.replace(Some((foreign, terminal)));
            }
        }));
        assert!(matches!(
            f.session
                .apply_with(&f.roots, Action::Install, initial.token),
            Err(Error::Interrupted)
        ));
        f.roots.hook.borrow_mut().take();
        assert!(matches!(
            f.session.inspect_with(&f.roots),
            Err(Error::Incomplete)
        ));
        assert!(!initial.install_path.exists() && !initial.maintenance_path.exists());
        assert!(!f.roots.programs.dir.exact(SHORTCUT).unwrap());
        let (foreign, terminal) = race.borrow_mut().take().unwrap();
        assert!(
            open_relative(terminal.key(), ARP_LEAF, KEY_READ)
                .unwrap()
                .is_none()
        );
        assert_string(
            terminal.key(),
            "OtherProductMetadata",
            "racing foreign parent",
        );
        assert_string(foreign.key(), "Keep", "racing foreign registration");
        assert_string(neighbor.key(), "Keep", "existing neighboring data");
        f.preserve();
        drop(f);
        foreign.delete();
        terminal.delete();
        neighbor.delete();
        anchor.delete();
    }
    #[test]
    fn actual_new_terminal_then_competing_legacy_before_live_preserves_both_and_incomplete_journal()
    {
        use super::super::{Action, Error, SHORTCUT, tests::Fixture};
        use std::{cell::RefCell, rc::Rc};

        let (name, anchor, neighbor) = fixture_anchor();
        let mut f = Fixture::new();
        f.roots.registration = terminal_fixture(&name);
        let initial = f.inspect();
        let collision = Rc::new(RefCell::new(None));
        let witness = Rc::clone(&collision);
        let prefix = vec!["Software".to_owned(), name.clone(), "Uninstall".to_owned()];
        *f.roots.hook.borrow_mut() = Some(Box::new(move |point| {
            if point == "registry-parent-prepared" {
                assert!(witness.borrow().is_none());
                // Real newly-created terminal is already visible. A separate
                // registry actor creates an exact known legacy key afterward.
                let parent = Parent::open(&prefix, KEY_READ | KEY_CREATE_SUB_KEY).unwrap();
                assert!(parent.open_leaf(ARP_LEAF, KEY_READ).unwrap().is_none());
                let legacy = FixtureKey::new(
                    parent
                        .create_new(LEGACY[0], KEY_READ | KEY_WRITE | DELETE)
                        .unwrap(),
                );
                legacy
                    .key()
                    .set("Keep", &string("post-parent legacy registration"))
                    .unwrap();
                witness.replace(Some(legacy));
            }
        }));
        assert!(
            open_relative(anchor.key(), "Uninstall", KEY_READ)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            f.session
                .apply_with(&f.roots, Action::Install, initial.token),
            Err(Error::Interrupted)
        ));
        f.roots.hook.borrow_mut().take();
        let legacy = collision
            .borrow_mut()
            .take()
            .expect("actual post-parent race");
        let terminal = FixtureKey::new(
            open_relative(anchor.key(), "Uninstall", KEY_READ | KEY_WRITE | DELETE)
                .unwrap()
                .expect("shared parent retained after interrupted installation"),
        );
        assert_string(legacy.key(), "Keep", "post-parent legacy registration");
        assert_string(neighbor.key(), "Keep", "existing neighboring data");
        assert!(
            open_relative(terminal.key(), ARP_LEAF, KEY_READ)
                .unwrap()
                .is_none()
        );
        assert!(!initial.install_path.exists() && !initial.maintenance_path.exists());
        assert!(!f.roots.programs.dir.exact(SHORTCUT).unwrap());
        f.preserve();
        assert!(matches!(
            f.session.inspect_with(&f.roots),
            Err(Error::Legacy)
        ));
        // Only this test actor removes its exact isolated legacy key. The
        // earlier Setup's durable journal still forbids retry, while the
        // newly established shared parent remains (no rollback/delete).
        legacy.delete();
        assert!(matches!(
            f.session.inspect_with(&f.roots),
            Err(Error::Incomplete)
        ));
        assert!(matches!(
            f.session
                .apply_with(&f.roots, Action::Install, initial.token),
            Err(Error::Incomplete)
        ));
        assert!(
            open_relative(anchor.key(), "Uninstall", KEY_READ)
                .unwrap()
                .is_some()
        );
        assert!(
            open_relative(terminal.key(), ARP_LEAF, KEY_READ)
                .unwrap()
                .is_none()
        );
        assert!(!initial.install_path.exists() && !initial.maintenance_path.exists());
        assert!(!f.roots.programs.dir.exact(SHORTCUT).unwrap());
        f.preserve();
        drop(f);
        terminal.delete();
        neighbor.delete();
        anchor.delete();
    }
    #[test]
    fn actual_literal_terminal_link_or_malformed_marker_never_counts_as_absent() {
        let (name, anchor, neighbor) = fixture_anchor();
        let registration = terminal_fixture(&name);
        let link = FixtureKey::new(
            create_relative(
                anchor.key(),
                "Uninstall",
                KEY_READ | KEY_WRITE | DELETE,
                REG_OPTION_CREATE_LINK,
            )
            .unwrap(),
        );
        link.key()
            .set(
                "SymbolicLinkValue",
                &Value {
                    kind: REG_LINK,
                    raw: neighbor
                        .key()
                        .name()
                        .unwrap()
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect(),
                },
            )
            .unwrap();
        let failure = match registration.observe_diagnostic() {
            Err(failure) => failure,
            Ok(_) => panic!("terminal link must not be absent"),
        };
        assert_eq!(failure.stage(), StartupStage::RegistryParent);
        assert_eq!(failure.error(), NativeError::LinkOrAlias);
        assert!(matches!(
            registration.check_mutation(false, true),
            Err(NativeError::LinkOrAlias)
        ));
        assert_string(neighbor.key(), "Keep", "existing neighboring data");
        assert!(
            open_relative(neighbor.key(), ARP_LEAF, KEY_READ)
                .unwrap()
                .is_none()
        );
        link.delete();
        let malformed = FixtureKey::new(
            create_relative(
                anchor.key(),
                "Uninstall",
                KEY_READ | KEY_WRITE | DELETE,
                REG_OPTION_NON_VOLATILE,
            )
            .unwrap(),
        );
        malformed
            .key()
            .set("SymbolicLinkValue", &string("not a legitimate link marker"))
            .unwrap();
        assert!(matches!(
            registration.observe(),
            Err(NativeError::LinkOrAlias)
        ));
        assert!(matches!(
            registration.check_mutation(false, true),
            Err(NativeError::LinkOrAlias)
        ));
        assert_string(
            malformed.key(),
            "SymbolicLinkValue",
            "not a legitimate link marker",
        );
        assert!(
            open_relative(malformed.key(), ARP_LEAF, KEY_READ)
                .unwrap()
                .is_none()
        );
        malformed.delete();
        assert!(registration.observe().unwrap().is_none());
        neighbor.delete();
        anchor.delete();
    }
    #[test]
    fn actual_registry_symbolic_link_parent_refuses_without_following_or_touching_target() {
        let parent = Parent::open(
            &["Software".to_owned()],
            KEY_READ | KEY_CREATE_SUB_KEY | KEY_CREATE_LINK,
        )
        .unwrap();
        let target_name = unique();
        let link_name = unique();
        let target = FixtureKey::new(
            create_relative(
                parent.last().unwrap().0,
                &target_name,
                KEY_READ | KEY_WRITE | DELETE,
                REG_OPTION_NON_VOLATILE,
            )
            .unwrap(),
        );
        let expected = sentinel();
        for (name, value) in &expected.0 {
            target.key().set(name, value).unwrap();
        }
        assert!(target.key().observe().unwrap() == expected);
        let link = FixtureKey::new(
            create_relative(
                parent.last().unwrap().0,
                &link_name,
                KEY_READ | KEY_WRITE | DELETE,
                REG_OPTION_CREATE_LINK,
            )
            .unwrap(),
        );
        let target_path = target.key().name().unwrap();
        // MS-RRP Symbolic Links: REG_LINK data is the native target Object Name,
        // encoded as UTF-16 without a terminating NUL. Entirely isolated HKCU fixture.
        link.key()
            .set(
                "SymbolicLinkValue",
                &Value {
                    kind: REG_LINK,
                    raw: target_path
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect(),
                },
            )
            .unwrap();
        let registration = Registration {
            parents: vec!["Software".to_owned(), link_name.clone()],
            leaf: "MustNotExist".to_owned(),
            production: false,
            permit_missing_terminal: false,
        };
        assert!(matches!(
            registration.observe(),
            Err(NativeError::LinkOrAlias)
        ));
        assert!(matches!(
            registration.check_mutation(false, false),
            Err(NativeError::LinkOrAlias)
        ));
        assert!(matches!(
            registration.apply(None, Some(&sentinel())),
            Err(NativeError::LinkOrAlias)
        ));
        assert!(target.key().observe().unwrap() == expected);
        assert!(
            open_relative(target.key(), "MustNotExist", KEY_READ)
                .unwrap()
                .is_none()
        );
        // Even a final leaf link is refused, rather than treated as an owned shortcut key.
        let leaf = Registration {
            parents: vec!["Software".to_owned()],
            leaf: link_name,
            production: false,
            permit_missing_terminal: false,
        };
        assert!(matches!(
            leaf.apply(None, Some(&sentinel())),
            Err(NativeError::LinkOrAlias)
        ));
        assert!(target.key().observe().unwrap() == expected);
        // Delete the exact fixture link source handle before the distinct target.
        link.delete();
        target.delete();
    }
}
