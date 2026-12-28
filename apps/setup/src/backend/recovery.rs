//! Explicit recovery of three exact Update cut shapes: fully applied
//! missing receipt, pre-publication old Manager backup, or fully applied with
//! a complete old-backup roster. Mixed cuts and arbitrary rollback stay blocked.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryKind {
    Finalization,
    ManagerBackupCut,
    AppliedBackups,
}

/// A comparison-only UI binding. The actual one-use review is non-Clone and
/// is consumed by finalization; these opaque values are never displayed.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct RecoveryBinding {
    kind: RecoveryKind,
    base: Token,
    intent: Seal,
    prepared: Seal,
    next_digest: [u8; 32],
    source: Seal,
}
impl std::fmt::Debug for RecoveryBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoveryBinding").finish_non_exhaustive()
    }
}
pub struct RecoveryReview {
    binding: RecoveryBinding,
    revision: u16,
    old_version: String,
    new_version: String,
}
impl RecoveryReview {
    pub fn kind(&self) -> RecoveryKind {
        self.binding.kind
    }
    pub fn binding(&self) -> RecoveryBinding {
        self.binding
    }
    pub fn revision(&self) -> u16 {
        self.revision
    }
    pub fn old_version(&self) -> &str {
        &self.old_version
    }
    pub fn new_version(&self) -> &str {
        &self.new_version
    }
}

struct PendingUpdate {
    intent_seal: Seal,
    prepared_seal: Seal,
    _intent_pin: Pin,
    _prepared_pin: Pin,
    current: BTreeMap<String, Seal>,
    manager_stage: Seal,
    maintenance_stage: Option<Seal>,
    next: Receipt,
}
fn read_pending_update(
    control: &Directory,
    owner: &Owner,
    owner_seal: Seal,
    kind: RecoveryKind,
) -> Result<(Receipt, [u8; 32], PendingUpdate)> {
    let (old, digest, mut expected) = history_prefix(control, owner, owner_seal)?;
    let rev = old
        .revision
        .checked_add(1)
        .filter(|n| *n < MAX_REVISION)
        .ok_or(Error::Limit)?;
    let old_active = old.active.as_ref().ok_or(Error::WrongAction)?;
    let old_maintenance = old.maintenance.ok_or(Error::Integrity)?;
    let intent_leaf = intent_name(rev);
    let prepared_leaf = prepared_name(rev);
    let intent_pin = control.open_file(&intent_leaf)?.ok_or(Error::Incomplete)?;
    let prepared_pin = control
        .open_file(&prepared_leaf)?
        .ok_or(Error::Incomplete)?;
    let (intent_seal, intent_raw) = intent_pin.bytes(MAX_RECORD)?;
    let (prepared_seal, prepared_raw) = prepared_pin.bytes(MAX_RECORD)?;
    let intent: Intent = decode(&intent_raw)?;
    let prepared: Prepared = decode(&prepared_raw)?;
    if intent.action != Action::Update
        || prepared.old_manager != Some(old_active.manager)
        || prepared.old_shortcut != Some(old_active.shortcut)
        || prepared.old_maintenance != Some(old_maintenance)
        || prepared.shortcut_stage.is_some()
        || prepared.manager_stage.is_none()
        || prepared
            .manager_stage
            .is_some_and(|s| s.identity == old_active.manager.identity)
        || prepared.maintenance_stage.is_some_and(|s| {
            s.identity == old_maintenance.identity
                || (s.digest == old_maintenance.digest && s.bytes == old_maintenance.bytes)
        })
    {
        return Err(Error::WrongAction);
    }
    let next = Receipt {
        schema_version: 1,
        owner: old.owner,
        owner_record: old.owner_record,
        revision: rev,
        prior_digest: Some(digest),
        intent_digest: Some(hash(&intent_raw)),
        prepared_digest: Some(hash(&prepared_raw)),
        active: prepared.next_active.clone(),
        maintenance: prepared.next_maintenance,
    };
    validate_step(&old, digest, &intent, &prepared, &next)?;
    let manager_stage = prepared.manager_stage.ok_or(Error::Integrity)?;
    let mut current = BTreeMap::from([(intent_leaf, intent_seal), (prepared_leaf, prepared_seal)]);
    match kind {
        RecoveryKind::ManagerBackupCut => {
            current.insert(staging('m', rev), manager_stage);
            current.insert(backup('m', rev), old_active.manager);
            if let Some(seal) = prepared.maintenance_stage {
                current.insert(staging('s', rev), seal);
            }
        }
        RecoveryKind::AppliedBackups => {
            // Complete exact old-backup roster, before *any* cleanup.
            // A partial roster is not this kind, even if the new payload is live.
            current.insert(backup('m', rev), old_active.manager);
            if prepared.maintenance_stage.is_some() {
                current.insert(backup('s', rev), old_maintenance);
            }
        }
        RecoveryKind::Finalization => {}
    }
    for (name, seal) in &current {
        if !expected.insert(name.clone()) || control.observe(name, seal.bytes)? != Some(*seal) {
            return Err(Error::Conflict);
        }
    }
    // No files beyond the precise chosen cut shape and committed history.
    if expected != control.names()? {
        return Err(Error::Incomplete);
    }
    control.verify()?;
    Ok((
        old,
        digest,
        PendingUpdate {
            intent_seal,
            prepared_seal,
            _intent_pin: intent_pin,
            _prepared_pin: prepared_pin,
            current,
            manager_stage,
            maintenance_stage: prepared.maintenance_stage,
            next,
        },
    ))
}
struct RecoveryPlan {
    owned: Owned,
    pending: PendingUpdate,
    review: RecoveryReview,
}

impl Session {
    /// Explicit read-only review using the exact current Setup source.
    pub fn review_finalization() -> Result<RecoveryReview> {
        let session = Self::current()?;
        let roots = Roots::current()?;
        session.review_finalization_with(&roots)
    }
    /// Consume the review, reopen and requalify the exact target. No regular
    /// action, payload move, cleanup, registry write or retry is admitted.
    pub fn finalize_update(review: RecoveryReview) -> Result<(Self, Status)> {
        let session = Self::current()?;
        let roots = Roots::current()?;
        let status = session.finalize_update_with(&roots, review)?;
        Ok((session, status))
    }
    /// Explicit read-only review of the exact old-Manager backup cut.
    pub fn review_backup_resume() -> Result<RecoveryReview> {
        let session = Self::current()?;
        let roots = Roots::current()?;
        session.review_backup_resume_with(&roots)
    }
    /// Consume that exact review and continue the existing prepared Update.
    pub fn resume_backup_update(review: RecoveryReview) -> Result<(Self, Status)> {
        let session = Self::current()?;
        let roots = Roots::current()?;
        let status = session.resume_backup_update_with(&roots, review)?;
        Ok((session, status))
    }
    /// Read-only review of the fully applied Update with all exact old backups.
    pub fn review_applied_backups() -> Result<RecoveryReview> {
        let session = Self::current()?;
        let roots = Roots::current()?;
        session.review_applied_backups_with(&roots)
    }
    /// Consume that exact review. Only confirmed old backups may be removed
    /// and the existing missing receipt committed; no payload or Registry write.
    pub fn finalize_applied_backups(review: RecoveryReview) -> Result<(Self, Status)> {
        let session = Self::current()?;
        let roots = Roots::current()?;
        let status = session.finalize_applied_backups_with(&roots, review)?;
        Ok((session, status))
    }
    pub(super) fn review_applied_backups_with(&self, roots: &Roots) -> Result<RecoveryReview> {
        Ok(self
            .recovery_plan(roots, RecoveryKind::AppliedBackups)?
            .review)
    }
    pub(super) fn review_finalization_with(&self, roots: &Roots) -> Result<RecoveryReview> {
        Ok(self
            .recovery_plan(roots, RecoveryKind::Finalization)?
            .review)
    }
    pub(super) fn review_backup_resume_with(&self, roots: &Roots) -> Result<RecoveryReview> {
        Ok(self
            .recovery_plan(roots, RecoveryKind::ManagerBackupCut)?
            .review)
    }
    fn recovery_plan(&self, roots: &Roots, kind: RecoveryKind) -> Result<RecoveryPlan> {
        let bundle = self.bundle.ok_or(Error::Bundle)?;
        if bundle.is_empty()
            || bundle.len() > MAX_EXE_BYTES
            || hash(bundle.bytes()) != bundle.digest()
        {
            return Err(Error::Bundle);
        }
        version(bundle.version())?;
        self.source.verify_current()?;
        roots.legacy_diagnostic().map_err(StartupFailure::error)?;
        let root = roots
            .local
            .dir
            .open_dir(INSTALL_ROOT)?
            .ok_or(Error::WrongAction)?;
        let (owned, pending) = roots.open_owned_with(root, |control, owner, seal| {
            read_pending_update(control, owner, seal, kind)
        })?;
        let next_active = pending.next.active.as_ref().ok_or(Error::Integrity)?;
        let next_maintenance = pending.next.maintenance.ok_or(Error::Integrity)?;
        if next_active.version != bundle.version()
            || next_active.manager.digest != bundle.digest()
            || next_active.manager.bytes != bundle.len()
            || next_maintenance.digest != self.source.seal.digest
            || next_maintenance.bytes != self.source.seal.bytes
        {
            return Err(Error::Bundle);
        }
        match kind {
            RecoveryKind::Finalization => Self::verify_finalization_state(roots, &owned, &pending)?,
            RecoveryKind::ManagerBackupCut => Self::verify_backup_cut(roots, &owned, &pending)?,
            RecoveryKind::AppliedBackups => {
                Self::verify_applied_backups_state(roots, &owned, &pending)?
            }
        }
        self.source.verify_current()?;
        let binding = RecoveryBinding {
            kind,
            base: owned.token(roots),
            intent: pending.intent_seal,
            prepared: pending.prepared_seal,
            next_digest: hash(&encode(&pending.next)?),
            source: self.source.seal,
        };
        let review = RecoveryReview {
            binding,
            revision: pending.next.revision,
            old_version: owned
                .receipt
                .active
                .as_ref()
                .ok_or(Error::Integrity)?
                .version
                .clone(),
            new_version: next_active.version.clone(),
        };
        Ok(RecoveryPlan {
            owned,
            pending,
            review,
        })
    }
    fn verify_finalization_state(
        roots: &Roots,
        owned: &Owned,
        pending: &PendingUpdate,
    ) -> Result<()> {
        let rev = pending.next.revision;
        if pending.current
            != BTreeMap::from([
                (intent_name(rev), pending.intent_seal),
                (prepared_name(rev), pending.prepared_seal),
            ])
        {
            return Err(Error::Incomplete);
        }
        owned.verify_history(roots, &pending.current)?;
        if roots
            .programs
            .dir
            .exact(&shortcut_stage(owned.owner.token, pending.next.revision))?
        {
            return Err(Error::Incomplete);
        }
        owned.exactly(
            roots,
            pending.next.active.as_ref(),
            pending.next.maintenance,
        )?;
        owned.verify_history(roots, &pending.current)
    }

    /// Verify the actual new state and exact allowed journal roster. This
    /// helper is private to the admitted AppliedBackups path; its allowed set
    /// shrinks only after a successful exact native deletion.
    fn verify_applied_backups_state(
        roots: &Roots,
        owned: &Owned,
        pending: &PendingUpdate,
    ) -> Result<()> {
        owned.verify_history(roots, &pending.current)?;
        if roots
            .programs
            .dir
            .exact(&shortcut_stage(owned.owner.token, pending.next.revision))?
        {
            return Err(Error::Incomplete);
        }
        owned.exactly(
            roots,
            pending.next.active.as_ref(),
            pending.next.maintenance,
        )?;
        owned.verify_history(roots, &pending.current)
    }

    fn verify_backup_cut(roots: &Roots, owned: &Owned, pending: &PendingUpdate) -> Result<()> {
        owned.verify_history(roots, &pending.current)?;
        if roots
            .programs
            .dir
            .exact(&shortcut_stage(owned.owner.token, pending.next.revision))?
        {
            return Err(Error::Incomplete);
        }
        let old = owned.receipt.active.as_ref().ok_or(Error::Integrity)?;
        let observed = owned.observe(roots)?;
        if observed.manager.is_some()
            || observed.maintenance != owned.receipt.maintenance
            || observed.shortcut != Some(old.shortcut)
            || observed.registry != owned.expected_registry(Some(old))?
        {
            return Err(Error::Incomplete);
        }
        owned.verify_history(roots, &pending.current)
    }

    pub(super) fn resume_backup_update_with(
        &self,
        roots: &Roots,
        review: RecoveryReview,
    ) -> Result<Status> {
        let RecoveryPlan {
            owned,
            mut pending,
            review: fresh,
        } = self.recovery_plan(roots, RecoveryKind::ManagerBackupCut)?;
        if review.binding != fresh.binding {
            return Err(Error::Conflict);
        }
        let rev = pending.next.revision;
        let old = owned.receipt.active.as_ref().ok_or(Error::Integrity)?;
        let old_manager = old.manager;
        let old_maintenance = owned.receipt.maintenance.ok_or(Error::Integrity)?;
        let active = pending
            .next
            .active
            .as_ref()
            .ok_or(Error::Integrity)?
            .clone();
        let manager_stage = pending.manager_stage;
        let maintenance_stage = pending.maintenance_stage;
        let next_maintenance = pending.next.maintenance;
        let registry_before = owned.expected_registry(Some(old))?;
        let registry_after = owned.expected_registry(Some(&active))?;
        let shortcut_pin = roots
            .programs
            .dir
            .open_file(SHORTCUT)?
            .ok_or(Error::Modified)?;
        if shortcut_pin.seal(MAX_SHORTCUT as u64)? != old.shortcut {
            return Err(Error::Modified);
        }
        // Confirm every exact source is movable/removable before the first
        // possible mutation. The actual native operations reacquire and
        // reverify their exclusive handle/seal; never overwrite a target.
        drop(
            owned
                .control
                .exclusive_delete(&staging('m', rev), manager_stage)?,
        );
        drop(
            owned
                .control
                .exclusive_delete(&backup('m', rev), old_manager)?,
        );
        if let Some(seal) = maintenance_stage {
            drop(owned.control.exclusive_delete(&staging('s', rev), seal)?);
            drop(
                owned
                    .maintenance
                    .exclusive_delete(SETUP_EXE, old_maintenance)?,
            );
        }
        let admission = roots.registration.check_mutation(false, false)?;
        let registry_prepared = roots.registration.prepare_mutation(
            admission,
            registry_before.as_ref(),
            registry_after.as_ref(),
        )?;
        // Update admission never permits creation of a missing shared parent.
        Self::verify_backup_cut(roots, &owned, &pending)?;
        roots.registration.reverify_prepared(&registry_prepared)?;
        self.source.verify_current()?;
        let result = (|| -> Result<Status> {
            owned.control.move_owned(
                &staging('m', rev),
                &owned.manager,
                MANAGER_EXE,
                manager_stage,
            )?;
            pending.current.remove(&staging('m', rev));
            roots.cut("resume-manager-published");
            owned.verify_history(roots, &pending.current)?;
            if let Some(seal) = maintenance_stage {
                owned.maintenance.move_owned(
                    SETUP_EXE,
                    &owned.control,
                    &backup('s', rev),
                    old_maintenance,
                )?;
                pending.current.insert(backup('s', rev), old_maintenance);
                owned.control.move_owned(
                    &staging('s', rev),
                    &owned.maintenance,
                    SETUP_EXE,
                    seal,
                )?;
                pending.current.remove(&staging('s', rev));
            }
            owned.verify_history(roots, &pending.current)?;
            // Hold the real new files before registry publication/backup
            // cleanup; exact observations on these pins deny write/delete.
            let manager_pin = owned
                .manager
                .open_file(MANAGER_EXE)?
                .ok_or(Error::Modified)?;
            let maintenance_pin = owned
                .maintenance
                .open_file(SETUP_EXE)?
                .ok_or(Error::Modified)?;
            if manager_pin.seal(MAX_EXE_BYTES)? != active.manager
                || Some(maintenance_pin.seal(MAX_EXE_BYTES)?) != next_maintenance
                || shortcut_pin.seal(MAX_SHORTCUT as u64)? != active.shortcut
            {
                return Err(Error::Modified);
            }
            self.source.verify_current()?;
            roots.registration.apply_prepared(registry_prepared)?;
            owned.exactly(roots, Some(&active), next_maintenance)?;
            owned.verify_history(roots, &pending.current)?;
            owned.control.remove_owned(&backup('m', rev), old_manager)?;
            pending.current.remove(&backup('m', rev));
            roots.cut("resume-manager-backup-removed");
            if maintenance_stage.is_some() {
                owned.verify_history(roots, &pending.current)?;
                owned
                    .control
                    .remove_owned(&backup('s', rev), old_maintenance)?;
                pending.current.remove(&backup('s', rev));
            }
            // Keep the actual new payload pins held through the same receipt
            // settlement used for final-ready recovery. Other cuts stay held.
            let status = self.commit_pending(roots, owned, pending, review.binding.next_digest)?;
            drop((manager_pin, maintenance_pin, shortcut_pin));
            Ok(status)
        })();
        result.map_err(|_| Error::Interrupted)
    }

    pub(super) fn finalize_applied_backups_with(
        &self,
        roots: &Roots,
        review: RecoveryReview,
    ) -> Result<Status> {
        let RecoveryPlan {
            owned,
            mut pending,
            review: fresh,
        } = self.recovery_plan(roots, RecoveryKind::AppliedBackups)?;
        if review.binding != fresh.binding {
            return Err(Error::Conflict);
        }
        let rev = pending.next.revision;
        let old_manager = owned
            .receipt
            .active
            .as_ref()
            .ok_or(Error::Integrity)?
            .manager;
        let old_maintenance = owned.receipt.maintenance.ok_or(Error::Integrity)?;
        let active = pending.next.active.as_ref().ok_or(Error::Integrity)?;
        let maintenance = pending.next.maintenance.ok_or(Error::Integrity)?;
        let manager_pin = owned
            .manager
            .open_file(MANAGER_EXE)?
            .ok_or(Error::Modified)?;
        let maintenance_pin = owned
            .maintenance
            .open_file(SETUP_EXE)?
            .ok_or(Error::Modified)?;
        let shortcut_pin = roots
            .programs
            .dir
            .open_file(SHORTCUT)?
            .ok_or(Error::Modified)?;
        if manager_pin.seal(MAX_EXE_BYTES)? != active.manager
            || maintenance_pin.seal(MAX_EXE_BYTES)? != maintenance
            || shortcut_pin.seal(MAX_SHORTCUT as u64)? != active.shortcut
        {
            return Err(Error::Modified);
        }
        let mut backups = vec![(backup('m', rev), old_manager)];
        if pending.maintenance_stage.is_some() {
            backups.push((backup('s', rev), old_maintenance));
        }
        // Acquire every exact delete-capable pin first, then release it.
        // The native remove_owned independently reacquires and validates.
        // New live payloads and shortcut stay pinned throughout.
        for (name, seal) in &backups {
            drop(owned.control.exclusive_delete(name, *seal)?);
        }
        Self::verify_applied_backups_state(roots, &owned, &pending)?;
        self.source.verify_current()?;
        let result = (|| -> Result<Status> {
            for (name, seal) in backups {
                // The first delete follows the pre-mutation verification
                // above. Reverify after each successful deletion, before
                // another possible mutation or the missing receipt append.
                owned.control.remove_owned(&name, seal)?;
                pending.current.remove(&name);
                Self::verify_applied_backups_state(roots, &owned, &pending)?;
                self.source.verify_current()?;
            }
            let status = self.commit_pending(roots, owned, pending, review.binding.next_digest)?;
            drop((manager_pin, maintenance_pin, shortcut_pin));
            Ok(status)
        })();
        // Once a deletion path has been admitted, do not report an ordinary
        // refusal or retry: the exact remaining state may be a mixed cut.
        result.map_err(|_| Error::Interrupted)
    }

    pub(super) fn finalize_update_with(
        &self,
        roots: &Roots,
        review: RecoveryReview,
    ) -> Result<Status> {
        let RecoveryPlan {
            owned,
            pending,
            review: fresh,
        } = self.recovery_plan(roots, RecoveryKind::Finalization)?;
        if review.binding != fresh.binding {
            return Err(Error::Conflict);
        }
        self.commit_pending(roots, owned, pending, review.binding.next_digest)
    }

    fn commit_pending(
        &self,
        roots: &Roots,
        mut owned: Owned,
        pending: PendingUpdate,
        next_digest: [u8; 32],
    ) -> Result<Status> {
        let next = &pending.next;
        let active = next.active.as_ref().ok_or(Error::Integrity)?;
        let maintenance = next.maintenance.ok_or(Error::Integrity)?;
        // Hold the real already-published payloads throughout the final receipt.
        let manager_pin = owned
            .manager
            .open_file(MANAGER_EXE)?
            .ok_or(Error::Modified)?;
        let maintenance_pin = owned
            .maintenance
            .open_file(SETUP_EXE)?
            .ok_or(Error::Modified)?;
        let shortcut_pin = roots
            .programs
            .dir
            .open_file(SHORTCUT)?
            .ok_or(Error::Modified)?;
        if manager_pin.seal(MAX_EXE_BYTES)? != active.manager
            || maintenance_pin.seal(MAX_EXE_BYTES)? != maintenance
            || shortcut_pin.seal(MAX_SHORTCUT as u64)? != active.shortcut
        {
            return Err(Error::Modified);
        }
        Self::verify_finalization_state(roots, &owned, &pending)?;
        self.source.verify_current()?;
        let next_raw = encode(next)?;
        if hash(&next_raw) != next_digest {
            return Err(Error::Conflict);
        }
        // Only this one existing no-clobber record publication may mutate.
        // After possible write failure, report interruption; never auto-retry.
        let result = (|| -> Result<Status> {
            owned
                .control
                .append_record(&receipt_name(next.revision), &next_raw)?;
            if required(&owned.control, &receipt_name(next.revision))? != next_raw {
                return Err(Error::Interrupted);
            }
            let (committed, digest) = history(
                &owned.control,
                &owned.owner,
                owned.receipt.owner_record,
                &BTreeMap::new(),
            )?;
            if committed != *next || digest != hash(&next_raw) {
                return Err(Error::Interrupted);
            }
            let observed = owned.exactly(roots, next.active.as_ref(), next.maintenance)?;
            owned.receipt = committed;
            owned.digest = digest;
            owned.verify_history(roots, &BTreeMap::new())?;
            if roots
                .programs
                .dir
                .exact(&shortcut_stage(owned.owner.token, next.revision))?
            {
                return Err(Error::Interrupted);
            }
            let status = self.status(roots, Some((&owned, &observed)))?;
            drop((manager_pin, maintenance_pin, shortcut_pin));
            Ok(status)
        })();
        result.map_err(|_| Error::Interrupted)
    }
}
