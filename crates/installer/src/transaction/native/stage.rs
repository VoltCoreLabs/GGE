//! Claimed per-asset staging attempts. A crash before claim publication can leave only an
//! unclaimed empty file; record its exact preserved identity, never adopt/delete it. A
//! claimed partial file may be cleaned only after proving its bytes are a prefix of actual
//! verified signed bytes and a complete verified stage exists under an exact claimed ID.
use super::*;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Claim,
    Abandoned,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    schema_version: u32,
    kind: Kind,
    root: DiskId,
    state: DiskId,
    operation: DiskId,
    pool: DiskId,
    attempt: DiskId,
    stage: String,
    index: u16,
    slot: u16,
    bytes: u64,
    digest: [u8; 32],
}
impl Claim {
    fn encoded(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| NativeError::Integrity)
    }
}
struct Context<'a> {
    stage: &'a TxPath,
    pool: TxPath,
    root_id: DiskId,
    state_id: DiskId,
    op_id: DiskId,
    pool_id: DiskId,
    index: u16,
    bytes: u64,
    digest: [u8; 32],
}
impl Context<'_> {
    fn claim(&self, slot: u16, attempt: DiskId, kind: Kind) -> Claim {
        Claim {
            schema_version: 1,
            kind,
            root: self.root_id,
            state: self.state_id,
            operation: self.op_id,
            pool: self.pool_id,
            attempt,
            stage: self.stage.0.clone(),
            index: self.index,
            slot,
            bytes: self.bytes,
            digest: self.digest,
        }
    }
    fn paths(&self, slot: u16) -> Result<SlotPaths> {
        let stem = format!("{}/a{:04}-p{slot:04}", self.pool.as_str(), self.index);
        Ok(SlotPaths {
            attempt: TxPath::parse_full(&format!("{stem}.bin"))?,
            claim: TxPath::parse_full(&format!("{stem}.claim.json"))?,
            abandoned: TxPath::parse_full(&format!("{stem}.abandoned.json"))?,
        })
    }
}
struct SlotPaths {
    attempt: TxPath,
    claim: TxPath,
    abandoned: TxPath,
}
struct Slot {
    index: u16,
    paths: SlotPaths,
    actual: Option<FileSeal>,
    claim: Option<Claim>,
    abandoned: Option<Claim>,
    used: bool,
}
struct Scan {
    slots: Vec<Slot>,
    names: BTreeSet<String>,
    final_seal: Option<FileSeal>,
}
fn prefix_check(pin: &Pin, seal: FileSeal, reference: &[u8]) -> Result<()> {
    let before = pin.verify()?;
    if pin.directory
        || pin.id() != seal.identity
        || before.len != seal.bytes
        || seal.bytes > reference.len() as u64
    {
        return Err(NativeError::Integrity);
    }
    let mut file = &pin.file;
    file.seek(SeekFrom::Start(0)).map_err(NativeError::io)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let limit = usize::try_from(seal.bytes).map_err(|_| NativeError::Limit)?;
    for chunk in reference[..limit].chunks(buffer.len()) {
        file.read_exact(&mut buffer[..chunk.len()])
            .map_err(NativeError::io)?;
        if buffer[..chunk.len()] != *chunk {
            return Err(NativeError::Integrity);
        }
        hash.update(chunk);
    }
    if before != pin.verify()? || <[u8; 32]>::from(hash.finalize()) != seal.digest {
        return Err(NativeError::Integrity);
    }
    Ok(())
}
fn full_bytes(pin: &Pin, seal: FileSeal) -> Result<Vec<u8>> {
    if seal.bytes > MAX_ASSET_BYTES || pin.seal(seal.bytes)? != seal {
        return Err(NativeError::Integrity);
    }
    let n = usize::try_from(seal.bytes).map_err(|_| NativeError::Limit)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(n).map_err(|_| NativeError::Limit)?;
    bytes.resize(n, 0);
    let mut file = &pin.file;
    file.seek(SeekFrom::Start(0)).map_err(NativeError::io)?;
    file.read_exact(&mut bytes).map_err(NativeError::io)?;
    if <[u8; 32]>::from(Sha256::digest(&bytes)) != seal.digest || pin.seal(seal.bytes)? != seal {
        return Err(NativeError::Integrity);
    }
    Ok(bytes)
}
impl LockedFs<'_> {
    fn stage_context<'a>(
        &self,
        stage: &'a TxPath,
        index: u16,
        bytes: u64,
        digest: [u8; 32],
    ) -> Result<Context<'a>> {
        self.verify()?;
        if stage.role() != Role::StageAsset
            || usize::from(index) >= crate::preflight::MAX_ASSETS
            || bytes > MAX_ASSET_BYTES
        {
            return Err(NativeError::InvalidPath);
        }
        let parts = stage.parts();
        let operation = TxPath::parse_full(&format!("{STATE}/{}", parts[1]))?;
        let pool = TxPath::parse_full(&format!("{}/attempts", operation.as_str()))?;
        let admitted = self.admitted.borrow();
        let op_id = *admitted
            .get(operation.as_str())
            .ok_or(NativeError::Conflict)?;
        let pool_id = *admitted.get(pool.as_str()).ok_or(NativeError::Conflict)?;
        if self.fs.observe_dir(&operation)? != Some(op_id)
            || self.fs.observe_dir(&pool)? != Some(pool_id)
        {
            return Err(NativeError::Conflict);
        }
        Ok(Context {
            stage,
            pool,
            root_id: self.fs.identity(),
            state_id: self.state_id(),
            op_id,
            pool_id,
            index,
            bytes,
            digest,
        })
    }
    fn marker(
        &self,
        context: &Context<'_>,
        path: &TxPath,
        slot: u16,
        actual: Option<FileSeal>,
        kind: Kind,
        names: &mut BTreeSet<String>,
    ) -> Result<(Option<Claim>, bool)> {
        let accepted = if let Some((_, raw)) = self.fs.read_record(path, MAX_RECORD_BYTES)? {
            let claim: Claim = serde_json::from_slice(&raw).map_err(|_| NativeError::Integrity)?;
            if claim.attempt == [0; 16]
                || claim != context.claim(slot, claim.attempt, kind)
                || claim.encoded()? != raw
                || actual.is_some_and(|v| v.identity != claim.attempt)
            {
                return Err(NativeError::Integrity);
            }
            names.insert(path.0.clone());
            Some(claim)
        } else {
            None
        };
        let expected = accepted
            .clone()
            .or_else(|| actual.map(|v| context.claim(slot, v.identity, kind)));
        let expected = expected.map(|claim| claim.encoded()).transpose()?;
        let mut pending = false;
        let mut gap = false;
        let mut full = false;
        for i in 0..MAX_PENDING_SLOTS {
            if let Some((_, raw)) = self.fs.read_pending(path, i, MAX_RECORD_BYTES)? {
                let bytes = expected.as_ref().ok_or(NativeError::Integrity)?;
                if gap || full || !bytes.starts_with(&raw) || (accepted.is_some() && raw == *bytes)
                {
                    return Err(NativeError::Integrity);
                }
                full = raw == *bytes;
                pending = true;
                names.insert(path.pending_name(i)?);
            } else {
                gap = true;
            }
        }
        Ok((accepted, pending))
    }
    fn scan_stage(&self, context: &Context<'_>, expected_final: Option<FileSeal>) -> Result<Scan> {
        let actual_final = self.fs.observe(context.stage)?;
        let valid_full =
            |seal: FileSeal| seal.bytes == context.bytes && seal.digest == context.digest;
        if actual_final.is_some_and(|seal| !valid_full(seal))
            || expected_final.is_some_and(|expected| {
                !valid_full(expected) || actual_final.is_some_and(|actual| actual != expected)
            })
        {
            return Err(NativeError::Integrity);
        }
        let final_seal = expected_final.or(actual_final);
        let mut names = BTreeSet::new();
        let mut slots = Vec::with_capacity(MAX_PENDING_SLOTS as usize);
        let mut gap = false;
        let mut matching_claims = 0usize;
        let mut full_attempts = 0usize;
        let mut attempt_ids = BTreeSet::new();
        for index in 0..MAX_PENDING_SLOTS {
            let paths = context.paths(index)?;
            let actual = self.fs.observe(&paths.attempt)?;
            if let Some(seal) = actual {
                names.insert(paths.attempt.0.clone());
                if seal.bytes > context.bytes || (seal.bytes == context.bytes && !valid_full(seal))
                {
                    return Err(NativeError::Integrity);
                }
            }
            let (claim, claim_pending) = self.marker(
                context,
                &paths.claim,
                index,
                actual,
                Kind::Claim,
                &mut names,
            )?;
            let (abandoned, abandoned_pending) = self.marker(
                context,
                &paths.abandoned,
                index,
                actual,
                Kind::Abandoned,
                &mut names,
            )?;
            let used = actual.is_some()
                || claim.is_some()
                || abandoned.is_some()
                || claim_pending
                || abandoned_pending;
            if used && gap {
                return Err(NativeError::Integrity);
            }
            gap |= !used;
            if claim.is_some() && (abandoned.is_some() || abandoned_pending) {
                return Err(NativeError::Integrity);
            }
            if let Some(claim) = claim.as_ref() {
                if !attempt_ids.insert(claim.attempt) {
                    return Err(NativeError::Integrity);
                }
                if final_seal.is_some_and(|v| v.identity == claim.attempt) {
                    matching_claims += 1;
                    if actual.is_some() {
                        return Err(NativeError::Integrity);
                    }
                }
                if let Some(raw) = actual {
                    if expected_final.is_some() {
                        return Err(NativeError::Integrity);
                    }
                    if valid_full(raw) {
                        full_attempts += 1;
                    }
                } else if final_seal.is_none() {
                    // Cleanup only after a complete final; disappearance before it is unknown.
                    return Err(NativeError::Integrity);
                }
            } else if used {
                let raw = actual.ok_or(NativeError::Integrity)?;
                if raw.bytes != 0
                    || raw.digest != <[u8; 32]>::from(Sha256::digest([]))
                    || (final_seal.is_some() && abandoned.is_none())
                {
                    return Err(NativeError::Integrity);
                }
                if !attempt_ids.insert(raw.identity) {
                    return Err(NativeError::Integrity);
                }
            }
            slots.push(Slot {
                index,
                paths,
                actual,
                claim,
                abandoned,
                used,
            });
        }
        if full_attempts > 1
            || (full_attempts != 0 && final_seal.is_some())
            || (final_seal.is_some() && matching_claims != 1)
        {
            return Err(NativeError::Integrity);
        }
        Ok(Scan {
            slots,
            names,
            final_seal,
        })
    }
    /// Return the exact known per-asset metadata/attempt inventory. The transaction must
    /// compare the union with its full control inventory. A Prepared/historical seal must
    /// match one durable claim even if its file has already moved live or been uninstalled.
    /// No claimed payload attempt may remain in that state; only exact abandoned empties.
    pub fn validate_stage_attempts(
        &self,
        stage: &TxPath,
        index: u16,
        bytes: u64,
        digest: [u8; 32],
        expected_final: Option<FileSeal>,
    ) -> Result<BTreeSet<String>> {
        let context = self.stage_context(stage, index, bytes, digest)?;
        Ok(self.scan_stage(&context, expected_final)?.names)
    }
    fn acquire_attempt(&self, paths: &SlotPaths, seal: FileSeal, access: Access) -> Result<Pin> {
        let parent = self.mutation_parent(&paths.attempt)?;
        let name = paths
            .attempt
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let pin = parent
            .leaf()
            .existing(name, false, access)?
            .ok_or(NativeError::Conflict)?;
        if pin.seal(seal.bytes)? != seal {
            return Err(NativeError::Conflict);
        }
        parent.verify()?;
        Ok(pin)
    }
    fn fill_attempt(
        &self,
        path: &TxPath,
        pin: &Pin,
        reference: &[u8],
        digest: [u8; 32],
    ) -> Result<FileSeal> {
        self.fs.fault(FaultPoint::BeforeWrite, path)?;
        let mut writer = BoundedWriter {
            file: &pin.file,
            remaining: reference.len() as u64,
        };
        self.write_chunks(path, &mut writer, reference)?;
        if writer.remaining != 0 {
            return Err(NativeError::Integrity);
        }
        self.fs.fault(FaultPoint::AfterWrite, path)?;
        self.fs.fault(FaultPoint::BeforeFlush, path)?;
        pin.file.sync_all().map_err(NativeError::io)?;
        self.fs.fault(FaultPoint::AfterFlush, path)?;
        self.fs.fault(FaultPoint::BeforeVerify, path)?;
        let seal = pin.seal(reference.len() as u64)?;
        if seal.bytes != reference.len() as u64 || seal.digest != digest {
            return Err(NativeError::Integrity);
        }
        self.fs.fault(FaultPoint::AfterVerify, path)?;
        Ok(seal)
    }
    fn remove_proven_attempt(&self, slot: &Slot, seal: FileSeal) -> Result<()> {
        // This is private and is called only after every prefix was checked against the
        // actual signed reference and the complete final stage is pinned. Filenames cannot
        // be supplied by a caller and unclaimed/abandoned objects are never deleted.
        if slot
            .claim
            .as_ref()
            .is_none_or(|claim| claim.attempt != seal.identity)
        {
            return Err(NativeError::Integrity);
        }
        let parent = self.mutation_parent(&slot.paths.attempt)?;
        let name = slot
            .paths
            .attempt
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let pin = parent
            .leaf()
            .existing(name, false, Access::MoveFile)?
            .ok_or(NativeError::Conflict)?;
        if pin.seal(seal.bytes)? != seal {
            return Err(NativeError::Integrity);
        }
        parent.verify()?;
        self.fs
            .fault(FaultPoint::BeforeDelete, &slot.paths.attempt)?;
        win::disposition(&pin.file)?;
        drop(pin);
        self.fs
            .fault(FaultPoint::AfterDelete, &slot.paths.attempt)?;
        if parent
            .leaf()
            .exact(name)
            .map_err(|_| NativeError::Interrupted)?
        {
            return Err(NativeError::Interrupted);
        }
        Ok(())
    }
    /// Resume verified stage in bounded independent attempts. The source bytes, if present,
    /// must be the exact signed asset; otherwise a complete claimed native attempt or final
    /// stage supplies the reference. Never manufacture missing bytes or trust a digest alone.
    pub fn resume_stage(
        &self,
        stage: &TxPath,
        index: u16,
        bytes: u64,
        digest: [u8; 32],
        content: Option<&[u8]>,
    ) -> Result<FileSeal> {
        let context = self.stage_context(stage, index, bytes, digest)?;
        if content.is_some_and(|raw| {
            raw.len() as u64 != bytes || <[u8; 32]>::from(Sha256::digest(raw)) != digest
        }) {
            return Err(NativeError::Source);
        }
        let scan = self.scan_stage(&context, None)?;
        let destination = self.mutation_parent(stage)?;
        let final_name = stage
            .parts()
            .last()
            .copied()
            .ok_or(NativeError::InvalidPath)?;
        let mut final_pin = destination
            .leaf()
            .existing(final_name, false, Access::ReadFile)?;
        if final_pin.as_ref().map(|pin| pin.seal(bytes)).transpose()? != scan.final_seal {
            return Err(NativeError::Conflict);
        }
        let complete = scan.slots.iter().find(|slot| {
            slot.claim.is_some()
                && slot
                    .actual
                    .is_some_and(|v| v.bytes == bytes && v.digest == digest)
        });
        let claimed_partials = scan
            .slots
            .iter()
            .any(|slot| slot.claim.is_some() && slot.actual.is_some_and(|v| v.bytes < bytes));
        if let Some(seal) = scan.final_seal
            && !claimed_partials
        {
            return Ok(seal);
        }
        let owned = if content.is_none() {
            if let Some(pin) = final_pin.as_ref() {
                Some(full_bytes(
                    pin,
                    scan.final_seal.ok_or(NativeError::Integrity)?,
                )?)
            } else if let Some(slot) = complete {
                let seal = slot.actual.ok_or(NativeError::Integrity)?;
                Some(full_bytes(
                    &self.acquire_attempt(&slot.paths, seal, Access::ReadFile)?,
                    seal,
                )?)
            } else {
                return Err(NativeError::Source);
            }
        } else {
            None
        };
        let reference = content.or(owned.as_deref()).ok_or(NativeError::Source)?;
        if let Some(pin) = final_pin.as_ref() {
            prefix_check(
                pin,
                scan.final_seal.ok_or(NativeError::Integrity)?,
                reference,
            )?;
        }
        // Validate ALL existing claimed bytes before creating a marker or another attempt.
        // A nonempty unclaimed attempt was already refused by scan_stage.
        for slot in &scan.slots {
            if slot.claim.is_some()
                && let Some(seal) = slot.actual
            {
                prefix_check(
                    &self.acquire_attempt(&slot.paths, seal, Access::ReadFile)?,
                    seal,
                    reference,
                )?;
            }
        }
        for slot in &scan.slots {
            if slot.claim.is_none()
                && slot.abandoned.is_none()
                && let Some(seal) = slot.actual
            {
                if final_pin.is_some() || seal.bytes != 0 {
                    return Err(NativeError::Integrity);
                }
                // Observe/preserve the unclaimed empty identity, never adopt it for writing.
                let pinned = self.acquire_attempt(&slot.paths, seal, Access::ReadFile)?;
                self.resume_record(
                    &slot.paths.abandoned,
                    &context
                        .claim(slot.index, seal.identity, Kind::Abandoned)
                        .encoded()?,
                )?;
                pinned.verify()?;
            }
        }
        let final_seal = if let Some(seal) = scan.final_seal {
            seal
        } else {
            let (mut pin, seal, source_path) = if let Some(slot) = complete {
                let seal = slot.actual.ok_or(NativeError::Integrity)?;
                (
                    self.acquire_attempt(&slot.paths, seal, Access::MoveFile)?,
                    seal,
                    slot.paths.attempt.clone(),
                )
            } else {
                let slot = scan
                    .slots
                    .iter()
                    .find(|slot| !slot.used)
                    .ok_or(NativeError::Limit)?;
                let parent = self.mutation_parent(&slot.paths.attempt)?;
                let name = slot
                    .paths
                    .attempt
                    .parts()
                    .last()
                    .copied()
                    .ok_or(NativeError::InvalidPath)?;
                self.fs
                    .fault(FaultPoint::BeforeCreate, &slot.paths.attempt)?;
                let pin = parent.leaf().new_child(name, false, Access::NewFile)?;
                self.fs
                    .fault(FaultPoint::AfterCreate, &slot.paths.attempt)?;
                let empty = pin.seal(0)?;
                if empty.bytes != 0 {
                    return Err(NativeError::Integrity);
                }
                // Critical durable identity claim before the first payload byte.
                self.write_record(
                    &slot.paths.claim,
                    &context
                        .claim(slot.index, empty.identity, Kind::Claim)
                        .encoded()?,
                )?;
                let seal = self.fill_attempt(&slot.paths.attempt, &pin, reference, digest)?;
                parent.verify()?;
                (pin, seal, slot.paths.attempt.clone())
            };
            let source = self.mutation_parent(&source_path)?;
            let old_name = source_path
                .parts()
                .last()
                .copied()
                .ok_or(NativeError::InvalidPath)?;
            self.publish(&mut pin, &destination, stage, final_name, seal)?;
            if source
                .leaf()
                .exact(old_name)
                .map_err(|_| NativeError::Interrupted)?
            {
                return Err(NativeError::Interrupted);
            }
            drop(pin);
            let held = destination
                .leaf()
                .existing(final_name, false, Access::ReadFile)?
                .ok_or(NativeError::Interrupted)?;
            if held.seal(bytes)? != seal {
                return Err(NativeError::Interrupted);
            }
            final_pin = Some(held);
            seal
        };
        // Full final stage stays pinned, excluding write/delete sharing while removing
        // only exact positively proven partials. Claims and abandonment markers remain.
        let held = final_pin.as_ref().ok_or(NativeError::Integrity)?;
        if held.seal(bytes)? != final_seal {
            return Err(NativeError::Integrity);
        }
        for slot in &scan.slots {
            if slot.claim.is_some()
                && let Some(seal) = slot.actual
                && seal.bytes < bytes
            {
                self.remove_proven_attempt(slot, seal)?;
            }
        }
        held.verify()?;
        self.scan_stage(&context, Some(final_seal))?;
        Ok(final_seal)
    }
}
