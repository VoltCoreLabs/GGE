//! Manager-only per-user Setup, isolated from game installation and preset storage.
//! All mutations are explicit, exact owner/receipt CAS operations. A failed/incomplete
//! operation is preserved and blocks ordinary writes. Explicit recovery may
//! finalize an already applied Update or resume its exact Manager backup cut.
//! No fake rollback, unknown cleanup or P03.3/game/service installation claim.
mod explorer;
mod known;
mod native;
mod recovery;
mod registration;
mod shortcut;
mod startup;
use crate::bundle::{Bundle, MAX_EXE_BYTES};
pub use native::NativeError as Error;
use native::{Directory, DiskId, MAX_RECORD, MAX_SHORTCUT, Pin, Result, Root, Seal, SelfSource};
pub use recovery::{RecoveryBinding, RecoveryKind, RecoveryReview};
use registration::{Registration, Values};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use startup::StartupResult;
pub use startup::{StartupFailure, StartupStage};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

const INSTALL_ROOT: &str = "VoltCoreLabs.GGE.NativeSetup";
const CONTROL: &str = "Control";
const MANAGER: &str = "Manager";
const MAINTENANCE: &str = "Maintenance";
const MANAGER_EXE: &str = "gge-manager.exe";
const SETUP_EXE: &str = "Setup.exe";
const SHORTCUT: &str = "GGE Manager.lnk";
const LOCK: &str = "lock.bin";
const LOCK_BYTES: &[u8] = b"GGE Manager native setup lock v1\n";
const MAX_REVISION: u16 = 32;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Install,
    Repair,
    Update,
    Uninstall,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token {
    local: DiskId,
    programs: DiskId,
    root: Option<DiskId>,
    owner: Option<DiskId>,
    revision: Option<u16>,
    digest: Option<[u8; 32]>,
}
#[derive(Clone, Debug)]
pub struct Status {
    pub token: Token,
    pub install_path: PathBuf,
    pub maintenance_path: PathBuf,
    pub package_version: Option<String>,
    pub package_sha256: Option<String>,
    pub installed_version: Option<String>,
    pub installed_sha256: Option<String>,
    pub revision: Option<u16>,
    pub maintenance_retained: bool,
    pub repair_needed: bool,
    pub can_install: bool,
    pub can_repair: bool,
    pub can_update: bool,
    pub can_uninstall: bool,
    pub can_launch: bool,
}
/// Read-only explanation of the existing Update eligibility. No mutation
/// token, trust decision, release discovery or additional authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateReadiness {
    NoBundle,
    NoActive,
    RepairRequired,
    HistoryReserve,
    SamePayload,
    OlderPackage,
    EligibleNewer,
    EligibleSameVersion,
    Unavailable,
}
impl Status {
    pub fn update_readiness(&self) -> UpdateReadiness {
        use UpdateReadiness as R;
        let (package, proposed_hash) = match (&self.package_version, &self.package_sha256) {
            (Some(version), Some(hash)) => (version, hash),
            (None, None) => return R::NoBundle,
            _ => return R::Unavailable,
        };
        let (installed, installed_hash, revision) = match (
            &self.installed_version,
            &self.installed_sha256,
            self.revision,
        ) {
            (Some(version), Some(hash), Some(revision)) => (version, hash, revision),
            (None, None, _) => return R::NoActive,
            _ => return R::Unavailable,
        };
        if revision >= MAX_REVISION - 1 {
            return R::HistoryReserve;
        }
        if self.repair_needed {
            return R::RepairRequired;
        }
        if proposed_hash == installed_hash {
            return R::SamePayload;
        }
        let (Ok(proposed), Ok(current)) = (version(package), version(installed)) else {
            return R::Unavailable;
        };
        if proposed < current {
            return R::OlderPackage;
        }
        // Never reconstruct permission in a display helper. The exact
        // current validated backend decision remains the sole authority.
        if !self.can_update {
            return R::Unavailable;
        }
        if proposed > current {
            R::EligibleNewer
        } else {
            R::EligibleSameVersion
        }
    }
    /// A successful inspection is distinct from permission to install/repair.
    /// This closed diagnostic token contains no personal or filesystem data.
    pub fn startup_code(&self) -> &'static str {
        if self.package_version.is_none() {
            "no_bundle"
        } else if self.repair_needed {
            "repair_needed"
        } else if self.installed_version.is_some() {
            "installed"
        } else if self.can_install {
            "ready"
        } else {
            "inactive"
        }
    }
    pub fn allows(&self, action: Action) -> bool {
        match action {
            Action::Install => self.can_install,
            Action::Repair => self.can_repair,
            Action::Update => self.can_update,
            Action::Uninstall => self.can_uninstall,
        }
    }
}
#[derive(Clone)]
pub struct Session {
    bundle: Option<Bundle<'static>>,
    source: SelfSource,
}
impl Session {
    pub fn current() -> Result<Self> {
        if !crate::game_bundle::compiled().allows_manager_actions() {
            return Err(Error::Bundle);
        }
        Ok(Self {
            bundle: crate::bundle::compiled(),
            source: SelfSource::current()?,
        })
    }
    /// Same exact existing read-only current-source and inspection operations,
    /// preserving refusal policy and attaching only a closed failure stage.
    pub fn startup() -> std::result::Result<(Self, Status), StartupFailure> {
        let session = StartupStage::SelfSource.check(Self::current())?;
        let roots = Roots::current_diagnostic()?;
        let status = session.inspect_diagnostic(&roots)?;
        Ok((session, status))
    }
    pub fn inspect(&self) -> Result<Status> {
        let roots = Roots::current()?;
        self.inspect_with(&roots)
    }
    pub fn apply(&self, action: Action, token: Token) -> Result<Status> {
        let roots = Roots::current()?;
        self.apply_with(&roots, action, token)
    }
    pub fn launch(&self, token: Token) -> Result<()> {
        let roots = Roots::current()?;
        let owned = roots.open()?.ok_or(Error::WrongAction)?;
        let observed = owned.observe(&roots)?;
        let status = self.status(&roots, Some((&owned, &observed)))?;
        if status.token != token || !status.can_launch {
            return Err(Error::Conflict);
        }
        let active = owned.receipt.active.as_ref().ok_or(Error::WrongAction)?;
        let pin = owned
            .manager
            .open_file(MANAGER_EXE)?
            .ok_or(Error::Modified)?;
        if pin.seal(MAX_EXE_BYTES)? != active.manager {
            return Err(Error::Modified);
        }
        // Exact held readable executable handle denies write and delete sharing until
        // CreateProcess returns; no arbitrary command, arguments, or GTA launch.
        std::process::Command::new(pin.path())
            .current_dir(owned.manager.path())
            .spawn()
            .map_err(|_| Error::Launch)?;
        pin.verify_identity()?;
        Ok(())
    }
    /// Explicit local Explorer selection of the exact verified installed Manager.
    /// No executable launch, file mutation, arbitrary path or shell verb.
    pub fn reveal_manager(&self, token: Token) -> Result<()> {
        let roots = Roots::current()?;
        self.reveal_manager_with(&roots, token, explorer::select)
    }
    fn reveal_manager_with(
        &self,
        roots: &Roots,
        token: Token,
        select: impl FnOnce(&Directory, &Pin, Seal, &dyn Fn() -> Result<()>) -> Result<()>,
    ) -> Result<()> {
        let owned = roots.open()?.ok_or(Error::WrongAction)?;
        let observed = owned.observe(roots)?;
        let status = self.status(roots, Some((&owned, &observed)))?;
        if status.token != token || !status.can_launch {
            return Err(Error::Conflict);
        }
        let active = owned.receipt.active.as_ref().ok_or(Error::WrongAction)?;
        let pin = owned
            .manager
            .open_file(MANAGER_EXE)?
            .ok_or(Error::Modified)?;
        if pin.seal(MAX_EXE_BYTES)? != active.manager {
            return Err(Error::Modified);
        }
        // Keep the exact owner lock, roots and current executable pin alive.
        // Reobserve the same complete owned state after the Shell item is
        // resolved and immediately before the single selection request.
        let recheck = || {
            owned.verify_history(roots, &BTreeMap::new())?;
            let observed = owned.observe(roots)?;
            let current = self.status(roots, Some((&owned, &observed)))?;
            if current.token != token || !current.can_launch {
                return Err(Error::Conflict);
            }
            owned.manager.verify()?;
            pin.verify_identity()?;
            owned.verify_history(roots, &BTreeMap::new())
        };
        select(&owned.manager, &pin, active.manager, &recheck)?;
        owned.manager.verify()?;
        pin.verify_identity()
    }
    #[cfg(test)]
    fn fixture(bundle: Bundle<'static>, source: SelfSource) -> Self {
        Self {
            bundle: Some(bundle),
            source,
        }
    }
}
#[cfg(test)]
type FixtureHook = Box<dyn Fn(&str)>;
struct Roots {
    local: Root,
    programs: Root,
    registration: Registration,
    #[cfg(test)]
    cut: std::cell::Cell<Option<&'static str>>,
    #[cfg(test)]
    hook: std::cell::RefCell<Option<FixtureHook>>,
}
impl Roots {
    fn current() -> Result<Self> {
        Self::current_diagnostic().map_err(StartupFailure::error)
    }
    fn current_diagnostic() -> StartupResult<Self> {
        let local_path = StartupStage::LocalKnownFolder.check(known::local_data())?;
        let local = StartupStage::LocalRoot.check(Root::open(&local_path))?;
        let programs_path = StartupStage::ProgramsKnownFolder.check(known::programs())?;
        let programs = StartupStage::ProgramsRoot.check(Root::open(&programs_path))?;
        StartupStage::FolderScope.check(Self::verify_scope(&local, &programs))?;
        Ok(Self {
            local,
            programs,
            registration: Registration::current(),
            #[cfg(test)]
            cut: std::cell::Cell::new(None),
            #[cfg(test)]
            hook: std::cell::RefCell::new(None),
        })
    }
    #[cfg(test)]
    fn fixture(local: &Path, programs: &Path, nonce: uuid::Uuid) -> Result<Self> {
        let local = Root::open(local)?;
        let programs = Root::open(programs)?;
        Self::verify_scope(&local, &programs)?;
        Ok(Self {
            local,
            programs,
            registration: Registration::fixture(nonce),
            cut: std::cell::Cell::new(None),
            hook: std::cell::RefCell::new(None),
        })
    }
    fn verify_scope(local: &Root, programs: &Root) -> Result<()> {
        if local.dir.id() == programs.dir.id()
            || native::paths_overlap(programs.dir.path(), &local.dir.path().join(INSTALL_ROOT))?
            || native::paths_overlap(
                programs.dir.path(),
                &local.dir.path().join("io.voltcorelabs.gge.manager"),
            )?
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    fn cut(&self, point: &str) {
        #[cfg(test)]
        if let Some(hook) = self.hook.borrow().as_ref() {
            hook(point);
        }
        #[cfg(test)]
        if self.cut.get() == Some(point) {
            // Dedicated private test child only. A real no-unwind process exit at a durable
            // native phase, not a production command/path override.
            std::process::exit(77);
        }
        let _ = point;
    }
    fn legacy_diagnostic(&self) -> StartupResult<()> {
        // Defined known old NSIS current-user hints only; no assertion that all arbitrary
        // old selected destinations can be discovered. Never auto-adopt or uninstall them.
        // Same short-circuit order as the original legacy refusal: if the
        // filesystem hint exists, never inspect a later registry location.
        if StartupStage::LegacyFilesystem.check(self.local.dir.exact("GGE Manager"))? {
            return Err(StartupStage::LegacyFilesystem.failure(Error::Legacy));
        }
        if self.registration.legacy_present_diagnostic()? {
            return Err(StartupStage::LegacyRegistration.failure(Error::Legacy));
        }
        Ok(())
    }
    fn paths(&self) -> (PathBuf, PathBuf) {
        let root = self.local.dir.path().join(INSTALL_ROOT);
        (
            root.join(MANAGER).join(MANAGER_EXE),
            root.join(MAINTENANCE).join(SETUP_EXE),
        )
    }
    fn absent_view(&self) -> Result<()> {
        self.absent_diagnostic().map_err(StartupFailure::error)
    }
    fn absent_diagnostic(&self) -> StartupResult<()> {
        self.legacy_diagnostic()?;
        if StartupStage::ShortcutCollision.check(self.programs.dir.exact(SHORTCUT))? {
            return Err(StartupStage::ShortcutCollision.failure(Error::Conflict));
        }
        if self.registration.observe_diagnostic()?.is_some() {
            return Err(StartupStage::RegistryObservation.failure(Error::Conflict));
        }
        Ok(())
    }
    fn open(&self) -> Result<Option<Owned>> {
        self.open_diagnostic().map_err(StartupFailure::error)
    }
    fn open_diagnostic(&self) -> StartupResult<Option<Owned>> {
        self.legacy_diagnostic()?;
        let Some(root) = StartupStage::InstallRoot.check(self.local.dir.open_dir(INSTALL_ROOT))?
        else {
            self.absent_diagnostic()?;
            return Ok(None);
        };
        StartupStage::OwnedJournal
            .check(self.open_owned(root))
            .map(Some)
    }
    fn open_owned(&self, root: Directory) -> Result<Owned> {
        self.open_owned_with(root, |control, owner, owner_seal| {
            let (receipt, digest) = history(control, owner, owner_seal, &BTreeMap::new())?;
            Ok((receipt, digest, ()))
        })
        .map(|(owned, _)| owned)
    }
    fn open_owned_with<T>(
        &self,
        root: Directory,
        read_history: impl FnOnce(&Directory, &Owner, Seal) -> Result<(Receipt, [u8; 32], T)>,
    ) -> Result<(Owned, T)> {
        let control = root.open_dir(CONTROL)?.ok_or(Error::Incomplete)?;
        let manager = root.open_dir(MANAGER)?.ok_or(Error::Incomplete)?;
        let maintenance = root.open_dir(MAINTENANCE)?.ok_or(Error::Incomplete)?;
        // Retain the exact read/no-write/no-delete owner file through the entire
        // operation; genesis separately binds its native identity and canonical bytes.
        let owner_record = control.open_file("owner.json")?.ok_or(Error::Incomplete)?;
        let (owner_seal, raw) = owner_record.bytes(MAX_RECORD)?;
        let owner: Owner = decode(&raw)?;
        owner.check(self, &root, &control, &manager, &maintenance)?;
        let lock = control.lock_file(LOCK)?.ok_or(Error::Incomplete)?;
        if lock.seal(256)? != owner.lock
            || owner_record.seal(MAX_RECORD as u64)? != owner_seal
            || control.observe("owner.json", MAX_RECORD as u64)? != Some(owner_seal)
        {
            return Err(Error::Conflict);
        }
        let (receipt, digest, detail) = read_history(&control, &owner, owner_seal)?;
        let result = Owned {
            root,
            control,
            manager,
            maintenance,
            lock,
            owner_record,
            owner,
            receipt,
            digest,
        };
        result.verify(self)?;
        Ok((result, detail))
    }
    fn bootstrap(&self) -> Result<Owned> {
        self.absent_view()?;
        if self.local.dir.exact(INSTALL_ROOT)? {
            return Err(Error::Conflict);
        }
        let root = self.local.dir.create_dir(INSTALL_ROOT)?;
        let control = root.create_dir(CONTROL)?;
        let manager = root.create_dir(MANAGER)?;
        let maintenance = root.create_dir(MAINTENANCE)?;
        let (lock, seal) = control.create_bytes(LOCK, LOCK_BYTES)?;
        let owner = Owner {
            schema_version: 1,
            token: *uuid::Uuid::new_v4().as_bytes(),
            local: self.local.dir.id(),
            programs: self.programs.dir.id(),
            root: root.id(),
            control: control.id(),
            manager: manager.id(),
            maintenance: maintenance.id(),
            lock: seal,
        };
        owner.check(self, &root, &control, &manager, &maintenance)?;
        let owner_seal = control.append_record("owner.json", &encode(&owner)?)?;
        let owner_record = control.open_file("owner.json")?.ok_or(Error::Interrupted)?;
        if owner_record.seal(MAX_RECORD as u64)? != owner_seal {
            return Err(Error::Interrupted);
        }
        let receipt = Receipt {
            schema_version: 1,
            owner: owner.token,
            owner_record: owner_seal,
            revision: 0,
            prior_digest: None,
            intent_digest: None,
            prepared_digest: None,
            active: None,
            maintenance: None,
        };
        let raw = encode(&receipt)?;
        control.append_record(&receipt_name(0), &raw)?;
        let digest = hash(&raw);
        let result = Owned {
            root,
            control,
            manager,
            maintenance,
            lock,
            owner_record,
            owner,
            receipt,
            digest,
        };
        result.verify(self)?;
        Ok(result)
    }
    fn no_owner_token(&self) -> Token {
        Token {
            local: self.local.dir.id(),
            programs: self.programs.dir.id(),
            root: None,
            owner: None,
            revision: None,
            digest: None,
        }
    }
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    schema_version: u32,
    token: DiskId,
    local: DiskId,
    programs: DiskId,
    root: DiskId,
    control: DiskId,
    manager: DiskId,
    maintenance: DiskId,
    lock: Seal,
}
impl Owner {
    fn check(
        &self,
        roots: &Roots,
        root: &Directory,
        control: &Directory,
        manager: &Directory,
        maintenance: &Directory,
    ) -> Result<()> {
        if self.schema_version != 1
            || self.token == [0; 16]
            || self.local != roots.local.dir.id()
            || self.programs != roots.programs.dir.id()
            || self.root != root.id()
            || self.control != control.id()
            || self.manager != manager.id()
            || self.maintenance != maintenance.id()
            || self.lock.bytes != LOCK_BYTES.len() as u64
            || self.lock.digest != hash(LOCK_BYTES)
            || self.lock.identity == [0; 16]
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Active {
    version: String,
    manager: Seal,
    shortcut: Seal,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema_version: u32,
    owner: DiskId,
    // Immutable anchor to the actual canonical owner file admitted at genesis.
    owner_record: Seal,
    revision: u16,
    prior_digest: Option<[u8; 32]>,
    intent_digest: Option<[u8; 32]>,
    prepared_digest: Option<[u8; 32]>,
    active: Option<Active>,
    maintenance: Option<Seal>,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    schema_version: u32,
    owner: DiskId,
    revision: u16,
    prior_digest: [u8; 32],
    action: Action,
    old_active: Option<Active>,
    old_maintenance: Option<Seal>,
    version: Option<String>,
    manager_digest: Option<[u8; 32]>,
    setup_digest: Option<[u8; 32]>,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    schema_version: u32,
    owner: DiskId,
    revision: u16,
    intent_digest: [u8; 32],
    manager_stage: Option<Seal>,
    maintenance_stage: Option<Seal>,
    shortcut_stage: Option<Seal>,
    old_manager: Option<Seal>,
    old_maintenance: Option<Seal>,
    old_shortcut: Option<Seal>,
    next_active: Option<Active>,
    next_maintenance: Option<Seal>,
}
fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
fn encode<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    let raw = serde_json::to_vec(v).map_err(|_| Error::Integrity)?;
    if raw.is_empty() || raw.len() > MAX_RECORD {
        return Err(Error::Limit);
    }
    Ok(raw)
}
fn decode<T: DeserializeOwned + Serialize>(raw: &[u8]) -> Result<T> {
    if raw.is_empty() || raw.len() > MAX_RECORD {
        return Err(Error::Integrity);
    }
    let value: T = serde_json::from_slice(raw).map_err(|_| Error::Integrity)?;
    if encode(&value)? != raw {
        return Err(Error::Integrity);
    }
    Ok(value)
}
fn version(v: &str) -> Result<[u32; 3]> {
    let mut out = [0u32; 3];
    let parts: Vec<_> = v.split('.').collect();
    if parts.len() != 3 || v.len() > 32 {
        return Err(Error::Integrity);
    }
    for (n, part) in out.iter_mut().zip(parts) {
        if part.is_empty()
            || !part.bytes().all(|b| b.is_ascii_digit())
            || part.len() > 1 && part.starts_with('0')
        {
            return Err(Error::Integrity);
        }
        *n = part.parse().map_err(|_| Error::Integrity)?;
    }
    Ok(out)
}
fn valid_seal(seal: Seal, limit: u64) -> bool {
    seal.identity != [0; 16] && seal.bytes > 0 && seal.bytes <= limit
}
fn valid_receipt(receipt: &Receipt) -> Result<()> {
    if receipt.schema_version != 1
        || receipt.revision > MAX_REVISION
        || receipt.owner == [0; 16]
        || !valid_seal(receipt.owner_record, MAX_RECORD as u64)
        || (receipt.revision == MAX_REVISION && receipt.active.is_some())
        || receipt
            .maintenance
            .is_some_and(|s| !valid_seal(s, MAX_EXE_BYTES))
    {
        return Err(Error::Integrity);
    }
    if let Some(active) = receipt.active.as_ref() {
        version(&active.version)?;
        if receipt.maintenance.is_none()
            || !valid_seal(active.manager, MAX_EXE_BYTES)
            || !valid_seal(active.shortcut, MAX_SHORTCUT as u64)
        {
            return Err(Error::Integrity);
        }
    }
    Ok(())
}
fn receipt_name(n: u16) -> String {
    format!("r{n:04}.json")
}
fn intent_name(n: u16) -> String {
    format!("i{n:04}.json")
}
fn prepared_name(n: u16) -> String {
    format!("p{n:04}.json")
}
fn staging(kind: char, n: u16) -> String {
    format!("{kind}{n:04}.stage")
}
fn backup(kind: char, n: u16) -> String {
    format!("{kind}{n:04}.old")
}
fn shortcut_stage(owner: DiskId, n: u16) -> String {
    format!(
        "GGE Manager.native-{}-{n:04}.pending.lnk",
        crate::bundle::hex(&owner)
    )
}
fn required(control: &Directory, name: &str) -> Result<Vec<u8>> {
    control.read_record(name)?.ok_or(Error::Incomplete)
}
fn validate_step(
    old: &Receipt,
    old_digest: [u8; 32],
    intent: &Intent,
    prepared: &Prepared,
    next: &Receipt,
) -> Result<()> {
    let rev = old.revision.checked_add(1).ok_or(Error::Limit)?;
    if rev > MAX_REVISION
        || (rev == MAX_REVISION && intent.action != Action::Uninstall)
        || intent.schema_version != 1
        || prepared.schema_version != 1
        || next.schema_version != 1
        || intent.owner != old.owner
        || prepared.owner != old.owner
        || next.owner != old.owner
        || next.owner_record != old.owner_record
        || intent.revision != rev
        || prepared.revision != rev
        || next.revision != rev
        || intent.prior_digest != old_digest
        || next.prior_digest != Some(old_digest)
        || intent.old_active != old.active
        || intent.old_maintenance != old.maintenance
        || prepared.intent_digest != hash(&encode(intent)?)
        || next.intent_digest != Some(prepared.intent_digest)
        || next.prepared_digest != Some(hash(&encode(prepared)?))
        || prepared.next_active != next.active
        || prepared.next_maintenance != next.maintenance
        || prepared
            .old_manager
            .is_some_and(|s| old.active.as_ref().map(|a| a.manager) != Some(s))
        || prepared
            .old_shortcut
            .is_some_and(|s| old.active.as_ref().map(|a| a.shortcut) != Some(s))
        || prepared
            .old_maintenance
            .is_some_and(|s| old.maintenance != Some(s))
    {
        return Err(Error::Integrity);
    }
    let old_active = old.active.as_ref();
    match intent.action {
        Action::Install if old_active.is_some() => return Err(Error::Integrity),
        Action::Repair | Action::Update | Action::Uninstall if old_active.is_none() => {
            return Err(Error::Integrity);
        }
        _ => {}
    }
    if intent.action == Action::Uninstall {
        if next.active.is_some()
            || intent.version.is_some()
            || intent.manager_digest.is_some()
            || intent.setup_digest.is_some()
            || prepared.manager_stage.is_some()
            || prepared.maintenance_stage.is_some()
            || prepared.shortcut_stage.is_some()
            || next.maintenance != prepared.old_maintenance
        {
            return Err(Error::Integrity);
        }
    } else {
        let active = next.active.as_ref().ok_or(Error::Integrity)?;
        let maintenance = next.maintenance.ok_or(Error::Integrity)?;
        if intent.version.as_deref() != Some(active.version.as_str())
            || intent.manager_digest != Some(active.manager.digest)
            || intent.setup_digest != Some(maintenance.digest)
            || prepared.manager_stage.or(prepared.old_manager) != Some(active.manager)
            || prepared.maintenance_stage.or(prepared.old_maintenance) != Some(maintenance)
            || prepared.shortcut_stage.or(prepared.old_shortcut) != Some(active.shortcut)
        {
            return Err(Error::Integrity);
        }
        if intent.action == Action::Repair
            && old_active.is_none_or(|a| {
                a.version != active.version || a.manager.digest != active.manager.digest
            })
        {
            return Err(Error::Integrity);
        }
        if intent.action == Action::Update
            && old_active.is_none_or(|a| {
                version(&active.version).ok() < version(&a.version).ok()
                    || a.manager.digest == active.manager.digest
            })
        {
            return Err(Error::Integrity);
        }
    }
    valid_receipt(next)
}
fn history_prefix(
    control: &Directory,
    owner: &Owner,
    owner_seal: Seal,
) -> Result<(Receipt, [u8; 32], BTreeSet<String>)> {
    let bytes = required(control, &receipt_name(0))?;
    let mut receipt: Receipt = decode(&bytes)?;
    valid_receipt(&receipt)?;
    if receipt.owner != owner.token
        || receipt.owner_record != owner_seal
        || receipt.revision != 0
        || receipt.prior_digest.is_some()
        || receipt.intent_digest.is_some()
        || receipt.prepared_digest.is_some()
        || receipt.active.is_some()
        || receipt.maintenance.is_some()
    {
        return Err(Error::Integrity);
    }
    let mut digest = hash(&bytes);
    let mut expected = BTreeSet::from(["owner.json".to_owned(), LOCK.to_owned(), receipt_name(0)]);
    for n in 1..=MAX_REVISION {
        let Some(bytes) = control.read_record(&receipt_name(n))? else {
            break;
        };
        let intent: Intent = decode(&required(control, &intent_name(n))?)?;
        let prepared: Prepared = decode(&required(control, &prepared_name(n))?)?;
        let next: Receipt = decode(&bytes)?;
        validate_step(&receipt, digest, &intent, &prepared, &next)?;
        expected.extend([receipt_name(n), intent_name(n), prepared_name(n)]);
        receipt = next;
        digest = hash(&bytes);
    }
    Ok((receipt, digest, expected))
}

fn history(
    control: &Directory,
    owner: &Owner,
    owner_seal: Seal,
    allowed_current: &BTreeMap<String, Seal>,
) -> Result<(Receipt, [u8; 32])> {
    let (receipt, digest, mut expected) = history_prefix(control, owner, owner_seal)?;
    // Only the exact phase-local files admitted by this operation may coexist
    // with the validated prior history. The caller must compare the old receipt
    // digest as well, so an inserted/replaced receipt cannot change authority.
    for (name, seal) in allowed_current {
        if !expected.insert(name.clone()) || control.observe(name, seal.bytes)? != Some(*seal) {
            return Err(Error::Conflict);
        }
    }
    if expected != control.names()? {
        // Pending/backup/extra record indicates an interrupted operation or unknown
        // private artifact. No auto-repair, overwrite, adopt or deletion of it.
        return Err(Error::Incomplete);
    }
    control.verify()?;
    Ok((receipt, digest))
}
struct Owned {
    root: Directory,
    control: Directory,
    manager: Directory,
    maintenance: Directory,
    lock: Pin,
    owner_record: Pin,
    owner: Owner,
    receipt: Receipt,
    digest: [u8; 32],
}
struct Observed {
    manager: Option<Seal>,
    maintenance: Option<Seal>,
    shortcut: Option<Seal>,
    registry: Option<Values>,
}
impl Owned {
    fn token(&self, roots: &Roots) -> Token {
        Token {
            local: roots.local.dir.id(),
            programs: roots.programs.dir.id(),
            root: Some(self.root.id()),
            owner: Some(self.owner.token),
            revision: Some(self.receipt.revision),
            digest: Some(self.digest),
        }
    }
    fn verify(&self, roots: &Roots) -> Result<()> {
        roots.local.dir.verify()?;
        roots.programs.dir.verify()?;
        self.root.verify()?;
        self.control.verify()?;
        self.manager.verify()?;
        self.maintenance.verify()?;
        self.owner.check(
            roots,
            &self.root,
            &self.control,
            &self.manager,
            &self.maintenance,
        )?;
        let canonical_owner = encode(&self.owner)?;
        if self.lock.seal(256)? != self.owner.lock
            || self.receipt.owner_record.bytes != canonical_owner.len() as u64
            || self.receipt.owner_record.digest != hash(&canonical_owner)
            || self.owner_record.seal(MAX_RECORD as u64)? != self.receipt.owner_record
            || self.control.observe("owner.json", MAX_RECORD as u64)?
                != Some(self.receipt.owner_record)
            || self.root.names()?
                != BTreeSet::from([
                    CONTROL.to_owned(),
                    MANAGER.to_owned(),
                    MAINTENANCE.to_owned(),
                ])
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    fn verify_history(
        &self,
        roots: &Roots,
        allowed_current: &BTreeMap<String, Seal>,
    ) -> Result<()> {
        self.verify(roots)?;
        let (receipt, digest) = history(
            &self.control,
            &self.owner,
            self.receipt.owner_record,
            allowed_current,
        )?;
        if receipt != self.receipt || digest != self.digest {
            return Err(Error::Conflict);
        }
        self.verify(roots)
    }
    fn expected_registry(&self, active: Option<&Active>) -> Result<Option<Values>> {
        active
            .map(|a| {
                registration::values(
                    &crate::bundle::hex(&self.owner.token),
                    &a.version,
                    &self.manager.path().join(MANAGER_EXE),
                    &self.maintenance.path().join(SETUP_EXE),
                )
            })
            .transpose()
    }
    fn observe(&self, roots: &Roots) -> Result<Observed> {
        self.observe_state(
            roots,
            self.receipt.active.as_ref(),
            self.receipt.maintenance,
        )
    }
    fn observe_state(
        &self,
        roots: &Roots,
        active: Option<&Active>,
        maintenance: Option<Seal>,
    ) -> Result<Observed> {
        self.verify(roots)?;
        let managers = self.manager.names()?;
        let maintenances = self.maintenance.names()?;
        if managers.iter().any(|n| n != MANAGER_EXE) || maintenances.iter().any(|n| n != SETUP_EXE)
        {
            return Err(Error::Modified);
        }
        let manager = self.manager.observe(MANAGER_EXE, MAX_EXE_BYTES)?;
        let actual_maintenance = self.maintenance.observe(SETUP_EXE, MAX_EXE_BYTES)?;
        if manager.is_some_and(|s| active.map(|a| a.manager) != Some(s))
            || actual_maintenance.is_some_and(|s| maintenance != Some(s))
        {
            return Err(Error::Modified);
        }
        let shortcut = if let Some(pin) = roots.programs.dir.open_file(SHORTCUT)? {
            let expected = active.map(|a| a.shortcut).ok_or(Error::Modified)?;
            let (seal, bytes) = pin.bytes(MAX_SHORTCUT)?;
            if seal != expected {
                return Err(Error::Modified);
            }
            shortcut::verify(&bytes, &self.manager.path().join(MANAGER_EXE))?;
            Some(seal)
        } else {
            None
        };
        let registry = if active.is_some() {
            roots.registration.observe_active()?
        } else {
            roots.registration.observe()?
        };
        let expected = self.expected_registry(active)?;
        if registry
            .as_ref()
            .is_some_and(|v| expected.as_ref() != Some(v))
        {
            return Err(Error::Modified);
        }
        Ok(Observed {
            manager,
            maintenance: actual_maintenance,
            shortcut,
            registry,
        })
    }
    fn exactly(
        &self,
        roots: &Roots,
        active: Option<&Active>,
        maintenance: Option<Seal>,
    ) -> Result<Observed> {
        let observation = self.observe_state(roots, active, maintenance)?;
        if observation.manager != active.map(|a| a.manager)
            || observation.maintenance != maintenance
            || observation.shortcut != active.map(|a| a.shortcut)
            || observation.registry != self.expected_registry(active)?
        {
            return Err(Error::Interrupted);
        }
        Ok(observation)
    }
}
impl Session {
    fn inspect_with(&self, roots: &Roots) -> Result<Status> {
        self.inspect_diagnostic(roots)
            .map_err(StartupFailure::error)
    }
    fn inspect_diagnostic(&self, roots: &Roots) -> StartupResult<Status> {
        match roots.open_diagnostic()? {
            None => StartupStage::Status.check(self.status(roots, None)),
            Some(owned) => {
                let observed = StartupStage::OwnedObservation.check(owned.observe(roots))?;
                StartupStage::Status.check(self.status(roots, Some((&owned, &observed))))
            }
        }
    }
    fn status(&self, roots: &Roots, loaded: Option<(&Owned, &Observed)>) -> Result<Status> {
        let (install_path, maintenance_path) = roots.paths();
        let package_version = self.bundle.map(|b| b.version().to_owned());
        let package_sha256 = self.bundle.map(|b| crate::bundle::hex(&b.digest()));
        let mut status = Status {
            token: roots.no_owner_token(),
            install_path,
            maintenance_path,
            package_version,
            package_sha256,
            installed_version: None,
            installed_sha256: None,
            revision: None,
            maintenance_retained: false,
            repair_needed: false,
            can_install: self.bundle.is_some(),
            can_repair: false,
            can_update: false,
            can_uninstall: false,
            can_launch: false,
        };
        if let Some((owned, observed)) = loaded {
            status.token = owned.token(roots);
            status.revision = Some(owned.receipt.revision);
            status.maintenance_retained = observed.maintenance.is_some();
            // The final revision is reserved for removing an active Manager. Never
            // consume its exit slot with install, repair or update.
            let capacity = owned.receipt.revision < MAX_REVISION - 1;
            let exit_capacity = owned.receipt.revision < MAX_REVISION;
            if let Some(active) = owned.receipt.active.as_ref() {
                status.installed_version = Some(active.version.clone());
                status.installed_sha256 = Some(crate::bundle::hex(&active.manager.digest));
                status.can_install = false;
                status.repair_needed = observed.manager.is_none()
                    || observed.maintenance.is_none()
                    || observed.shortcut.is_none()
                    || observed.registry.is_none();
                status.can_launch = !status.repair_needed;
                status.can_uninstall = exit_capacity && self.bundle.is_some();
                status.can_repair = capacity
                    && status.repair_needed
                    && self.bundle.is_some_and(|b| {
                        b.version() == active.version && b.digest() == active.manager.digest
                    })
                    && (observed.maintenance.is_some()
                        || owned.receipt.maintenance.is_some_and(|s| {
                            s.digest == self.source.seal.digest && s.bytes == self.source.seal.bytes
                        }));
                status.can_update = capacity
                    && !status.repair_needed
                    && self.bundle.is_some_and(|b| {
                        b.digest() != active.manager.digest
                            && version(b.version()).ok() >= version(&active.version).ok()
                    });
            } else {
                status.can_install = capacity && self.bundle.is_some();
            }
        }
        Ok(status)
    }
    fn apply_with(&self, roots: &Roots, action: Action, token: Token) -> Result<Status> {
        let bundle = self.bundle.ok_or(Error::Bundle)?;
        if bundle.is_empty()
            || bundle.len() > MAX_EXE_BYTES
            || hash(bundle.bytes()) != bundle.digest()
        {
            return Err(Error::Bundle);
        }
        version(bundle.version())?;
        let registry_admission = roots
            .registration
            .check_mutation(action == Action::Uninstall, action == Action::Install)?;
        let (mut owned, bootstrapped) = match roots.open()? {
            Some(owned) => (owned, false),
            None => {
                if action != Action::Install || token != roots.no_owner_token() {
                    return Err(Error::Conflict);
                }
                // Capacity check before any creation; native space observation is not a
                // reservation and all real write failures still preserve incomplete work.
                if roots.local.free_space()?
                    < bundle
                        .len()
                        .saturating_add(self.source.seal.bytes)
                        .saturating_add(16 * 1024 * 1024)
                {
                    return Err(Error::Limit);
                }
                // Bootstrap itself may already have created private objects if it
                // fails. Preserve them and report uncertainty, not a harmless retry.
                (roots.bootstrap().map_err(|_| Error::Interrupted)?, true)
            }
        };
        let observed = owned.observe(roots)?;
        let status = self.status(roots, Some((&owned, &observed)))?;
        // Bootstrap is the only explicit transition from absence to the freshly owned
        // genesis. Otherwise exact owner, root, revision and receipt digest CAS.
        if !bootstrapped && status.token != token {
            return Err(Error::Conflict);
        }
        if !status.allows(action) {
            return Err(Error::WrongAction);
        }
        let rev = owned.receipt.revision + 1;
        let old_active = owned.receipt.active.clone();
        let old_maintenance = owned.receipt.maintenance;
        let uninstall = action == Action::Uninstall;
        let need_manager = !uninstall && (action != Action::Repair || observed.manager.is_none());
        let need_maintenance = !uninstall
            && (observed.maintenance.is_none()
                || matches!(action, Action::Install | Action::Update)
                    && observed.maintenance.is_some_and(|s| {
                        s.digest != self.source.seal.digest || s.bytes != self.source.seal.bytes
                    }));
        let need_shortcut = !uninstall && observed.shortcut.is_none();
        let mut required_space = 16 * 1024 * 1024u64;
        if need_manager {
            required_space = required_space.saturating_add(bundle.len())
        }
        if need_maintenance {
            required_space = required_space.saturating_add(self.source.seal.bytes)
        }
        if roots.local.free_space()? < required_space {
            return Err(Error::Limit);
        }
        if need_shortcut && roots.programs.free_space()? < MAX_SHORTCUT as u64 {
            return Err(Error::Limit);
        }
        // Fail early for known executing/locked owned files, before durable intent.
        if (uninstall || need_manager)
            && let Some(seal) = observed.manager
        {
            drop(owned.manager.exclusive_delete(MANAGER_EXE, seal)?);
        }
        if need_maintenance && let Some(seal) = observed.maintenance {
            drop(owned.maintenance.exclusive_delete(SETUP_EXE, seal)?);
        }
        if uninstall && let Some(seal) = observed.shortcut {
            drop(roots.programs.dir.exclusive_delete(SHORTCUT, seal)?);
        }
        let intent = Intent {
            schema_version: 1,
            owner: owned.owner.token,
            revision: rev,
            prior_digest: owned.digest,
            action,
            old_active,
            old_maintenance,
            version: (!uninstall).then(|| bundle.version().to_owned()),
            manager_digest: (!uninstall).then(|| bundle.digest()),
            setup_digest: if uninstall {
                None
            } else if need_maintenance {
                Some(self.source.seal.digest)
            } else {
                observed.maintenance.map(|s| s.digest)
            },
        };
        let intent_raw = encode(&intent)?;
        // After the first possible durable intent write, any failure is an
        // interrupted operation with uncertain partial own-file/metadata changes.
        // Do not surface a normal preflight refusal or promise a safe retry.
        let result = (|| -> Result<Status> {
            let intent_seal = owned
                .control
                .append_record(&intent_name(rev), &intent_raw)?;
            let mut current = BTreeMap::from([(intent_name(rev), intent_seal)]);
            roots.cut("intent");
            // Private file staging after intent. Any incomplete operation is preserved and
            // refuses subsequent writes rather than claiming an unimplemented auto rollback.
            let manager_stage = if need_manager {
                Some(
                    owned
                        .control
                        .create_file(
                            &staging('m', rev),
                            bundle.len(),
                            bundle.digest(),
                            bundle.bytes(),
                        )?
                        .1,
                )
            } else {
                None
            };
            let maintenance_stage = if need_maintenance {
                Some(self.source.copy_to(&owned.control, &staging('s', rev))?)
            } else {
                None
            };
            let temporary_shortcut = shortcut_stage(owned.owner.token, rev);
            let shortcut_stage = if need_shortcut {
                let bytes = shortcut::create(&owned.manager.path().join(MANAGER_EXE))?;
                let (_, seal) = roots
                    .programs
                    .dir
                    .create_bytes(&temporary_shortcut, &bytes)?;
                Some(seal)
            } else {
                None
            };
            let next_active = if uninstall {
                None
            } else {
                Some(Active {
                    version: bundle.version().to_owned(),
                    manager: manager_stage.or(observed.manager).ok_or(Error::Integrity)?,
                    shortcut: shortcut_stage
                        .or(observed.shortcut)
                        .ok_or(Error::Integrity)?,
                })
            };
            let next_maintenance = maintenance_stage.or(observed.maintenance);
            let prepared = Prepared {
                schema_version: 1,
                owner: owned.owner.token,
                revision: rev,
                intent_digest: hash(&intent_raw),
                manager_stage,
                maintenance_stage,
                shortcut_stage,
                old_manager: observed.manager,
                old_maintenance: observed.maintenance,
                old_shortcut: observed.shortcut,
                next_active: next_active.clone(),
                next_maintenance,
            };
            let prepared_raw = encode(&prepared)?;
            let next = Receipt {
                schema_version: 1,
                owner: owned.owner.token,
                owner_record: owned.receipt.owner_record,
                revision: rev,
                prior_digest: Some(owned.digest),
                intent_digest: Some(hash(&intent_raw)),
                prepared_digest: Some(hash(&prepared_raw)),
                active: next_active.clone(),
                maintenance: next_maintenance,
            };
            validate_step(&owned.receipt, owned.digest, &intent, &prepared, &next)?;
            let prepared_seal = owned
                .control
                .append_record(&prepared_name(rev), &prepared_raw)?;
            current.insert(prepared_name(rev), prepared_seal);
            if let Some(seal) = manager_stage {
                current.insert(staging('m', rev), seal);
            }
            if let Some(seal) = maintenance_stage {
                current.insert(staging('s', rev), seal);
            }
            roots.cut("prepared");
            owned.verify_history(roots, &current)?;
            if let Some(seal) = shortcut_stage
                && roots
                    .programs
                    .dir
                    .observe(&temporary_shortcut, seal.bytes)?
                    != Some(seal)
            {
                return Err(Error::Conflict);
            }
            // Before all live mutations, revalidate prior file/shortcut/key ownership. Staged
            // files are private control entries; active payload and user settings untouched.
            let fresh = owned.observe(roots)?;
            if fresh.manager != observed.manager
                || fresh.maintenance != observed.maintenance
                || fresh.shortcut != observed.shortcut
                || fresh.registry != observed.registry
            {
                return Err(Error::Conflict);
            }
            // Only here, after the durable prepared record and exact pre-live
            // revalidation, may explicit Install create the fixed missing ARP
            // terminal. Keep its verified native chain through leaf publication.
            let desired = owned.expected_registry(next_active.as_ref())?;
            let registry_prepared = roots.registration.prepare_mutation(
                registry_admission,
                observed.registry.as_ref(),
                desired.as_ref(),
            )?;
            roots.cut("registry-parent-prepared");
            owned.verify_history(roots, &current)?;
            roots.registration.reverify_prepared(&registry_prepared)?;
            if uninstall {
                if let Some(seal) = observed.manager {
                    owned.manager.remove_owned(MANAGER_EXE, seal)?;
                }
                if let Some(seal) = observed.shortcut {
                    roots.programs.dir.remove_owned(SHORTCUT, seal)?;
                }
            } else {
                if let Some(seal) = manager_stage {
                    if let Some(old) = observed.manager {
                        owned.manager.move_owned(
                            MANAGER_EXE,
                            &owned.control,
                            &backup('m', rev),
                            old,
                        )?;
                        current.insert(backup('m', rev), old);
                        roots.cut("old-manager-backed-up");
                    }
                    owned.control.move_owned(
                        &staging('m', rev),
                        &owned.manager,
                        MANAGER_EXE,
                        seal,
                    )?;
                    current.remove(&staging('m', rev));
                }
                if let Some(seal) = maintenance_stage {
                    if let Some(old) = observed.maintenance {
                        owned.maintenance.move_owned(
                            SETUP_EXE,
                            &owned.control,
                            &backup('s', rev),
                            old,
                        )?;
                        current.insert(backup('s', rev), old);
                    }
                    owned.control.move_owned(
                        &staging('s', rev),
                        &owned.maintenance,
                        SETUP_EXE,
                        seal,
                    )?;
                    current.remove(&staging('s', rev));
                }
                if let Some(seal) = shortcut_stage {
                    roots.programs.dir.move_owned(
                        &temporary_shortcut,
                        &roots.programs.dir,
                        SHORTCUT,
                        seal,
                    )?;
                }
            }
            owned.verify_history(roots, &current)?;
            roots.registration.apply_prepared(registry_prepared)?;
            // Exact old backups are removed only after new payload/registration verified;
            // never remove an unexplained object or recursively clean a directory.
            owned.exactly(roots, next_active.as_ref(), next_maintenance)?;
            roots.cut("applied-backups");
            if manager_stage.is_some()
                && let Some(old) = observed.manager
            {
                owned.control.remove_owned(&backup('m', rev), old)?;
                current.remove(&backup('m', rev));
            }
            if maintenance_stage.is_some()
                && let Some(old) = observed.maintenance
            {
                owned.control.remove_owned(&backup('s', rev), old)?;
                current.remove(&backup('s', rev));
            }
            let manager_pin = owned.manager.open_file(MANAGER_EXE)?;
            let maintenance_pin = owned.maintenance.open_file(SETUP_EXE)?;
            let shortcut_pin = roots.programs.dir.open_file(SHORTCUT)?;
            // These ordinary no-write/no-delete handles remain live through final receipt.
            owned.exactly(roots, next_active.as_ref(), next_maintenance)?;
            owned.verify_history(roots, &current)?;
            let next_raw = encode(&next)?;
            roots.cut("final-ready");
            owned.control.append_record(&receipt_name(rev), &next_raw)?;
            if required(&owned.control, &receipt_name(rev))? != next_raw {
                return Err(Error::Interrupted);
            }
            let (committed, digest) = history(
                &owned.control,
                &owned.owner,
                owned.receipt.owner_record,
                &BTreeMap::new(),
            )?;
            if committed != next || digest != hash(&next_raw) {
                return Err(Error::Interrupted);
            }
            roots.cut("receipt-committed");
            let final_observed = owned
                .exactly(roots, next_active.as_ref(), next_maintenance)
                .map_err(|_| Error::Interrupted)?;
            // Settle this exact committed revision while the exclusive operation
            // lock and all actual payload pins remain held. Never return another
            // writer's later revision as this operation's success receipt.
            owned.receipt = committed;
            owned.digest = digest;
            owned.verify_history(roots, &BTreeMap::new())?;
            let status = self.status(roots, Some((&owned, &final_observed)))?;
            drop((manager_pin, maintenance_pin, shortcut_pin));
            Ok(status)
        })();
        result.map_err(|_| Error::Interrupted)
    }
}
#[cfg(test)]
mod tests;
