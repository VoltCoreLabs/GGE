//! A bounded observation is evidence about specific names, not an integrity
//! guarantee, adapter allowlist, or permission to write.
use serde::Serialize;

pub(crate) const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_ROWS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    ExpectedOriginal,
    EnhancedName,
    ForeignMarker,
    GgeNamespace,
}
impl Role {
    pub(crate) fn is_marker(self) -> bool {
        matches!(self, Self::ForeignMarker | Self::GgeNamespace)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditionShape {
    LegacyExecutableShape,
    EnhancedRefused,
    Unidentified,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Process {
    ClearNameSnapshot,
    Running,
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Hint {
    Present,
    Missing,
    Locked,
    LinkOrAlias,
    NonRegular,
    Invalid,
    Unavailable,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    ProcessNotClear,
    LegacyShapeUnverified,
    Locked,
    LinkOrAlias,
    NonRegular,
    Invalid,
    Unavailable,
    NamedStreamOrUnverified,
    ChangedDuringObservation,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Limit {
    PerFile,
    Aggregate,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Data {
    Absent,
    Hashed { bytes: u64, sha256: String },
    Limit { bytes: u64, reason: Limit },
    DirectoryPresenceOnly,
    Unknown { reason: Reason },
}
impl Data {
    fn present(&self) -> bool {
        matches!(
            self,
            Self::Hashed { .. } | Self::Limit { .. } | Self::DirectoryPresenceOnly
        )
    }
    fn complete_for(&self, role: Role) -> bool {
        match self {
            Self::Hashed { .. } => role != Role::EnhancedName && role != Role::GgeNamespace,
            Self::Absent => role != Role::ExpectedOriginal,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Row {
    pub(crate) name: &'static str,
    pub(crate) role: Role,
    pub(crate) observed: Hint,
    pub(crate) data: Data,
}

/// Native identities never enter a public Serializable object.
pub(crate) struct Record<I> {
    pub(crate) row: Row,
    pub(crate) identity: Option<I>,
}

pub(crate) struct Snapshot<I> {
    pub(crate) root: I,
    pub(crate) shape: EditionShape,
    pub(crate) build: Option<[u16; 4]>,
    pub(crate) process: Process,
    pub(crate) shape_and_pins_stable: bool,
    pub(crate) records: Vec<Record<I>>,
    /// Account attempted bytes even if an admitted hash fails part way through.
    pub(crate) charged_bytes: u64,
}
impl<I> Snapshot<I> {
    pub(crate) fn complete(&self) -> bool {
        self.shape_and_pins_stable
            && self.shape == EditionShape::LegacyExecutableShape
            && self.build.is_some()
            && self.process == Process::ClearNameSnapshot
            && self.records.len() == MAX_ROWS
            && self.records.iter().all(|r| {
                r.row.data.complete_for(r.row.role)
                    && match r.row.data {
                        Data::Hashed { .. } => r.identity.is_some(),
                        Data::Absent => r.identity.is_none(),
                        _ => false,
                    }
            })
    }

    pub(crate) fn report(&self, phase: &'static str) -> Report<'_> {
        Report {
            schema_version: 1,
            scope: "selected_legacy_shape_limited_read_only",
            phase,
            source: "manual_selected_root_storefront_unverified",
            edition: self.shape,
            build: self.build,
            process: self.process,
            shape_and_pins_stable: self.shape_and_pins_stable,
            complete_limited_snapshot: self.complete(),
            max_file_bytes: MAX_FILE_BYTES,
            max_total_bytes: MAX_TOTAL_BYTES,
            charged_bytes: self.charged_bytes,
            foreign_markers_observed: self
                .records
                .iter()
                .any(|r| r.row.role.is_marker() && r.row.observed == Hint::Present),
            foreign_markers_unknown: self.records.len() != MAX_ROWS
                || self.records.iter().any(|r| {
                    r.row.role.is_marker()
                        && !(matches!(r.row.data, Data::Absent | Data::Hashed { .. }))
                }),
            rows: self.records.iter().map(|r| &r.row).collect(),
            vanilla_confirmed: false,
            compatibility_confirmed: false,
            game_install_authorized: false,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Report<'a> {
    schema_version: u32,
    scope: &'static str,
    phase: &'static str,
    source: &'static str,
    edition: EditionShape,
    build: Option<[u16; 4]>,
    process: Process,
    shape_and_pins_stable: bool,
    pub(crate) complete_limited_snapshot: bool,
    max_file_bytes: u64,
    max_total_bytes: u64,
    charged_bytes: u64,
    foreign_markers_observed: bool,
    foreign_markers_unknown: bool,
    rows: Vec<&'a Row>,
    vanilla_confirmed: bool,
    compatibility_confirmed: bool,
    game_install_authorized: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Difference {
    SameAbsence,
    SameFileIdentityAndBytes,
    NewPresent,
    BecameAbsent,
    ChangedBytes,
    ReplacedSameBytes,
    ReplacedDifferentBytes,
    ReplacedContentsUnknown,
    ChangedLengthContentsUnknown,
    ContentsUnknown,
    ObservationUnavailable,
}
impl Difference {
    fn changed(self) -> bool {
        matches!(
            self,
            Self::NewPresent
                | Self::BecameAbsent
                | Self::ChangedBytes
                | Self::ReplacedSameBytes
                | Self::ReplacedDifferentBytes
                | Self::ReplacedContentsUnknown
                | Self::ChangedLengthContentsUnknown
        )
    }
    fn same(self) -> bool {
        matches!(self, Self::SameAbsence | Self::SameFileIdentityAndBytes)
    }
}

pub(crate) fn difference<I: Eq>(before: &Record<I>, after: &Record<I>) -> Difference {
    use Data::*;
    use Difference::*;
    let a = &before.row.data;
    let b = &after.row.data;
    if matches!(a, Unknown { .. }) || matches!(b, Unknown { .. }) {
        return ObservationUnavailable;
    }
    match (a, b) {
        (Absent, Absent) => SameAbsence,
        (Absent, d) if d.present() => NewPresent,
        (d, Absent) if d.present() => BecameAbsent,
        _ if before.identity.is_none() || after.identity.is_none() => ObservationUnavailable,
        (
            Hashed {
                bytes: a,
                sha256: x,
            },
            Hashed {
                bytes: b,
                sha256: y,
            },
        ) => {
            let bytes_equal = a == b && x == y;
            match (before.identity == after.identity, bytes_equal) {
                (true, true) => SameFileIdentityAndBytes,
                (true, false) => ChangedBytes,
                (false, true) => ReplacedSameBytes,
                (false, false) => ReplacedDifferentBytes,
            }
        }
        _ if before.identity != after.identity => ReplacedContentsUnknown,
        (
            Limit { bytes: a, .. } | Hashed { bytes: a, .. },
            Limit { bytes: b, .. } | Hashed { bytes: b, .. },
        ) if a != b => ChangedLengthContentsUnknown,
        _ => ContentsUnknown,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    SameLimitedSet,
    ChangesDetected,
    Incomplete,
    ScopeChanged,
}
#[derive(Serialize)]
pub(crate) struct ComparedRow {
    name: &'static str,
    difference: Difference,
}
#[derive(Serialize)]
pub(crate) struct Comparison<'a> {
    schema_version: u32,
    scope: &'static str,
    same_pinned_root: bool,
    same_catalogue_shape_build_source: bool,
    before_complete: bool,
    after: Report<'a>,
    pub(crate) outcome: Outcome,
    differences: Vec<ComparedRow>,
    vanilla_confirmed: bool,
    compatibility_confirmed: bool,
    game_install_authorized: bool,
}

pub(crate) fn compare<'a, I: Eq>(before: &Snapshot<I>, after: &'a Snapshot<I>) -> Comparison<'a> {
    let same_root = before.root == after.root;
    // Source is deliberately fixed to manual selection on the exact retained root.
    let full_catalogues = before.records.len() == MAX_ROWS && after.records.len() == MAX_ROWS;
    let same_names = full_catalogues
        && before
            .records
            .iter()
            .zip(&after.records)
            .all(|(a, b)| a.row.name == b.row.name && a.row.role == b.row.role);
    let same_shape_build = before.shape == after.shape && before.build == after.build;
    let same_scope = same_shape_build && same_names;
    let scope_changed = !same_root || !same_shape_build || (full_catalogues && !same_names);
    let differences: Vec<_> = if same_root && same_scope {
        before
            .records
            .iter()
            .zip(&after.records)
            .map(|(a, b)| ComparedRow {
                name: a.row.name,
                difference: difference(a, b),
            })
            .collect()
    } else {
        Vec::new()
    };
    let outcome = if scope_changed {
        Outcome::ScopeChanged
    } else if !same_scope {
        Outcome::Incomplete
    } else if differences.iter().any(|r| r.difference.changed()) {
        Outcome::ChangesDetected
    } else if before.complete()
        && after.complete()
        && differences.iter().all(|r| r.difference.same())
    {
        Outcome::SameLimitedSet
    } else {
        Outcome::Incomplete
    };
    Comparison {
        schema_version: 1,
        scope: "same_process_selected_root_limited_comparison",
        same_pinned_root: same_root,
        same_catalogue_shape_build_source: same_scope,
        before_complete: before.complete(),
        after: after.report("after"),
        outcome,
        differences,
        vanilla_confirmed: false,
        compatibility_confirmed: false,
        game_install_authorized: false,
    }
}
