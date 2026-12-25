//! Exact HKCU registration only. No shell, elevation, HKLM, recursive key deletion,
//! arbitrary registry paths or mutation of another product's values. Existing ancestor
//! keys are opened one segment at a time without following symbolic links; only the
//! exact leaf may be created. Same-user concurrent arbitrary Registry edits are not
//! an isolation boundary; exact own values and parent names are re-observed pre/post.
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
        self.verify()?;
        component(leaf)?;
        if self.open_leaf(leaf, KEY_READ)?.is_some() {
            return Err(NativeError::Conflict);
        }
        let key = create_relative(
            self.last()?.0,
            leaf,
            KEY_READ | KEY_WRITE,
            REG_OPTION_NON_VOLATILE,
        )?;
        // Must be exactly the newly created child, before writing any value.
        self.verify_leaf(&key, leaf)?;
        Ok(key)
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
pub(super) struct Registration {
    parents: Vec<String>,
    leaf: String,
    production: bool,
}
impl Registration {
    pub fn current() -> Self {
        Self {
            parents: ARP_PARENT.map(str::to_owned).to_vec(),
            leaf: ARP_LEAF.to_owned(),
            production: true,
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture(nonce: uuid::Uuid) -> Self {
        Self {
            parents: vec!["Software".to_owned()],
            leaf: format!("GGE-Native-Setup-Fixture-{}", nonce.simple()),
            production: false,
        }
    }
    fn parent(&self, access: u32) -> Result<Parent> {
        Parent::open(&self.parents, access)
    }
    pub fn legacy_present_diagnostic(&self) -> StartupResult<bool> {
        if self.production {
            let parent = StartupStage::RegistryParent.check(self.parent(KEY_READ))?;
            for key in LEGACY {
                if StartupStage::LegacyRegistration
                    .check(parent.open_leaf(key, KEY_READ))?
                    .is_some()
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    pub fn observe(&self) -> Result<Option<Values>> {
        self.observe_diagnostic().map_err(StartupFailure::error)
    }
    pub fn observe_diagnostic(&self) -> StartupResult<Option<Values>> {
        let parent = StartupStage::RegistryParent.check(self.parent(KEY_READ))?;
        let existing =
            StartupStage::RegistryObservation.check(parent.open_leaf(&self.leaf, KEY_READ))?;
        StartupStage::RegistryObservation.check(
            existing
                .map(|key| {
                    let values = key.observe()?;
                    parent.verify_leaf(&key, &self.leaf)?;
                    Ok(values)
                })
                .transpose(),
        )
    }
    /// Existing fixed parent and required leaf access before any Setup writes.
    /// Opening a parent for permission checks does not create or change a key.
    pub fn check_mutation(&self, removing: bool) -> Result<()> {
        let parent = self.parent(KEY_READ | KEY_CREATE_SUB_KEY)?;
        let _ = parent.open_leaf(
            &self.leaf,
            KEY_READ | if removing { DELETE } else { KEY_WRITE },
        )?;
        parent.verify()
    }
    pub fn apply(&self, before: Option<&Values>, desired: Option<&Values>) -> Result<()> {
        let parent = self.parent(KEY_READ | KEY_CREATE_SUB_KEY)?;
        let actual = parent
            .open_leaf(&self.leaf, KEY_READ)?
            .map(|key| key.observe())
            .transpose()?;
        if actual.as_ref() != before {
            return Err(NativeError::Modified);
        }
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
            registration.check_mutation(false),
            Err(NativeError::Unavailable)
        ));
        assert!(matches!(
            registration.apply(None, Some(&sentinel())),
            Err(NativeError::Unavailable)
        ));
        assert!(parent.open_leaf(&missing, KEY_READ).unwrap().is_none());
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
        };
        assert!(matches!(
            registration.observe(),
            Err(NativeError::LinkOrAlias)
        ));
        assert!(matches!(
            registration.check_mutation(false),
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
