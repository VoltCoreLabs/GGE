//! Redacted offline support projection, not a game admission or runtime report.
//! No path, profile label, store/session ID, raw metadata or pasted text enters
//! the report; no worker, discovery, file writer or protocol call is made.
use crate::{diagnostics::Diagnostics, preset_store::LocalSnapshot, state::ManagerState};
use gge_installer::inspect::{
    Blocker, ConflictCategory, ConflictCounts, ConflictState, EditionHint, GraphicsConflicts,
    ObservedState,
};

// Secondary serialization allowlist only (the installer owns discovery and
// observation). Exact fixed catalogue order/group/kind; future catalogue
// additions must be explicitly reviewed before support can disclose them.
const ALLOWED: [(&str, ConflictCategory, bool); 11] = [
    ("d3d11.dll", ConflictCategory::GraphicsProxy, false),
    ("dxgi.dll", ConflictCategory::GraphicsProxy, false),
    ("dinput8.dll", ConflictCategory::OtherLoaderNameHint, false),
    ("d3d9.dll", ConflictCategory::GraphicsProxy, false),
    ("ReShade.ini", ConflictCategory::ReShadeNameHint, false),
    (
        "ReShadePreset.ini",
        ConflictCategory::ReShadeNameHint,
        false,
    ),
    ("enblocal.ini", ConflictCategory::EnbNameHint, false),
    ("enbseries.ini", ConflictCategory::EnbNameHint, false),
    (
        "ScriptHookV.dll",
        ConflictCategory::OtherLoaderNameHint,
        false,
    ),
    ("reshade-shaders", ConflictCategory::ReShadeNameHint, true),
    ("enbseries", ConflictCategory::EnbNameHint, true),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Refusal {
    Busy,
    LabConnected,
    NoSelectedObservation,
    UnknownObservation,
    NoLocalReceipt,
}
impl Refusal {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Busy => (
                "Дождитесь завершения текущей операции.",
                "Wait for the current operation to settle.",
            ),
            Self::LabConnected => (
                "Отчёт только автономный. Для подключённого стенда используйте его диагностику.",
                "Offline report only. Use separate diagnostics for a connected lab.",
            ),
            Self::NoSelectedObservation => (
                "Выберите и проверьте папку игры заново.",
                "Select and recheck the game folder.",
            ),
            Self::UnknownObservation => (
                "Проверка неполная или неоднозначная. Отчёт не создаётся.",
                "Observation incomplete or ambiguous. No report is produced.",
            ),
            Self::NoLocalReceipt => (
                "Откройте локальные пресеты: нужна подтверждённая квитанция хранилища.",
                "Open local presets: a confirmed storage receipt is required.",
            ),
        };
        if en { english } else { ru }
    }
}

/// All strings in this receipt are selected from literal closed tokens below.
/// In particular no field from the profile catalogue or its editor is included.
struct StorageReceipt {
    mode: &'static str,
    revision: u16,
    persistence: &'static str,
    durability: &'static str,
}
impl StorageReceipt {
    fn from_snapshot(local: &LocalSnapshot) -> Option<Self> {
        let mode = match local.mode {
            "empty" => "empty",
            "legacy" => "legacy",
            "catalog" => "catalog",
            _ => return None,
        };
        let persistence = match local.persistence {
            "loaded" => "loaded",
            "saved" => "saved",
            "unchanged" => "unchanged",
            _ => return None,
        };
        let durability = match local.durability {
            None if persistence != "saved" => "not_recorded",
            Some("file_synced_and_visible") if persistence == "saved" => "file_synced_and_visible",
            Some("file_and_directory_synced") if persistence == "saved" => {
                "file_and_directory_synced"
            }
            _ => return None,
        };
        Some(Self {
            mode,
            revision: local.revision,
            persistence,
            durability,
        })
    }
}

/// This type retains only the actual closed fixed-name projection and the
/// allowlisted storage receipt. It never retains Diagnostics/Inspection,
/// LocalSnapshot, Candidate, runtime metadata or a filesystem path.
pub(crate) struct LocalSupportReport {
    conflicts: GraphicsConflicts,
    storage: StorageReceipt,
}
impl LocalSupportReport {
    /// Build anew at the explicit user action, using the current exact selected
    /// inspection and the confirmed local receipt. The rendered ButtonBinding
    /// separately rejects older sequence/selection/revision actions.
    pub(crate) fn current(
        diagnostics: &Diagnostics,
        state: &ManagerState,
    ) -> Result<Self, Refusal> {
        if diagnostics.busy() || state.local_busy() || state.runtime_busy() {
            return Err(Refusal::Busy);
        }
        if state.runtime.current.is_some() {
            return Err(Refusal::LabConnected);
        }
        let inspection = diagnostics
            .support_inspection()
            .ok_or(Refusal::NoSelectedObservation)?;
        if inspection.edition_hint != EditionHint::LegacyExecutableShape
            || !inspection.refused()
            || ![
                Blocker::EditionUnverified,
                Blocker::BuildUnverified,
                Blocker::NoReviewedAdapter,
            ]
            .iter()
            .all(|blocker| inspection.blockers.contains(blocker))
        {
            return Err(Refusal::UnknownObservation);
        }
        let local = state
            .offline_support_snapshot()
            .ok_or(Refusal::NoLocalReceipt)?;
        Self::project(inspection.graphics_conflicts(), local)
    }

    fn project(conflicts: GraphicsConflicts, local: &LocalSnapshot) -> Result<Self, Refusal> {
        if !conflicts.legacy_shape_complete
            || conflicts.gge_namespace != ObservedState::Missing
            || conflicts.state == ConflictState::Unknown
        {
            return Err(Refusal::UnknownObservation);
        }
        // The installer projection owns the exact eleven-name catalogue.
        // Check the serialization boundary too: only safe fixed-name tokens,
        // definite rows, matching totals and disjoint category counts.
        let mut total = ConflictCounts::default();
        let mut groups = [ConflictCounts::default(); 4];
        for (row, (name, category, directory)) in conflicts.rows.iter().zip(ALLOWED) {
            if row.fixed_name != name || row.category != category || row.directory != directory {
                return Err(Refusal::UnknownObservation);
            }
            let group = ConflictCategory::ALL
                .iter()
                .position(|category| *category == row.category)
                .ok_or(Refusal::UnknownObservation)?;
            match row.state {
                ObservedState::Present => {
                    total.present += 1;
                    groups[group].present += 1;
                }
                ObservedState::Missing => {
                    total.missing += 1;
                    groups[group].missing += 1;
                }
                _ => return Err(Refusal::UnknownObservation),
            }
        }
        let expected = if total.present == 0 {
            ConflictState::NoKnownMarkersObserved
        } else {
            ConflictState::MarkersObserved
        };
        if conflicts.state != expected
            || conflicts.counts != total
            || !conflicts
                .groups
                .iter()
                .zip(ConflictCategory::ALL)
                .zip(groups)
                .all(|((group, category), counts)| {
                    group.category == category && group.counts == counts
                })
        {
            return Err(Refusal::UnknownObservation);
        }
        let storage = StorageReceipt::from_snapshot(local).ok_or(Refusal::NoLocalReceipt)?;
        Ok(Self { conflicts, storage })
    }

    /// JSON serialization over bounded closed literal codes, validated static
    /// marker names, booleans and integers only. No arbitrary input text or
    /// serialization dependency, and never an imported/runtime report.
    pub(crate) fn json(&self) -> String {
        fn counts(value: ConflictCounts) -> String {
            format!(
                r#"{{"present":{},"missing":{},"unknown":{}}}"#,
                value.present, value.missing, value.unknown
            )
        }
        let marker_rows = self
            .conflicts
            .rows
            .iter()
            .map(|row| {
                let state = match row.state {
                    ObservedState::Present => "present",
                    ObservedState::Missing => "missing",
                    _ => unreachable!("checked definite rows"),
                };
                format!(
                    r#"{{"name":"{}","category":"{}","kind":"{}","observation":"{}"}}"#,
                    row.fixed_name,
                    row.category.id(),
                    if row.directory { "directory" } else { "file" },
                    state
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let group_rows = self
            .conflicts
            .groups
            .iter()
            .map(|group| {
                format!(
                    r#"{{"category":"{}","counts":{}}}"#,
                    group.category.id(),
                    counts(group.counts)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let conflict_state = match self.conflicts.state {
            ConflictState::NoKnownMarkersObserved => "no_known_markers_observed",
            ConflictState::MarkersObserved => "known_markers_observed",
            ConflictState::Unknown => unreachable!("checked definite scope"),
        };
        format!(
            concat!(
                r#"{{"scope":"offline_local_support","selected_root":{{"edition_hint":"legacy_executable_shape","edition":"unverified","build":"unverified","compatibility":"unverified","installation_authorized":false,"gge_namespace":"absent","conflicts":{{"state":"{}","counts":{},"groups":[{}],"known_markers":[{}]}}}},"#,
                r#""local_storage":{{"mode":"{}","revision":{},"persistence":"{}","durability":"{}"}},"engine":"no_confirmed_lab_connection"}}"#
            ),
            conflict_state,
            counts(self.conflicts.counts),
            group_rows,
            marker_rows,
            self.storage.mode,
            self.storage.revision,
            self.storage.persistence,
            self.storage.durability,
        )
    }
}

#[cfg(test)]
pub(crate) fn assert_policy_fixture(local: &LocalSnapshot) {
    use ConflictCategory::{EnbNameHint, GraphicsProxy, OtherLoaderNameHint, ReShadeNameHint};
    use gge_installer::inspect::{ConflictGroup, ConflictRow};
    use serde_json::{Value, json};
    // Pure closed policy witness only, no claim of observing an actual game.
    let markers = [
        ("d3d11.dll", GraphicsProxy, false),
        ("dxgi.dll", GraphicsProxy, false),
        ("dinput8.dll", OtherLoaderNameHint, false),
        ("d3d9.dll", GraphicsProxy, false),
        ("ReShade.ini", ReShadeNameHint, false),
        ("ReShadePreset.ini", ReShadeNameHint, false),
        ("enblocal.ini", EnbNameHint, false),
        ("enbseries.ini", EnbNameHint, false),
        ("ScriptHookV.dll", OtherLoaderNameHint, false),
        ("reshade-shaders", ReShadeNameHint, true),
        ("enbseries", EnbNameHint, true),
    ];
    let rows = markers.map(|(fixed_name, category, directory)| ConflictRow {
        category,
        fixed_name,
        directory,
        state: if fixed_name == "dinput8.dll" {
            ObservedState::Present
        } else {
            ObservedState::Missing
        },
    });
    let groups = ConflictCategory::ALL.map(|category| ConflictGroup {
        category,
        counts: if category == OtherLoaderNameHint {
            ConflictCounts {
                present: 1,
                missing: 1,
                unknown: 0,
            }
        } else {
            ConflictCounts {
                present: 0,
                missing: 3,
                unknown: 0,
            }
        },
    });
    let conflicts = GraphicsConflicts {
        state: ConflictState::MarkersObserved,
        counts: ConflictCounts {
            present: 1,
            missing: 10,
            unknown: 0,
        },
        groups,
        rows,
        gge_namespace: ObservedState::Missing,
        legacy_shape_complete: true,
    };
    let text = LocalSupportReport::project(conflicts.clone(), local)
        .unwrap()
        .json();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        value,
        json!({
            "scope":"offline_local_support",
            "selected_root": {
                "edition_hint":"legacy_executable_shape","edition":"unverified","build":"unverified","compatibility":"unverified","installation_authorized":false,"gge_namespace":"absent",
                "conflicts": {
                    "state":"known_markers_observed","counts":{"present":1,"missing":10,"unknown":0},
                    "groups": groups.iter().map(|g|json!({"category":g.category.id(),"counts":{"present":g.counts.present,"missing":g.counts.missing,"unknown":0}})).collect::<Vec<_>>(),
                    "known_markers":rows.iter().map(|r|json!({"name":r.fixed_name,"category":r.category.id(),"kind":if r.directory {"directory"}else{"file"},"observation":if r.state==ObservedState::Present {"present"}else{"missing"}})).collect::<Vec<_>>()
                }
            },
            "local_storage":{"mode":"catalog","revision":7,"persistence":"loaded","durability":"not_recorded"},
            "engine":"no_confirmed_lab_connection"
        })
    );
    assert!(!text.contains(&local.store_id));
    assert!(!text.contains(local.active_profile.as_deref().unwrap()));
    assert!(!text.contains("Custom"));
    let mut unknown = conflicts.clone();
    unknown.rows[0].state = ObservedState::Unavailable;
    assert_eq!(
        LocalSupportReport::project(unknown, local).err(),
        Some(Refusal::UnknownObservation)
    );
    let mut ambiguous = conflicts.clone();
    ambiguous.gge_namespace = ObservedState::Present;
    assert_eq!(
        LocalSupportReport::project(ambiguous, local).err(),
        Some(Refusal::UnknownObservation)
    );
    let mut injected = conflicts;
    injected.rows[0].fixed_name = "C:\\private";
    assert_eq!(
        LocalSupportReport::project(injected, local).err(),
        Some(Refusal::UnknownObservation)
    );
}
