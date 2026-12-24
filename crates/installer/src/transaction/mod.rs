//! Native transaction engine for immutable, signed GGE payload generations.
//! Production authority is deliberately unavailable until the reviewed game build,
//! adapter and release trust roots exist. The fixture policy is test-only; the
//! identical state machine, native writes and recovery are compiled in production.
mod engine;
mod native;
mod records;

use crate::discovery::Candidate;
use crate::inspect::{self, Blocker, TransactionPolicy};
use crate::native::{NativeRoot, ProcessState, game_process_state};
use std::path::{Path, PathBuf};

/// The caller's explicit local revision expectation; it is not write authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Expected {
    Uninitialized,
    Revision { install_id: [u8; 16], revision: u16 },
}
/// Exactly one requested action. Unknown commands and arbitrary target paths are not
/// representable. Source package paths are explicitly selected, never fetched/run.
#[derive(Clone, Copy, Debug)]
pub enum Action<'a> {
    Install {
        package: &'a Path,
    },
    Update {
        package: &'a Path,
    },
    Repair {
        package: &'a Path,
    },
    Rollback,
    Uninstall,
    /// A known interrupted operation may need the same signed source again if its
    /// staged files were not completely verified. A different package is refused.
    Recover {
        package: Option<&'a Path>,
    },
}
impl<'a> Action<'a> {
    fn package(self) -> Option<&'a Path> {
        match self {
            Self::Install { package } | Self::Update { package } | Self::Repair { package } => {
                Some(package)
            }
            Self::Recover { package } => package,
            _ => None,
        }
    }
}
/// A receipt is historical metadata, not perpetual physical integrity. A current
/// status can distinguish the last trusted selection from the actual live observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveEvidence {
    VerifiedSnapshot,
    Pending,
    MissingOwned,
    Unverified,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    pub install_id: [u8; 16],
    pub revision: u16,
    pub active_generation: Option<u16>,
    pub active_version: Option<String>,
    pub previous_generation: Option<u16>,
    pub retained_generations: usize,
    pub pending_revision: Option<u16>,
    pub live_evidence: LiveEvidence,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Unchanged(Status),
    Committed(Status),
    Recovered(Status),
}
/// A local observation only, NOT permission to load the asset into a process. It is
/// obtained from the active receipt and exact native identity/hash verification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedAsset {
    pub local_path: PathBuf,
    pub bytes: u64,
    pub sha256: [u8; 32],
    pub generation: u16,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    AuthorizationRefused(Vec<Blocker>),
    PackageRefused,
    PackageRequired,
    SourceOverlapsTarget,
    RootUnavailable,
    UnsafePath,
    Locked,
    ProcessUnavailable,
    InsufficientSpace,
    Conflict,
    InvalidRecord,
    Integrity,
    MissingOwned,
    ForeignData,
    WrongAction,
    VersionConflict,
    Capacity,
    Pending,
    IncompleteJournal,
    NativeUnavailable,
    PublicationUncertain,
}

#[derive(Clone, Copy)]
enum Policy {
    Production,
    #[cfg(test)]
    Fixture,
}
impl Policy {
    fn game(self) -> TransactionPolicy {
        match self {
            Self::Production => TransactionPolicy::Production,
            #[cfg(test)]
            Self::Fixture => TransactionPolicy::Fixture,
        }
    }
    fn record(self) -> records::RecordPolicy {
        match self {
            Self::Production => records::RecordPolicy::Production,
            #[cfg(test)]
            Self::Fixture => records::RecordPolicy::Fixture,
        }
    }
}
fn authorize(candidate: &Candidate, policy: Policy) -> Result<(NativeRoot, [u16; 4]), Error> {
    inspect::transaction_game(candidate, policy.game())
        .map(|(root, build)| (root, build.0))
        .map_err(Error::AuthorizationRefused)
}
fn process_clear() -> Result<(), Error> {
    if game_process_state() == ProcessState::ClearSnapshot {
        Ok(())
    } else {
        Err(Error::ProcessUnavailable)
    }
}
fn overlaps(a: &Path, b: &Path) -> bool {
    let fold = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let a = fold(a);
    let b = fold(b);
    a == b
        || a.strip_prefix(&b).is_some_and(|p| p.starts_with('\\'))
        || b.strip_prefix(&a).is_some_and(|p| p.starts_with('\\'))
}

/// Production entry to the same engine used by real native fixture transactions.
/// Currently refuses before any write: production build/adapter/release trust are
/// absent. A positive read-only discovery report alone never creates write authority.
pub fn execute(
    candidate: &Candidate,
    expected: Expected,
    action: Action<'_>,
) -> Result<Outcome, Error> {
    engine::run(
        candidate,
        expected,
        action,
        Policy::Production,
        &mut engine::Hooks::default(),
    )
}
/// Read current trusted local receipt and pending status, never create a registry.
pub fn status(candidate: &Candidate) -> Result<Option<Status>, Error> {
    engine::status(candidate, Policy::Production)
}
/// Resolve only a declared logical `gge/**` path from the exactly expected active
/// receipt. It cannot grant game/runtime authorization or perform a file write.
pub fn resolve_active(
    candidate: &Candidate,
    expected: Expected,
    logical_path: &str,
) -> Result<ResolvedAsset, Error> {
    engine::resolve(candidate, expected, logical_path, Policy::Production)
}

#[cfg(test)]
mod tests;
