//! Redacted offline support projection, not a game admission or runtime report.
//! No path, profile label, store/session ID, raw metadata or pasted text enters
//! the report. Copy and optional explicit file export share this exact projection;
//! no discovery or protocol call is made here.
use crate::{
    advanced_diagnostics::ReportStatus, diagnostics::Diagnostics, preset_store::LocalSnapshot,
    state::ManagerState,
};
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

/// Independent bounded support-file capability. Private construction only from
/// the closed report below; never arbitrary text or diagnostic/preset bytes.
pub(crate) const MAX_SUPPORT_EXPORT_BYTES: usize = 4096;
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SupportBytes(String);
impl SupportBytes {
    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// One explicit in-process read-only preview. The opaque lease is qualified
/// by the caller against the current observation, candidate and exact bytes.
/// The generation distinguishes Close/reopen even for identical content.
pub(crate) struct SupportPreview<T> {
    sequence: u64,
    entry: Option<T>,
}
impl<T> Default for SupportPreview<T> {
    fn default() -> Self {
        Self {
            sequence: 0,
            entry: None,
        }
    }
}
impl<T> SupportPreview<T> {
    pub(crate) fn binding(&self) -> (u64, bool) {
        (self.sequence, self.entry.is_some())
    }
    pub(crate) fn open(&mut self, entry: T) -> bool {
        if self.entry.is_some() {
            return false;
        }
        let Some(next) = self.sequence.checked_add(1) else {
            return false;
        };
        self.sequence = next;
        self.entry = Some(entry);
        true
    }
    pub(crate) fn current(&self, qualifies: impl FnOnce(&T) -> bool) -> Option<&T> {
        self.entry.as_ref().filter(|entry| qualifies(entry))
    }
    pub(crate) fn close(&mut self) {
        self.entry = None;
    }
    pub(crate) fn retire_if_stale(&mut self, current: bool) {
        if !current {
            self.close();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum FileStatus {
    #[default]
    Idle,
    Choosing,
    Writing,
    Saved,
    SavedPrior,
    Canceled,
    Refused,
    Stale,
    Uncertain,
}
impl FileStatus {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Idle => ("Файл поддержки не сохранялся.", "No support file saved."),
            Self::Choosing => (
                "Выберите новое имя JSON в папке Документы.",
                "Choose a new JSON filename in Documents.",
            ),
            Self::Writing => (
                "Записываем проверенный снимок в новый файл.",
                "Writing the confirmed snapshot to a new file.",
            ),
            Self::Saved => (
                "Новый очищенный JSON записан и проверен.",
                "New redacted JSON written and verified.",
            ),
            Self::SavedPrior => (
                "Сохранён ранее подтверждённый снимок; текущее состояние изменилось.",
                "Earlier confirmed snapshot saved; current state changed.",
            ),
            Self::Canceled => ("Сохранение отменено.", "Save canceled."),
            Self::Refused => (
                "Файл или операция отклонены; запись не подтверждена.",
                "File or operation refused; no confirmed write.",
            ),
            Self::Stale => (
                "Снимок изменился; выберите файл заново.",
                "Snapshot changed; choose the file again.",
            ),
            Self::Uncertain => (
                "Запись не подтверждена; возможный файл оставлен без удаления.",
                "Write unconfirmed; any possible file was left in place.",
            ),
        };
        if en { english } else { ru }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FileTicket(u64);
#[derive(Default)]
pub(crate) struct SupportFile {
    sequence: u64,
    status: FileStatus,
}
impl SupportFile {
    pub(crate) fn binding(&self) -> (u64, FileStatus) {
        (self.sequence, self.status)
    }
    pub(crate) fn status(&self) -> FileStatus {
        self.status
    }
    pub(crate) fn busy(&self) -> bool {
        matches!(self.status, FileStatus::Choosing | FileStatus::Writing)
    }
    pub(crate) fn begin(&mut self) -> Option<FileTicket> {
        if self.busy() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.status = FileStatus::Choosing;
        Some(FileTicket(self.sequence))
    }
    pub(crate) fn admit_write(&mut self, ticket: FileTicket, current: bool) -> bool {
        if self.sequence != ticket.0 || self.status != FileStatus::Choosing || !current {
            return false;
        }
        self.status = FileStatus::Writing;
        true
    }
    pub(crate) fn finish(&mut self, ticket: FileTicket, current: bool, result: ReportStatus) {
        if self.sequence != ticket.0 || !self.busy() {
            return;
        }
        self.status = match result {
            ReportStatus::Saved if self.status == FileStatus::Writing => {
                if current {
                    FileStatus::Saved
                } else {
                    FileStatus::SavedPrior
                }
            }
            ReportStatus::Uncertain if self.status == FileStatus::Writing => FileStatus::Uncertain,
            _ if !current => FileStatus::Stale,
            ReportStatus::Canceled => FileStatus::Canceled,
            _ => FileStatus::Refused,
        };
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

    pub(crate) fn export(&self) -> Option<SupportBytes> {
        let bytes = self.json();
        (!bytes.is_empty() && bytes.len() <= MAX_SUPPORT_EXPORT_BYTES)
            .then_some(SupportBytes(bytes))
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
fn fixture_conflicts() -> GraphicsConflicts {
    use ConflictCategory::{EnbNameHint, GraphicsProxy, OtherLoaderNameHint, ReShadeNameHint};
    use gge_installer::inspect::{ConflictGroup, ConflictRow};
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
    GraphicsConflicts {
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
    }
}
#[cfg(test)]
pub(crate) fn fixture_support_bytes() -> SupportBytes {
    LocalSupportReport {
        conflicts: fixture_conflicts(),
        storage: StorageReceipt {
            mode: "catalog",
            revision: 7,
            persistence: "loaded",
            durability: "not_recorded",
        },
    }
    .export()
    .unwrap()
}
#[cfg(test)]
pub(crate) fn assert_policy_fixture(local: &LocalSnapshot) {
    use serde_json::{Value, json};
    let conflicts = fixture_conflicts();
    let groups = conflicts.groups;
    let rows = conflicts.rows;
    let report = LocalSupportReport::project(conflicts.clone(), local).unwrap();
    let text = report.json();
    assert_eq!(report.export().unwrap().bytes(), text.as_bytes());
    assert_eq!(fixture_support_bytes().bytes(), text.as_bytes());
    let export = report.export().unwrap();
    assert_eq!(export.as_str(), text);
    let mut preview = SupportPreview::default();
    let scope = 7_u64;
    assert!(preview.open((scope, export.clone())));
    let first = preview.binding();
    let qualifies = |entry: &(u64, SupportBytes)| entry.0 == scope && entry.1 == export;
    assert_eq!(preview.current(qualifies).unwrap().1.as_str(), text);
    assert!(!preview.open((scope, export.clone())));
    // Same exact bytes cannot retarget another observation, and even an equal
    // later qualification cannot resurrect a retired generation.
    let stale = preview.current(|entry| entry.0 == scope + 1).is_some();
    preview.retire_if_stale(stale);
    assert!(preview.current(qualifies).is_none());
    assert!(preview.open((scope, export.clone())));
    assert_ne!(preview.binding(), first);
    let changed = LocalSupportReport {
        conflicts: fixture_conflicts(),
        storage: StorageReceipt {
            mode: "catalog",
            revision: 8,
            persistence: "loaded",
            durability: "not_recorded",
        },
    }
    .export()
    .unwrap();
    let current = preview
        .current(|entry| entry.0 == scope && entry.1 == changed)
        .is_some();
    preview.retire_if_stale(current);
    assert!(preview.current(qualifies).is_none());
    assert!(preview.open((scope, export.clone())));
    preview.retire_if_stale(false); // busy or connected

    assert!(preview.current(qualifies).is_none());
    assert!(preview.open((scope, export.clone())));
    preview.close();
    assert!(preview.current(qualifies).is_none());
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
    let mut file = SupportFile::default();
    let stale = file.begin().unwrap();
    assert!(!file.admit_write(stale, false));
    file.finish(stale, false, ReportStatus::Refused);
    assert_eq!(file.status(), FileStatus::Stale);
    let current = file.begin().unwrap();
    assert!(!file.admit_write(stale, true));
    assert!(file.admit_write(current, true));
    file.finish(current, false, ReportStatus::Saved);
    assert_eq!(file.status(), FileStatus::SavedPrior);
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
