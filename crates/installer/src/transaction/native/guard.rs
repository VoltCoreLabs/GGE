//! Finite live-generation snapshot held through final receipt append/readback. Retained
//! file handles deny write/delete sharing; directory namespace pins deny DELETE sharing
//! but permit write sharing for native destination-parent opens. Directory child/attribute/
//! stream changes remain possible; exact post-publication re-observation is mandatory.
//! Never traverse user profile/cache siblings of the reserved generations subtree.
use super::*;

pub(in crate::transaction) struct LiveInventoryGuard<'a> {
    fs: &'a NativeFs,
    snapshot: Option<Inventory>,
    pins: Vec<Pin>,
}
fn names(entries: &[win::Entry]) -> BTreeMap<String, (bool, Option<String>)> {
    entries
        .iter()
        .map(|e| (e.name.clone(), (e.directory, e.short.clone())))
        .collect()
}
fn pin_tree(
    pin: Pin,
    path: &TxPath,
    snapshot: &mut Inventory,
    pins: &mut Vec<Pin>,
    seen: &mut BTreeSet<DiskId>,
    total: &mut u64,
) -> Result<()> {
    if pins.len() + snapshot.dirs.len() + snapshot.files.len() >= MAX_TREE_ENTRIES * 2
        || !seen.insert(pin.id())
    {
        return Err(NativeError::Limit);
    }
    snapshot.dirs.insert(path.0.clone(), pin.id());
    let entries = pin.entries()?;
    let before = names(&entries);
    if before.len() != entries.len() {
        return Err(NativeError::LinkOrAlias);
    }
    for entry in entries {
        if snapshot.dirs.len() + snapshot.files.len() >= MAX_TREE_ENTRIES {
            return Err(NativeError::Limit);
        }
        let child = path.child(&entry.name)?;
        if entry.directory {
            if !child.can_dir() {
                return Err(NativeError::NonRegular);
            }
            let child_pin = pin
                .existing(&entry.name, true, Access::Directory)?
                .ok_or(NativeError::Integrity)?;
            pin_tree(child_pin, &child, snapshot, pins, seen, total)?;
        } else {
            if !child.can_file() {
                return Err(NativeError::NonRegular);
            }
            let child_pin = pin
                .existing(&entry.name, false, Access::ReadFile)?
                .ok_or(NativeError::Integrity)?;
            let seal = child_pin.seal(MAX_ASSET_BYTES)?;
            if !seen.insert(seal.identity) {
                return Err(NativeError::LinkOrAlias);
            }
            *total = total
                .checked_add(seal.bytes)
                .filter(|v| *v <= MAX_TREE_BYTES)
                .ok_or(NativeError::Limit)?;
            snapshot.files.insert(child.0, seal);
            pins.push(child_pin);
        }
    }
    let after = pin.entries()?;
    if names(&after) != before || after.len() != before.len() {
        return Err(NativeError::Conflict);
    }
    pins.push(pin);
    Ok(())
}
/// Observe the managed subtree only, retaining the gge parent identity, not listing or
/// hashing profile/cache sibling contents. The exact-name check detects alias/collision
/// of the generations entry but does not touch any sibling file or subtree.
pub(super) fn observe_managed(fs: &NativeFs) -> Result<Option<Inventory>> {
    let gge = TxPath::live("gge")?;
    let Some(parent) = fs.find(&gge, true, Access::Directory)? else {
        return Ok(None);
    };
    let generations = TxPath::live("gge/generations")?;
    let mut snapshot = fs.inventory(&generations)?.unwrap_or_default();
    if snapshot.dirs.insert(gge.0, parent.id()).is_some() {
        return Err(NativeError::Integrity);
    }
    parent.verify()?;
    Ok(Some(snapshot))
}
impl<'a> LiveInventoryGuard<'a> {
    pub(super) fn open(fs: &'a NativeFs) -> Result<Self> {
        fs.root.verify()?;
        let gge = TxPath::live("gge")?;
        let mut pins = Vec::new();
        let snapshot = if let Some(parent) = fs.find(&gge, true, Access::Directory)? {
            let mut out = Inventory::default();
            out.dirs.insert(gge.0, parent.id());
            let mut seen = BTreeSet::from([parent.id()]);
            if let Some(generations) = parent.existing("generations", true, Access::Directory)? {
                pin_tree(
                    generations,
                    &TxPath::live("gge/generations")?,
                    &mut out,
                    &mut pins,
                    &mut seen,
                    &mut 0,
                )?;
            }
            pins.push(parent);
            Some(out)
        } else {
            None
        };
        let guard = Self { fs, snapshot, pins };
        guard.verify()?;
        Ok(guard)
    }
    pub fn inventory(&self) -> Option<&Inventory> {
        self.snapshot.as_ref()
    }
    pub fn verify(&self) -> Result<()> {
        self.fs.root.verify()?;
        for pin in &self.pins {
            pin.verify()?;
        }
        if observe_managed(self.fs)? != self.snapshot {
            return Err(NativeError::Conflict);
        }
        for pin in &self.pins {
            pin.verify()?;
        }
        self.fs.root.verify()?;
        Ok(())
    }
}
