//! Explain a bounded, already observed plan, without filesystem or installer access.
//! The caller is responsible for a verified package manifest, ownership registry,
//! and actual observations. Nothing here establishes signature trust or grants
//! write authority. In particular a positive plan is not a transaction token.
use std::collections::BTreeMap;

pub const MAX_ASSETS: usize = 128;
pub const MAX_PATH_BYTES: usize = 240;
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sha256(pub [u8; 32]);
/// Scope identifier from a trusted fixture owner, not a path or OS identity proof.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RootId(pub [u8; 16]);

pub struct AssetIntent<'a> {
    /// Canonical GGE-owned namespace, relative to a separately verified fixture root.
    pub path: &'a str,
    pub manifest_digest: Sha256,
    /// Independently observed SHA-256 of the package asset; absence fails closed.
    pub payload_digest: Option<Sha256>,
}
pub struct FileEvidence<'a> {
    pub path: &'a str,
    pub observation: Observation,
}
#[derive(Clone, Copy)]
pub enum Observation {
    /// Caller checked the entire path, including parents, and found no final file.
    VerifiedAbsent,
    /// Unique ordinary file beneath verified, non-reparse ancestors, with observed digest.
    VerifiedRegular(Sha256),
    /// Reparse point, alias, ambiguous case or more than one hard link in the chain.
    LinkOrAlias,
    NonRegular,
    Unreadable,
}
pub enum RootEvidence {
    AppPrivateFixture(RootId),
    Unverified,
}
pub struct Inventory<'a> {
    pub root: RootEvidence,
    pub files: &'a [FileEvidence<'a>],
}
pub struct PriorAsset<'a> {
    pub path: &'a str,
    pub last_installed: Sha256,
}
/// Only the trusted local registry adapter should supply AcceptedSnapshot. Constructing
/// Rust values does not authenticate receipts. Never deserialize this from a package.
pub enum ReceiptEvidence<'a> {
    AcceptedSnapshot {
        root: RootId,
        assets: &'a [PriorAsset<'a>],
    },
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    New,
    OwnedUnchanged,
    OwnedUpdate,
    OwnedModified,
    OwnedMissing,
    Foreign,
    Collision,
    Unavailable,
    PackageUnverified,
}
impl Decision {
    fn blocks(self) -> bool {
        !matches!(self, Self::New | Self::OwnedUnchanged | Self::OwnedUpdate)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    ScopeUnverified,
    ReceiptUnavailable,
    SnapshotScopeMismatch,
    EmptyPlan,
    SizeLimit,
    InvalidPath,
    NamespaceCollision,
    UnexpectedObservation,
}
/// Decisions follow caller intent order. No raw path, digest or external record in output.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    rows: Vec<Decision>,
}
impl Report {
    pub fn decisions(&self) -> &[Decision] {
        &self.rows
    }
    pub fn has_blockers(&self) -> bool {
        self.rows.iter().any(|d| d.blocks())
    }
}

fn key(path: &str) -> Result<String, Refusal> {
    if path.len() > MAX_PATH_BYTES || !path.starts_with("gge/") {
        return Err(Refusal::InvalidPath);
    }
    for (i, p) in path.split('/').enumerate() {
        if i >= 16
            || p.is_empty()
            || p.len() > 80
            || p.starts_with('.')
            || p.ends_with('.')
            || !p
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return Err(Refusal::InvalidPath);
        }
        let stem = p.split('.').next().unwrap_or("").to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "NUL" | "AUX")
            || ["COM", "LPT"].into_iter().any(|x| {
                stem.strip_prefix(x).is_some_and(|s| {
                    matches!(s, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
                })
            })
        {
            return Err(Refusal::InvalidPath);
        }
    }
    Ok(path.to_ascii_lowercase())
}

fn index<T>(rows: &[T], path: impl Fn(&T) -> &str) -> Result<BTreeMap<String, &T>, Refusal> {
    let mut m = BTreeMap::new();
    for row in rows {
        if m.insert(key(path(row))?, row).is_some() {
            return Err(Refusal::NamespaceCollision);
        }
    }
    // A file cannot also be a directory prefix (including case aliases).
    for k in m.keys() {
        for (i, _) in k.match_indices('/') {
            if m.contains_key(&k[..i]) {
                return Err(Refusal::NamespaceCollision);
            }
        }
    }
    Ok(m)
}

/// Evaluates only explicit, bounded fixture evidence. A caller must treat any Err or
/// blocking row as refusal of the entire plan, including otherwise eligible siblings.
/// Prior-only assets outside the requested paths are not evaluated for removal or
/// preservation. A blocker-free list is not an uninstall plan or full reconciliation.
/// There is intentionally no installer, writer, or conversion to executable actions.
pub fn plan(
    intents: &[AssetIntent<'_>],
    inventory: &Inventory<'_>,
    receipts: &ReceiptEvidence<'_>,
) -> Result<Report, Refusal> {
    if intents.is_empty() {
        return Err(Refusal::EmptyPlan);
    }
    let RootEvidence::AppPrivateFixture(root) = inventory.root else {
        return Err(Refusal::ScopeUnverified);
    };
    let ReceiptEvidence::AcceptedSnapshot {
        root: prior_root,
        assets,
    } = receipts
    else {
        return Err(Refusal::ReceiptUnavailable);
    };
    if root.0 == [0; 16] || root != *prior_root {
        return Err(Refusal::SnapshotScopeMismatch);
    }
    if [intents.len(), inventory.files.len(), assets.len()]
        .into_iter()
        .any(|n| n > MAX_ASSETS)
    {
        return Err(Refusal::SizeLimit);
    }
    // Case-sensitive directories exist on Windows. Do not equate distinct ancestor
    // spellings merely because both would resolve on an ordinary NTFS directory.
    let mut ancestors = BTreeMap::new();
    for path in intents
        .iter()
        .map(|r| r.path)
        .chain(inventory.files.iter().map(|r| r.path))
        .chain(assets.iter().map(|r| r.path))
    {
        key(path)?;
        for (i, _) in path.match_indices('/') {
            let ancestor = &path[..i];
            if ancestors
                .insert(ancestor.to_ascii_lowercase(), ancestor)
                .is_some_and(|p| p != ancestor)
            {
                return Err(Refusal::NamespaceCollision);
            }
        }
    }
    let desired = index(intents, |i| i.path)?;
    let observed = index(inventory.files, |i| i.path)?;
    let prior = index(assets, |i| i.path)?;
    if observed.keys().any(|k| !desired.contains_key(k)) {
        return Err(Refusal::UnexpectedObservation);
    }
    // Historical file-vs-directory conflicts still matter when a package changes layout.
    for k in desired.keys() {
        if prior.keys().any(|p| {
            k.strip_prefix(p).is_some_and(|r| r.starts_with('/'))
                || p.strip_prefix(k).is_some_and(|r| r.starts_with('/'))
        }) {
            return Err(Refusal::NamespaceCollision);
        }
    }
    let mut rows = Vec::with_capacity(intents.len());
    for i in intents {
        let k = i.path.to_ascii_lowercase();
        let file = observed.get(&k).copied();
        let receipt = prior.get(&k).copied();
        let d = if i.payload_digest != Some(i.manifest_digest) {
            Decision::PackageUnverified
        } else if file.is_some_and(|f| f.path != i.path)
            || receipt.is_some_and(|r| r.path != i.path)
        {
            Decision::Collision
        } else {
            match (file.map(|f| f.observation), receipt) {
                (None | Some(Observation::Unreadable), _) => Decision::Unavailable,
                (Some(Observation::LinkOrAlias | Observation::NonRegular), _) => {
                    Decision::Collision
                }
                (Some(Observation::VerifiedAbsent), None) => Decision::New,
                (Some(Observation::VerifiedAbsent), Some(_)) => Decision::OwnedMissing,
                (Some(Observation::VerifiedRegular(_)), None) => Decision::Foreign,
                (Some(Observation::VerifiedRegular(now)), Some(r)) if now != r.last_installed => {
                    Decision::OwnedModified
                }
                (Some(Observation::VerifiedRegular(now)), Some(_)) if now == i.manifest_digest => {
                    Decision::OwnedUnchanged
                }
                (Some(Observation::VerifiedRegular(_)), Some(_)) => Decision::OwnedUpdate,
            }
        };
        rows.push(d);
    }
    Ok(Report { rows })
}
