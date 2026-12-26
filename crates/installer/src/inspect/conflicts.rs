//! Read-only projection of the exact fixed P03.1 marker observations already
//! made by the selected-root preflight (also used by transaction admission).
//! Names are naming hints only, never identity, loaded-module or compatibility
//! evidence. No extra scan, root reference, arbitrary path or authority token.
use super::{
    ENHANCED_EXE, EXPECTED, EditionHint, FileCheck, Inspection, LEGACY_EXE, ObservedState,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictCategory {
    GraphicsProxy,
    ReShadeNameHint,
    EnbNameHint,
    OtherLoaderNameHint,
}
impl ConflictCategory {
    pub const ALL: [Self; 4] = [
        Self::GraphicsProxy,
        Self::ReShadeNameHint,
        Self::EnbNameHint,
        Self::OtherLoaderNameHint,
    ];
    pub const fn id(self) -> &'static str {
        match self {
            Self::GraphicsProxy => "graphics-proxy",
            Self::ReShadeNameHint => "reshade-hints",
            Self::EnbNameHint => "enb-hints",
            Self::OtherLoaderNameHint => "other-loader-hints",
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Marker {
    pub(super) name: &'static str,
    category: ConflictCategory,
    pub(super) directory: bool,
}
const fn marker(name: &'static str, category: ConflictCategory, directory: bool) -> Marker {
    Marker {
        name,
        category,
        directory,
    }
}
// Exactly the existing 9 file + 2 directory names, in their original order.
// A d3d11/dxgi/d3d9 proxy name is not evidence of ENB or ReShade specifically.
pub(super) const MARKERS: [Marker; 11] = [
    marker("d3d11.dll", ConflictCategory::GraphicsProxy, false),
    marker("dxgi.dll", ConflictCategory::GraphicsProxy, false),
    marker("dinput8.dll", ConflictCategory::OtherLoaderNameHint, false),
    marker("d3d9.dll", ConflictCategory::GraphicsProxy, false),
    marker("ReShade.ini", ConflictCategory::ReShadeNameHint, false),
    marker(
        "ReShadePreset.ini",
        ConflictCategory::ReShadeNameHint,
        false,
    ),
    marker("enblocal.ini", ConflictCategory::EnbNameHint, false),
    marker("enbseries.ini", ConflictCategory::EnbNameHint, false),
    marker(
        "ScriptHookV.dll",
        ConflictCategory::OtherLoaderNameHint,
        false,
    ),
    marker("reshade-shaders", ConflictCategory::ReShadeNameHint, true),
    marker("enbseries", ConflictCategory::EnbNameHint, true),
];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictState {
    /// A complete, Legacy-shaped selected root had all fixed names and the
    /// `gge` namespace definitely absent at observation. Not a clean mod list.
    NoKnownMarkersObserved,
    /// At least one exact ordinary named marker was observed. No inferred
    /// vendor, active loader, or advice to overwrite/remove a foreign file.
    MarkersObserved,
    /// Unsafe/incomplete/unknown scope, or unproven `gge` namespace. Positive
    /// rows (if any) remain visible; absence cannot be inferred.
    Unknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConflictRow {
    pub category: ConflictCategory,
    pub fixed_name: &'static str,
    pub directory: bool,
    pub state: ObservedState,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConflictCounts {
    pub present: u8,
    pub missing: u8,
    pub unknown: u8,
}
impl ConflictCounts {
    fn add(&mut self, state: ObservedState) {
        match state {
            ObservedState::Present => self.present += 1,
            ObservedState::Missing => self.missing += 1,
            _ => self.unknown += 1,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConflictGroup {
    pub category: ConflictCategory,
    pub counts: ConflictCounts,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GraphicsConflicts {
    pub state: ConflictState,
    pub counts: ConflictCounts,
    pub groups: [ConflictGroup; 4],
    pub rows: [ConflictRow; 11],
    /// A present `gge` namespace is not proven owned by us, even if empty.
    pub gge_namespace: ObservedState,
    /// This reports only the known Legacy-shaped file presence checks, not
    /// the commercial build, source entitlement, or compatibility.
    pub legacy_shape_complete: bool,
}
impl GraphicsConflicts {
    pub(super) fn project(report: &Inspection) -> Self {
        let complete = report.mod_markers.len() == MARKERS.len()
            && report
                .mod_markers
                .iter()
                .zip(MARKERS)
                .all(|(seen, expected)| seen.fixed_name == expected.name);
        // If a future producer accidentally supplies an incomplete/duplicate/
        // reordered marker set, do not mix it into apparently definite rows.
        let rows = std::array::from_fn(|i| {
            let m = MARKERS[i];
            ConflictRow {
                category: m.category,
                fixed_name: m.name,
                directory: m.directory,
                state: if complete {
                    report.mod_markers[i].state
                } else {
                    ObservedState::Unavailable
                },
            }
        });
        let mut counts = ConflictCounts::default();
        let mut groups = ConflictCategory::ALL.map(|category| ConflictGroup {
            category,
            counts: ConflictCounts::default(),
        });
        for row in &rows {
            counts.add(row.state);
            groups
                .iter_mut()
                .find(|group| group.category == row.category)
                .expect("closed marker category")
                .counts
                .add(row.state);
        }
        let expected_files = [
            FileCheck {
                fixed_name: LEGACY_EXE,
                state: ObservedState::Present,
            },
            FileCheck {
                fixed_name: ENHANCED_EXE,
                state: ObservedState::Missing,
            },
        ];
        let legacy_shape_complete = report.edition_hint == EditionHint::LegacyExecutableShape
            && report.files.len() == expected_files.len() + EXPECTED.len()
            && report.files.starts_with(&expected_files)
            && report.files[expected_files.len()..]
                .iter()
                .zip(EXPECTED)
                .all(|(seen, name)| {
                    seen.fixed_name == *name && seen.state == ObservedState::Present
                });
        let state = if !legacy_shape_complete
            || !complete
            || counts.unknown != 0
            || report.namespace_state != ObservedState::Missing
        {
            ConflictState::Unknown
        } else if counts.present != 0 {
            ConflictState::MarkersObserved
        } else {
            ConflictState::NoKnownMarkersObserved
        };
        Self {
            state,
            counts,
            groups,
            rows,
            gge_namespace: report.namespace_state,
            legacy_shape_complete,
        }
    }
}
