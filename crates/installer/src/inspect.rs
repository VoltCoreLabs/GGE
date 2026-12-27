//! The actual Windows P03.1 selected-folder entry point. Every report is local and
//! read-only; absence of a reviewed commercial build, package trust or ownership never
//! becomes a transaction token. No installer/file writers, launchers or game injection.
use crate::discovery::{Candidate, CandidateSource};
use crate::native::{NativeError, NativeRoot, PeMetadata, ProcessState, game_process_state};
use crate::package::{self, PackageError, VerifiedPackage};
use crate::preflight::{self, Observation};
#[cfg(test)]
use crate::preflight::{
    AssetIntent, FileEvidence, Inventory, ReceiptEvidence, RootEvidence, Sha256,
};
use gge_core::compatibility::GameBuild;
use std::path::Path;

// Conservative engineering preflight reserve, not measured game storage needs or
// a promise of future transaction/backup sizing. The actual free bytes are observed.
const MIN_FREE_RESERVE: u64 = 64 * 1024 * 1024;
const LEGACY_EXE: &str = "GTA5.exe";
const ENHANCED_EXE: &str = "GTA5_Enhanced.exe";
// Fixed known file-presence checks, not a complete commercial build file allowlist.
const EXPECTED: &[&str] = &["update/update.rpf", "x64a.rpf"];
// Closed typed marker catalog shared by the existing preflight/transaction
// admission and the read-only user-facing conflict projection.
mod conflicts;
use conflicts::MARKERS;
pub use conflicts::{
    ConflictCategory, ConflictCounts, ConflictGroup, ConflictRow, ConflictState, GraphicsConflicts,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservedState {
    Present,
    Missing,
    Locked,
    LinkOrAlias,
    NonRegular,
    Invalid,
    Unavailable,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditionHint {
    Unidentified,
    EnhancedSourceOrFile,
    LegacyExecutableShape,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileCheck {
    pub fixed_name: &'static str,
    pub state: ObservedState,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackageStatus {
    NotSelected,
    Unavailable,
    Refused(PackageError),
    Verified,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Blocker {
    RootUnavailable,
    EnhancedUnsupported,
    EditionUnverified,
    BuildUnverified,
    StorefrontUnverified,
    NoReviewedAdapter,
    ExpectedFileMissing,
    InvalidFile,
    InvalidExecutable,
    UnsafePath,
    Locked,
    SourceUnreadable,
    ForeignGraphicsMarker,
    RunningGame,
    ProcessStateUnknown,
    FreeSpaceUnknown,
    InsufficientSpace,
    PackageUnavailable,
    PackageUnverified,
    PackageOverlapsGame,
    TargetCollision,
    TargetUnavailable,
    OwnershipUnavailable,
}
/// Only static names and bounded typed observations. No paths, registry strings,
/// process IDs/names, resource strings or imported metadata in this report.
#[derive(Debug)]
pub struct Inspection {
    pub source_hints: Vec<CandidateSource>,
    pub edition_hint: EditionHint,
    pub build: Option<GameBuild>,
    pub files: Vec<FileCheck>,
    pub mod_markers: Vec<FileCheck>,
    pub free_bytes: Option<u64>,
    pub process: ProcessState,
    pub package: PackageStatus,
    pub namespace_state: ObservedState,
    pub target_states: Vec<ObservedState>,
    pub blockers: Vec<Blocker>,
    // The only positive row plan is constructed in the cfg(test) fixture policy. The
    // public production entry always refuses absent a real, reviewed ownership policy.
    plan: Option<preflight::Report>,
}
impl Inspection {
    fn new(source_hints: &[CandidateSource]) -> Self {
        Self {
            source_hints: source_hints.to_vec(),
            edition_hint: EditionHint::Unidentified,
            build: None,
            files: Vec::new(),
            mod_markers: Vec::new(),
            free_bytes: None,
            process: ProcessState::Unknown,
            package: PackageStatus::NotSelected,
            namespace_state: ObservedState::Unavailable,
            target_states: Vec::new(),
            blockers: Vec::new(),
            plan: None,
        }
    }
    fn block(&mut self, why: Blocker) {
        if !self.blockers.contains(&why) {
            self.blockers.push(why);
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture_plan(&self) -> Option<&preflight::Report> {
        self.plan.as_ref()
    }
    pub fn refused(&self) -> bool {
        !self.blockers.is_empty() || self.plan.is_none()
    }
    /// Reuse the exact already observed fixed-name and namespace evidence.
    /// The projection is never transaction authority and performs no I/O.
    pub fn graphics_conflicts(&self) -> GraphicsConflicts {
        GraphicsConflicts::project(self)
    }
}
fn state(error: NativeError) -> ObservedState {
    match error {
        NativeError::Locked => ObservedState::Locked,
        NativeError::LinkOrAlias | NativeError::NotLocal | NativeError::InvalidPath => {
            ObservedState::LinkOrAlias
        }
        NativeError::NonRegular => ObservedState::NonRegular,
        NativeError::MalformedPe => ObservedState::Invalid,
        _ => ObservedState::Unavailable,
    }
}
fn check_file(root: &NativeRoot, name: &str) -> ObservedState {
    match root.open_file(name) {
        Ok(Some(file)) => {
            if !file.is_empty() {
                ObservedState::Present
            } else {
                ObservedState::Invalid
            }
        }
        Ok(None) => ObservedState::Missing,
        Err(e) => state(e),
    }
}
fn check_dir(root: &NativeRoot, name: &str) -> ObservedState {
    match root.open_subdir(name) {
        Ok(Some(_)) => ObservedState::Present,
        Ok(None) => ObservedState::Missing,
        Err(e) => state(e),
    }
}
fn check_pe(root: &NativeRoot, name: &str) -> (ObservedState, Option<PeMetadata>) {
    match root.pe_relative(name) {
        Ok(Some(pe)) => (ObservedState::Present, Some(pe)),
        Ok(None) => (ObservedState::Missing, None),
        Err(e) => (state(e), None),
    }
}
fn state_block(report: &mut Inspection, value: ObservedState, missing: Blocker) {
    match value {
        ObservedState::Present => {}
        ObservedState::Missing => report.block(missing),
        ObservedState::Locked => report.block(Blocker::Locked),
        ObservedState::LinkOrAlias | ObservedState::NonRegular => report.block(Blocker::UnsafePath),
        ObservedState::Invalid => report.block(Blocker::InvalidFile),
        ObservedState::Unavailable => report.block(Blocker::SourceUnreadable),
    }
}
fn observe_game(
    root: &NativeRoot,
    candidate: &Candidate,
    report: &mut Inspection,
) -> Option<PeMetadata> {
    let (legacy_state, legacy) = check_pe(root, LEGACY_EXE);
    let (enhanced_state, enhanced) = check_pe(root, ENHANCED_EXE);
    report.files.push(FileCheck {
        fixed_name: LEGACY_EXE,
        state: legacy_state,
    });
    report.files.push(FileCheck {
        fixed_name: ENHANCED_EXE,
        state: enhanced_state,
    });
    // The additional executable (including malformed/link/locked evidence) never
    // disappears from the report. An Enhanced name or official app ID is a reason
    // to refuse, not definitive executable edition/entitlement proof.
    if enhanced.is_some()
        || candidate
            .sources()
            .contains(&CandidateSource::SteamEnhancedAppIdHint)
        || candidate
            .sources()
            .contains(&CandidateSource::EpicEnhancedExecutableNameHint)
        || enhanced_state != ObservedState::Missing
    {
        report.edition_hint = EditionHint::EnhancedSourceOrFile;
        report.block(Blocker::EnhancedUnsupported);
        if !matches!(
            enhanced_state,
            ObservedState::Missing | ObservedState::Present
        ) {
            state_block(report, enhanced_state, Blocker::EnhancedUnsupported);
        }
    } else if legacy.is_some() {
        report.edition_hint = EditionHint::LegacyExecutableShape;
    }
    state_block(report, legacy_state, Blocker::ExpectedFileMissing);
    if legacy_state == ObservedState::Invalid {
        report.block(Blocker::InvalidExecutable);
    }
    report.build = legacy
        .as_ref()
        .map(|p| p.build)
        .or_else(|| enhanced.as_ref().map(|p| p.build));
    for &file in EXPECTED {
        let observed = check_file(root, file);
        report.files.push(FileCheck {
            fixed_name: file,
            state: observed,
        });
        state_block(report, observed, Blocker::ExpectedFileMissing);
    }
    for marker in MARKERS {
        let name = marker.name;
        let observed = if marker.directory {
            check_dir(root, name)
        } else {
            check_file(root, name)
        };
        report.mod_markers.push(FileCheck {
            fixed_name: name,
            state: observed,
        });
        // Any previously blocked nonmissing state remains a blocker, even
        // when the user-facing summary cannot classify it as a valid marker.
        if observed != ObservedState::Missing {
            report.block(Blocker::ForeignGraphicsMarker);
            state_block(report, observed, Blocker::ForeignGraphicsMarker);
        }
    }
    // Existing gge namespace has no ownership proof in this card, even when empty.
    // A foreign sibling under gge/ must not be hidden by an otherwise absent target.
    report.namespace_state = check_dir(root, "gge");
    if report.namespace_state != ObservedState::Missing {
        report.block(Blocker::TargetCollision);
        state_block(report, report.namespace_state, Blocker::TargetUnavailable);
    }
    report.free_bytes = root.free_space().ok();
    if report.free_bytes.is_none() {
        report.block(Blocker::FreeSpaceUnknown);
    }
    report.process = game_process_state();
    match report.process {
        ProcessState::ClearSnapshot => {}
        ProcessState::Running => report.block(Blocker::RunningGame),
        ProcessState::Unknown => report.block(Blocker::ProcessStateUnknown),
    }
    legacy
}
fn overlap(a: &Path, b: &Path) -> bool {
    // NativeRoot already proved local, exact pinned lexical components; folding here
    // is only a conservative overlap REFUSAL (never authorizes a path).
    fn key(p: &Path) -> String {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    }
    let a = key(a);
    let b = key(b);
    a == b
        || a.strip_prefix(&b).is_some_and(|s| s.starts_with('\\'))
        || b.strip_prefix(&a).is_some_and(|s| s.starts_with('\\'))
}
fn verify_selected_package(
    root: &NativeRoot,
    path: Option<&Path>,
    report: &mut Inspection,
    verify: impl FnOnce(&NativeRoot) -> Result<VerifiedPackage, PackageError>,
) -> Option<VerifiedPackage> {
    let Some(path) = path else {
        report.block(Blocker::PackageUnavailable);
        return None;
    };
    let package_root = match NativeRoot::open(path) {
        Ok(r) => r,
        Err(e) => {
            report.package = PackageStatus::Unavailable;
            report.block(Blocker::PackageUnavailable);
            state_block(report, state(e), Blocker::PackageUnavailable);
            return None;
        }
    };
    if package_root.identity() == root.identity() || overlap(root.path(), package_root.path()) {
        report.package = PackageStatus::Unavailable;
        report.block(Blocker::PackageOverlapsGame);
        return None;
    }
    match verify(&package_root) {
        Ok(package) => {
            report.package = PackageStatus::Verified;
            Some(package)
        }
        Err(e) => {
            report.package = PackageStatus::Refused(e);
            report.block(Blocker::PackageUnverified);
            None
        }
    }
}
fn observe_targets(
    root: &NativeRoot,
    package: &VerifiedPackage,
    report: &mut Inspection,
) -> Vec<Observation> {
    let mut observations = Vec::new();
    for asset in package.assets() {
        let (seen, state) = match root.hash_relative(asset.path(), 128 * 1024 * 1024) {
            Ok(None) => (Observation::VerifiedAbsent, ObservedState::Missing),
            Ok(Some(f)) => (
                Observation::VerifiedRegular(f.digest),
                ObservedState::Present,
            ),
            Err(e) => {
                let st = state(e);
                let observation = match st {
                    ObservedState::LinkOrAlias => Observation::LinkOrAlias,
                    ObservedState::NonRegular => Observation::NonRegular,
                    _ => Observation::Unreadable,
                };
                (observation, st)
            }
        };
        report.target_states.push(state);
        match state {
            ObservedState::Missing => {}
            ObservedState::Present => report.block(Blocker::TargetCollision),
            _ => {
                report.block(Blocker::TargetUnavailable);
                state_block(report, state, Blocker::TargetUnavailable);
            }
        }
        observations.push(seen);
    }
    observations
}
fn check_space(report: &mut Inspection, package: Option<&VerifiedPackage>, reserve: u64) {
    if let Some(free) = report.free_bytes {
        let required = package
            .map_or(0, VerifiedPackage::total_bytes)
            .saturating_add(reserve);
        if free < required {
            report.block(Blocker::InsufficientSpace);
        }
    }
}

// The policy is private and closed at compile time. No production caller can select,
// construct, deserialize or activate the fixture policy or its signing key.
#[derive(Clone, Copy)]
enum InspectPolicy {
    Production,
    #[cfg(test)]
    Fixture {
        reserve: u64,
    },
}
impl InspectPolicy {
    fn identity(self, report: &mut Inspection, candidate: &Candidate, pe: Option<&PeMetadata>) {
        match self {
            Self::Production => {
                let _ = (candidate, pe);
                // Observed file metadata and source hints cannot establish a reviewed
                // commercial identity, entitlement, approved adapter or ownership.
                report.block(Blocker::EditionUnverified);
                report.block(Blocker::BuildUnverified);
                report.block(Blocker::StorefrontUnverified);
                report.block(Blocker::NoReviewedAdapter);
                report.block(Blocker::OwnershipUnavailable);
            }
            #[cfg(test)]
            Self::Fixture { .. } => {
                if report.edition_hint != EditionHint::LegacyExecutableShape
                    || !pe.is_some_and(|p| {
                        p.original_filename.as_deref() == Some(LEGACY_EXE)
                            && p.product_name.as_deref() == Some("GGE P03.1 Fixture")
                    })
                {
                    report.block(Blocker::EditionUnverified);
                }
                if report.build != Some(GameBuild([1, 2, 3, 4])) {
                    report.block(Blocker::BuildUnverified);
                }
                if !matches!(
                    candidate.sources(),
                    [CandidateSource::FixtureSteam
                        | CandidateSource::FixtureEpic
                        | CandidateSource::FixtureRockstar]
                ) {
                    report.block(Blocker::StorefrontUnverified);
                }
            }
        }
    }
    fn verify(self, root: &NativeRoot) -> Result<VerifiedPackage, PackageError> {
        match self {
            Self::Production => package::verify_release(root),
            #[cfg(test)]
            Self::Fixture { .. } => package::fixture::verify_release(root),
        }
    }
    fn reserve(self) -> u64 {
        match self {
            Self::Production => MIN_FREE_RESERVE,
            #[cfg(test)]
            Self::Fixture { reserve } => reserve,
        }
    }
}
fn inspect_with(
    candidate: &Candidate,
    package_root: Option<&Path>,
    policy: InspectPolicy,
) -> Inspection {
    let mut report = Inspection::new(candidate.sources());
    let root = match candidate.reopen() {
        Ok(root) => root,
        Err(_) => {
            report.block(Blocker::RootUnavailable);
            return report;
        }
    };
    let pe = observe_game(&root, candidate, &mut report);
    policy.identity(&mut report, candidate, pe.as_ref());
    let package = verify_selected_package(&root, package_root, &mut report, |r| policy.verify(r));
    let observations = package
        .as_ref()
        .map(|p| observe_targets(&root, p, &mut report));
    check_space(&mut report, package.as_ref(), policy.reserve());
    #[cfg(test)]
    if matches!(policy, InspectPolicy::Fixture { .. }) && report.blockers.is_empty() {
        let package = package.unwrap();
        let observations = observations.unwrap();
        // Exact actual observations, new empty temp namespace only. A missing prior
        // receipt never becomes an empty receipt for an existing or production root.
        assert_eq!(report.namespace_state, ObservedState::Missing);
        let scope = root.identity().scope_id();
        let intents: Vec<_> = package
            .assets()
            .iter()
            .map(|a| AssetIntent {
                path: a.path(),
                manifest_digest: Sha256(a.digest()),
                payload_digest: Some(Sha256(a.digest())),
            })
            .collect();
        let files: Vec<_> = intents
            .iter()
            .zip(observations)
            .map(|(a, observation)| FileEvidence {
                path: a.path,
                observation,
            })
            .collect();
        let plan = preflight::plan(
            &intents,
            &Inventory {
                root: RootEvidence::AppPrivateFixture(scope),
                files: &files,
            },
            &ReceiptEvidence::AcceptedSnapshot {
                root: scope,
                assets: &[],
            },
        )
        .unwrap();
        assert!(!plan.has_blockers());
        report.plan = Some(plan);
    }
    #[cfg(not(test))]
    let _ = observations;
    report
}

/// The selected production entry. No compatible game build or trusted production
/// package key is currently configured. Actual observations are still useful while
/// typed refusals independently explain why installation cannot proceed.
pub fn preflight_selected(candidate: &Candidate, package_root: Option<&Path>) -> Inspection {
    inspect_with(candidate, package_root, InspectPolicy::Production)
}

// The transaction entry reuses the same actual game observations as P03.1. The
// existing namespace may be provisionally present, but ownership is still proved
// independently by the transactional state engine before any writer is acquired.
#[derive(Clone, Copy)]
pub(crate) enum TransactionPolicy {
    Production,
    #[cfg(test)]
    Fixture,
}

pub(crate) fn transaction_game(
    candidate: &Candidate,
    policy: TransactionPolicy,
) -> Result<(NativeRoot, GameBuild), Vec<Blocker>> {
    let mut report = Inspection::new(candidate.sources());
    let root = candidate
        .reopen()
        .map_err(|_| vec![Blocker::RootUnavailable])?;
    let pe = observe_game(&root, candidate, &mut report);
    if report.namespace_state == ObservedState::Present {
        report.blockers.retain(|b| *b != Blocker::TargetCollision);
    }
    match policy {
        TransactionPolicy::Production => {
            InspectPolicy::Production.identity(&mut report, candidate, pe.as_ref())
        }
        #[cfg(test)]
        TransactionPolicy::Fixture => {
            // Manual selection is a valid test entry only for the exact synthetic
            // PE fixture. This authority never exists in a production build.
            if report.edition_hint != EditionHint::LegacyExecutableShape
                || !pe.as_ref().is_some_and(|p| {
                    p.original_filename.as_deref() == Some(LEGACY_EXE)
                        && p.product_name.as_deref() == Some("GGE P03.1 Fixture")
                })
            {
                report.block(Blocker::EditionUnverified);
            }
            if report.build != Some(GameBuild([1, 2, 3, 4])) {
                report.block(Blocker::BuildUnverified);
            }
        }
    }
    if report.blockers.is_empty()
        && let Some(build) = report.build
    {
        return Ok((root, build));
    }
    Err(report.blockers)
}

#[cfg(test)]
pub(crate) mod tests;
