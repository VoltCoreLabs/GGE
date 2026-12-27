//! Explicit finalization of one already-applied Update whose final receipt
//! was never published. Mixed/partial states, arbitrary cleanup and rollback
//! are deliberately not recoverable through this route.
use super::*;

/// A comparison-only UI binding. The actual one-use review is non-Clone and
/// is consumed by finalization; these opaque values are never displayed.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct RecoveryBinding {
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
    next: Receipt,
}
fn read_pending_update(
    control: &Directory,
    owner: &Owner,
    owner_seal: Seal,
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
    let current = BTreeMap::from([(intent_leaf, intent_seal), (prepared_leaf, prepared_seal)]);
    for (name, seal) in &current {
        if !expected.insert(name.clone()) || control.observe(name, seal.bytes)? != Some(*seal) {
            return Err(Error::Conflict);
        }
    }
    // No stage, backup, final-pending, extra journal or unknown private file.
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
    pub(super) fn review_finalization_with(&self, roots: &Roots) -> Result<RecoveryReview> {
        Ok(self.finalization_plan(roots)?.review)
    }
    fn finalization_plan(&self, roots: &Roots) -> Result<RecoveryPlan> {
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
        let (owned, pending) = roots.open_owned_with(root, read_pending_update)?;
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
        Self::verify_finalization_state(roots, &owned, &pending)?;
        self.source.verify_current()?;
        let binding = RecoveryBinding {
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

    pub(super) fn finalize_update_with(
        &self,
        roots: &Roots,
        review: RecoveryReview,
    ) -> Result<Status> {
        let RecoveryPlan {
            mut owned,
            pending,
            review: fresh,
        } = self.finalization_plan(roots)?;
        if review.binding != fresh.binding {
            return Err(Error::Conflict);
        }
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
        if hash(&next_raw) != review.binding.next_digest {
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
