//! Orchestration only. The native capability owns every filesystem mutation and
//! revalidation; the record codec owns canonical structure and signed metadata.
use super::native::{FileSeal, Inventory, LockedFs, NativeError, NativeFs, TxPath};
use super::records::*;
use super::{
    Action, Error, Expected, LiveEvidence, Outcome, Policy, ResolvedAsset, Status, authorize,
    overlaps, process_clear,
};
use crate::discovery::Candidate;
use crate::native::NativeRoot;
use crate::package::{self, PinnedPackage, VerifiedManifest};
use crate::preflight::RootId;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const RESERVE: u64 = 64 * 1024 * 1024;
const CONTROL: &str = "gge-install-state";
const PHASES: [Phase; 3] = [Phase::Published, Phase::Verified, Phase::Cleaned];

#[cfg(test)]
type NativeCut = Box<dyn Fn(super::native::FaultPoint, &TxPath)>;
#[derive(Default)]
pub(super) struct Hooks<'a> {
    #[cfg(test)]
    pub cut: Option<&'a mut dyn FnMut(&str)>,
    #[cfg(test)]
    pub native_cut: Option<NativeCut>,
    #[cfg(test)]
    pub insufficient_space: bool,
    #[cfg(test)]
    pub deny_write: bool,
    #[cfg(not(test))]
    marker: std::marker::PhantomData<&'a ()>,
}
impl Hooks<'_> {
    fn at(&mut self, label: &str) {
        #[cfg(test)]
        if let Some(cut) = &mut self.cut {
            cut(label);
        }
        #[cfg(not(test))]
        let _ = label;
    }
    fn check_space(&self, native: &NativeFs, total: u64) -> Result<(), Error> {
        #[cfg(test)]
        if self.insufficient_space {
            return Err(Error::InsufficientSpace);
        }
        let needed = total.checked_add(RESERVE).ok_or(Error::Capacity)?;
        if native.free_space().map_err(native_error)? < needed {
            return Err(Error::InsufficientSpace);
        }
        Ok(())
    }
    fn check_write(&self) -> Result<(), Error> {
        #[cfg(test)]
        if self.deny_write {
            return Err(Error::NativeUnavailable);
        }
        Ok(())
    }
}
fn native_error(error: NativeError) -> Error {
    match error {
        NativeError::InvalidPath
        | NativeError::NotLocal
        | NativeError::LinkOrAlias
        | NativeError::NonRegular => Error::UnsafePath,
        NativeError::Locked => Error::Locked,
        NativeError::Conflict => Error::Conflict,
        NativeError::Limit => Error::Capacity,
        NativeError::Integrity => Error::Integrity,
        NativeError::Source => Error::PackageRefused,
        NativeError::Interrupted => Error::PublicationUncertain,
        NativeError::Unavailable => Error::NativeUnavailable,
    }
}
fn invalid(_: RecordError) -> Error {
    Error::InvalidRecord
}
fn id(bytes: [u8; 16]) -> Result<Id, Error> {
    Id::from_bytes(bytes).map_err(invalid)
}
fn seal(value: &FileSeal) -> Result<Seal, Error> {
    Ok(Seal {
        identity: id(value.identity)?,
        bytes: value.bytes,
        digest: value.digest,
    })
}
fn native_seal(value: &Seal) -> FileSeal {
    FileSeal {
        identity: value.identity.as_bytes(),
        bytes: value.bytes,
        digest: value.digest,
    }
}
fn control(value: &str) -> Result<TxPath, Error> {
    TxPath::control(value).map_err(native_error)
}
fn live(value: &str) -> Result<TxPath, Error> {
    TxPath::live(value).map_err(native_error)
}
fn receipt_name(rev: u16) -> String {
    format!("r{rev:04}.json")
}
fn op_name(rev: u16) -> String {
    format!("t{rev:04}")
}
fn op_file(rev: u16, name: &str) -> String {
    format!("{}/{}.json", op_name(rev), name)
}
fn stage_name(rev: u16, path: &str) -> String {
    format!("{}/stage/{path}", op_name(rev))
}
fn full_control(path: &str) -> String {
    format!("{CONTROL}/{path}")
}
fn strip_control(path: &str) -> Result<&str, Error> {
    path.strip_prefix("gge-install-state/")
        .ok_or(Error::InvalidRecord)
}
fn gen_root(rev: u16) -> String {
    format!("gge/generations/g{rev:04}")
}
fn physical(rev: u16, logical: &str) -> Result<String, Error> {
    let tail = logical.strip_prefix("gge/").ok_or(Error::InvalidRecord)?;
    let path = format!("{}/{tail}", gen_root(rev));
    live(&path)?;
    Ok(path)
}
fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Published => "published",
        Phase::Verified => "verified",
        Phase::Cleaned => "cleaned",
    }
}
fn get_generation(receipt: &Receipt, generation: u16) -> Result<&Generation, Error> {
    receipt
        .generations
        .iter()
        .find(|g| g.generation == generation)
        .ok_or(Error::InvalidRecord)
}
fn active(receipt: &Receipt) -> Result<Option<&Generation>, Error> {
    receipt
        .active
        .map(|g| get_generation(receipt, g))
        .transpose()
}
fn complete(g: &Generation) -> bool {
    g.complete()
}
fn status_of(receipt: &Receipt, pending: Option<u16>) -> Result<Status, Error> {
    Ok(Status {
        install_id: receipt.owner.install_id.as_bytes(),
        revision: receipt.revision,
        active_generation: receipt.active,
        active_version: active(receipt)?.map(|g| g.manifest.release_version().to_owned()),
        previous_generation: receipt.previous,
        retained_generations: receipt.generations.len(),
        pending_revision: pending,
        live_evidence: if pending.is_some() {
            LiveEvidence::Pending
        } else {
            LiveEvidence::VerifiedSnapshot
        },
    })
}
fn expect(receipt: &Receipt, expected: Expected) -> Result<(), Error> {
    if expected
        != (Expected::Revision {
            install_id: receipt.owner.install_id.as_bytes(),
            revision: receipt.revision,
        })
    {
        return Err(Error::Conflict);
    }
    Ok(())
}
fn open_package_root(
    target: &NativeRoot,
    path: Option<&Path>,
) -> Result<Option<NativeRoot>, Error> {
    let Some(path) = path else {
        return Ok(None);
    };
    let source = NativeRoot::open(path).map_err(|_| Error::PackageRefused)?;
    if source.identity() == target.identity() || overlaps(source.path(), target.path()) {
        return Err(Error::SourceOverlapsTarget);
    }
    Ok(Some(source))
}
fn open_package<'a>(root: &'a NativeRoot, policy: Policy) -> Result<PinnedPackage<'a>, Error> {
    match policy {
        Policy::Production => package::open_pinned_release(root),
        #[cfg(test)]
        Policy::Fixture => package::fixture::open_pinned_release(root),
    }
    .map_err(|_| Error::PackageRefused)
}
fn manifest_of(source: &PinnedPackage<'_>) -> ManifestRecord {
    ManifestRecord::from_manifest(source.manifest())
}
fn version(manifest: &ManifestRecord) -> Result<[u32; 3], Error> {
    let v: Vec<_> = manifest
        .release_version()
        .split('.')
        .map(|x| x.parse::<u32>().map_err(|_| Error::InvalidRecord))
        .collect::<Result<_, _>>()?;
    v.try_into().map_err(|_| Error::InvalidRecord)
}
fn native_open(root: &NativeRoot) -> Result<NativeFs, Error> {
    NativeFs::open(root.path(), RootId(root.identity().scope_id().0)).map_err(native_error)
}
fn raw(fs: &NativeFs, name: &str) -> Result<Option<Vec<u8>>, Error> {
    fs.read_record(&control(name)?, MAX_RECORD_BYTES)
        .map(|v| v.map(|(_, bytes)| bytes))
        .map_err(native_error)
}
fn required(fs: &NativeFs, name: &str) -> Result<Vec<u8>, Error> {
    raw(fs, name)?.ok_or(Error::IncompleteJournal)
}
fn put(lock: &LockedFs<'_>, name: &str, bytes: &[u8]) -> Result<(), Error> {
    lock.resume_record(&control(name)?, bytes)
        .map_err(native_error)?;
    if required(lock.fs(), name)? != bytes {
        return Err(Error::Integrity);
    }
    Ok(())
}
fn owner_at(fs: &NativeFs, policy: Policy, build: [u16; 4]) -> Result<Option<Owner>, Error> {
    let Some(bytes) = raw(fs, "identity.json")? else {
        if fs
            .observe_dir(&TxPath::control_root())
            .map_err(native_error)?
            .is_some()
        {
            return Err(Error::IncompleteJournal);
        }
        return Ok(None);
    };
    let owner = decode_owner(&bytes, policy.record()).map_err(invalid)?;
    if owner.root.as_bytes() != fs.identity() || owner.game.build != build {
        return Err(Error::Conflict);
    }
    let expected_scope = match policy {
        Policy::Production => BuildScope::Production,
        #[cfg(test)]
        Policy::Fixture => BuildScope::Fixture,
    };
    if owner.game.scope != expected_scope {
        return Err(Error::Conflict);
    }
    Ok(Some(owner))
}
fn reopen<'a>(fs: &'a NativeFs, owner: &Owner, policy: Policy) -> Result<LockedFs<'a>, Error> {
    let lock = fs
        .reopen_control(owner.control.as_bytes(), native_seal(&owner.lock))
        .map_err(native_error)?;
    if lock.state_id() != owner.control.as_bytes()
        || seal(&lock.lock_seal())? != owner.lock
        || decode_owner(&required(fs, "identity.json")?, policy.record()).map_err(invalid)?
            != *owner
    {
        return Err(Error::Conflict);
    }
    Ok(lock)
}
fn genesis(owner: &Owner) -> Receipt {
    Receipt {
        owner: owner.clone(),
        revision: 0,
        active: None,
        previous: None,
        parents: vec![],
        generations: vec![],
        prior_digest: None,
    }
}
fn read_owner_seal(lock: &LockedFs<'_>, owner: &Owner, policy: Policy) -> Result<FileSeal, Error> {
    let (seal, bytes) = lock
        .fs()
        .read_record(&control("identity.json")?, MAX_RECORD_BYTES)
        .map_err(native_error)?
        .ok_or(Error::IncompleteJournal)?;
    if bytes != encode_owner(owner, policy.record()).map_err(invalid)? {
        return Err(Error::Integrity);
    }
    Ok(seal)
}
fn check_owner(
    lock: &LockedFs<'_>,
    owner: &Owner,
    expected: FileSeal,
    policy: Policy,
) -> Result<(), Error> {
    if read_owner_seal(lock, owner, policy)? != expected {
        return Err(Error::Integrity);
    }
    Ok(())
}
fn owner_only(
    lock: &LockedFs<'_>,
    owner: &Owner,
    owner_seal: FileSeal,
    policy: Policy,
) -> Result<bool, Error> {
    check_owner(lock, owner, owner_seal, policy)?;
    if raw(lock.fs(), &receipt_name(0))?.is_some() {
        return Ok(false);
    }
    if lock
        .fs()
        .observe_dir(&live("gge")?)
        .map_err(native_error)?
        .is_some()
    {
        return Err(Error::ForeignData);
    }
    let inv = lock
        .inventory(&TxPath::control_root())
        .map_err(native_error)?
        .ok_or(Error::IncompleteJournal)?;
    let mut files = BTreeSet::from([full_control("identity.json"), full_control("lock.bin")]);
    prefixes(
        &pending_bytes(lock.fs(), "identity.json", &mut files)?,
        &encode_owner(owner, policy.record()).map_err(invalid)?,
        true,
    )?;
    prefixes(
        &pending_bytes(lock.fs(), &receipt_name(0), &mut files)?,
        &encode_receipt(&genesis(owner), policy.record()).map_err(invalid)?,
        false,
    )?;
    if inv.files.keys().cloned().collect::<BTreeSet<_>>() != files
        || inv.dirs != BTreeMap::from([(CONTROL.to_owned(), owner.control.as_bytes())])
        || inv.files.get(&full_control("lock.bin")) != Some(&native_seal(&owner.lock))
    {
        return Err(Error::IncompleteJournal);
    }
    Ok(true)
}
fn bootstrap<'a>(
    fs: &'a NativeFs,
    build: [u16; 4],
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<(LockedFs<'a>, Owner), Error> {
    hooks.check_write()?;
    let lock = fs.bootstrap_state().map_err(native_error)?;
    hooks.at("bootstrap-control");
    let owner = Owner {
        root: id(fs.identity())?,
        control: id(lock.state_id())?,
        lock: seal(&lock.lock_seal())?,
        install_id: id(*uuid::Uuid::new_v4().as_bytes())?,
        game: GameIdentity {
            scope: match policy {
                Policy::Production => BuildScope::Production,
                #[cfg(test)]
                Policy::Fixture => BuildScope::Fixture,
            },
            build,
        },
    };
    put(
        &lock,
        "identity.json",
        &encode_owner(&owner, policy.record()).map_err(invalid)?,
    )?;
    hooks.at("owner");
    let genesis = genesis(&owner);
    put(
        &lock,
        &receipt_name(0),
        &encode_receipt(&genesis, policy.record()).map_err(invalid)?,
    )?;
    hooks.at("genesis");
    Ok((lock, owner))
}

struct Work {
    intent: Intent,
    intent_published: bool,
    prepared: Option<Prepared>,
    prepared_pending: bool,
    phases: Vec<PhaseRecord>,
}
struct Loaded {
    receipt: Receipt,
    pending: Option<Work>,
}
fn add_known(set: &mut BTreeSet<String>, path: &str) {
    set.insert(full_control(path));
}
fn allowed_stage(rev: u16, manifest: &VerifiedManifest) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut files = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for asset in manifest.assets() {
        let path = full_control(&stage_name(rev, asset.path()));
        for (i, _) in path.match_indices('/').skip(2) {
            dirs.insert(path[..i].to_owned());
        }
        files.insert(path);
    }
    (files, dirs)
}
// A known record may retain a bounded private prefix from an interrupted write.
// Prefixes never authorize an operation or become a receipt; only exact canonical
// bytes atomically published at the final name have that role.
fn pending_bytes(
    fs: &NativeFs,
    name: &str,
    files: &mut BTreeSet<String>,
) -> Result<Vec<Vec<u8>>, Error> {
    let path = control(name)?;
    let mut result = Vec::new();
    let mut gap = false;
    for slot in 0..super::native::MAX_PENDING_SLOTS {
        match fs
            .read_pending(&path, slot, MAX_RECORD_BYTES)
            .map_err(native_error)?
        {
            Some((_, bytes)) => {
                if gap {
                    return Err(Error::ForeignData);
                }
                files.insert(path.pending_name(slot).map_err(native_error)?);
                result.push(bytes);
            }
            None => gap = true,
        }
    }
    Ok(result)
}
fn prefixes(pending: &[Vec<u8>], expected: &[u8], finalized: bool) -> Result<(), Error> {
    for (index, slot) in pending.iter().enumerate() {
        if !expected.starts_with(slot)
            || (slot.len() == expected.len() && (finalized || index + 1 != pending.len()))
        {
            return Err(Error::Integrity);
        }
    }
    Ok(())
}
fn known_record(
    fs: &NativeFs,
    name: &str,
    files: &mut BTreeSet<String>,
) -> Result<Option<Vec<u8>>, Error> {
    let value = raw(fs, name)?;
    let pending = pending_bytes(fs, name, files)?;
    if let Some(bytes) = &value {
        add_known(files, name);
        prefixes(&pending, bytes, true)?;
    } else if !pending.is_empty() {
        return Err(Error::IncompleteJournal);
    }
    Ok(value)
}
fn read_work(
    lock: &LockedFs<'_>,
    inventory: &Inventory,
    prior: &Receipt,
    policy: Policy,
    files: &mut BTreeSet<String>,
    dirs: &mut BTreeSet<String>,
    committed: bool,
) -> Result<Work, Error> {
    let rev = prior.revision.checked_add(1).ok_or(Error::Capacity)?;
    let fs = lock.fs();
    let record_policy = policy.record();
    let op = op_name(rev);
    let op_path = full_control(&op);
    dirs.insert(op_path.clone());
    let name = op_file(rev, "intent");
    let final_intent = raw(fs, &name)?;
    let intent_pending = pending_bytes(fs, &name, files)?;
    let intent_published = final_intent.is_some();
    let bytes = if let Some(value) = final_intent {
        add_known(files, &name);
        value
    } else {
        if committed {
            return Err(Error::IncompleteJournal);
        }
        // A complete canonical pending intent is recoverable. An unclaimed partial
        // begin has no authoritative operation and is preserved, without live writes.
        intent_pending
            .iter()
            .find(|p| decode_intent(p, record_policy).is_ok())
            .cloned()
            .ok_or(Error::IncompleteJournal)?
    };
    prefixes(&intent_pending, &bytes, intent_published)?;
    let intent = decode_intent(&bytes, record_policy).map_err(invalid)?;
    if intent.owner != prior.owner
        || intent.revision != rev
        || (rev == MAX_REVISION && intent.operation != Operation::Uninstall)
        || inventory.dirs.get(&op_path).copied() != Some(intent.operation_dir.as_bytes())
        || intent.base_receipt_digest
            != record_digest(&encode_receipt(prior, record_policy).map_err(invalid)?)
    {
        return Err(Error::InvalidRecord);
    }
    lock.admit_dir(&control(&op)?, intent.operation_dir.as_bytes())
        .map_err(native_error)?;
    let prepared_name = op_file(rev, "prepared");
    let final_prepared = raw(fs, &prepared_name)?;
    let prepared_slots = pending_bytes(fs, &prepared_name, files)?;
    let prepared_pending = !prepared_slots.is_empty() && final_prepared.is_none();
    let prepared = final_prepared
        .map(|data| {
            add_known(files, &prepared_name);
            prefixes(&prepared_slots, &data, true)?;
            decode_prepared(&data, record_policy).map_err(invalid)
        })
        .transpose()?;
    if let Some(p) = &prepared {
        if !intent_published {
            return Err(Error::InvalidRecord);
        }
        validate_prepared(&intent, p, prior, record_policy).map_err(invalid)?;
    } else if committed {
        return Err(Error::IncompleteJournal);
    }
    // Pending Prepared bytes are validated against a deterministic read-only
    // reconstruction from claimed stage identities before its resume publication.
    let mut phases = Vec::new();
    for phase in PHASES {
        let name = op_file(rev, phase_name(phase));
        let final_phase = raw(fs, &name)?;
        let slots = pending_bytes(fs, &name, files)?;
        let index = PHASES.iter().position(|p| *p == phase).unwrap();
        if final_phase.is_some() || !slots.is_empty() {
            let p = prepared.as_ref().ok_or(Error::InvalidRecord)?;
            if phases.len() != index {
                return Err(Error::InvalidRecord);
            }
            let expected = phase_value(&intent, p, phase, policy)?;
            let expected_bytes = encode_phase(&expected, record_policy).map_err(invalid)?;
            prefixes(&slots, &expected_bytes, final_phase.is_some())?;
            if let Some(value) = final_phase {
                if value != expected_bytes
                    || decode_phase(&value, record_policy).map_err(invalid)? != expected
                {
                    return Err(Error::InvalidRecord);
                }
                add_known(files, &name);
                phases.push(expected);
            } else if committed {
                return Err(Error::IncompleteJournal);
            }
        } else if committed {
            return Err(Error::IncompleteJournal);
        }
    }
    if let Some(p) = &prepared {
        validate_phases(&intent, p, &phases, record_policy).map_err(invalid)?;
    }
    if let Some(record) = &intent.desired_manifest {
        let manifest = record.verify(record_policy).map_err(invalid)?;
        let pool = intent.attempts_root.as_ref().ok_or(Error::InvalidRecord)?;
        if inventory.dirs.get(&pool.path).copied() != Some(pool.identity.as_bytes()) {
            return Err(Error::Integrity);
        }
        dirs.insert(pool.path.clone());
        lock.admit_dir(
            &control(strip_control(&pool.path)?)?,
            pool.identity.as_bytes(),
        )
        .map_err(native_error)?;
        for (index, asset) in manifest.assets().iter().enumerate() {
            let stage = control(&stage_name(rev, asset.path()))?;
            let expected = prepared
                .as_ref()
                .map(|p| {
                    get_generation(&p.receipt, rev).and_then(|g| {
                        g.assets
                            .iter()
                            .find(|f| f.path == asset.path())
                            .map(|f| native_seal(&f.seal))
                            .ok_or(Error::InvalidRecord)
                    })
                })
                .transpose()?;
            files.extend(
                lock.validate_stage_attempts(
                    &stage,
                    index as u16,
                    asset.size(),
                    asset.digest(),
                    expected,
                )
                .map_err(native_error)?,
            );
            if !committed && inventory.files.contains_key(stage.as_str()) {
                files.insert(stage.as_str().to_owned());
            }
        }
        if !committed {
            for d in &intent.stage_dirs {
                match inventory.dirs.get(&d.path) {
                    Some(actual) if *actual == d.identity.as_bytes() => {
                        dirs.insert(d.path.clone());
                        lock.admit_dir(&control(strip_control(&d.path)?)?, *actual)
                            .map_err(native_error)?;
                    }
                    None if phases.len() >= 2 => {}
                    _ => return Err(Error::Integrity),
                }
            }
            let dir_root = intent.dir_stage_root.as_ref().ok_or(Error::InvalidRecord)?;
            match inventory.dirs.get(&dir_root.path) {
                Some(actual) if *actual == dir_root.identity.as_bytes() => {
                    dirs.insert(dir_root.path.clone());
                    lock.admit_dir(&control(strip_control(&dir_root.path)?)?, *actual)
                        .map_err(native_error)?;
                }
                None if phases.len() >= 2 => {}
                _ => return Err(Error::Integrity),
            }
            for movement in &intent.directory_moves {
                let d = &movement.source;
                match inventory.dirs.get(&d.path) {
                    Some(actual) if *actual == d.identity.as_bytes() => {
                        dirs.insert(d.path.clone());
                        lock.admit_dir(&control(strip_control(&d.path)?)?, *actual)
                            .map_err(native_error)?;
                    }
                    None if prepared.is_some() => {}
                    _ => return Err(Error::Integrity),
                }
            }
        }
    }
    Ok(Work {
        intent,
        intent_published,
        prepared,
        prepared_pending,
        phases,
    })
}
fn load(
    lock: &LockedFs<'_>,
    owner: &Owner,
    owner_seal: FileSeal,
    policy: Policy,
) -> Result<Loaded, Error> {
    check_owner(lock, owner, owner_seal, policy)?;
    let fs = lock.fs();
    let inv = lock
        .inventory(&TxPath::control_root())
        .map_err(native_error)?
        .ok_or(Error::IncompleteJournal)?;
    let mut files = BTreeSet::from([full_control("identity.json"), full_control("lock.bin")]);
    let mut dirs = BTreeSet::from([CONTROL.to_owned()]);
    if inv.dirs.get(CONTROL).copied() != Some(owner.control.as_bytes())
        || inv.files.get(&full_control("lock.bin")) != Some(&native_seal(&owner.lock))
    {
        return Err(Error::Conflict);
    }
    let record_policy = policy.record();
    let owner_bytes = encode_owner(owner, record_policy).map_err(invalid)?;
    prefixes(
        &pending_bytes(fs, "identity.json", &mut files)?,
        &owner_bytes,
        true,
    )?;
    let mut receipt = decode_receipt(
        &known_record(fs, &receipt_name(0), &mut files)?.ok_or(Error::IncompleteJournal)?,
        record_policy,
    )
    .map_err(invalid)?;
    if receipt.owner != *owner || receipt.revision != 0 {
        return Err(Error::InvalidRecord);
    }
    for rev in 1..=MAX_REVISION {
        let name = receipt_name(rev);
        if !inv.files.contains_key(&full_control(&name)) {
            break;
        }
        let data = known_record(fs, &name, &mut files)?.ok_or(Error::IncompleteJournal)?;
        let next = decode_receipt(&data, record_policy).map_err(invalid)?;
        validate_history_link(&receipt, &next, record_policy).map_err(invalid)?;
        let work = read_work(lock, &inv, &receipt, policy, &mut files, &mut dirs, true)?;
        if work.prepared.as_ref().map(|p| &p.receipt) != Some(&next) {
            return Err(Error::InvalidRecord);
        }
        receipt = next;
    }
    let pending = if receipt.revision < MAX_REVISION
        && inv
            .dirs
            .contains_key(&full_control(&op_name(receipt.revision + 1)))
    {
        let work = read_work(lock, &inv, &receipt, policy, &mut files, &mut dirs, false)?;
        let slots = pending_bytes(fs, &receipt_name(receipt.revision + 1), &mut files)?;
        if !slots.is_empty() {
            let p = work
                .prepared
                .as_ref()
                .filter(|_| work.phases.len() == 3)
                .ok_or(Error::InvalidRecord)?;
            prefixes(
                &slots,
                &encode_receipt(&p.receipt, record_policy).map_err(invalid)?,
                false,
            )?;
        }
        Some(work)
    } else {
        None
    };
    if inv.files.keys().cloned().collect::<BTreeSet<_>>() != files
        || inv.dirs.keys().cloned().collect::<BTreeSet<_>>() != dirs
    {
        return Err(Error::ForeignData);
    }
    Ok(Loaded { receipt, pending })
}

#[derive(Default)]
struct LiveView {
    files: BTreeMap<String, FileSeal>,
    dirs: BTreeMap<String, [u8; 16]>,
}
/// Verify exact known parents, then inspect only the managed generations namespace.
/// Siblings (including user profiles/cache) never become installer-owned data.
fn actual_live(
    lock: &LockedFs<'_>,
    parents: &[DirRecord],
    allow_new_parents: bool,
) -> Result<LiveView, Error> {
    let fs = lock.fs();
    if parents.is_empty() {
        if fs
            .observe_dir(&live("gge")?)
            .map_err(native_error)?
            .is_some()
        {
            return Err(Error::ForeignData);
        }
        return Ok(LiveView::default());
    }
    if parents.len() != 2 || parents[0].path != "gge" || parents[1].path != "gge/generations" {
        return Err(Error::InvalidRecord);
    }
    for parent in parents {
        let path = live(&parent.path)?;
        match fs.observe_dir(&path).map_err(native_error)? {
            Some(actual) if actual == parent.identity.as_bytes() => {}
            None if allow_new_parents => return Ok(LiveView::default()),
            _ => return Err(Error::Integrity),
        }
        lock.admit_dir(&path, parent.identity.as_bytes())
            .map_err(native_error)?;
    }
    let inv = fs
        .live_inventory()
        .map_err(native_error)?
        .ok_or(Error::Integrity)?;
    if inv.dirs.get("gge").copied() != Some(parents[0].identity.as_bytes())
        || inv.dirs.get("gge/generations").copied() != Some(parents[1].identity.as_bytes())
    {
        return Err(Error::Integrity);
    }
    let mut dirs = inv.dirs;
    dirs.remove("gge");
    dirs.remove("gge/generations");
    Ok(LiveView {
        files: inv.files,
        dirs,
    })
}
#[derive(Clone, Copy)]
enum MissingMode {
    Exact,
    Repair(u16),
    Publishing {
        generation: u16,
        allow_dirs: bool,
        allow_new_parents: bool,
    },
    Uninstall,
}
/// An observed missing file or directory is not an excuse to adopt a replacement.
/// Only explicit Repair may extend the missing list; during publication/uninstall
/// a known Prepared journal permits precisely the not-yet-moved/deleted subset.
fn validate_live(
    lock: &LockedFs<'_>,
    receipt: &Receipt,
    mode: MissingMode,
) -> Result<Vec<Generation>, Error> {
    let view = actual_live(
        lock,
        &receipt.parents,
        matches!(
            mode,
            MissingMode::Publishing {
                allow_new_parents: true,
                ..
            }
        ),
    )?;
    let mut known_files = BTreeSet::new();
    let mut known_dirs = BTreeSet::new();
    let mut generations = receipt.generations.clone();
    for generation in &mut generations {
        let allow_file_missing = matches!(mode, MissingMode::Repair(g) | MissingMode::Publishing{generation:g,..} if g == generation.generation)
            || matches!(mode, MissingMode::Uninstall);
        let allow_dir_missing = matches!(mode, MissingMode::Repair(g) | MissingMode::Publishing{generation:g,allow_dirs:true,..} if g == generation.generation)
            || matches!(mode, MissingMode::Uninstall);
        for file in &generation.assets {
            let path = physical(generation.generation, &file.path)?;
            if !known_files.insert(path.clone()) {
                return Err(Error::InvalidRecord);
            }
            let known_missing = generation.missing.contains(&file.path);
            match view.files.get(&path) {
                Some(actual) if !known_missing && *actual == native_seal(&file.seal) => {}
                Some(_) => return Err(Error::Integrity),
                None if known_missing => {}
                None if allow_file_missing => {
                    if matches!(mode, MissingMode::Repair(g) if g == generation.generation) {
                        generation.missing.push(file.path.clone());
                    }
                }
                None => return Err(Error::MissingOwned),
            }
        }
        for dir in &generation.dirs {
            if !known_dirs.insert(dir.path.clone()) {
                return Err(Error::InvalidRecord);
            }
            let known_missing = generation.missing_dirs.contains(&dir.path);
            match view.dirs.get(&dir.path) {
                Some(actual) if !known_missing && *actual == dir.identity.as_bytes() => lock
                    .admit_dir(&live(&dir.path)?, *actual)
                    .map_err(native_error)?,
                Some(_) => return Err(Error::Integrity),
                None if known_missing => {}
                None if allow_dir_missing => {
                    if matches!(mode, MissingMode::Repair(g) if g == generation.generation) {
                        generation.missing_dirs.push(dir.path.clone());
                    }
                }
                None => return Err(Error::MissingOwned),
            }
        }
        generation.missing.sort_by_key(|s| s.to_ascii_lowercase());
        generation
            .missing_dirs
            .sort_by_key(|s| s.to_ascii_lowercase());
    }
    if view.files.keys().any(|p| !known_files.contains(p))
        || view.dirs.keys().any(|p| !known_dirs.contains(p))
    {
        return Err(Error::ForeignData);
    }
    Ok(generations)
}
fn new_dir(lock: &LockedFs<'_>, path: &TxPath) -> Result<DirRecord, Error> {
    let identity = lock.create_dir(path).map_err(native_error)?;
    Ok(DirRecord {
        path: path.as_str().to_owned(),
        identity: id(identity)?,
    })
}
fn sort_dirs(dirs: &mut [DirRecord]) {
    dirs.sort_by_key(|d| d.path.to_ascii_lowercase());
}
fn parent_order(paths: &BTreeSet<String>) -> Vec<String> {
    let mut ordered: Vec<_> = paths.iter().cloned().collect();
    ordered.sort_by_key(|s| (s.matches('/').count(), s.to_ascii_lowercase()));
    ordered
}
fn generation_dirs(rev: u16, manifest: &VerifiedManifest) -> Result<BTreeSet<String>, Error> {
    let root = gen_root(rev);
    let mut dirs = BTreeSet::from([root.clone()]);
    for asset in manifest.assets() {
        let path = physical(rev, asset.path())?;
        for (i, _) in path.match_indices('/') {
            if i > root.len() {
                dirs.insert(path[..i].to_owned());
            }
        }
    }
    Ok(dirs)
}
fn stage_inventory(
    lock: &LockedFs<'_>,
    rev: u16,
    manifest: &VerifiedManifest,
) -> Result<Inventory, Error> {
    let path = control(&format!("{}/stage", op_name(rev)))?;
    let inv = lock
        .fs()
        .inventory(&path)
        .map_err(native_error)?
        .unwrap_or_default();
    let (files, dirs) = allowed_stage(rev, manifest);
    if inv.files.keys().any(|p| !files.contains(p)) || inv.dirs.keys().any(|p| !dirs.contains(p)) {
        return Err(Error::ForeignData);
    }
    for asset in manifest.assets() {
        let stage = full_control(&stage_name(rev, asset.path()));
        if let Some(value) = inv.files.get(&stage)
            && (value.bytes != asset.size() || value.digest != asset.digest())
        {
            return Err(Error::Integrity);
        }
    }
    Ok(inv)
}
fn prepare_stage(
    lock: &LockedFs<'_>,
    intent: &Intent,
    mut source: Option<PinnedPackage<'_>>,
    policy: Policy,
    hooks: &mut Hooks<'_>,
    read_only: bool,
) -> Result<Vec<FileRecord>, Error> {
    let rev = intent.revision;
    let record = intent
        .desired_manifest
        .as_ref()
        .ok_or(Error::InvalidRecord)?;
    let manifest = record.verify(policy.record()).map_err(invalid)?;
    if let Some(p) = source.as_ref()
        && manifest_of(p) != *record
    {
        return Err(Error::VersionConflict);
    }
    let inv = stage_inventory(lock, rev, &manifest)?;
    let expected_dirs: BTreeMap<_, _> = intent
        .stage_dirs
        .iter()
        .map(|d| (d.path.clone(), d.identity.as_bytes()))
        .collect();
    if inv.dirs != expected_dirs {
        return Err(Error::Integrity);
    }
    for (path, identity) in &expected_dirs {
        lock.admit_dir(&control(strip_control(path)?)?, *identity)
            .map_err(native_error)?;
    }
    let pool = intent.attempts_root.as_ref().ok_or(Error::InvalidRecord)?;
    lock.admit_dir(
        &control(strip_control(&pool.path)?)?,
        pool.identity.as_bytes(),
    )
    .map_err(native_error)?;
    if !read_only
        && manifest.assets().iter().any(|a| {
            !inv.files
                .contains_key(&full_control(&stage_name(rev, a.path())))
        })
    {
        hooks.check_space(lock.fs(), manifest.total_bytes())?;
    }
    let mut assets = Vec::new();
    for (index, asset) in manifest.assets().iter().enumerate() {
        process_clear()?;
        let stage = stage_name(rev, asset.path());
        let path = control(&stage)?;
        let file = if read_only {
            // A pending Prepared can only have been written after all claimed
            // stages were complete. Reconstruct without any write before checking
            // its exact deterministic prefix and resuming record publication.
            let value = *inv
                .files
                .get(&full_control(&stage))
                .ok_or(Error::IncompleteJournal)?;
            lock.validate_stage_attempts(
                &path,
                index as u16,
                asset.size(),
                asset.digest(),
                Some(value),
            )
            .map_err(native_error)?;
            if let Some(p) = source.as_mut() {
                p.stage_asset(asset.path(), &mut std::io::sink())
                    .map_err(|_| Error::PackageRefused)?;
            }
            value
        } else {
            let mut content = None;
            if let Some(p) = source.as_mut() {
                let capacity = usize::try_from(asset.size()).map_err(|_| Error::Capacity)?;
                let mut data = Vec::new();
                data.try_reserve_exact(capacity)
                    .map_err(|_| Error::Capacity)?;
                p.stage_asset(asset.path(), &mut data)
                    .map_err(|_| Error::PackageRefused)?;
                if data.len() != capacity {
                    return Err(Error::PackageRefused);
                }
                content = Some(data);
            }
            hooks.check_write()?;
            let value = lock
                .resume_stage(
                    &path,
                    index as u16,
                    asset.size(),
                    asset.digest(),
                    content.as_deref(),
                )
                .map_err(|e| {
                    if e == NativeError::Source && content.is_none() {
                        Error::PackageRequired
                    } else {
                        native_error(e)
                    }
                })?;
            hooks.at(&format!("stage-file-{index}"));
            value
        };
        if file.bytes != asset.size()
            || file.digest != asset.digest()
            || lock.fs().observe(&path).map_err(native_error)? != Some(file)
        {
            return Err(Error::Integrity);
        }
        assets.push(FileRecord {
            path: asset.path().to_owned(),
            seal: seal(&file)?,
        });
    }
    if let Some(p) = source {
        p.finish().map_err(|_| Error::PackageRefused)?;
    }
    let actual = stage_inventory(lock, rev, &manifest)?;
    if actual.files.len() != assets.len() || actual.dirs != expected_dirs {
        return Err(Error::Integrity);
    }
    for asset in &assets {
        if actual
            .files
            .get(&full_control(&stage_name(rev, &asset.path)))
            != Some(&native_seal(&asset.seal))
        {
            return Err(Error::Integrity);
        }
    }
    Ok(assets)
}
fn planned_generation(
    prior: &Receipt,
    intent: &Intent,
) -> Result<(Vec<DirRecord>, Vec<DirRecord>), Error> {
    let parents = if prior.parents.is_empty() {
        intent
            .directory_moves
            .iter()
            .filter(|m| matches!(m.destination.path.as_str(), "gge" | "gge/generations"))
            .map(|m| m.destination.clone())
            .collect()
    } else {
        prior.parents.clone()
    };
    let mut dirs: Vec<_> = intent
        .directory_moves
        .iter()
        .filter(|m| m.destination.path.starts_with("gge/generations/g"))
        .map(|m| m.destination.clone())
        .collect();
    sort_dirs(&mut dirs);
    if parents.len() != 2 || dirs.is_empty() {
        return Err(Error::InvalidRecord);
    }
    Ok((parents, dirs))
}
fn make_prepared(
    lock: &LockedFs<'_>,
    prior: &Receipt,
    intent: &Intent,
    source: Option<PinnedPackage<'_>>,
    policy: Policy,
    hooks: &mut Hooks<'_>,
    read_only: bool,
) -> Result<Prepared, Error> {
    lock.admit_dir(
        &control(&op_name(intent.revision))?,
        intent.operation_dir.as_bytes(),
    )
    .map_err(native_error)?;
    let mut next = prior.clone();
    next.revision = intent.revision;
    next.prior_digest = Some(intent.base_receipt_digest);
    let mut stage_dirs = vec![];
    let mut cleanup = vec![];
    match intent.operation {
        Operation::Install | Operation::Update | Operation::Repair => {
            let current = active(prior)?;
            let record = intent
                .desired_manifest
                .as_ref()
                .ok_or(Error::InvalidRecord)?;
            match intent.operation {
                Operation::Install if current.is_some() => return Err(Error::WrongAction),
                Operation::Update if current.is_none() => return Err(Error::WrongAction),
                Operation::Update if version(record)? <= version(&current.unwrap().manifest)? => {
                    return Err(Error::VersionConflict);
                }
                Operation::Repair if current.is_none() => return Err(Error::WrongAction),
                Operation::Repair if *record != current.unwrap().manifest => {
                    return Err(Error::VersionConflict);
                }
                _ => {}
            }
            if prior.generations.len() >= MAX_GENERATIONS {
                return Err(Error::Capacity);
            }
            let mode = if intent.operation == Operation::Repair {
                MissingMode::Repair(prior.active.ok_or(Error::WrongAction)?)
            } else {
                MissingMode::Exact
            };
            next.generations = validate_live(lock, prior, mode)?;
            let assets = prepare_stage(lock, intent, source, policy, hooks, read_only)?;
            stage_dirs = intent.stage_dirs.clone();
            let (parents, dirs) = planned_generation(prior, intent)?;
            next.parents = parents;
            next.generations.push(Generation {
                generation: intent.revision,
                manifest: record.clone(),
                assets,
                dirs,
                missing: vec![],
                missing_dirs: vec![],
            });
            next.active = Some(intent.revision);
            if intent.operation == Operation::Update {
                next.previous = prior.active;
            }
        }
        Operation::Rollback => {
            validate_live(lock, prior, MissingMode::Exact)?;
            let target = prior.previous.ok_or(Error::WrongAction)?;
            if intent.target_generation != Some(target) || !complete(get_generation(prior, target)?)
            {
                return Err(Error::InvalidRecord);
            }
            next.active = Some(target);
            next.previous = prior.active;
        }
        Operation::Uninstall => {
            validate_live(lock, prior, MissingMode::Uninstall)?;
            cleanup = prior.generations.clone();
            next.active = None;
            next.previous = None;
            next.generations.clear();
        }
    }
    let p = Prepared {
        owner: prior.owner.clone(),
        revision: intent.revision,
        intent_digest: record_digest(&encode_intent(intent, policy.record()).map_err(invalid)?),
        receipt: next,
        dir_stage_root: intent.dir_stage_root.clone(),
        directory_moves: intent.directory_moves.clone(),
        stage_dirs,
        cleanup,
    };
    validate_prepared(intent, &p, prior, policy.record()).map_err(invalid)?;
    process_clear()?;
    put(
        lock,
        &op_file(intent.revision, "prepared"),
        &encode_prepared(&p, policy.record()).map_err(invalid)?,
    )?;
    hooks.at("prepared");
    Ok(p)
}

fn verify_directory_stage(
    lock: &LockedFs<'_>,
    prepared: &Prepared,
    phases: usize,
) -> Result<(), Error> {
    let root = prepared
        .dir_stage_root
        .as_ref()
        .ok_or(Error::InvalidRecord)?;
    let path = control(strip_control(&root.path)?)?;
    let inv = lock
        .fs()
        .inventory(&path)
        .map_err(native_error)?
        .unwrap_or_default();
    if !inv.files.is_empty() {
        return Err(Error::ForeignData);
    }
    if let Some(actual) = inv.dirs.get(&root.path) {
        if *actual != root.identity.as_bytes() || phases >= 3 {
            return Err(Error::Integrity);
        }
        lock.admit_dir(&path, *actual).map_err(native_error)?;
    } else if phases < 2 {
        return Err(Error::Integrity);
    }
    let known: BTreeMap<_, _> = prepared
        .directory_moves
        .iter()
        .map(|m| (m.source.path.clone(), m.source.identity.as_bytes()))
        .chain(std::iter::once((
            root.path.clone(),
            root.identity.as_bytes(),
        )))
        .collect();
    if inv
        .dirs
        .iter()
        .any(|(path, id)| known.get(path) != Some(id))
    {
        return Err(Error::ForeignData);
    }
    for movement in &prepared.directory_moves {
        let source = inv.dirs.get(&movement.source.path).copied();
        let dest = live(&movement.destination.path)?;
        let target = lock.fs().observe_dir(&dest).map_err(native_error)?;
        let id = movement.source.identity.as_bytes();
        match (source, target) {
            (Some(s), None) if s == id && phases == 0 => lock
                .admit_dir(&control(strip_control(&movement.source.path)?)?, s)
                .map_err(native_error)?,
            (None, Some(t)) if t == id => lock.admit_dir(&dest, t).map_err(native_error)?,
            _ => return Err(Error::Integrity),
        }
    }
    Ok(())
}
fn verify_stage_prepared(
    lock: &LockedFs<'_>,
    intent: &Intent,
    prepared: &Prepared,
    phase_count: usize,
    policy: Policy,
) -> Result<(), Error> {
    let Some(record) = &intent.desired_manifest else {
        if !prepared.stage_dirs.is_empty() {
            return Err(Error::InvalidRecord);
        }
        return Ok(());
    };
    verify_directory_stage(lock, prepared, phase_count)?;
    let manifest = record.verify(policy.record()).map_err(invalid)?;
    let actual = stage_inventory(lock, intent.revision, &manifest)?;
    let known_dirs: BTreeMap<_, _> = prepared
        .stage_dirs
        .iter()
        .map(|d| (d.path.clone(), d.identity.as_bytes()))
        .collect();
    if actual
        .dirs
        .iter()
        .any(|(path, id)| known_dirs.get(path) != Some(id))
    {
        return Err(Error::Integrity);
    }
    for (path, id) in &actual.dirs {
        lock.admit_dir(&control(strip_control(path)?)?, *id)
            .map_err(native_error)?;
    }
    if phase_count < 2 && actual.dirs != known_dirs {
        return Err(Error::Integrity);
    }
    if phase_count >= 3 && !actual.dirs.is_empty() {
        return Err(Error::Integrity);
    }
    let generation = get_generation(&prepared.receipt, intent.revision)?;
    for asset in &generation.assets {
        let staged = actual
            .files
            .get(&full_control(&stage_name(intent.revision, &asset.path)));
        let target = lock
            .fs()
            .observe(&live(&physical(intent.revision, &asset.path)?)?)
            .map_err(native_error)?;
        let expected = native_seal(&asset.seal);
        match (staged, target) {
            (Some(s), None) if *s == expected && phase_count == 0 => {}
            (None, Some(t)) if t == expected => {}
            _ => return Err(Error::Integrity),
        }
    }
    Ok(())
}
fn publish_generation(
    lock: &LockedFs<'_>,
    intent: &Intent,
    prepared: &Prepared,
    phases: usize,
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<(), Error> {
    validate_live(
        lock,
        &prepared.receipt,
        MissingMode::Publishing {
            generation: intent.revision,
            allow_dirs: phases == 0,
            allow_new_parents: phases == 0
                && prepared
                    .directory_moves
                    .iter()
                    .any(|m| m.destination.path == "gge"),
        },
    )?;
    verify_stage_prepared(lock, intent, prepared, phases, policy)?;
    if phases != 0 {
        return Ok(());
    }
    for (index, movement) in prepared.directory_moves.iter().enumerate() {
        let from = control(strip_control(&movement.source.path)?)?;
        let to = live(&movement.destination.path)?;
        let id = movement.source.identity.as_bytes();
        match (
            lock.fs().observe_dir(&from).map_err(native_error)?,
            lock.fs().observe_dir(&to).map_err(native_error)?,
        ) {
            (Some(s), None) if s == id => {
                process_clear()?;
                hooks.check_write()?;
                if lock.move_empty_dir(&from, &to, id).map_err(native_error)? != id {
                    return Err(Error::Integrity);
                }
                hooks.at(&format!("publish-dir-{index}"));
            }
            (None, Some(t)) if t == id => {
                lock.admit_dir(&to, t).map_err(native_error)?;
            }
            _ => return Err(Error::Integrity),
        }
    }
    validate_live(
        lock,
        &prepared.receipt,
        MissingMode::Publishing {
            generation: intent.revision,
            allow_dirs: false,
            allow_new_parents: false,
        },
    )?;
    let generation = get_generation(&prepared.receipt, intent.revision)?;
    for (index, asset) in generation.assets.iter().enumerate() {
        let from = control(&stage_name(intent.revision, &asset.path))?;
        let to = live(&physical(intent.revision, &asset.path)?)?;
        let expected = native_seal(&asset.seal);
        match (
            lock.fs().observe(&from).map_err(native_error)?,
            lock.fs().observe(&to).map_err(native_error)?,
        ) {
            (Some(s), None) if s == expected => {
                process_clear()?;
                hooks.check_write()?;
                if lock
                    .move_leaf(&from, &to, &expected)
                    .map_err(native_error)?
                    != expected
                {
                    return Err(Error::Integrity);
                }
                hooks.at(&format!("publish-file-{index}"));
            }
            (None, Some(t)) if t == expected => {}
            _ => return Err(Error::Integrity),
        }
    }
    verify_stage_prepared(lock, intent, prepared, 1, policy)?;
    Ok(())
}
fn remove_uninstall(
    lock: &LockedFs<'_>,
    prior: &Receipt,
    prepared: &Prepared,
    phases: usize,
    hooks: &mut Hooks<'_>,
) -> Result<(), Error> {
    if prepared.cleanup != prior.generations {
        return Err(Error::InvalidRecord);
    }
    if phases != 0 {
        validate_live(lock, &prepared.receipt, MissingMode::Exact)?;
        return Ok(());
    }
    validate_live(lock, prior, MissingMode::Uninstall)?;
    let mut index = 0;
    for generation in &prepared.cleanup {
        for asset in &generation.assets {
            let path = live(&physical(generation.generation, &asset.path)?)?;
            if let Some(actual) = lock.fs().observe(&path).map_err(native_error)? {
                if generation.missing.contains(&asset.path) || actual != native_seal(&asset.seal) {
                    return Err(Error::Integrity);
                }
                process_clear()?;
                hooks.check_write()?;
                lock.remove_leaf(&path, &actual).map_err(native_error)?;
                hooks.at(&format!("uninstall-file-{index}"));
            }
            index += 1;
        }
    }
    let mut dirs: Vec<_> = prepared
        .cleanup
        .iter()
        .flat_map(|g| g.dirs.iter())
        .collect();
    dirs.sort_by_key(|d| {
        (
            std::cmp::Reverse(d.path.matches('/').count()),
            d.path.to_ascii_lowercase(),
        )
    });
    for (index, dir) in dirs.into_iter().enumerate() {
        let path = live(&dir.path)?;
        if let Some(actual) = lock.fs().observe_dir(&path).map_err(native_error)? {
            if actual != dir.identity.as_bytes() {
                return Err(Error::Integrity);
            }
            process_clear()?;
            hooks.check_write()?;
            lock.remove_empty_dir(&path, actual).map_err(native_error)?;
            hooks.at(&format!("uninstall-dir-{index}"));
        }
    }
    validate_live(lock, &prepared.receipt, MissingMode::Exact)?;
    Ok(())
}
fn phase_value(
    intent: &Intent,
    prepared: &Prepared,
    phase: Phase,
    policy: Policy,
) -> Result<PhaseRecord, Error> {
    let record_policy = policy.record();
    Ok(PhaseRecord {
        owner: intent.owner.clone(),
        revision: intent.revision,
        intent_digest: record_digest(&encode_intent(intent, record_policy).map_err(invalid)?),
        prepared_digest: record_digest(&encode_prepared(prepared, record_policy).map_err(invalid)?),
        receipt_digest: record_digest(
            &encode_receipt(&prepared.receipt, record_policy).map_err(invalid)?,
        ),
        phase,
    })
}
fn ensure_phase(
    lock: &LockedFs<'_>,
    intent: &Intent,
    prepared: &Prepared,
    phases: &mut Vec<PhaseRecord>,
    phase: Phase,
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<(), Error> {
    let index = PHASES.iter().position(|p| *p == phase).unwrap();
    let expected = phase_value(intent, prepared, phase, policy)?;
    if let Some(known) = phases.get(index) {
        if *known != expected {
            return Err(Error::InvalidRecord);
        }
        return Ok(());
    }
    if phases.len() != index {
        return Err(Error::InvalidRecord);
    }
    phases.push(expected.clone());
    process_clear()?;
    validate_phases(intent, prepared, phases, policy.record()).map_err(invalid)?;
    put(
        lock,
        &op_file(intent.revision, phase_name(phase)),
        &encode_phase(&expected, policy.record()).map_err(invalid)?,
    )?;
    hooks.at(phase_name(phase));
    Ok(())
}
fn clean_stage(
    lock: &LockedFs<'_>,
    intent: &Intent,
    prepared: &Prepared,
    phases: usize,
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<(), Error> {
    if intent.desired_manifest.is_none() {
        return Ok(());
    }
    verify_stage_prepared(lock, intent, prepared, phases, policy)?;
    if phases >= 3 {
        return Ok(());
    }
    let mut dirs: Vec<_> = prepared
        .stage_dirs
        .iter()
        .chain(prepared.dir_stage_root.iter())
        .collect();
    dirs.sort_by_key(|d| {
        (
            std::cmp::Reverse(d.path.matches('/').count()),
            d.path.to_ascii_lowercase(),
        )
    });
    for (index, dir) in dirs.into_iter().enumerate() {
        let path = control(strip_control(&dir.path)?)?;
        if let Some(actual) = lock.fs().observe_dir(&path).map_err(native_error)? {
            if actual != dir.identity.as_bytes() {
                return Err(Error::Integrity);
            }
            process_clear()?;
            hooks.check_write()?;
            lock.remove_empty_dir(&path, actual).map_err(native_error)?;
            hooks.at(&format!("clean-stage-dir-{index}"));
        }
    }
    verify_stage_prepared(lock, intent, prepared, 3, policy)?;
    Ok(())
}
fn commit_work(
    lock: &LockedFs<'_>,
    prior: &Receipt,
    owner_seal: FileSeal,
    work: Work,
    source: Option<PinnedPackage<'_>>,
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<Receipt, Error> {
    let Work {
        intent,
        intent_published,
        prepared,
        prepared_pending,
        mut phases,
    } = work;
    lock.admit_dir(
        &control(&op_name(intent.revision))?,
        intent.operation_dir.as_bytes(),
    )
    .map_err(native_error)?;
    if !intent_published {
        process_clear()?;
        put(
            lock,
            &op_file(intent.revision, "intent"),
            &encode_intent(&intent, policy.record()).map_err(invalid)?,
        )?;
        hooks.at("intent");
    }
    let prepared = match prepared {
        Some(value) => {
            if let Some(p) = source
                && intent.desired_manifest.as_ref() != Some(&manifest_of(&p))
            {
                return Err(Error::VersionConflict);
            }
            value
        }
        None => make_prepared(
            lock,
            prior,
            &intent,
            source,
            policy,
            hooks,
            prepared_pending,
        )?,
    };
    validate_prepared(&intent, &prepared, prior, policy.record()).map_err(invalid)?;
    validate_phases(&intent, &prepared, &phases, policy.record()).map_err(invalid)?;
    match intent.operation {
        Operation::Install | Operation::Update | Operation::Repair => {
            publish_generation(lock, &intent, &prepared, phases.len(), policy, hooks)?
        }
        Operation::Rollback => {
            validate_live(lock, &prepared.receipt, MissingMode::Exact)?;
        }
        Operation::Uninstall => remove_uninstall(lock, prior, &prepared, phases.len(), hooks)?,
    }
    ensure_phase(
        lock,
        &intent,
        &prepared,
        &mut phases,
        Phase::Published,
        policy,
        hooks,
    )?;
    // The verified phase is an actual full observation, not a marker replacing I/O.
    validate_live(lock, &prepared.receipt, MissingMode::Exact)?;
    ensure_phase(
        lock,
        &intent,
        &prepared,
        &mut phases,
        Phase::Verified,
        policy,
        hooks,
    )?;
    clean_stage(lock, &intent, &prepared, phases.len(), policy, hooks)?;
    ensure_phase(
        lock,
        &intent,
        &prepared,
        &mut phases,
        Phase::Cleaned,
        policy,
        hooks,
    )?;
    validate_live(lock, &prepared.receipt, MissingMode::Exact)?;
    // Final append-only publication. All old generations remain unchanged unless
    // this is an explicitly CAS-authorized uninstall. No active pointer is overwritten.
    hooks.at("pre-commit");
    check_owner(lock, &prior.owner, owner_seal, policy)?;
    // Hold actual no-write/no-delete payload file pins and no-delete directory
    // identity pins through receipt append/readback. Directory child/metadata
    // changes are still possible; exact re-observation detects drift as uncertainty.
    process_clear()?;
    let guard = lock.pin_live_inventory().map_err(native_error)?;
    if guard.inventory().is_none() {
        return Err(Error::Integrity);
    }
    validate_live(lock, &prepared.receipt, MissingMode::Exact)?;
    guard.verify().map_err(native_error)?;
    hooks.at("commit-pinned");
    let before = load(lock, &prior.owner, owner_seal, policy)?;
    if before.receipt != *prior
        || !before.pending.as_ref().is_some_and(|w| {
            w.intent == intent
                && w.intent_published
                && w.prepared.as_ref() == Some(&prepared)
                && w.phases == phases
        })
    {
        return Err(Error::Integrity);
    }
    guard.verify().map_err(native_error)?;
    process_clear()?;
    check_owner(lock, &prior.owner, owner_seal, policy)?;
    put(
        lock,
        &receipt_name(intent.revision),
        &encode_receipt(&prepared.receipt, policy.record()).map_err(invalid)?,
    )
    .map_err(|_| Error::PublicationUncertain)?;
    hooks.at("receipt-committed");
    let actual =
        load(lock, &prior.owner, owner_seal, policy).map_err(|_| Error::PublicationUncertain)?;
    if actual.pending.is_some() || actual.receipt != prepared.receipt {
        return Err(Error::PublicationUncertain);
    }
    guard.verify().map_err(|_| Error::PublicationUncertain)?;
    validate_live(lock, &prepared.receipt, MissingMode::Exact)
        .map_err(|_| Error::PublicationUncertain)?;
    hooks.at("post-commit");
    Ok(actual.receipt)
}

fn verify_source(root: &NativeRoot, policy: Policy) -> Result<ManifestRecord, Error> {
    let package = match policy {
        Policy::Production => package::verify_release(root),
        #[cfg(test)]
        Policy::Fixture => package::fixture::verify_release(root),
    }
    .map_err(|_| Error::PackageRefused)?;
    Ok(ManifestRecord::from_manifest(package.manifest()))
}
type ActionPlan = (Operation, Option<ManifestRecord>, Option<u16>);
fn plan(
    lock: &LockedFs<'_>,
    prior: &Receipt,
    action: Action<'_>,
    source: Option<&PinnedPackage<'_>>,
) -> Result<Option<ActionPlan>, Error> {
    let manifest = source.map(manifest_of);
    let current = active(prior)?;
    let revision = prior.revision.checked_add(1).ok_or(Error::Capacity)?;
    let result = match action {
        Action::Install { .. } => {
            validate_live(lock, prior, MissingMode::Exact)?;
            let manifest = manifest.ok_or(Error::PackageRequired)?;
            if let Some(current) = current {
                if manifest == current.manifest {
                    return Ok(None);
                }
                return Err(if version(&manifest)? == version(&current.manifest)? {
                    Error::VersionConflict
                } else {
                    Error::WrongAction
                });
            }
            (Operation::Install, Some(manifest), Some(revision))
        }
        Action::Update { .. } => {
            validate_live(lock, prior, MissingMode::Exact)?;
            let current = current.ok_or(Error::WrongAction)?;
            let manifest = manifest.ok_or(Error::PackageRequired)?;
            if manifest == current.manifest {
                return Ok(None);
            }
            if version(&manifest)? <= version(&current.manifest)? {
                return Err(Error::VersionConflict);
            }
            (Operation::Update, Some(manifest), Some(revision))
        }
        Action::Repair { .. } => {
            let current = current.ok_or(Error::WrongAction)?;
            let manifest = manifest.ok_or(Error::PackageRequired)?;
            if manifest != current.manifest {
                return Err(Error::VersionConflict);
            }
            let observed = validate_live(lock, prior, MissingMode::Repair(current.generation))?;
            if observed == prior.generations {
                return Ok(None);
            }
            (Operation::Repair, Some(manifest), Some(revision))
        }
        Action::Rollback => {
            validate_live(lock, prior, MissingMode::Exact)?;
            let previous = prior.previous.ok_or(Error::WrongAction)?;
            if current.is_none() || !complete(get_generation(prior, previous)?) {
                return Err(Error::WrongAction);
            }
            (Operation::Rollback, None, Some(previous))
        }
        Action::Uninstall => {
            validate_live(lock, prior, MissingMode::Uninstall)?;
            if current.is_none() && prior.generations.is_empty() {
                return Ok(None);
            }
            (Operation::Uninstall, None, None)
        }
        Action::Recover { .. } => return Err(Error::WrongAction),
    };
    if revision > MAX_REVISION
        || (revision == MAX_REVISION && result.0 != Operation::Uninstall)
        || (result.1.is_some() && prior.generations.len() >= MAX_GENERATIONS)
    {
        return Err(Error::Capacity);
    }
    Ok(Some(result))
}
// Conservative fixed-wire budget, checked before creating any new operation or
// control root. Actual IDs are fixed-size hex; path/manifest strings are bounded
// canonical ASCII. This overestimates all next receipt, Intent, Prepared and
// phase envelopes, including missing-path metadata and uninstall cleanup copies.
// A conservative budget below the native 32,768-entry inventory bound. Each
// source asset can consume four attempts, each retaining the empty artifact,
// claim/abandonment marker and all four pending slots. Reserve enough final
// metadata space for an uninstall even after the maximum interrupted operation.
const CONTROL_ENTRY_BUDGET: usize = 24_000;
const UNINSTALL_ENTRY_RESERVE: usize = 64;
pub(super) fn control_entry_budget(
    existing: usize,
    assets: usize,
    dirs: usize,
    uninstall: bool,
) -> Result<(), Error> {
    let source_entries = assets
        .checked_mul(45)
        .and_then(|v| dirs.checked_mul(3).and_then(|d| v.checked_add(d)))
        .and_then(|v| v.checked_add(16))
        .ok_or(Error::Capacity)?;
    let required = existing
        .checked_add(UNINSTALL_ENTRY_RESERVE)
        .and_then(|v| {
            if uninstall {
                Some(v)
            } else {
                v.checked_add(UNINSTALL_ENTRY_RESERVE)?
                    .checked_add(source_entries)
            }
        })
        .ok_or(Error::Capacity)?;
    if required > CONTROL_ENTRY_BUDGET {
        return Err(Error::Capacity);
    }
    Ok(())
}
fn check_control_budget(
    lock: &LockedFs<'_>,
    manifest: Option<&ManifestRecord>,
    operation: Operation,
    policy: Policy,
) -> Result<(), Error> {
    let inv = lock
        .inventory(&TxPath::control_root())
        .map_err(native_error)?
        .ok_or(Error::IncompleteJournal)?;
    let (assets, dirs) = if let Some(record) = manifest {
        let signed = record.verify(policy.record()).map_err(invalid)?;
        (signed.assets().len(), generation_dirs(1, &signed)?.len())
    } else {
        (0, 0)
    };
    control_entry_budget(
        inv.files.len().saturating_add(inv.dirs.len()),
        assets,
        dirs,
        operation == Operation::Uninstall,
    )
}
fn capacity(
    prior: Option<&Receipt>,
    manifest: Option<&ManifestRecord>,
    policy: Policy,
) -> Result<(), Error> {
    let mut bound = prior
        .map(|p| encode_receipt(p, policy.record()).map(|b| b.len()))
        .transpose()
        .map_err(invalid)?
        .unwrap_or(4096);
    bound = bound.saturating_add(32 * 1024);
    if let Some(record) = manifest {
        let signed = record.verify(policy.record()).map_err(invalid)?;
        let dirs = generation_dirs(1, &signed)?;
        let (_, stage_dirs) = allowed_stage(1, &signed);
        if dirs.len() > 256 {
            return Err(Error::Capacity);
        }
        bound = bound
            .saturating_add(record.raw_manifest.len().saturating_mul(3))
            .saturating_add(4096);
        for a in signed.assets() {
            bound = bound
                .saturating_add(a.path().len().saturating_mul(3))
                .saturating_add(1024);
        }
        for d in dirs.iter().chain(stage_dirs.iter()) {
            bound = bound
                .saturating_add(d.len().saturating_mul(4))
                .saturating_add(1024);
        }
        if let Some(p) = prior
            && let Some(g) = active(p)?
        {
            for a in &g.assets {
                bound = bound.saturating_add(a.path.len() + 64);
            }
            for d in &g.dirs {
                bound = bound.saturating_add(d.path.len() + 64);
            }
        }
    }
    if bound > MAX_RECORD_BYTES {
        return Err(Error::Capacity);
    }
    Ok(())
}
fn begin(
    lock: &LockedFs<'_>,
    prior: &Receipt,
    operation: Operation,
    manifest: Option<ManifestRecord>,
    target: Option<u16>,
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<Work, Error> {
    capacity(Some(prior), manifest.as_ref(), policy)?;
    check_control_budget(lock, manifest.as_ref(), operation, policy)?;
    process_clear()?;
    hooks.check_write()?;
    if let Some(m) = &manifest {
        hooks.check_space(
            lock.fs(),
            m.verify(policy.record()).map_err(invalid)?.total_bytes(),
        )?;
    }
    let revision = prior
        .revision
        .checked_add(1)
        .filter(|r| *r < MAX_REVISION || (*r == MAX_REVISION && operation == Operation::Uninstall))
        .ok_or(Error::Capacity)?;
    let op = new_dir(lock, &control(&op_name(revision))?)?;
    hooks.at("operation-dir");
    let mut stage_dirs = vec![];
    let mut directory_moves = vec![];
    let mut dir_stage_root = None;
    let mut attempts_root = None;
    if let Some(record) = &manifest {
        let signed = record.verify(policy.record()).map_err(invalid)?;
        let (_, paths) = allowed_stage(revision, &signed);
        // Precreate only private empty directories, then bind all actual identities
        // durably in Intent. No target directory or file is created here. A cut
        // before Intent is an unclaimed private bootstrap, never adopted/deleted.
        for (index, path) in parent_order(&paths).iter().enumerate() {
            process_clear()?;
            stage_dirs.push(new_dir(lock, &control(strip_control(path)?)?)?);
            hooks.at(&format!("private-stage-dir-{index}"));
        }
        sort_dirs(&mut stage_dirs);
        dir_stage_root = Some(new_dir(
            lock,
            &control(&format!("{}/dirs", op_name(revision)))?,
        )?);
        attempts_root = Some(new_dir(
            lock,
            &control(&format!("{}/attempts", op_name(revision)))?,
        )?);
        let mut destinations = generation_dirs(revision, &signed)?;
        if prior.parents.is_empty() {
            destinations.insert("gge".to_owned());
            destinations.insert("gge/generations".to_owned());
        }
        for (index, path) in parent_order(&destinations).iter().enumerate() {
            process_clear()?;
            let source = new_dir(
                lock,
                &control(&format!("{}/dirs/d{index:04}", op_name(revision)))?,
            )?;
            let destination = DirRecord {
                path: path.clone(),
                identity: source.identity,
            };
            directory_moves.push(DirMove {
                source,
                destination,
            });
            hooks.at(&format!("private-dir-slot-{index}"));
        }
    }
    let intent = Intent {
        owner: prior.owner.clone(),
        revision,
        operation,
        operation_dir: op.identity,
        base_receipt_digest: record_digest(
            &encode_receipt(prior, policy.record()).map_err(invalid)?,
        ),
        desired_manifest: manifest,
        target_generation: target,
        stage_dirs,
        dir_stage_root,
        directory_moves,
        attempts_root,
    };
    process_clear()?;
    put(
        lock,
        &op_file(revision, "intent"),
        &encode_intent(&intent, policy.record()).map_err(invalid)?,
    )?;
    hooks.at("intent");
    Ok(Work {
        intent,
        intent_published: true,
        prepared: None,
        prepared_pending: false,
        phases: vec![],
    })
}
pub(super) fn run(
    candidate: &Candidate,
    expected: Expected,
    action: Action<'_>,
    policy: Policy,
    hooks: &mut Hooks<'_>,
) -> Result<Outcome, Error> {
    let (root, build) = authorize(candidate, policy)?;
    let fs = native_open(&root)?;
    #[cfg(test)]
    if let Some(hook) = hooks.native_cut.take() {
        fs.set_fault_hook(hook);
    }
    let package_root = open_package_root(&root, action.package())?;
    // Full preflight verifies actual signed bytes before even creating control state.
    // A second pinned source is consumed through the actual stage writer; source
    // data changing between these observations is never accepted.
    let source = if let Some(source_root) = package_root.as_ref() {
        let verified = verify_source(source_root, policy)?;
        let pinned = open_package(source_root, policy)?;
        if manifest_of(&pinned) != verified {
            return Err(Error::PackageRefused);
        }
        Some(pinned)
    } else {
        None
    };
    let existing = owner_at(&fs, policy, build)?;
    let fresh = existing.is_none();
    let (lock, owner) = match existing {
        Some(owner) => {
            let lock = reopen(&fs, &owner, policy)?;
            (lock, owner)
        }
        None => {
            if expected != Expected::Uninitialized || !matches!(action, Action::Install { .. }) {
                return Err(Error::Conflict);
            }
            if fs
                .observe_dir(&live("gge")?)
                .map_err(native_error)?
                .is_some()
            {
                return Err(Error::ForeignData);
            }
            let p = source.as_ref().ok_or(Error::PackageRequired)?;
            capacity(None, Some(&manifest_of(p)), policy)?;
            control_entry_budget(
                16,
                p.manifest().assets().len(),
                generation_dirs(1, p.manifest())?.len(),
                false,
            )?;
            hooks.check_space(&fs, p.manifest().total_bytes())?;
            process_clear()?;
            bootstrap(&fs, build, policy, hooks)?
        }
    };
    let owner_seal = read_owner_seal(&lock, &owner, policy)?;
    if !fresh && owner_only(&lock, &owner, owner_seal, policy)? {
        let initial = genesis(&owner);
        expect(&initial, expected)?;
        if !matches!(action, Action::Recover { .. }) {
            return Err(Error::Pending);
        }
        process_clear()?;
        hooks.check_write()?;
        put(
            &lock,
            &receipt_name(0),
            &encode_receipt(&initial, policy.record()).map_err(invalid)?,
        )?;
        hooks.at("genesis");
        let committed = load(&lock, &owner, owner_seal, policy)?;
        return Ok(Outcome::Recovered(status_of(&committed.receipt, None)?));
    }
    let Loaded { receipt, pending } = load(&lock, &owner, owner_seal, policy)?;
    if !fresh {
        expect(&receipt, expected)?;
    }
    if let Some(work) = pending {
        if !matches!(action, Action::Recover { .. }) {
            return Err(Error::Pending);
        }
        if source
            .as_ref()
            .is_some_and(|s| work.intent.desired_manifest.as_ref() != Some(&manifest_of(s)))
        {
            return Err(Error::VersionConflict);
        }
        let next = commit_work(&lock, &receipt, owner_seal, work, source, policy, hooks)?;
        return Ok(Outcome::Recovered(status_of(&next, None)?));
    }
    if matches!(action, Action::Recover { .. }) {
        validate_live(&lock, &receipt, MissingMode::Exact)?;
        return Ok(Outcome::Unchanged(status_of(&receipt, None)?));
    }
    let Some((operation, manifest, target)) = plan(&lock, &receipt, action, source.as_ref())?
    else {
        return Ok(Outcome::Unchanged(status_of(&receipt, None)?));
    };
    let work = begin(&lock, &receipt, operation, manifest, target, policy, hooks)?;
    let next = commit_work(&lock, &receipt, owner_seal, work, source, policy, hooks)?;
    Ok(Outcome::Committed(status_of(&next, None)?))
}
pub(super) fn status(candidate: &Candidate, policy: Policy) -> Result<Option<Status>, Error> {
    let (root, build) = authorize(candidate, policy)?;
    let fs = native_open(&root)?;
    let Some(owner) = owner_at(&fs, policy, build)? else {
        if fs
            .observe_dir(&live("gge")?)
            .map_err(native_error)?
            .is_some()
        {
            return Err(Error::ForeignData);
        }
        return Ok(None);
    };
    let lock = reopen(&fs, &owner, policy)?;
    let owner_seal = read_owner_seal(&lock, &owner, policy)?;
    if owner_only(&lock, &owner, owner_seal, policy)? {
        return Ok(Some(status_of(&genesis(&owner), Some(0))?));
    }
    let loaded = load(&lock, &owner, owner_seal, policy)?;
    let mut status = status_of(
        &loaded.receipt,
        loaded.pending.as_ref().map(|w| w.intent.revision),
    )?;
    if loaded.pending.is_none() {
        status.live_evidence = match validate_live(&lock, &loaded.receipt, MissingMode::Exact) {
            Ok(_) => LiveEvidence::VerifiedSnapshot,
            Err(Error::MissingOwned) => LiveEvidence::MissingOwned,
            Err(_) => LiveEvidence::Unverified,
        };
    }
    Ok(Some(status))
}
pub(super) fn resolve(
    candidate: &Candidate,
    expected: Expected,
    logical_path: &str,
    policy: Policy,
) -> Result<ResolvedAsset, Error> {
    let (root, build) = authorize(candidate, policy)?;
    let fs = native_open(&root)?;
    let owner = owner_at(&fs, policy, build)?.ok_or(Error::Conflict)?;
    let lock = reopen(&fs, &owner, policy)?;
    let owner_seal = read_owner_seal(&lock, &owner, policy)?;
    let loaded = load(&lock, &owner, owner_seal, policy)?;
    expect(&loaded.receipt, expected)?;
    if loaded.pending.is_some() {
        return Err(Error::Pending);
    }
    validate_live(&lock, &loaded.receipt, MissingMode::Exact)?;
    let generation = active(&loaded.receipt)?.ok_or(Error::WrongAction)?;
    let file = generation
        .assets
        .iter()
        .find(|f| f.path == logical_path)
        .ok_or(Error::WrongAction)?;
    let relative = physical(generation.generation, &file.path)?;
    if fs.observe(&live(&relative)?).map_err(native_error)? != Some(native_seal(&file.seal)) {
        return Err(Error::Integrity);
    }
    Ok(ResolvedAsset {
        local_path: fs.path().join(relative),
        bytes: file.seal.bytes,
        sha256: file.seal.digest,
        generation: generation.generation,
    })
}
