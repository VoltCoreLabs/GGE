//! Native Manager shell. This window never attaches to a game process.
use crate::advanced_diagnostics::ReportStatus;
use crate::diagnostics::{self, Diagnostics};
use crate::editor::{self, Editor};
use crate::history_preview::{self, Preview as HistoryPreview};
use crate::lab_diagnostics::{self, LabDiagnostics, Status as LabStatus};
use crate::language_preference::{self, Language, Snapshot as LanguageSnapshot};
use crate::offline_support::{
    self, FileStatus as SupportFileStatus, SupportBytes, SupportFile, SupportPreview,
};
use crate::parameter_controls::{self, Reason, Scope};
use crate::preset_files::{
    self, InactiveBinding, PresetFile, PresetFiles, SavedSource, Status as PresetFileStatus,
};
use crate::preset_store::{self, EditRequest, LocalError, Operation, RuntimeSaveTarget};
use crate::profile_removal::{self, Panel as RemovalPanel};
use crate::release_preflight::{self, Outcome as ReleaseOutcome};
use crate::runtime_live;
use crate::state::{
    self, DraftReplacement, DraftReplacementKind, GpuObservation, ManagerState, RuntimeAction,
};
use gge_installer::native::authenticode::ArtifactRole;
use gge_ipc::protocol::{
    OwnedGpuAttemptOutcome, OwnedGpuBackend, OwnedGpuCaptureState, OwnedGpuFreshness, OwnedGpuRoute,
};
use gge_presets::parameter_edit::{Setting, Value};
use gpui::{
    AccessibleAction, App, Bounds, Context, Entity, FocusHandle, KeyBinding, Role, ScrollHandle,
    SharedString, Window, WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use std::ffi::OsString;
use std::io::Write as _;
use std::os::windows::ffi::OsStringExt as _;
use std::path::PathBuf;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, SHGetKnownFolderPath,
};

pub(crate) fn local_data_root() -> Result<PathBuf, LocalError> {
    known_folder(&FOLDERID_LocalAppData)
}
pub(crate) fn current_documents_path() -> Option<PathBuf> {
    known_folder(&FOLDERID_Documents).ok()
}
fn known_folder(folder: &windows_sys::core::GUID) -> Result<PathBuf, LocalError> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: fixed Windows Known Folder identifier; null token denotes the current user.
    // The returned allocation is owned by CoTaskMemFree, including error cases.
    let hr = unsafe { SHGetKnownFolderPath(folder, 0, std::ptr::null_mut(), &mut raw) };
    let result = if hr < 0 || raw.is_null() {
        Err(LocalError::Unavailable)
    } else {
        // SAFETY: successful SHGetKnownFolderPath yields a NUL-terminated PWSTR.
        // Bound scan by Windows extended path capacity.
        let len = (0..32768).find(|i| unsafe { *raw.add(*i) == 0 });
        len.map(|len| {
            PathBuf::from(OsString::from_wide(unsafe {
                std::slice::from_raw_parts(raw, len)
            }))
        })
        .filter(|root| root.is_absolute())
        .ok_or(LocalError::Unavailable)
    };
    if !raw.is_null() {
        // SAFETY: exactly the allocation returned by SHGetKnownFolderPath.
        unsafe { CoTaskMemFree(raw.cast()) };
    }
    result
}

actions!(manager, [TabNext, TabPrevious]);

/// Stable children of the single scrolling workspace. Conditional controls
/// stay inside their section, so a busy receipt cannot shift a destination.
#[derive(Clone, Copy)]
enum WorkspaceSection {
    Home,
    Lab,
    Presets,
    Diagnostics,
    Release,
}
impl WorkspaceSection {
    const ALL: [Self; 5] = [
        Self::Home,
        Self::Lab,
        Self::Presets,
        Self::Diagnostics,
        Self::Release,
    ];
    const fn index(self) -> usize {
        match self {
            Self::Home => 0,
            Self::Lab => 1,
            Self::Presets => 2,
            Self::Diagnostics => 3,
            Self::Release => 4,
        }
    }
    const fn nav_id(self) -> &'static str {
        match self {
            Self::Home => "nav-home",
            Self::Lab => "nav-lab",
            Self::Presets => "nav-presets",
            Self::Diagnostics => "nav-diagnostics",
            Self::Release => "nav-release",
        }
    }
    const fn section_id(self) -> &'static str {
        match self {
            Self::Home => "workspace-home",
            Self::Lab => "workspace-lab",
            Self::Presets => "workspace-presets",
            Self::Diagnostics => "workspace-diagnostics",
            Self::Release => "workspace-release",
        }
    }
    const fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::Home, false) => "Главная / игра",
            (Self::Home, true) => "Home / game",
            (Self::Lab, false) => "Стенд GGE",
            (Self::Lab, true) => "GGE lab",
            (Self::Presets, false) => "Пресеты",
            (Self::Presets, true) => "Presets",
            (Self::Diagnostics, false) => "Диагностика",
            (Self::Diagnostics, true) => "Diagnostics",
            (Self::Release, false) => "Файл выпуска",
            (Self::Release, true) => "Release artifact",
        }
    }
}

/// Uncommitted numeric input belongs to exactly one currently eligible JSON
/// draft. Raw editor changes and every authoritative load retire the old input,
/// even if the numeric value happens to be the same.
#[derive(Clone, Debug, Eq, PartialEq)]
enum NumericSource {
    Local(state::LocalOrigin),
    Runtime(state::Target),
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct NumericBinding {
    source: NumericSource,
    draft_generation: u64,
    raw_edit_generation: u64,
}
struct NumericEditors {
    fields: [Entity<Editor>; 2],
    binding: Option<NumericBinding>,
    generation: u64,
}
impl NumericEditors {
    const SETTINGS: [Setting; 2] = [Setting::TargetExtraGpuMs, Setting::MaxVramMib];

    fn new(scope: Scope, cx: &mut Context<Desktop>) -> Self {
        let ids = match scope {
            Scope::Local => [
                "preset-parameter-gpu-budget-input",
                "preset-parameter-vram-budget-input",
            ],
            Scope::Runtime => [
                "lab-parameter-gpu-budget-input",
                "lab-parameter-vram-budget-input",
            ],
        };
        let fields = [
            cx.new(|cx| Editor::new(ids[0], "Extra GPU budget, ms", false, 64, cx)),
            cx.new(|cx| Editor::new(ids[1], "VRAM limit, MiB", false, 10, cx)),
        ];
        for field in &fields {
            cx.observe(field, move |this, _, cx| {
                if scope == Scope::Local {
                    this.retire_history_preview(cx);
                    this.retire_removal_preview(cx);
                }
                cx.notify();
            })
            .detach();
        }
        Self {
            fields,
            binding: None,
            generation: 0,
        }
    }
    fn field(&self, setting: Setting) -> Option<&Entity<Editor>> {
        Self::SETTINGS
            .iter()
            .position(|&s| s == setting)
            .map(|i| &self.fields[i])
    }
    fn sync(
        &mut self,
        source: Option<(NumericBinding, gge_presets::Preset)>,
        english: bool,
        cx: &mut Context<Desktop>,
    ) {
        let next = source.as_ref().map(|(key, _)| key.clone());
        if self.binding != next {
            self.generation = self
                .generation
                .checked_add(1)
                .expect("numeric input generation exhausted");
            self.binding = next;
            for (field, setting) in self.fields.iter().zip(Self::SETTINGS) {
                let text = source
                    .as_ref()
                    .and_then(|(_, preset)| preset.setting(setting))
                    .and_then(parameter_controls::numeric_text)
                    .unwrap_or_default();
                field.update(cx, |field, cx| field.load(&text, self.generation, cx));
            }
        }
        for (field, setting) in self.fields.iter().zip(Self::SETTINGS) {
            field.update(cx, |field, cx| {
                field.configure(
                    parameter_controls::field(setting, english).name,
                    self.binding.is_some(),
                    cx,
                )
            });
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct SafetyConfirmation {
    sequence: u64,
    catalog: crate::preset_files::CatalogBinding,
}

/// Exact logical catalogue/name receipt for an explicit saved-row duplicate.
/// The full rendered source row is separately captured and requalified.
#[derive(Clone, Debug, Eq, PartialEq)]
struct InactiveDuplicateContext {
    catalogue: crate::preset_files::CatalogBinding,
    name: String,
    name_generation: u64,
}

/// Exact reviewed logical source retained only across this explicit file
/// chooser/write. The worker reopens the existing store before the old writer.
struct InactivePresetExport {
    binding: InactiveBinding,
    reviewed: std::sync::Arc<preset_store::InactiveSavedPreview>,
    expected: preset_store::LocalSnapshot,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ProfileFilterKind {
    #[default]
    All,
    Builtin,
    Custom,
    V1,
    V2,
}
impl ProfileFilterKind {
    const ALL: [Self; 5] = [Self::All, Self::Builtin, Self::Custom, Self::V1, Self::V2];
    fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Builtin => "builtin",
            Self::Custom => "custom",
            Self::V1 => "v1",
            Self::V2 => "v2",
        }
    }
    fn matches(self, row: &preset_store::ProfileRow) -> bool {
        match self {
            Self::All => true,
            Self::Builtin => row.builtin,
            Self::Custom => !row.builtin,
            Self::V1 => row.schema_version == 1,
            Self::V2 => row.schema_version == 2,
        }
    }
}
/// View-only binding: a delayed selection cannot survive a query or mode
/// change and return to an identical spelling. Saturated generations refuse.
#[derive(Clone, Debug, Eq, PartialEq)]
struct ProfileFilterBinding {
    query: String,
    edit_generation: u64,
    kind: ProfileFilterKind,
    generation: u64,
}
impl ProfileFilterBinding {
    fn qualified(&self) -> bool {
        self.query.len() <= gge_presets::MAX_NAME_BYTES
            && self.edit_generation < u64::MAX
            && self.generation < u64::MAX
    }
    fn matches(&self, row: &preset_store::ProfileRow) -> bool {
        self.query.len() <= gge_presets::MAX_NAME_BYTES
            && self.kind.matches(row)
            && row.name.to_lowercase().contains(&self.query.to_lowercase())
    }
}

/// Exact logical catalogue and new display-name editor for an inactive rename.
/// The existing native CAS remains the authority for the actual saved profile.
#[derive(Clone, Debug, Eq, PartialEq)]
struct InactiveRenameContext {
    filter: ProfileFilterBinding,
    catalogue: crate::preset_files::CatalogBinding,
    name: String,
    name_generation: u64,
}

struct Desktop {
    state: ManagerState,
    focus: FocusHandle,
    workspace_scroll: ScrollHandle,
    workspace_focus: [FocusHandle; WorkspaceSection::ALL.len()],
    english: bool,
    language_generation: u64,
    language_snapshot: Option<LanguageSnapshot>,
    language_error: Option<language_preference::Error>,
    language_loading: bool,
    language_saving: bool,
    name: Entity<Editor>,
    profile_filter: Entity<Editor>,
    profile_filter_kind: ProfileFilterKind,
    profile_filter_generation: u64,
    rollback: Entity<Editor>,
    local_editor: Entity<Editor>,
    runtime_editor: Entity<Editor>,
    imported_lab_name: Entity<Editor>,
    local_numeric: NumericEditors,
    runtime_numeric: NumericEditors,
    local_effect: gge_presets::EffectId,
    runtime_effect: gge_presets::EffectId,
    show_local_exports: bool,
    show_local_gates: bool,
    show_runtime_metrics: bool,
    show_advanced_diagnostics: bool,
    show_details: bool,
    diagnostics: Diagnostics,
    lab_diagnostics: LabDiagnostics,
    preset_files: PresetFiles,
    release: release_preflight::Panel,
    release_receipt: Entity<Editor>,
    show_release_preflight: bool,
    safety_sequence: u64,
    safety_confirmation: Option<SafetyConfirmation>,
    history_preview: HistoryPreview,
    removal: RemovalPanel,
    support_file: SupportFile,
    support_preview: SupportPreview<SupportLease>,
    readonly_copy_request: Option<(u64, ReadonlyJsonSource)>,
    draft_replacement_sequence: u64,
    draft_replacement: Option<DraftReplacement>,
    stale_action: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct ButtonBinding {
    authority: state::ActionBinding,
    local_effect: gge_presets::EffectId,
    runtime_effect: gge_presets::EffectId,
    editors: [u64; 8],
    profile_filter: ProfileFilterBinding,
    diagnostics: (u64, bool, Option<usize>),
    advanced_open: bool,
    imported_lab: (u64, LabStatus),
    imported_lab_graph: (u64, Option<lab_diagnostics::SeriesKey>),
    imported_memory: (u64, lab_diagnostics::MemoryStatus),
    imported_lab_name_generation: u64,
    preset_files: (u64, PresetFileStatus, bool),
    release: (bool, release_preflight::Binding),
    safety_sequence: u64,
    safety_confirmation: Option<SafetyConfirmation>,
    history_preview: (u64, history_preview::Status),
    removal: (
        u64,
        profile_removal::Status,
        Option<profile_removal::Binding>,
    ),
    support_file: (u64, SupportFileStatus),
    support_preview: (u64, bool),
    readonly_copy_request: Option<(u64, ReadonlyJsonSource)>,
    draft_replacement: (u64, Option<DraftReplacementKind>),
}
/// Exact completed observation and local authority captured at file selection.
/// Internal only: no IDs, paths or Candidate enter the report bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
struct SupportBinding {
    authority: state::ActionBinding,
    diagnostics: (u64, bool, Option<usize>),
    imported_lab: (u64, LabStatus),
    preset_files: (u64, PresetFileStatus, bool),
}
struct SupportLease {
    binding: SupportBinding,
    game: std::sync::Arc<gge_installer::discovery::Candidate>,
    report: SupportBytes,
}
impl Desktop {
    fn label(&self, ru: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { ru }
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let name = cx.new(|cx| {
            Editor::new(
                "preset-name",
                "Имя нового / выбранного пресета",
                false,
                gge_presets::MAX_NAME_BYTES,
                cx,
            )
        });
        let profile_filter = cx.new(|cx| {
            Editor::new(
                "preset-filter-query",
                "Имя для поиска профиля",
                false,
                gge_presets::MAX_NAME_BYTES,
                cx,
            )
        });
        cx.observe(&profile_filter, |_, _, cx| cx.notify()).detach();
        let rollback =
            cx.new(|cx| Editor::new("preset-revision", "Версия для восстановления", false, 3, cx));
        let local_editor = cx.new(|cx| {
            Editor::new(
                "preset-editor",
                "JSON для локального сохранения или импорта",
                true,
                gge_presets::MAX_DOCUMENT_BYTES,
                cx,
            )
        });
        let runtime_editor = cx.new(|cx| {
            Editor::new(
                "runtime-editor",
                "JSON намерения runtime (v2)",
                true,
                gge_presets::MAX_DOCUMENT_BYTES,
                cx,
            )
        });
        let local_numeric = NumericEditors::new(Scope::Local, cx);
        let runtime_numeric = NumericEditors::new(Scope::Runtime, cx);
        let imported_lab_name = cx.new(|cx| {
            Editor::new(
                "imported-lab-export-name",
                "Имя нового JSON или CSV в Документах",
                false,
                lab_diagnostics::DocumentName::MAX_BYTES,
                cx,
            )
        });
        cx.observe(&imported_lab_name, |_, _, cx| cx.notify())
            .detach();
        let release_receipt = cx.new(|cx| {
            Editor::new(
                "release-expected-receipt",
                "Версия, размер в байтах, SHA-256",
                false,
                release_preflight::MAX_RECEIPT_BYTES,
                cx,
            )
        });
        cx.observe(&release_receipt, |this, editor, cx| {
            this.release.retire_edit(editor.read(cx).edit_generation());
            cx.notify();
        })
        .detach();
        cx.observe(&name, |this, _, cx| {
            this.retire_history_preview(cx);
            this.retire_removal_preview(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&rollback, |this, _, cx| {
            this.retire_history_preview(cx);
            this.retire_removal_preview(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&local_editor, |this, editor, cx| {
            let text = &editor.read(cx).text;
            let changed = this.state.edit_local_text(text);
            let history_retired = this.retire_history_preview(cx);
            let removal_retired = this.retire_removal_preview(cx);
            let replacement_retired = this.retire_draft_replacement(cx);
            if changed || history_retired || removal_retired || replacement_retired {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&runtime_editor, |this, editor, cx| {
            let text = &editor.read(cx).text;
            let changed = this.state.runtime.draft.text != *text;
            if changed {
                this.state.runtime.draft.text = text.clone();
                this.state.runtime.draft.dirty = true;
            }
            let replacement_retired = this.retire_draft_replacement(cx);
            if changed || replacement_retired {
                cx.notify();
            }
        })
        .detach();
        // A read-only startup observation never creates the settings or preset
        // namespace. A transient user toggle wins over a late startup read.
        let language_read = cx
            .background_executor()
            .spawn(async move { language_preference::load_current() });
        cx.spawn(async move |entity, cx| {
            let result = language_read.await;
            let _ = entity.update(cx, |this, cx| {
                this.language_loading = false;
                match result {
                    Ok(snapshot) => {
                        if this.language_generation == 0
                            && snapshot.language().is_some_and(Language::english)
                        {
                            this.english = true;
                            this.configure_editors(cx);
                        }
                        this.language_snapshot = Some(snapshot);
                    }
                    Err(error) => this.language_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            state: ManagerState::default(),
            focus,
            workspace_scroll: ScrollHandle::new(),
            workspace_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(false)),
            english: false,
            language_generation: 0,
            language_snapshot: None,
            language_error: None,
            language_loading: true,
            language_saving: false,
            name,
            profile_filter,
            profile_filter_kind: ProfileFilterKind::All,
            profile_filter_generation: 0,
            rollback,
            local_editor,
            runtime_editor,
            imported_lab_name,
            local_numeric,
            runtime_numeric,
            local_effect: gge_presets::EffectId::G01,
            runtime_effect: gge_presets::EffectId::G01,
            show_local_exports: false,
            show_local_gates: false,
            show_runtime_metrics: false,
            show_advanced_diagnostics: false,
            show_details: false,
            diagnostics: Diagnostics::default(),
            lab_diagnostics: LabDiagnostics::default(),
            preset_files: PresetFiles::default(),
            release: release_preflight::Panel::default(),
            release_receipt,
            show_release_preflight: false,
            safety_sequence: 0,
            safety_confirmation: None,
            history_preview: HistoryPreview::default(),
            removal: RemovalPanel::default(),
            support_file: SupportFile::default(),
            support_preview: SupportPreview::default(),
            readonly_copy_request: None,
            draft_replacement_sequence: 0,
            draft_replacement: None,
            stale_action: false,
        }
    }
    fn sync_editors(&self, cx: &mut Context<Self>) {
        self.local_editor.update(cx, |field, cx| {
            field.load(
                &self.state.local_draft.text,
                self.state.local_draft.generation,
                cx,
            )
        });
        self.runtime_editor.update(cx, |field, cx| {
            field.load(
                &self.state.runtime.draft.text,
                self.state.runtime.draft.generation,
                cx,
            )
        });
    }
    fn configure_editors(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.local_busy();
        let rollback = enabled
            && self
                .state
                .local_snapshot
                .as_ref()
                .is_some_and(|s| s.revision >= 2);
        self.name.update(cx, |field, cx| {
            field.configure(
                self.label(
                    "Имя нового / выбранного пресета",
                    "Name for a new / selected preset",
                ),
                self.state.local_editor_enabled(),
                cx,
            )
        });
        let filter_editable =
            self.state.local_editor_enabled() && self.profile_filter_binding(cx).qualified();
        self.profile_filter.update(cx, |field, cx| {
            field.configure(
                self.label("Имя для поиска профиля", "Search profile name"),
                filter_editable,
                cx,
            )
        });
        self.rollback.update(cx, |field, cx| {
            field.configure(
                self.label("Версия для восстановления", "Revision to restore"),
                rollback,
                cx,
            )
        });
        self.local_editor.update(cx, |field, cx| {
            field.configure(
                self.label(
                    "JSON для локального сохранения или импорта",
                    "JSON for local save or import",
                ),
                self.state.local_editor_enabled(),
                cx,
            )
        });
        self.release_receipt.update(cx, |field, cx| {
            field.configure(
                self.label(
                    "Версия, размер в байтах, SHA-256",
                    "Version, size in bytes, SHA-256",
                ),
                self.show_release_preflight,
                cx,
            )
        });
        self.runtime_editor.update(cx, |field, cx| {
            field.configure(
                self.label("JSON намерения runtime (v2)", "Runtime intent JSON (v2)"),
                self.state.runtime_editor_enabled(),
                cx,
            )
        });
        self.imported_lab_name.update(cx, |field, cx| {
            field.configure(
                self.label(
                    "Имя нового JSON или CSV в Документах",
                    "New JSON or CSV filename in Documents",
                ),
                self.can_edit_imported_lab_name(),
                cx,
            )
        });
        let local = self.numeric_source(Scope::Local, cx);
        let runtime = self.numeric_source(Scope::Runtime, cx);
        self.local_numeric.sync(local, self.english, cx);
        self.runtime_numeric.sync(runtime, self.english, cx);
        self.preset_files
            .retire_if_stale(self.state.preset_file_binding().as_ref());
        let inactive = self.current_inactive_saved_binding();
        self.preset_files
            .retire_inactive_if_stale(inactive.as_ref());
        self.retire_history_preview(cx);
        self.retire_removal_preview(cx);
        self.retire_support_preview();
        self.retire_draft_replacement(cx);
        if self.safety_confirmation.as_ref().is_some_and(|pending| {
            self.state.preset_file_binding().as_ref() != Some(&pending.catalog)
                || !self.can_create_safety_profile()
        }) {
            self.safety_confirmation = None;
        }
    }
    fn can_edit_imported_lab_name(&self) -> bool {
        self.show_advanced_diagnostics
            && self.lab_diagnostics.can_export()
            && !self.diagnostics.busy()
    }
    fn numeric_source(
        &self,
        scope: Scope,
        cx: &Context<Self>,
    ) -> Option<(NumericBinding, gge_presets::Preset)> {
        let view = self.state.parameter_view(scope).ok()?;
        if !view.writable() {
            return None;
        }
        let binding = match scope {
            Scope::Local => {
                let draft = &self.state.local_draft;
                if self.local_editor.read(cx).text != draft.text {
                    return None;
                }
                NumericBinding {
                    source: NumericSource::Local(draft.origin.clone()?),
                    draft_generation: draft.generation,
                    raw_edit_generation: self.local_editor.read(cx).edit_generation(),
                }
            }
            Scope::Runtime => {
                let draft = &self.state.runtime.draft;
                if self.runtime_editor.read(cx).text != draft.text {
                    return None;
                }
                NumericBinding {
                    source: NumericSource::Runtime(draft.origin.clone()?),
                    draft_generation: draft.generation,
                    raw_edit_generation: self.runtime_editor.read(cx).edit_generation(),
                }
            }
        };
        Some((binding, view.preset))
    }
    fn numeric_editors(&self, scope: Scope) -> &NumericEditors {
        match scope {
            Scope::Local => &self.local_numeric,
            Scope::Runtime => &self.runtime_numeric,
        }
    }
    fn profile_filter_binding(&self, cx: &Context<Self>) -> ProfileFilterBinding {
        let editor = self.profile_filter.read(cx);
        ProfileFilterBinding {
            query: editor.text.clone(),
            edit_generation: editor.edit_generation(),
            kind: self.profile_filter_kind,
            generation: self.profile_filter_generation,
        }
    }

    fn set_profile_filter(&mut self, kind: ProfileFilterKind, cx: &mut Context<Self>) {
        if !self.profile_filter_binding(cx).qualified() || self.profile_filter_kind == kind {
            self.stale_action = true;
            return;
        }
        let Some(next) = self.profile_filter_generation.checked_add(1) else {
            self.stale_action = true;
            return;
        };
        self.profile_filter_kind = kind;
        self.profile_filter_generation = next;
    }

    fn clear_profile_filter(&mut self, cx: &mut Context<Self>) {
        let binding = self.profile_filter_binding(cx);
        if !binding.qualified()
            || (binding.query.is_empty() && binding.kind == ProfileFilterKind::All)
        {
            self.stale_action = true;
            return;
        }
        let Some(next) = self.profile_filter_generation.checked_add(1) else {
            self.stale_action = true;
            return;
        };
        self.profile_filter_kind = ProfileFilterKind::All;
        self.profile_filter_generation = next;
        self.profile_filter
            .update(cx, |editor, cx| editor.load("", next, cx));
    }

    fn select_filtered_profile(
        &mut self,
        filter: &ProfileFilterBinding,
        catalogue: &crate::preset_files::CatalogBinding,
        row: &preset_store::ProfileRow,
        cx: &mut Context<Self>,
    ) {
        if !filter.qualified()
            || &self.profile_filter_binding(cx) != filter
            || !filter.matches(row)
            || self.state.preset_file_binding().as_ref() != Some(catalogue)
            || row.id == catalogue.profile
            || !self
                .state
                .confirmed_saved_comparison_snapshot()
                .is_some_and(|receipt| {
                    receipt.profiles.iter().find(|r| r.id == row.id) == Some(row)
                })
        {
            self.stale_action = true;
            return;
        }
        self.change_local(
            Operation::Select {
                profile: row.id.clone(),
            },
            cx,
        );
    }

    fn button_binding(&self, cx: &Context<Self>) -> ButtonBinding {
        ButtonBinding {
            authority: self.state.action_binding(),
            local_effect: self.local_effect,
            runtime_effect: self.runtime_effect,
            editors: [
                self.name.read(cx).edit_generation(),
                self.rollback.read(cx).edit_generation(),
                self.local_editor.read(cx).edit_generation(),
                self.runtime_editor.read(cx).edit_generation(),
                self.local_numeric.fields[0].read(cx).edit_generation(),
                self.local_numeric.fields[1].read(cx).edit_generation(),
                self.runtime_numeric.fields[0].read(cx).edit_generation(),
                self.runtime_numeric.fields[1].read(cx).edit_generation(),
            ],
            profile_filter: self.profile_filter_binding(cx),
            diagnostics: self.diagnostics.binding(),
            advanced_open: self.show_advanced_diagnostics,
            imported_lab: self.lab_diagnostics.binding(),
            imported_lab_graph: self.lab_diagnostics.graph_binding(),
            imported_memory: self.lab_diagnostics.memory_binding(),
            imported_lab_name_generation: self.imported_lab_name.read(cx).edit_generation(),
            preset_files: self.preset_files.binding(),
            release: (
                self.show_release_preflight,
                self.release
                    .binding(self.release_receipt.read(cx).edit_generation()),
            ),
            safety_sequence: self.safety_sequence,
            safety_confirmation: self.safety_confirmation.clone(),
            history_preview: self.history_preview.binding(),
            removal: self.removal.binding(),
            support_file: self.support_file.binding(),
            support_preview: self.support_preview.binding(),
            readonly_copy_request: self.readonly_copy_request,
            draft_replacement: (
                self.draft_replacement_sequence,
                self.draft_replacement.as_ref().map(DraftReplacement::kind),
            ),
        }
    }
    fn copy_readonly_json(
        &mut self,
        source: ReadonlyJsonSource,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(generation) = self
            .readonly_copy_request
            .map_or(0, |(generation, _)| generation)
            .checked_add(1)
        else {
            self.stale_action = true;
            return;
        };
        if value.is_empty() {
            self.stale_action = true;
            return;
        }
        // Exactly the previous bound clipboard write, once. This receipt
        // records only that the request returned, not verified OS bytes.
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(value.to_owned()));
        self.readonly_copy_request = Some((generation, source));
    }
    fn run_bound<F>(&mut self, binding: &ButtonBinding, action: &F, cx: &mut Context<Self>)
    where
        F: Fn(&mut Self, &mut Context<Self>),
    {
        if &self.button_binding(cx) != binding
            || self.local_editor.read(cx).text != self.state.local_draft.text
            || self.runtime_editor.read(cx).text != self.state.runtime.draft.text
        {
            self.stale_action = true;
            cx.notify();
            return;
        }
        self.stale_action = false;
        action(self, cx);
        // Synchronous before returning from this UI event. Even queued IME or
        // AccessKit SetValue input must see editors locked while workers settle.
        self.configure_editors(cx);
        cx.notify();
    }
    fn button<F>(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        action: F,
        cx: &Context<Self>,
    ) -> impl IntoElement
    where
        F: Fn(&mut Self, &mut Context<Self>) + Clone + 'static,
    {
        let id = id.into();
        let label = label.into();
        let binding = self.button_binding(cx);
        let click_binding = binding.clone();
        let key_binding = binding.clone();
        let click = action.clone();
        let key = action.clone();
        let this = cx.entity().downgrade();
        let description = if self.english {
            "Unavailable"
        } else {
            "Недоступно"
        };
        let element = div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x355456))
            .bg(rgb(if enabled { 0x244449 } else { 0x263035 }))
            .text_color(rgb(if enabled { 0xd4f3ea } else { 0x849396 }))
            .when(enabled, |el| {
                el.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x35646a)))
                    .focus(|style| style.border_color(rgb(0x81d8bd)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_bound(&click_binding, &click, cx);
                    }))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            if !event.is_held
                                && matches!(event.keystroke.key.as_str(), "enter" | "space")
                            {
                                this.run_bound(&key_binding, &key, cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.run_bound(&binding, &action, cx);
                        });
                    })
            })
            .when(!enabled, |el| el.aria_description(description))
            .child(label);
        crate::semantics::Semantic::new(element, !enabled, false)
    }
    fn toggle_language(&mut self, _: &mut Context<Self>) {
        self.english = !self.english;
        self.language_generation = self
            .language_generation
            .checked_add(1)
            .expect("language choice generation exhausted");
    }
    fn can_remember_language(&self) -> bool {
        !self.language_loading
            && !self.language_saving
            && self.language_error.is_none()
            && self.preset_export_game_root().is_ok()
            && self.language_snapshot.as_ref().is_some_and(|snapshot| {
                !snapshot.capacity()
                    && snapshot.language() != Some(Language::from_english(self.english))
            })
    }
    fn remember_language(
        &mut self,
        generation: u64,
        expected: Option<&LanguageSnapshot>,
        cx: &mut Context<Self>,
    ) {
        if !self.can_remember_language()
            || self.language_generation != generation
            || self.language_snapshot.as_ref() != expected
        {
            self.stale_action = true;
            return;
        }
        let Some(expected) = expected.cloned() else {
            return;
        };
        let Ok(game) = self.preset_export_game_root() else {
            return;
        };
        let language = Language::from_english(self.english);
        self.language_saving = true;
        let work = cx.background_executor().spawn(async move {
            language_preference::remember_current(&expected, language, game.as_deref())
        });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.language_saving = false;
                // The worker saved the explicitly captured language only. A
                // later transient toggle is never overwritten by its receipt.
                match result {
                    Ok(snapshot) => this.language_snapshot = Some(snapshot),
                    Err(error) => {
                        this.language_snapshot = None;
                        this.language_error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn language_status(&self) -> String {
        if self.language_loading {
            return self
                .label(
                    "Читаем сохранённый язык (без записи).",
                    "Reading remembered language (read only).",
                )
                .into();
        }
        if self.language_saving {
            return self
                .label(
                    "Запоминаем выбранный язык локально…",
                    "Remembering the selected language locally…",
                )
                .into();
        }
        if let Some(error) = self.language_error {
            return error.label(self.english).into();
        }
        match self.language_snapshot.as_ref() {
            Some(snapshot) if snapshot.capacity() => language_preference::Error::Capacity
                .label(self.english)
                .into(),
            Some(snapshot) => match snapshot.language() {
                Some(language) => format!(
                    "{}: {}",
                    self.label("Запомненный язык", "Remembered language"),
                    language.name(self.english)
                ),
                None => self
                    .label(
                        "Язык не сохранён. При запуске — русский.",
                        "Language not remembered. Startup default is Russian.",
                    )
                    .into(),
            },
            None => self
                .label(
                    "Настройки языка недоступны.",
                    "Language settings unavailable.",
                )
                .into(),
        }
    }
    fn open_local(&mut self, cx: &mut Context<Self>) {
        let Some(ticket) = self.state.begin_local() else {
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root().and_then(|root| preset_store::open_local(&root))
        });
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(10));
        cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| {
                if this.state.expire_local(ticket) {
                    this.configure_editors(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_local(ticket, result, false);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn local_deadline(&mut self, ticket: state::Ticket, cx: &mut Context<Self>) {
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(10));
        cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| {
                if this.state.expire_local(ticket) {
                    this.configure_editors(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn change_local(&mut self, operation: Operation, cx: &mut Context<Self>) {
        let Some(snapshot) = self.state.local_snapshot.as_ref() else {
            return;
        };
        let explicit = matches!(operation, Operation::Save { .. });
        if let Operation::Save {
            ref profile,
            ref json,
        } = operation
            && (!self.state.can_save_local()
                || snapshot.active_profile.as_ref() != Some(profile)
                || json != &self.state.local_draft.text)
        {
            return;
        }
        let request = EditRequest::for_snapshot(snapshot, operation);
        let Some(ticket) = self.state.begin_local() else {
            return;
        };
        self.start_local_change(ticket, request, explicit, cx);
    }

    fn start_local_change(
        &mut self,
        ticket: state::Ticket,
        request: EditRequest,
        explicit: bool,
        cx: &mut Context<Self>,
    ) {
        let work = cx.background_executor().spawn(async move {
            local_data_root().and_then(|root| preset_store::edit_local(&root, request))
        });
        self.local_deadline(ticket, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_local(ticket, result, explicit);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn recover_local(&mut self, profile: Option<String>, cx: &mut Context<Self>) {
        let Some(ticket) = self.state.begin_local() else {
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root()
                .and_then(|root| preset_store::recover_local(&root, profile.as_deref()))
        });
        self.local_deadline(ticket, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_recovery(ticket, result);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn active_profile(&self) -> Option<String> {
        self.state.local_snapshot.as_ref()?.active_profile.clone()
    }
    fn can_create_safety_profile(&self) -> bool {
        !self.preset_files.busy()
            && self.state.preset_file_binding().is_some()
            && self.state.local_snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.revision < gge_presets::storage::MAX_REVISIONS
                    && snapshot.profiles.iter().filter(|row| !row.builtin).count()
                        < gge_presets::catalog::MAX_CUSTOM_PROFILES
            })
    }
    fn request_safety_profile(&mut self, _: &mut Context<Self>) {
        if self.safety_confirmation.is_some() || !self.can_create_safety_profile() {
            return;
        }
        let Some(catalog) = self.state.preset_file_binding() else {
            return;
        };
        let Some(sequence) = self.safety_sequence.checked_add(1) else {
            return;
        };
        self.safety_sequence = sequence;
        self.safety_confirmation = Some(SafetyConfirmation { sequence, catalog });
    }
    fn cancel_safety_profile(&mut self, _: &mut Context<Self>) {
        self.safety_confirmation = None;
    }
    fn confirm_safety_profile(&mut self, cx: &mut Context<Self>) {
        // Old confirmation buttons cannot reauthorize a new request after a
        // cancel/reopen or a changed catalogue. The old ButtonBinding also
        // rechecks the exact rendered authority and editor generations.
        let Some(pending) = self.safety_confirmation.take() else {
            self.stale_action = true;
            return;
        };
        if !self.can_create_safety_profile()
            || pending.sequence != self.safety_sequence
            || self.state.preset_file_binding().as_ref() != Some(&pending.catalog)
        {
            self.stale_action = true;
            return;
        }
        // In-process Rust operation via the existing worker and one native
        // CAS. No raw command serialization, runtime call or editor overwrite.
        self.change_local(Operation::CreateSafetyProfileAndSelect, cx);
    }
    fn create_local(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text.clone();
        self.change_local(Operation::Create { name }, cx);
    }
    fn duplicate_local(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            let name = self.name.read(cx).text.clone();
            self.change_local(Operation::Duplicate { profile, name }, cx);
        }
    }
    fn inactive_duplicate_context(&self, cx: &Context<Self>) -> Option<InactiveDuplicateContext> {
        if self.state.runtime_busy()
            || self.preset_files.busy()
            || self.history_preview.busy()
            || self.removal.pending()
            || self.safety_confirmation.is_some()
        {
            return None;
        }
        let snapshot = self.state.confirmed_saved_comparison_snapshot()?;
        let catalogue = self.state.preset_file_binding()?;
        if snapshot.revision >= gge_presets::storage::MAX_REVISIONS
            || snapshot.profiles.iter().filter(|row| !row.builtin).count()
                >= gge_presets::catalog::MAX_CUSTOM_PROFILES
        {
            return None;
        }
        let editor = self.name.read(cx);
        let name = editor.text.clone();
        // Reuse the closed name codec only. No inactive profile document
        // is inferred from this known built-in; actual duplication below
        // asks the existing catalogue CAS to copy the saved source row.
        if gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Natural)
            .and_then(|preset| preset.with_name(&name))
            .is_err()
        {
            return None;
        }
        Some(InactiveDuplicateContext {
            catalogue,
            name,
            name_generation: editor.edit_generation(),
        })
    }

    fn duplicate_inactive_saved(
        &mut self,
        binding: &InactiveDuplicateContext,
        row: &preset_store::ProfileRow,
        cx: &mut Context<Self>,
    ) {
        if self.inactive_duplicate_context(cx).as_ref() != Some(binding)
            || row.id == binding.catalogue.profile
            || !self
                .state
                .confirmed_saved_comparison_snapshot()
                .is_some_and(|snapshot| {
                    snapshot.profiles.iter().find(|r| r.id == row.id) == Some(row)
                })
        {
            self.stale_action = true;
            return;
        }
        self.change_local(
            Operation::Duplicate {
                profile: row.id.clone(),
                name: binding.name.clone(),
            },
            cx,
        );
    }

    fn rename_local(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            let name = self.name.read(cx).text.clone();
            self.change_local(Operation::Rename { profile, name }, cx);
        }
    }
    fn inactive_rename_context(&self, cx: &Context<Self>) -> Option<InactiveRenameContext> {
        let filter = self.profile_filter_binding(cx);
        if !filter.qualified()
            || self.state.runtime_busy()
            || self.preset_files.busy()
            || self.history_preview.busy()
            || self.removal.pending()
            || self.safety_confirmation.is_some()
        {
            return None;
        }
        let snapshot = self.state.confirmed_saved_comparison_snapshot()?;
        let catalogue = self.state.preset_file_binding()?;
        if snapshot.revision >= gge_presets::storage::MAX_REVISIONS {
            return None;
        }
        let editor = self.name.read(cx);
        let name_generation = editor.edit_generation();
        if name_generation == u64::MAX
            || gge_presets::Preset::builtin(gge_presets::BuiltinProfile::Natural)
                .and_then(|preset| preset.with_name(&editor.text))
                .is_err()
        {
            return None;
        }
        // Only the name codec is reused. No inactive profile document was
        // inferred from the built-in; native Rename uses the actual saved ID.
        Some(InactiveRenameContext {
            filter,
            catalogue,
            name: editor.text.clone(),
            name_generation,
        })
    }

    fn rename_inactive_saved(
        &mut self,
        binding: &InactiveRenameContext,
        row: &preset_store::ProfileRow,
        cx: &mut Context<Self>,
    ) {
        if self.inactive_rename_context(cx).as_ref() != Some(binding)
            || !binding.filter.qualified()
            || !binding.filter.matches(row)
            || row.builtin
            || row.id == binding.catalogue.profile
            || row.name == binding.name
            || !self
                .state
                .confirmed_saved_comparison_snapshot()
                .is_some_and(|snapshot| {
                    snapshot.profiles.iter().find(|r| r.id == row.id) == Some(row)
                })
        {
            self.stale_action = true;
            return;
        }
        self.change_local(
            Operation::Rename {
                profile: row.id.clone(),
                name: binding.name.clone(),
            },
            cx,
        );
    }

    fn reset_local(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            self.change_local(Operation::Reset { profile }, cx);
        }
    }
    fn migrate_local(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            self.change_local(Operation::Migrate { profile }, cx);
        }
    }
    fn reset_local_effect(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            self.change_local(
                Operation::ResetEffect {
                    profile,
                    effect: self.local_effect.as_str().to_owned(),
                },
                cx,
            );
        }
    }
    fn history_binding(&self, cx: &Context<Self>) -> Option<history_preview::Binding> {
        let input = self.rollback.read(cx);
        self.state.history_preview_binding(
            input.text.parse::<u16>().ok()?,
            [
                input.edit_generation(),
                self.name.read(cx).edit_generation(),
                self.local_editor.read(cx).edit_generation(),
                self.local_numeric.fields[0].read(cx).edit_generation(),
                self.local_numeric.fields[1].read(cx).edit_generation(),
            ],
        )
    }
    fn retire_history_preview(&mut self, cx: &Context<Self>) -> bool {
        let bound = self.history_binding(cx);
        self.history_preview.retire_if_stale(bound.as_ref())
    }
    fn removal_binding(
        &self,
        profile: &str,
        cx: &Context<Self>,
    ) -> Option<profile_removal::Binding> {
        if self.preset_files.busy() || self.history_preview.busy() {
            return None;
        }
        self.state.removal_binding(
            profile,
            [
                self.name.read(cx).edit_generation(),
                self.rollback.read(cx).edit_generation(),
                self.local_editor.read(cx).edit_generation(),
                self.local_numeric.fields[0].read(cx).edit_generation(),
                self.local_numeric.fields[1].read(cx).edit_generation(),
            ],
        )
    }
    fn retire_removal_preview(&mut self, cx: &Context<Self>) -> bool {
        let current = self
            .removal
            .bound()
            .and_then(|bound| self.removal_binding(&bound.profile, cx));
        self.removal.retire_if_stale(current.as_ref())
    }
    fn request_remove_local(&mut self, profile: &str, cx: &mut Context<Self>) {
        let Some(binding) = self.removal_binding(profile, cx) else {
            self.stale_action = true;
            return;
        };
        let Some(snapshot) = self.state.confirmed_saved_comparison_snapshot().cloned() else {
            return;
        };
        let profile = binding.profile.clone();
        let name = binding.name.clone();
        let Some(ticket) = self.removal.begin(binding) else {
            self.stale_action = true;
            return;
        };
        let expected_profile = profile.clone();
        let work = cx.background_executor().spawn(async move {
            local_data_root().and_then(|root| {
                preset_store::preview_removal_local(&root, &snapshot, &profile, &name)
            })
        });
        cx.spawn(async move |entity, cx| {
            let outcome = work.await;
            let _ = entity.update(cx, |this, cx| {
                let current = this.removal_binding(&expected_profile, cx);
                this.removal.finish(ticket, current.as_ref(), outcome);
                cx.notify();
            });
        })
        .detach();
    }
    fn cancel_remove_local(&mut self, cx: &mut Context<Self>) {
        let current = self
            .removal
            .bound()
            .and_then(|bound| self.removal_binding(&bound.profile, cx));
        if !self.removal.cancel(current.as_ref()) {
            self.retire_removal_preview(cx);
            self.stale_action = true;
        }
    }
    fn confirm_remove_local(&mut self, cx: &mut Context<Self>) {
        let current = self
            .removal
            .bound()
            .and_then(|bound| self.removal_binding(&bound.profile, cx));
        let Some(snapshot) = self.state.confirmed_saved_comparison_snapshot().cloned() else {
            self.retire_removal_preview(cx);
            self.stale_action = true;
            return;
        };
        let Some(preview) = self.removal.confirm(current.as_ref()) else {
            self.stale_action = true;
            return;
        };
        let Some(ticket) = self.state.begin_local() else {
            self.removal.refused_after_admission();
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root()
                .and_then(|root| preset_store::confirm_removal_local(&root, &snapshot, preview))
        });
        self.local_deadline(ticket, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_local(ticket, result, false);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn preview_history(&mut self, cx: &mut Context<Self>) {
        let Some(binding) = self.history_binding(cx) else {
            self.stale_action = true;
            return;
        };
        let Some(snapshot) = self.state.local_snapshot.clone() else {
            return;
        };
        let revision = binding.revision;
        let Some(ticket) = self.history_preview.begin(binding) else {
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root()
                .and_then(|root| preset_store::preview_local(&root, &snapshot, revision))
        });
        cx.spawn(async move |entity, cx| {
            let outcome = work.await;
            let _ = entity.update(cx, |this, cx| {
                let binding = this.history_binding(cx);
                this.history_preview
                    .finish(ticket, binding.as_ref(), outcome);
                cx.notify();
            });
        })
        .detach();
    }
    fn cancel_rollback(&mut self, cx: &mut Context<Self>) {
        let bound = self.history_binding(cx);
        if !self.history_preview.cancel(bound.as_ref()) {
            self.stale_action = true;
        }
    }
    fn confirm_rollback(&mut self, cx: &mut Context<Self>) {
        let bound = self.history_binding(cx);
        let Some(snapshot) = self.state.local_snapshot.clone() else {
            return;
        };
        if snapshot.revision >= gge_presets::storage::MAX_REVISIONS || self.preset_files.busy() {
            self.stale_action = true;
            return;
        }
        let Some(preview) = self.history_preview.confirm(bound.as_ref()) else {
            self.stale_action = true;
            return;
        };
        let Some(ticket) = self.state.begin_local() else {
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root()
                .and_then(|root| preset_store::restore_local(&root, &snapshot, &preview))
        });
        self.local_deadline(ticket, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_local(ticket, result, false);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn save_local(&mut self, cx: &mut Context<Self>) {
        if let Some(profile) = self.active_profile() {
            self.change_local(
                Operation::Save {
                    profile,
                    json: self.state.local_draft.text.clone(),
                },
                cx,
            );
        }
    }
    fn import_local(&mut self, cx: &mut Context<Self>) {
        self.change_local(
            Operation::Import {
                json: self.state.local_draft.text.clone(),
            },
            cx,
        );
    }
    fn choose_preset_file(&mut self, cx: &mut Context<Self>) {
        let Some(binding) = self.state.preset_file_binding() else {
            return;
        };
        let Some(ticket) = self.preset_files.begin_import(binding) else {
            return;
        };
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.label("Выбрать JSON пресета", "Select preset JSON")
                    .into(),
            ),
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let allowed = entity
                        .update(cx, |this, cx| {
                            let allowed = this
                                .preset_files
                                .admit_read(ticket, this.state.preset_file_binding().as_ref());
                            cx.notify();
                            allowed
                        })
                        .unwrap_or(false);
                    if allowed {
                        let path = paths.pop().expect("one exact selected preset");
                        Some(
                            executor
                                .spawn(async move { preset_files::read_selected(&path) })
                                .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(())),
            };
            let _ = entity.update(cx, |this, cx| {
                this.preset_files.finish_import(
                    ticket,
                    this.state.preset_file_binding().as_ref(),
                    result,
                );
                cx.notify();
            });
        })
        .detach();
    }
    fn import_comparison(&self) -> Option<crate::preset_compare::ImportComparison> {
        crate::preset_compare::ImportComparison::current(&self.state, &self.preset_files)
    }

    fn import_preset_file(
        &mut self,
        rendered: &crate::preset_compare::ImportBinding,
        cx: &mut Context<Self>,
    ) {
        if self.local_editor.read(cx).text != self.state.local_draft.text
            || !self
                .import_comparison()
                .as_ref()
                .and_then(|review| review.admission())
                .is_some_and(|current| rendered.matches(current))
        {
            self.stale_action = true;
            return; // A refusal before a local lease never consumes the Ready file.
        }
        let Some(snapshot) = self.state.confirmed_saved_comparison_snapshot().cloned() else {
            self.stale_action = true;
            return;
        };
        // Admit the actual one local lease before consuming the exact already
        // qualified candidate. No asynchronous work or UI event has intervened.
        let Some(ticket) = self.state.begin_local() else {
            self.stale_action = true;
            return;
        };
        let Some(json) = self.preset_files.take_import(Some(rendered.catalogue())) else {
            self.state
                .finish_local(ticket, Err(LocalError::Invalid), false);
            self.stale_action = true;
            return;
        };
        let request = EditRequest::for_snapshot(&snapshot, Operation::Import { json });
        // Same native catalogue CAS as raw Import as new, never Save/rename/
        // select or load into the active profile's editor.
        self.start_local_change(ticket, request, false, cx);
        if !self.state.local_busy() {
            self.preset_files.refuse_request();
        }
    }
    fn inactive_saved_binding(&self, row: &preset_store::ProfileRow) -> Option<InactiveBinding> {
        if self.state.runtime_busy()
            || self.history_preview.busy()
            || self.removal.pending()
            || self.safety_confirmation.is_some()
        {
            return None;
        }
        let receipt = self.state.confirmed_saved_comparison_snapshot()?;
        let catalogue = self.state.preset_file_binding()?;
        if receipt.mode != "catalog"
            || row.id == catalogue.profile
            || receipt.profiles.iter().find(|r| r.id == row.id) != Some(row)
        {
            return None;
        }
        Some(InactiveBinding {
            catalogue,
            row: row.clone(),
            rows: receipt.profiles.clone(),
            active_current: receipt.current_json.clone()?,
            active_original: receipt.original_json.clone()?,
        })
    }

    fn current_inactive_saved_binding(&self) -> Option<InactiveBinding> {
        self.preset_files
            .inactive_bound()
            .and_then(|bound| self.inactive_saved_binding(&bound.row))
    }

    fn review_inactive_saved(&mut self, rendered: &InactiveBinding, cx: &mut Context<Self>) {
        if self.inactive_saved_binding(&rendered.row).as_ref() != Some(rendered) {
            self.stale_action = true;
            return;
        }
        let Some(expected) = self.state.confirmed_saved_comparison_snapshot().cloned() else {
            self.stale_action = true;
            return;
        };
        let row = rendered.row.clone();
        let Some(ticket) = self.preset_files.begin_inactive(rendered.clone()) else {
            self.stale_action = true;
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root()
                .and_then(|root| preset_store::preview_inactive_saved_local(&root, &expected, &row))
        });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                let current = this.current_inactive_saved_binding();
                this.preset_files
                    .finish_inactive(ticket, current.as_ref(), result);
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_inactive_saved(&mut self, _: &mut Context<Self>) {
        if !self.preset_files.cancel_inactive() {
            self.stale_action = true;
        }
    }

    fn save_inactive_preset_file(
        &mut self,
        rendered: &InactiveBinding,
        reviewed: &std::sync::Arc<preset_store::InactiveSavedPreview>,
        source: SavedSource,
        cx: &mut Context<Self>,
    ) {
        if self.inactive_saved_binding(&rendered.row).as_ref() != Some(rendered)
            || !reviewed.matches_binding(rendered)
        {
            self.stale_action = true;
            return;
        }
        let Some(expected) = self.state.confirmed_saved_comparison_snapshot().cloned() else {
            self.stale_action = true;
            return;
        };
        let Some(file) = PresetFile::from_saved(reviewed.file(source).text()) else {
            self.stale_action = true;
            return;
        };
        let Some(ticket) = self
            .preset_files
            .begin_inactive_export(rendered, source, reviewed)
        else {
            self.stale_action = true;
            return;
        };
        self.prompt_preset_export(
            ticket,
            file,
            source,
            Some(InactivePresetExport {
                binding: rendered.clone(),
                reviewed: reviewed.clone(),
                expected,
            }),
            cx,
        );
    }

    fn saved_preset_file(&self, source: SavedSource) -> Option<PresetFile> {
        self.state.preset_file_binding()?;
        let snapshot = self.state.local_snapshot.as_ref()?;
        let text = match source {
            SavedSource::Current => snapshot.current_json.as_deref(),
            SavedSource::Original => snapshot.original_json.as_deref(),
        }?;
        PresetFile::from_saved(text)
    }
    /// Only the actual explicitly selected candidate; no automatic discovery
    /// or path scan. A busy/ambiguous selection is not evidence of disjointness.
    fn preset_export_game_root(
        &self,
    ) -> Result<Option<std::sync::Arc<gge_installer::discovery::Candidate>>, ()> {
        if self.diagnostics.busy() {
            return Err(());
        }
        match self.diagnostics.selected() {
            Some(index) => self.diagnostics.candidate(index).map(Some).ok_or(()),
            None => Ok(None),
        }
    }
    fn save_preset_file(&mut self, source: SavedSource, cx: &mut Context<Self>) {
        let Some(binding) = self.state.preset_file_binding() else {
            return;
        };
        let Some(file) = self.saved_preset_file(source) else {
            return;
        };
        let Some(ticket) = self.preset_files.begin_export(binding) else {
            return;
        };
        self.prompt_preset_export(ticket, file, source, None, cx);
    }

    fn prompt_preset_export(
        &mut self,
        ticket: preset_files::Ticket,
        file: PresetFile,
        source: SavedSource,
        inactive: Option<InactivePresetExport>,
        cx: &mut Context<Self>,
    ) {
        let game_binding = self.diagnostics.binding();
        let Ok(game_root) = self.preset_export_game_root() else {
            self.preset_files.finish_export(
                ticket,
                self.state.preset_file_binding().as_ref(),
                ReportStatus::Refused,
            );
            return;
        };
        let Ok(directory) = known_folder(&FOLDERID_Documents) else {
            self.preset_files.finish_export(
                ticket,
                self.state.preset_file_binding().as_ref(),
                ReportStatus::Refused,
            );
            return;
        };
        let filename = match (inactive.is_some(), source) {
            (false, SavedSource::Current) => "gge-preset.json",
            (false, SavedSource::Original) => "gge-preset-original.json",
            (true, SavedSource::Current) => "gge-inactive-preset.json",
            (true, SavedSource::Original) => "gge-inactive-preset-original.json",
        };
        let prompt = cx.prompt_for_new_path(&directory, Some(filename));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let outcome = match prompt.await {
                Ok(Ok(Some(path))) => {
                    let allowed = entity
                        .update(cx, |this, cx| {
                            let same_game =
                                match (this.preset_export_game_root(), game_root.as_ref()) {
                                    (Ok(None), None) => true,
                                    (Ok(Some(current)), Some(expected)) => {
                                        std::sync::Arc::ptr_eq(&current, expected)
                                    }
                                    _ => false,
                                };
                            let exact_game =
                                this.diagnostics.binding() == game_binding && same_game;
                            let allowed = exact_game
                                && if let Some(inactive) = inactive.as_ref() {
                                    let current =
                                        this.inactive_saved_binding(&inactive.binding.row);
                                    current.as_ref() == Some(&inactive.binding)
                                        && inactive.reviewed.matches_binding(&inactive.binding)
                                        && file.bytes() == inactive.reviewed.file(source).bytes()
                                        && this.preset_files.admit_inactive_write(
                                            ticket,
                                            current.as_ref(),
                                            source,
                                            &inactive.reviewed,
                                        )
                                } else {
                                    this.saved_preset_file(source)
                                        .is_some_and(|current| current.bytes() == file.bytes())
                                        && this.preset_files.admit_write(
                                            ticket,
                                            this.state.preset_file_binding().as_ref(),
                                        )
                                };
                            cx.notify();
                            allowed
                        })
                        .unwrap_or(false);
                    if allowed {
                        executor
                            .spawn(async move {
                                // A fresh existing-only read of the exact full
                                // canonical logical source before the old writer.
                                if let Some(inactive) = inactive
                                    && local_data_root()
                                        .and_then(|root| {
                                            preset_store::requalify_inactive_saved_local(
                                                &root,
                                                &inactive.expected,
                                                &inactive.reviewed,
                                            )
                                        })
                                        .is_err()
                                {
                                    return ReportStatus::Refused;
                                }
                                // Re-observe the actual Known Folder immediately
                                // before creation, then the anchored writer pins it.
                                if known_folder(&FOLDERID_Documents).ok().as_ref()
                                    != Some(&directory)
                                {
                                    return ReportStatus::Refused;
                                }
                                crate::diagnostic_export::write_preset_new(
                                    &path,
                                    &directory,
                                    game_root.as_deref(),
                                    &file,
                                )
                            })
                            .await
                    } else {
                        ReportStatus::Refused
                    }
                }
                Ok(Ok(None)) => ReportStatus::Canceled,
                _ => ReportStatus::Refused,
            };
            let _ = entity.update(cx, |this, cx| {
                this.preset_files.finish_export(
                    ticket,
                    this.state.preset_file_binding().as_ref(),
                    outcome,
                );
                cx.notify();
            });
        })
        .detach();
    }
    fn keep_local_draft(&mut self, cx: &mut Context<Self>) {
        if self.local_editor.read(cx).text != self.state.local_draft.text
            || !self.state.keep_local_draft()
        {
            self.stale_action = true;
            return;
        }
        self.sync_editors(cx);
    }
    fn replacement_editor(&self, kind: DraftReplacementKind) -> &Entity<Editor> {
        if kind.is_local() {
            &self.local_editor
        } else {
            &self.runtime_editor
        }
    }

    fn replacement_dirty(&self, kind: DraftReplacementKind) -> bool {
        if kind.is_local() {
            self.state.local_draft.dirty
        } else {
            self.state.runtime.draft.dirty
        }
    }

    /// The clean path keeps its existing one-click admission. Dirty input
    /// requires the separate current-source and exact edit-generation proof.
    fn can_replace_draft(&self, kind: DraftReplacementKind, cx: &Context<Self>) -> bool {
        if !self.replacement_dirty(kind) {
            return true;
        }
        let editor = self.replacement_editor(kind).read(cx);
        self.draft_replacement_sequence != u64::MAX
            && self
                .state
                .can_review_draft_replacement(kind, &editor.text, editor.edit_generation())
    }

    fn review_draft_replacement(&mut self, kind: DraftReplacementKind, cx: &mut Context<Self>) {
        self.draft_replacement = None;
        let editor = self.replacement_editor(kind).read(cx);
        let review =
            self.state
                .review_draft_replacement(kind, &editor.text, editor.edit_generation());
        if let (Some(review), Some(sequence)) =
            (review, self.draft_replacement_sequence.checked_add(1))
        {
            self.draft_replacement_sequence = sequence;
            self.draft_replacement = Some(review);
        } else {
            self.stale_action = true;
        }
    }

    fn retire_draft_replacement(&mut self, cx: &Context<Self>) -> bool {
        let stale = self.draft_replacement.as_ref().is_some_and(|review| {
            let editor = self.replacement_editor(review.kind()).read(cx);
            !self
                .state
                .matches_draft_replacement(review, &editor.text, editor.edit_generation())
        });
        if stale {
            self.draft_replacement = None;
        }
        stale
    }

    fn confirm_draft_replacement(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.draft_replacement.take() else {
            self.stale_action = true;
            return;
        };
        let editor = self.replacement_editor(review.kind()).clone();
        let field = editor.read(cx);
        if self
            .state
            .confirm_draft_replacement(review, &field.text, field.edit_generation())
        {
            self.sync_editors(cx);
        } else {
            self.stale_action = true;
        }
    }

    fn cancel_draft_replacement(&mut self, _: &mut Context<Self>) {
        self.draft_replacement = None;
    }

    fn draft_replacement_panel(&self, local: bool, cx: &Context<Self>) -> impl IntoElement {
        let (review_id, confirm_id, cancel_id) = if local {
            (
                "preset-replace-draft-review",
                "preset-replace-draft-confirm",
                "preset-replace-draft-cancel",
            )
        } else {
            (
                "lab-replace-draft-review",
                "lab-replace-draft-confirm",
                "lab-replace-draft-cancel",
            )
        };
        let message = match self.draft_replacement.as_ref().map(DraftReplacement::kind) {
            Some(DraftReplacementKind::LocalSaved) => self.label(
                "Заменить несохранённый черновик текущим сохранённым профилем? Изменения черновика будут потеряны. Файл не изменится.",
                "Replace the unsaved draft with the currently saved profile? Draft changes will be lost. The file will not change.",
            ),
            Some(DraftReplacementKind::RuntimeCurrent) => self.label(
                "Заменить несохранённое намерение текущим подтверждённым JSON стенда? Изменения черновика будут потеряны. Ничего не отправляется runtime.",
                "Replace unsaved intent with the current confirmed lab JSON? Draft changes will be lost. Nothing is sent to runtime.",
            ),
            Some(DraftReplacementKind::RuntimeLocalSaved) => self.label(
                "Заменить несохранённое намерение текущим сохранённым локальным профилем v2? Изменения черновика будут потеряны. Ничего не отправляется runtime.",
                "Replace unsaved intent with the currently saved local v2 profile? Draft changes will be lost. Nothing is sent to runtime.",
            ),
            None => "",
        };
        panel().child(status(review_id, message)).child(
            row()
                .child(self.button(
                    confirm_id,
                    self.label("Заменить черновик", "Confirm replace draft"),
                    true,
                    Self::confirm_draft_replacement,
                    cx,
                ))
                .child(self.button(
                    cancel_id,
                    self.label("Отмена · сохранить черновик", "Cancel · keep draft"),
                    true,
                    Self::cancel_draft_replacement,
                    cx,
                )),
        )
    }

    fn use_saved(&mut self, cx: &mut Context<Self>) {
        if self.state.local_draft.dirty {
            self.review_draft_replacement(DraftReplacementKind::LocalSaved, cx);
            return;
        }
        self.state.load_local_draft();
        self.sync_editors(cx);
    }
    fn use_runtime(&mut self, cx: &mut Context<Self>) {
        if self.state.runtime.draft.dirty {
            self.review_draft_replacement(DraftReplacementKind::RuntimeCurrent, cx);
            return;
        }
        self.state.runtime.load_draft(None);
        self.sync_editors(cx);
    }
    fn use_local_runtime(&mut self, cx: &mut Context<Self>) {
        if self.state.runtime.draft.dirty {
            self.review_draft_replacement(DraftReplacementKind::RuntimeLocalSaved, cx);
            return;
        }
        if let Some(text) = self
            .state
            .local_snapshot
            .as_ref()
            .and_then(|s| s.current_json.clone())
            && gge_ipc::protocol::ConfigDocument::from_json(text.as_bytes()).is_ok()
        {
            self.state.runtime.load_draft(Some(text));
            self.sync_editors(cx);
        }
    }
    fn apply_runtime(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.state.runtime.target() else {
            return;
        };
        let request = runtime_live::ApplyRequest::new(
            target.session.clone(),
            target.revision.clone(),
            self.state.runtime.draft.text.clone(),
        );
        let Some(ticket) = self.state.begin_runtime(RuntimeAction::Apply) else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { runtime_live::apply(request) });
        self.runtime_deadline(ticket, 16, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_ack(ticket, &target, result);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn capture_runtime(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.state.runtime.target() else {
            return;
        };
        let Some(local) = self.state.capture_target() else {
            return;
        };
        let Some(target_local) = self
            .state
            .local_snapshot
            .as_ref()
            .and_then(RuntimeSaveTarget::for_snapshot)
        else {
            return;
        };
        let request = runtime_live::SaveRequest::new(
            target.session.clone(),
            target.revision.clone(),
            target_local,
        );
        let Some(ticket) = self.state.begin_runtime(RuntimeAction::Capture) else {
            return;
        };
        let work = cx.background_executor().spawn(async move {
            local_data_root()
                .map_err(|_| runtime_live::BridgeError::LocalUnavailable)
                .and_then(|root| runtime_live::save(&root, request))
        });
        self.runtime_deadline(ticket, 16, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_capture(ticket, &target, &local, result);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn scan_games(&mut self, cx: &mut Context<Self>) {
        let Some(ticket) = self.diagnostics.start() else {
            return;
        };
        let work = cx
            .background_executor()
            .spawn(async move { gge_installer::discovery::discover_windows() });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.diagnostics.accept_scan(ticket, result);
                cx.notify();
            });
        })
        .detach();
    }
    fn choose_game(&mut self, cx: &mut Context<Self>) {
        let Some(ticket) = self.diagnostics.start() else {
            return;
        };
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.label("Выбрать папку GTA V", "Select GTA V folder")
                    .into(),
            ),
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let selected = prompt
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| {
                    if paths.len() == 1 {
                        paths.into_iter().next()
                    } else {
                        None
                    }
                });
            if let Some(path) = selected {
                let result = executor
                    .spawn(async move { gge_installer::discovery::manual_candidate(&path) })
                    .await;
                let _ = entity.update(cx, |this, cx| {
                    this.diagnostics.accept_manual(ticket, result);
                    cx.notify();
                });
            } else {
                let _ = entity.update(cx, |this, cx| {
                    this.diagnostics.cancel(ticket);
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn toggle_release_preflight(&mut self, _: &mut Context<Self>) {
        self.show_release_preflight = !self.show_release_preflight;
        if !self.show_release_preflight {
            self.release.invalidate();
        }
    }
    fn choose_release_artifact(&mut self, cx: &mut Context<Self>) {
        if !self.show_release_preflight || self.diagnostics.busy() {
            return;
        }
        let role = self.release.role();
        let editor = self.release_receipt.read(cx);
        let Some(expected) = release_preflight::expected(role, &editor.text) else {
            return;
        };
        let Some(ticket) = self.release.begin(editor.edit_generation()) else {
            return;
        };
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.label("Выбрать файл выпуска", "Select release artifact")
                    .into(),
            ),
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let selected = prompt
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| {
                    if paths.len() == 1 {
                        paths.into_iter().next()
                    } else {
                        None
                    }
                });
            let admitted = entity
                .update(cx, |this, cx| {
                    let edit = this.release_receipt.read(cx).edit_generation();
                    if selected.is_some()
                        && this.show_release_preflight
                        && this.release.may_read(ticket, edit)
                    {
                        true
                    } else {
                        this.release.finish(ticket, edit, ReleaseOutcome::Cancelled);
                        cx.notify();
                        false
                    }
                })
                .ok()
                == Some(true);
            if !admitted {
                return;
            }
            let Some(path) = selected else {
                return;
            };
            let outcome = executor
                .spawn(async move { release_preflight::inspect(&path, expected) })
                .await;
            let _ = entity.update(cx, |this, cx| {
                let edit = this.release_receipt.read(cx).edit_generation();
                this.release.finish(ticket, edit, outcome);
                cx.notify();
            });
        })
        .detach();
    }
    fn inspect_game(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(candidate) = self.diagnostics.candidate(index) else {
            return;
        };
        let Some(ticket) = self.diagnostics.start() else {
            return;
        };
        let expected = candidate.clone();
        let work = cx
            .background_executor()
            .spawn(async move { gge_installer::inspect::preflight_selected(&candidate, None) });
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.diagnostics
                    .accept_inspection(ticket, index, &expected, result);
                cx.notify();
            });
        })
        .detach();
    }
    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        // Native status belongs to this process; never convert it into connection or installation evidence.
        if let Some(i) = self.diagnostics.selected() {
            self.inspect_game(i, cx);
        } else {
            cx.notify();
        }
    }
    fn connect(&mut self, cx: &mut Context<Self>) {
        self.query_runtime(false, cx);
    }
    fn refresh_runtime(&mut self, cx: &mut Context<Self>) {
        self.query_runtime(true, cx);
    }
    fn query_runtime(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let expected = if refresh {
            self.state
                .runtime
                .current
                .as_ref()
                .map(|c| c.session.clone())
        } else {
            None
        };
        if refresh && expected.is_none() {
            return;
        }
        let Some(ticket) = self.state.begin_runtime(if refresh {
            RuntimeAction::Refresh
        } else {
            RuntimeAction::Connect
        }) else {
            return;
        };
        let query = expected.clone();
        let work = cx.background_executor().spawn(async move {
            match query {
                Some(session) => runtime_live::refresh(&session),
                None => runtime_live::connect(),
            }
        });
        self.runtime_deadline(ticket, 26, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_query(ticket, expected.as_deref(), result);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn read_owned_gpu_metrics(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.state.runtime.target() else {
            return;
        };
        let frame_floor = self.state.runtime.known_gpu_frame_floor(&target);
        let Some(ticket) = self.state.begin_runtime(RuntimeAction::ReadGpuMetrics) else {
            return;
        };
        let expected = target.clone();
        let work = cx
            .background_executor()
            .spawn(async move { runtime_live::read_owned_gpu(target, frame_floor) });
        self.runtime_deadline(ticket, 8, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_gpu_metrics(ticket, &expected, result);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn read_advanced_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.state.runtime.target() else {
            return;
        };
        let Some(ticket) = self.state.begin_runtime(RuntimeAction::Diagnostics) else {
            return;
        };
        let expected = target.clone();
        let work = cx
            .background_executor()
            .spawn(async move { runtime_live::collect_diagnostics(target) });
        self.runtime_deadline(ticket, 26, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_diagnostics(ticket, &expected, result);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn copy_advanced_diagnostics(&mut self, cx: &mut Context<Self>) {
        if let Some(report) = self.state.copy_diagnostics() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(report.text().to_owned()));
        }
    }
    fn save_advanced_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Ok(directory) = known_folder(&FOLDERID_Documents) else {
            if self.state.can_export_diagnostics() {
                self.state.advanced.status = ReportStatus::Refused;
            }
            return;
        };
        let Some(ticket) = self.state.begin_runtime(RuntimeAction::ExportDiagnostics) else {
            return;
        };
        let prompt = cx.prompt_for_new_path(&directory, Some("gge-diagnostics.json"));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let outcome = match prompt.await {
                Ok(Ok(Some(path))) => {
                    let report = entity
                        .update(cx, |this, cx| {
                            let report = this.state.begin_diagnostic_write(ticket);
                            if report.is_some() {
                                this.runtime_deadline(ticket, 16, cx);
                                cx.notify();
                            }
                            report
                        })
                        .ok()
                        .flatten();
                    match report {
                        Some(report) => {
                            executor
                                .spawn(async move {
                                    crate::diagnostic_export::write_new(&path, &report)
                                })
                                .await
                        }
                        None => ReportStatus::Canceled,
                    }
                }
                Ok(Ok(None)) => ReportStatus::Canceled,
                _ => ReportStatus::Refused,
            };
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_diagnostic_export(ticket, outcome);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn import_lab_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Some(ticket) = self.lab_diagnostics.begin_import() else {
            return;
        };
        // A new/failed/canceled import cannot reuse an old export filename
        // or a rendered native input callback from the previous report.
        self.imported_lab_name.update(cx, |field, cx| {
            field.load("", self.lab_diagnostics.binding().0, cx);
        });
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.label(
                    "Выбрать JSON отдельного стенда",
                    "Select standalone lab JSON",
                )
                .into(),
            ),
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let admitted = entity
                        .update(cx, |this, cx| {
                            let admitted = this.show_advanced_diagnostics
                                && this.lab_diagnostics.admit_read(ticket);
                            cx.notify();
                            admitted
                        })
                        .unwrap_or(false);
                    if admitted {
                        let selected = paths.pop().expect("one exact selected path");
                        Some(
                            executor
                                .spawn(async move { lab_diagnostics::read_selected(&selected) })
                                .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(())),
            };
            let _ = entity.update(cx, |this, cx| {
                this.lab_diagnostics.finish_import(ticket, result);
                cx.notify();
            });
        })
        .detach();
    }
    fn import_memory_diagnostics(&mut self, cx: &mut Context<Self>) {
        let Some(ticket) = self.lab_diagnostics.begin_memory_import() else {
            return;
        };
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.label(
                    "Выбрать JSON памяти отдельного стенда",
                    "Select standalone memory JSON",
                )
                .into(),
            ),
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                    let admitted = entity
                        .update(cx, |this, cx| {
                            let admitted = this.show_advanced_diagnostics
                                && this.lab_diagnostics.admit_memory_read(ticket);
                            cx.notify();
                            admitted
                        })
                        .unwrap_or(false);
                    if admitted {
                        let selected = paths.pop().expect("one exact selected path");
                        Some(
                            executor
                                .spawn(
                                    async move { lab_diagnostics::read_memory_selected(&selected) },
                                )
                                .await,
                        )
                    } else {
                        None
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some(Err(())),
            };
            let _ = entity.update(cx, |this, cx| {
                let result = if this.show_advanced_diagnostics {
                    result
                } else {
                    None
                };
                this.lab_diagnostics.finish_memory_import(ticket, result);
                cx.notify();
            });
        })
        .detach();
    }
    fn copy_imported_lab(&mut self, cx: &mut Context<Self>) {
        if let Some(report) = self.lab_diagnostics.copy() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(report.text().to_owned()));
        }
    }
    fn copy_imported_timing_csv(&mut self, cx: &mut Context<Self>) {
        if let Some(csv) = self.lab_diagnostics.copy_timing_csv() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(csv));
        }
    }
    fn save_imported_lab(&mut self, cx: &mut Context<Self>) {
        let Ok(directory) = known_folder(&FOLDERID_Documents) else {
            if self.lab_diagnostics.can_export() {
                self.lab_diagnostics.status = LabStatus::Refused;
            }
            return;
        };
        let Some(ticket) = self.lab_diagnostics.begin_export() else {
            return;
        };
        let prompt = cx.prompt_for_new_path(&directory, Some("gge-imported-lab.json"));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let outcome = match prompt.await {
                Ok(Ok(Some(path))) => {
                    let report = entity
                        .update(cx, |this, cx| {
                            let report = if this.show_advanced_diagnostics {
                                this.lab_diagnostics.admit_write(ticket)
                            } else {
                                None
                            };
                            cx.notify();
                            report
                        })
                        .ok()
                        .flatten();
                    match report {
                        Some(report) => {
                            executor
                                .spawn(async move {
                                    crate::diagnostic_export::write_new(&path, &report)
                                })
                                .await
                        }
                        None => ReportStatus::Canceled,
                    }
                }
                Ok(Ok(None)) => ReportStatus::Canceled,
                _ => ReportStatus::Refused,
            };
            let _ = entity.update(cx, |this, cx| {
                this.lab_diagnostics.finish_export(ticket, outcome);
                cx.notify();
            });
        })
        .detach();
    }
    fn save_imported_lab_documents(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit_imported_lab_name() {
            return;
        }
        let Some(name) =
            lab_diagnostics::DocumentName::parse(&self.imported_lab_name.read(cx).text)
        else {
            return;
        };
        let selected = match self.diagnostics.selected() {
            Some(index) => match self.diagnostics.candidate(index) {
                Some(candidate) => Some(candidate),
                None => {
                    self.lab_diagnostics.status = LabStatus::Refused;
                    return;
                }
            },
            None => None,
        };
        let Some(documents) = current_documents_path()
            .and_then(|path| gge_installer::native::NativeRoot::open(&path).ok())
        else {
            self.lab_diagnostics.status = LabStatus::Refused;
            return;
        };
        let Some(ticket) = self.lab_diagnostics.begin_export() else {
            return;
        };
        let Some(report) = self.lab_diagnostics.admit_write(ticket) else {
            self.lab_diagnostics
                .finish_export(ticket, ReportStatus::Refused);
            return;
        };
        // Explicit click admits exactly the currently bound report and name.
        // Immutable selected candidate and pinned Documents root travel with
        // the worker; no later editor/selection may retarget the write.
        let work = cx.background_executor().spawn(async move {
            crate::diagnostic_export::write_imported_documents_new(
                &documents,
                &name,
                &report,
                selected.as_deref(),
            )
        });
        cx.spawn(async move |entity, cx| {
            let outcome = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.lab_diagnostics.finish_export(ticket, outcome);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn save_imported_csv_documents(&mut self, cx: &mut Context<Self>) {
        if !self.can_edit_imported_lab_name() {
            return;
        }
        let Some(name) =
            lab_diagnostics::CsvDocumentName::parse(&self.imported_lab_name.read(cx).text)
        else {
            return;
        };
        let selected = match self.diagnostics.selected() {
            Some(index) => match self.diagnostics.candidate(index) {
                Some(candidate) => Some(candidate),
                None => {
                    self.lab_diagnostics.status = LabStatus::Refused;
                    return;
                }
            },
            None => None,
        };
        let Some(documents) = current_documents_path()
            .and_then(|path| gge_installer::native::NativeRoot::open(&path).ok())
        else {
            self.lab_diagnostics.status = LabStatus::Refused;
            return;
        };
        let Some(ticket) = self.lab_diagnostics.begin_csv_export() else {
            return;
        };
        let Some(report) = self.lab_diagnostics.admit_csv_write(ticket) else {
            self.lab_diagnostics
                .finish_csv_export(ticket, ReportStatus::Refused);
            return;
        };
        // One explicit bound gesture owns exactly this typed CSV, filename
        // extension, actual Documents root and selected candidate. A later
        // editor/report/selection change cannot retarget this worker.
        let work = cx.background_executor().spawn(async move {
            crate::diagnostic_export::write_imported_csv_documents_new(
                &documents,
                &name,
                &report,
                selected.as_deref(),
            )
        });
        cx.spawn(async move |entity, cx| {
            let outcome = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.lab_diagnostics.finish_csv_export(ticket, outcome);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn runtime_deadline(&mut self, ticket: state::Ticket, secs: u64, cx: &mut Context<Self>) {
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(secs));
        cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| {
                if this.state.expire_runtime(ticket) {
                    this.configure_editors(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn disconnect(&mut self, _: &mut Context<Self>) {
        self.state.disconnect();
    }
    fn reset_effect(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.state.runtime.target() else {
            return;
        };
        let effect = self.runtime_effect;
        let Some(ticket) = self.state.begin_runtime(RuntimeAction::Reset(effect)) else {
            return;
        };
        let work_target = target.clone();
        let work = cx.background_executor().spawn(async move {
            runtime_live::reset(runtime_live::ResetRequest::new(
                work_target.session,
                work_target.revision,
                effect,
            ))
        });
        self.runtime_deadline(ticket, 16, cx);
        cx.spawn(async move |entity, cx| {
            let result = work.await;
            let _ = entity.update(cx, |this, cx| {
                this.state.finish_ack(ticket, &target, result);
                this.sync_editors(cx);
                this.configure_editors(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
fn heading(id: &'static str, label: &'static str) -> impl IntoElement {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(label)
        .text_lg()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(label)
}
fn status(id: &'static str, label: impl Into<SharedString>) -> impl IntoElement {
    let label = label.into();
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Status)
        .aria_label(label.clone())
        .text_color(rgb(0xbacdcb))
        .child(label)
}
fn panel() -> gpui::Div {
    div()
        .p_4()
        .rounded_lg()
        .bg(rgb(0x1b2b30))
        .border_1()
        .border_color(rgb(0x2d464b))
        .flex()
        .flex_col()
        .gap_3()
}
fn row() -> gpui::Div {
    div().flex().flex_wrap().gap_2().items_center()
}
fn field_label(label: &str) -> impl IntoElement {
    div()
        .text_sm()
        .text_color(rgb(0xa6c0bf))
        .child(label.to_owned())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadonlyJsonSource {
    PresetFile,
    LocalCurrent,
    LocalOriginal,
    RecoveryCurrent,
    RecoveryOriginal,
}
impl ReadonlyJsonSource {
    fn id(self) -> &'static str {
        match self {
            Self::PresetFile => "preset-file-source",
            Self::LocalCurrent => "local-current",
            Self::LocalOriginal => "local-original",
            Self::RecoveryCurrent => "recovery-current",
            Self::RecoveryOriginal => "recovery-original",
        }
    }
}
fn readonly_json(
    source: ReadonlyJsonSource,
    title: &str,
    text: &str,
    english: bool,
    cx: &Context<Desktop>,
    desktop: &Desktop,
) -> impl IntoElement {
    let id = source.id();
    let value = text.to_owned();
    div()
        .id(SharedString::from(id.to_owned()))
        .flex()
        .flex_col()
        .gap_1()
        .child(field_label(title))
        .child(
            div()
                .id(SharedString::from(format!("{id}-value")))
                .overflow_scroll()
                .max_h(px(150.))
                .p_2()
                .bg(rgb(0x10191d))
                .font_family("Consolas")
                .text_size(px(12.))
                .child(text.to_owned()),
        )
        .child(desktop.button(
            format!("{id}-copy"),
            if english {
                "Copy JSON"
            } else {
                "Копировать JSON"
            },
            !value.is_empty(),
            move |this, cx| this.copy_readonly_json(source, &value, cx),
            cx,
        ))
}
fn history_json_view(id: &'static str, title: &str, text: &str) -> impl IntoElement {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(title.to_owned())
        .flex()
        .flex_col()
        .gap_1()
        .child(field_label(title))
        .child(
            div()
                .id(SharedString::from(format!("{id}-value")))
                .overflow_scroll()
                .max_h(px(150.))
                .p_2()
                .bg(rgb(0x10191d))
                .font_family("Consolas")
                .text_size(px(12.))
                .child(text.to_owned()),
        )
}
impl Desktop {
    fn effects(
        &self,
        id: &'static str,
        selected: gge_presets::EffectId,
        enabled: bool,
        is_runtime: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        row()
            .id(id)
            .role(Role::Group)
            .aria_label(self.label("Эффект", "Effect"))
            .children(gge_presets::EffectId::ALL.into_iter().map(|effect| {
                let label = format!(
                    "{}{}",
                    effect.as_str(),
                    if effect == selected { " ✓" } else { "" }
                );
                self.button(
                    format!("{id}-{}", effect.as_str()),
                    label,
                    enabled,
                    move |this, _| {
                        if is_runtime {
                            this.runtime_effect = effect
                        } else {
                            this.local_effect = effect
                        }
                    },
                    cx,
                )
            }))
    }
    fn parameter_panel(&self, scope: Scope, cx: &Context<Self>) -> impl IntoElement {
        let (prefix, effect, help, reset) = match scope {
            Scope::Local => ("preset-parameter", self.local_effect,
                self.label("Меняет только черновик. Сохраните выбранный профиль явно. Сброс поля — из исходного профиля.", "Edits the draft only. Explicitly save the selected profile. Reset a field from the original profile."),
                self.label("Сбросить поле по исходному", "Reset field to original")),
            Scope::Runtime => ("lab-parameter", self.runtime_effect,
                self.label("Меняет только черновик привязанной ревизии стенда. Отправьте намерение явно; ожидайте точную квитанцию. Сброс поля — из текущего JSON стенда.", "Edits only the draft bound to the lab revision. Explicitly send intent and await the exact acknowledgement. Reset a field from current lab JSON."),
                self.label("Сбросить поле по текущему", "Reset field to current")),
        };
        let title = self.label("Параметры запроса v2", "Requested v2 settings");
        let mut group = div().id(prefix).accessibility_id(prefix).role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1()
            .child(title).child(help)
            .child(self.label("Стоимость GPU / FPS / VRAM: нет связанного замера. Доступность не меняется черновиком.", "GPU cost / FPS / VRAM: no linked measurement. A draft does not change availability."));
        let view = match self.state.parameter_view(scope) {
            Ok(view) => view,
            Err(reason) => return group.child(reason.label(self.english)),
        };
        let writable = view.writable();
        if !writable {
            group = group.child(Reason::Builtin.label(self.english));
        }
        let settings = [
            Setting::Master,
            Setting::Tier,
            Setting::Look,
            Setting::BudgetMode,
            Setting::TargetExtraGpuMs,
            Setting::MaxVramMib,
            Setting::Enabled(effect),
        ]
        .into_iter()
        .chain(Setting::parameters(effect).iter().copied());
        for setting in settings {
            let Some(value) = view.preset.setting(setting) else {
                continue;
            };
            let field = parameter_controls::field(setting, self.english);
            let id = format!("{prefix}-{}", field.id);
            let value_id = SharedString::from(format!("{id}-value"));
            let label = format!(
                "{} · {}: {}",
                field.name,
                self.label("Запрошено", "Requested"),
                parameter_controls::value_label(value, self.english)
            );
            let mut field_row = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .id(value_id.clone())
                        .accessibility_id(value_id)
                        .role(Role::Group)
                        .aria_label(label.clone())
                        .child(label),
                )
                .child(field.description);
            let mut options = row();
            if writable && let Some(input) = self.numeric_editors(scope).field(setting) {
                let parsed = setting.parse_numeric_text(&input.read(cx).text);
                let bound = self
                    .numeric_editors(scope)
                    .binding
                    .as_ref()
                    .is_some_and(|binding| {
                        self.numeric_source(scope, cx)
                            .is_some_and(|(current, _)| current == *binding)
                    });
                field_row = field_row.child(input.clone()).child(self.label(
                    "Введите точное число и внесите в черновик. Незавершённый ввод сбрасывается при изменении исходного черновика.",
                    "Enter an exact number and set it in the draft. Pending input reloads when the source draft changes.",
                ));
                if parsed.is_none() {
                    field_row = field_row.child(self.label(
                        "Некорректное число: проверьте диапазон и единицы.",
                        "Invalid number: check the range and units.",
                    ));
                }
                options = options.child(self.button(
                    format!("{id}-set"),
                    format!(
                        "{}: {}",
                        field.name,
                        self.label("Внести в черновик", "Set draft value")
                    ),
                    bound && parsed.is_some_and(|v| v != value),
                    move |this, cx| this.set_numeric_parameter(scope, setting, cx),
                    cx,
                ));
            }
            for (index, &choice) in parameter_controls::choices(value).iter().enumerate() {
                let choice_label = format!(
                    "{}: {}{}",
                    field.name,
                    parameter_controls::value_label(choice, self.english),
                    if value == choice { " ✓" } else { "" }
                );
                options = options.child(self.button(
                    format!("{id}-choice-{index}"),
                    choice_label,
                    writable && value != choice,
                    move |this, cx| this.change_parameter(scope, setting, Some(choice), cx),
                    cx,
                ));
            }
            if let Value::Fraction(current) = value {
                // Fine adjustment stays within the actual validated [0,1] range;
                // arbitrary valid precision is still available in the JSON editor.
                for (suffix, delta, label) in [
                    (
                        "minus",
                        -0.05,
                        self.label("Уменьшить на 0.05", "Decrease by 0.05"),
                    ),
                    (
                        "plus",
                        0.05,
                        self.label("Увеличить на 0.05", "Increase by 0.05"),
                    ),
                ] {
                    let adjusted = Value::Fraction((current + delta).clamp(0.0, 1.0));
                    options = options.child(self.button(
                        format!("{id}-{suffix}"),
                        format!("{}: {label}", field.name),
                        writable && adjusted != value,
                        move |this, cx| this.change_parameter(scope, setting, Some(adjusted), cx),
                        cx,
                    ));
                }
            }
            options = options.child(self.button(
                format!("{id}-reset"),
                format!("{}: {reset}", field.name),
                writable,
                move |this, cx| this.change_parameter(scope, setting, None, cx),
                cx,
            ));
            field_row = field_row.child(options);
            group = group.child(field_row);
        }
        group
    }
    fn set_numeric_parameter(&mut self, scope: Scope, setting: Setting, cx: &mut Context<Self>) {
        let editors = self.numeric_editors(scope);
        // Recheck the exact numeric-input source as well as the existing
        // rendered ButtonBinding. An old editor may never retarget itself to
        // a new profile/revision or modify a raw draft that has since changed.
        let value = self.numeric_source(scope, cx).and_then(|(key, _)| {
            (editors.binding.as_ref() == Some(&key))
                .then(|| editors.field(setting))
                .flatten()
                .and_then(|input| setting.parse_numeric_text(&input.read(cx).text))
        });
        if let Some(value) = value {
            self.change_parameter(scope, setting, Some(value), cx);
        } else {
            self.stale_action = true;
        }
    }
    fn change_parameter(
        &mut self,
        scope: Scope,
        setting: Setting,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        if self.state.edit_parameter(scope, setting, value) {
            self.sync_editors(cx);
            // Even a no-op reset restores the current numeric entry, never
            // leaves an invalid/pending value masquerading as reset.
            if value.is_none() && NumericEditors::SETTINGS.contains(&setting) {
                match scope {
                    Scope::Local => self.local_numeric.binding = None,
                    Scope::Runtime => self.runtime_numeric.binding = None,
                }
            }
        } else {
            self.stale_action = true;
        }
    }
    fn game_conflicts_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let d = &self.diagnostics;
        let report = d
            .inspection()
            .map(|inspection| inspection.graphics_conflicts());
        let state = if d.busy() {
            self.label(
                "Проверяем выбранные источники; прежний отчёт скрыт.",
                "Checking selected sources; prior report retired.",
            )
        } else if let Some(report) = &report {
            diagnostics::conflict_state(report, self.english)
        } else {
            self.label(
                "Конфликты не проверены. Выберите папку игры и кандидата.",
                "Conflicts not checked. Select a game folder and candidate.",
            )
        };
        panel().id("game-conflict-panel").accessibility_id("game-conflict-panel").role(Role::Group)
            .aria_label(self.label("Конфликты графических модов (только чтение)","Graphics mod conflicts (read only)"))
            .child(self.label("Только 11 известных имён и пространство gge выбранной папки; не определяет активные моды, их разработчика или совместимость. Не заменяйте и не удаляйте чужие файлы автоматически.","Only 11 known names and the gge namespace in the selected root; not active mods, vendor identity or compatibility. Never automatically replace or delete foreign files."))
            .child(status("game-conflict-status",state))
            .when_some((!d.busy()).then(||d.selected().and_then(|i|d.candidate(i))).flatten(),|el,candidate| {
                // The selected path is already part of this local-only
                // candidate UI; label it explicitly instead of showing an
                // ambiguous report beside several candidate paths.
                el.child(status("game-conflict-selected",format!("{}: {}",self.label("Выбранная папка","Selected folder"),candidate.local_path().display())))
            })
            .child(self.button("game-conflicts-refresh",self.label("Перепроверить конфликты","Recheck conflicts"),!d.busy()&&d.selected().is_some(),Self::refresh_status,cx))
            .when_some(report, |el,r| {
                el.child(status("game-conflict-scope",diagnostics::conflict_scope(&r,self.english)))
                    .child(status("game-conflict-counts",diagnostics::conflict_counts(r.counts,self.english)))
                    .children(r.groups.iter().map(|group|{
                        let label=diagnostics::conflict_group(*group,self.english);
                        let id=SharedString::from(format!("game-conflict-{}",group.category.id()));
                        div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(label.clone()).child(label)
                            .children(r.rows.iter().filter(|row|row.category==group.category).map(|row|{
                                let label=diagnostics::conflict_row(*row,self.english);
                                let id=SharedString::from(format!("game-conflict-marker-{}",row.fixed_name));
                                div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(label.clone()).child(label)
                            }))
                    }))
                    .child(status("game-conflict-namespace",diagnostics::conflict_namespace(&r,self.english)))
            })
    }
    fn support_report_candidate(
        &self,
    ) -> Result<offline_support::LocalSupportReport, offline_support::Refusal> {
        if self.preset_files.busy() || self.lab_diagnostics.busy() {
            return Err(offline_support::Refusal::Busy);
        }
        offline_support::LocalSupportReport::current(&self.diagnostics, &self.state)
    }
    fn offline_support_report(
        &self,
    ) -> Result<offline_support::LocalSupportReport, offline_support::Refusal> {
        if self.support_file.busy() {
            return Err(offline_support::Refusal::Busy);
        }
        self.support_report_candidate()
    }
    fn support_binding(&self) -> SupportBinding {
        SupportBinding {
            authority: self.state.action_binding(),
            diagnostics: self.diagnostics.binding(),
            imported_lab: self.lab_diagnostics.binding(),
            preset_files: self.preset_files.binding(),
        }
    }
    fn support_lease_is_current(&self, lease: &SupportLease) -> bool {
        self.support_binding() == lease.binding
            && matches!(self.preset_export_game_root(), Ok(Some(game)) if std::sync::Arc::ptr_eq(&game,&lease.game))
            && self
                .support_report_candidate()
                .ok()
                .and_then(|report| report.export())
                .is_some_and(|report| report == lease.report)
    }
    fn current_support_preview(&self) -> Option<&SupportLease> {
        // The save lease itself permits a settled write in progress; the
        // read-only preview is hidden and retired as soon as any file action
        // becomes busy, even if its captured support bytes are identical.
        self.support_preview
            .current(|lease| !self.support_file.busy() && self.support_lease_is_current(lease))
    }
    fn retire_support_preview(&mut self) {
        let current = self.current_support_preview().is_some();
        self.support_preview.retire_if_stale(current);
    }
    fn preview_offline_support(&mut self, _: &mut Context<Self>) {
        self.retire_support_preview();
        let Some(report) = self
            .offline_support_report()
            .ok()
            .and_then(|report| report.export())
        else {
            self.stale_action = true;
            return;
        };
        let Ok(Some(game)) = self.preset_export_game_root() else {
            self.stale_action = true;
            return;
        };
        let lease = SupportLease {
            binding: self.support_binding(),
            game,
            report,
        };
        if !self.support_lease_is_current(&lease) || !self.support_preview.open(lease) {
            self.stale_action = true;
        }
    }
    fn close_support_preview(&mut self, _: &mut Context<Self>) {
        self.support_preview.close();
    }
    fn save_offline_support(&mut self, cx: &mut Context<Self>) {
        let Some(report) = self
            .offline_support_report()
            .ok()
            .and_then(|report| report.export())
        else {
            self.stale_action = true;
            return;
        };
        // Unlike the preset writer, support export always requires the exact
        // selected candidate that produced the completed offline observation.
        let Ok(Some(game)) = self.preset_export_game_root() else {
            self.stale_action = true;
            return;
        };
        let lease = SupportLease {
            binding: self.support_binding(),
            game,
            report,
        };
        let Some(ticket) = self.support_file.begin() else {
            return;
        };
        // Retire while Choosing, before a synchronous destination refusal can
        // settle the file operation without a render observing the busy state.
        self.retire_support_preview();
        let Ok(directory) = known_folder(&FOLDERID_Documents) else {
            self.support_file
                .finish(ticket, true, ReportStatus::Refused);
            return;
        };
        let Ok(documents) = gge_installer::native::NativeRoot::open(&directory) else {
            self.support_file
                .finish(ticket, true, ReportStatus::Refused);
            return;
        };
        // Retain the exact ordinary Documents directory and its ancestors
        // across the chooser, not merely the KnownFolder path spelling.
        let prompt = cx.prompt_for_new_path(documents.path(), Some("gge-offline-support.json"));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |entity, cx| {
            let outcome = match prompt.await {
                Ok(Ok(Some(path))) => {
                    let allowed = entity
                        .update(cx, |this, cx| {
                            let current = this.support_lease_is_current(&lease);
                            let allowed = this.support_file.admit_write(ticket, current);
                            cx.notify();
                            allowed
                        })
                        .unwrap_or(false);
                    if allowed {
                        let report = lease.report.clone();
                        let game = lease.game.clone();
                        executor
                            .spawn(async move {
                                // Re-observe the actual Known Folder immediately
                                // before the writer pins its ordinary parent.
                                if known_folder(&FOLDERID_Documents).ok().as_ref()
                                    != Some(&directory)
                                {
                                    return ReportStatus::Refused;
                                }
                                crate::diagnostic_export::write_support_new(
                                    &path, &documents, &game, &report,
                                )
                            })
                            .await
                    } else {
                        ReportStatus::Refused
                    }
                }
                Ok(Ok(None)) => ReportStatus::Canceled,
                _ => ReportStatus::Refused,
            };
            let _ = entity.update(cx, |this, cx| {
                let current = this.support_lease_is_current(&lease);
                // The native write was admitted against exact current scope.
                // A later change cannot make that already-written snapshot
                // current, and never authorizes a second write or retry.
                this.support_file.finish(ticket, current, outcome);
                cx.notify();
            });
        })
        .detach();
    }
    fn copy_offline_support(&mut self, cx: &mut Context<Self>) {
        // The existing rendered ButtonBinding has already rechecked the exact
        // diagnostics sequence/selection and storage/runtime authority. Derive
        // the allowlisted report again; never copy cached bytes or a raw path.
        if let Ok(report) = self.offline_support_report() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(report.json()));
        } else {
            self.stale_action = true;
        }
    }
    fn offline_support_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let report = self.offline_support_report();
        let title = self.label("Автономный отчёт поддержки", "Offline support summary");
        let preview = self.current_support_preview();
        let can_preview = preview.is_none()
            && report
                .as_ref()
                .is_ok_and(|report| report.export().is_some())
            && matches!(self.preset_export_game_root(), Ok(Some(_)));
        let text = match &report {
            Ok(_) => self.label(
                "Снимок готов к копированию или отдельному сохранению.",
                "Observation ready to copy or separately save.",
            ),
            Err(reason) => reason.label(self.english),
        };
        div().id("offline-support-panel").accessibility_id("offline-support-panel").role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1().child(title)
            .child(self.label("Только завершённая проверка выбранной папки, известные имена и локальная квитанция. Без путей, имён профилей, идентификаторов, замеров или подтверждения совместимости. Не отправляется автоматически.", "Completed selected-root observation, known marker names and local receipt only. No paths, profile names, identifiers, measurements or compatibility clearance. Never sent automatically."))
            .child(status("offline-support-status",text))
            .child(row().child(self.button("offline-support-copy",self.label("Копировать очищенный JSON поддержки","Copy redacted support JSON"),report.is_ok(),Self::copy_offline_support,cx))
                .child(self.button("offline-support-save",self.label("Сохранить новый JSON поддержки","Save new support JSON"),report.as_ref().is_ok_and(|report|report.export().is_some()),Self::save_offline_support,cx))
                .child(self.button("offline-support-preview", self.label("Просмотреть очищенный JSON поддержки (только чтение)", "Preview redacted support JSON (read only)"), can_preview, Self::preview_offline_support, cx)))
            .when_some(preview, |el, lease| {
                let text = lease.report.as_str().to_owned();
                el.child(div().id("offline-support-preview-panel").accessibility_id("offline-support-preview-panel").role(Role::Group)
                    .aria_label(self.label("Текущий очищенный JSON поддержки", "Current redacted support JSON"))
                    .flex().flex_col().gap_1()
                    .child(field_label(self.label("Точные текущие байты JSON (только чтение). Ничего не копируется, не сохраняется и не отправляется при просмотре.", "Exact current JSON bytes (read only). Preview does not copy, save or send anything.")))
                    .child(div().id("offline-support-preview-json").accessibility_id("offline-support-preview-json").role(Role::Group)
                        .aria_label(text.clone()).overflow_scroll().max_h(px(150.)).p_2().bg(rgb(0x10191d)).font_family("Consolas").text_size(px(12.)).child(text))
                    .child(self.button("offline-support-preview-close", self.label("Закрыть просмотр", "Close preview"), true, Self::close_support_preview, cx)))
            })
            .child(self.label("Сохранение — только новое имя JSON непосредственно в папке Документы текущего пользователя, без перезаписи или отправки.", "Save only as a new JSON filename directly in the current user's Documents folder, without overwrite or sharing."))
            .child(status("offline-support-file-status",self.support_file.status().label(self.english)))
    }
    fn game_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let d = &self.diagnostics;
        panel().child(heading("game-title",if d.selected().is_some(){self.label("Локальная диагностика игры","Local game diagnostics")}else{self.label("Копия игры не выбрана","No game copy selected")}))
            .child(self.label("Диагностика только чтение; результаты не подтверждают совместимость или право установки.","Read-only diagnostics; observations do not establish compatibility or installation authorization."))
            .child(row().child(self.button("game-scan",self.label("Найти GTA V","Find GTA V"),!d.busy(),Self::scan_games,cx))
                .child(self.button("game-folder",self.label("Выбрать папку","Choose folder"),!d.busy(),Self::choose_game,cx)))
            .child(status("game-diagnostics-status",d.status(self.english)))
            .children(d.candidates().iter().enumerate().map(|(i,c)|{
                let path=c.local_path().display().to_string();
                let sources=c.sources().iter().map(|source|diagnostics::source(*source,self.english)).collect::<Vec<_>>().join(", ");
                div().flex().flex_col().gap_1().child(self.button(format!("game-candidate-{i}"),path,!d.busy(),move|this,cx|this.inspect_game(i,cx),cx)).child(sources)
            }))
            .when_some(d.inspection(),|el,report|el.children(diagnostics::report_lines(report,self.english).into_iter().map(|line|div().child(line))))
            .child(self.game_conflicts_panel(cx))
            .child(self.offline_support_panel(cx))
            .child(row().child(self.label("Совместимость: не подтверждена","Compatibility: unverified")).child(self.label("Производительность игры: нет данных","Game performance: no data")))
            .child(row().child(field_label(self.label("Версия менеджера","Manager version"))).child(status("manager-version",env!("CARGO_PKG_VERSION"))))
            .child(row().child(self.button("game-install",self.label("Установить","Install"),false,|_,_|{},cx))
              .child(self.button("status-refresh",self.label("Обновить статус","Refresh status"),!d.busy(),Self::refresh_status,cx)))
    }
    fn safety_profile_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let title = self.label("Локальный профиль безопасности", "Local safety profile");
        let all_off = self
            .state
            .local_snapshot
            .as_ref()
            .and_then(|s| s.current_json.as_deref())
            .and_then(|text| gge_presets::Preset::from_json(text.as_bytes()).ok())
            .filter(|preset| preset.schema_version() == gge_presets::SCHEMA_VERSION)
            .map(|preset| {
                !preset.master_requested()
                    && gge_presets::EffectId::ALL
                        .into_iter()
                        .all(|effect| !preset.effect_intent(effect))
            });
        let text = if self.state.local_busy() {
            self.label(
                "Ожидаем локальную квитанцию.",
                "Waiting for the local receipt.",
            )
        } else {
            match all_off {
                Some(true) => self.label("Последний подтверждённый выбранный профиль запрашивает Master и все 11 эффектов ВЫКЛ. Только локальные настройки.", "The last confirmed saved selection requests Master and all 11 effects OFF. Local settings only."),
                Some(false) => self.label("Последний подтверждённый выбранный профиль не запрашивает полное выключение.", "The last confirmed saved selection does not request all OFF."),
                None => self.label("Не подтверждён сохранённый профиль v2.", "No confirmed saved v2 profile."),
            }
        };
        let can_create = self.can_create_safety_profile();
        div().id("preset-safety-panel").accessibility_id("preset-safety-panel").role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1().child(title)
            .child(status("preset-safety-status",text))
            .when(!can_create && !self.state.local_busy(),|el|el.child(if self.preset_files.busy(){
                self.label("Дождитесь завершения операции с файлом.","Wait for the file operation to settle.")
            }else{
                self.label("Недоступен новый слот профиля или ревизии в подтверждённом каталоге.","No new profile or revision slot is available in the confirmed catalogue.")
            }))
            .child(self.label("Новый пользовательский v2 профиль выключает только локальные запросы. Игра и текущий runtime не меняются, автоматической отправки нет. Для возврата явно выберите прежний профиль или восстановите ревизию.", "A new custom v2 profile turns off local requests only. The game and current runtime are not changed; nothing is sent automatically. To restore, explicitly select the previous profile or restore a revision."))
            .when(self.safety_confirmation.is_none(),|el|el.child(self.button("preset-safety-request",self.label("Создать и выбрать локальный профиль безопасности","Create and select local safety profile"),can_create,Self::request_safety_profile,cx)))
            .when_some(self.safety_confirmation.as_ref(),|el,pending|el
                .child(status("preset-safety-confirmation",format!("{} · {}: {}",self.label("Создать новый отдельный профиль GGE Local Safe Mode и выбрать его? Существующие сохранённые профили не меняются. Несохранённый черновик останется привязан к прежней ревизии.","Create and select a new separate GGE Local Safe Mode profile? Existing saved profiles are unchanged. Any unsaved draft remains bound to its previous revision."),self.label("Ревизия","Revision"),pending.catalog.revision)))
                .child(row().child(self.button("preset-safety-confirm",self.label("Подтвердить локальное создание и выбор","Confirm local create and select"),can_create,Self::confirm_safety_profile,cx))
                .child(self.button("preset-safety-cancel",self.label("Отмена","Cancel"),true,Self::cancel_safety_profile,cx))))
    }
    fn removal_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let title = self.label(
            "Удаление неактивного пользовательского пресета",
            "Remove an inactive custom preset",
        );
        let snapshot = self.state.local_snapshot.as_ref();
        div().id("preset-removal-panel").accessibility_id("preset-removal-panel").role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1().child(title)
            .child(self.label("Можно убрать только неактивный пользовательский профиль. Для выбранного сначала явно выберите другой профиль. История и файлы не удаляются, игра и runtime не меняются.", "Only an inactive custom profile can be removed. To remove the selected profile, explicitly select another first. History and files are not deleted; game and runtime are unchanged."))
            .child(status("preset-remove-status",self.removal.status().label(self.english)))
            .when_some(snapshot, |el, snapshot| el.child(row().children(snapshot.profiles.iter()
                .filter(|profile| !profile.builtin && Some(&profile.id) != snapshot.active_profile.as_ref())
                .map(|profile| {
                    let id = profile.id.clone();
                    let label = format!("{} · {} · {}", self.label("Проверить удаление","Review removal"),profile.name,&id[id.len().saturating_sub(8)..]);
                    self.button(format!("preset-remove-request-{id}"),label,!self.removal.pending()&&self.removal_binding(&id,cx).is_some(),move|this,cx|this.request_remove_local(&id,cx),cx)
                }))))
            .when_some(self.removal.bound().filter(|bound|self.removal.ready(self.removal_binding(&bound.profile,cx).as_ref())),|el,bound|el
                .child(status("preset-remove-confirmation",format!("{}: {} · {}. {}",self.label("Убрать из текущего каталога","Remove from the current catalogue"),bound.name,&bound.profile[bound.profile.len().saturating_sub(8)..],self.label("Будет создана одна новая локальная версия. Выбранный профиль и несохранённый черновик сохранятся; прежние ревизии не меняются.","One new local revision will be created. The selected profile and unsaved draft are preserved; earlier revisions are unchanged."))))
                .child(row()
                    .child(self.button("preset-remove-confirm",self.label("Подтвердить удаление из каталога","Confirm removal from catalogue"),true,Self::confirm_remove_local,cx))
                    .child(self.button("preset-remove-cancel",self.label("Отмена","Cancel"),true,Self::cancel_remove_local,cx))))
    }
    fn inactive_saved_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let current = self.current_inactive_saved_binding();
        let review = self
            .preset_files
            .inactive_candidate(current.as_ref())
            .cloned();
        let busy = self.preset_files.busy();
        let snapshot = self.state.local_snapshot.as_ref();
        div().id("preset-file-inactive-panel").accessibility_id("preset-file-inactive-panel")
            .role(Role::Group).aria_label(self.label("Сохранённые копии другого профиля","Saved copies of another profile"))
            .flex().flex_col().gap_1()
            .child(field_label(self.label("Экспорт другого сохранённого профиля","Export another saved profile")))
            .child(self.label("Сначала проверка точной сохранённой ревизии без выбора/записи. Затем явное сохранение новой копии в Документах. Исходная копия может иметь другое имя или версию схемы.","First review the exact saved revision without selecting or writing. Then explicitly save a new copy in Documents. Original copy may have a different name or schema."))
            .child(row().children(snapshot.into_iter().flat_map(|s| s.profiles.iter().filter(move |r| Some(&r.id) != s.active_profile.as_ref())).map(|profile| {
                let bound = self.inactive_saved_binding(profile);
                let label = format!("{}: {} · v{}", self.label("Проверить сохранённый JSON","Review saved JSON"), profile.name, profile.schema_version);
                self.button(format!("preset-file-inactive-review-{}",profile.id), label, !busy && bound.is_some(), move |this,cx| {
                    if let Some(binding) = bound.as_ref() {
                        this.review_inactive_saved(binding,cx);
                    } else { this.stale_action=true; }
                },cx)
            })))
            .when(matches!(self.preset_files.status(),PresetFileStatus::ReadingInactive | PresetFileStatus::InactiveReady), |el| el
                .child(self.button("preset-file-inactive-cancel", self.label("Отменить предпросмотр","Cancel saved preview"),true,Self::cancel_inactive_saved,cx)))
            .when_some(current.zip(review), |el,(binding,reviewed)| {
                let current_file = reviewed.file(SavedSource::Current);
                let original_file = reviewed.file(SavedSource::Original);
                let current_binding = binding.clone();
                let current_review = reviewed.clone();
                el.child(status("preset-file-inactive-status",format!("{}: {} · {} · v{}",self.label("Проверенная сохранённая ревизия","Reviewed saved revision"),binding.catalogue.revision,reviewed.row.name,reviewed.row.schema_version)))
                    .child(history_json_view("preset-file-inactive-current",self.label("Сохранённый JSON другого профиля (только чтение)","Other profile saved JSON (read only)"),current_file.text()))
                    .child(history_json_view("preset-file-inactive-original",self.label("Исходный JSON другого профиля (только чтение)","Other profile original JSON (read only)"),original_file.text()))
                    .child(row()
                        .child(self.button("preset-file-inactive-save-current",self.label("Сохранить проверенный текущий JSON","Save reviewed current JSON"),!busy,move|this,cx|this.save_inactive_preset_file(&current_binding,&current_review,SavedSource::Current,cx),cx))
                        .child(self.button("preset-file-inactive-save-original",self.label("Сохранить проверенный исходный JSON","Save reviewed original JSON"),!busy,move|this,cx|this.save_inactive_preset_file(&binding,&reviewed,SavedSource::Original,cx),cx)))
            })
    }

    fn preset_file_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let binding = self.state.preset_file_binding();
        let file_busy = self.preset_files.busy();
        let title = self.label("Файлы пресетов JSON", "Preset JSON files");
        div().id("preset-file-panel").accessibility_id("preset-file-panel").role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1().child(title)
            .child(self.label("Выбор файла — только проверка, черновик и выбранный профиль не меняются. Импорт добавляет новый отдельный профиль. Новый экспорт — только имя файла в папке Документы; перезапись, выбранная или имеющая признаки игры папка и неоднозначные предки отклоняются. JSON включает имя пресета, но не путь или идентификаторы хранилища.", "Choosing a file only validates it; the draft and selected profile stay unchanged. Import adds a separate new profile. New exports must be filenames directly in Documents; overwrite and any selected/known game-shaped destination or ambiguous ancestor are refused. JSON includes the preset name but no path or store identifiers."))
            .child(status("preset-file-status",self.preset_files.status().label(self.english)))
            .child(row().child(self.button("preset-file-open",self.label("Выбрать JSON пресета","Choose preset JSON"),binding.is_some()&&!file_busy,Self::choose_preset_file,cx))
                .child(self.button("preset-file-save-current",self.label("Сохранить текущий JSON в новый файл","Save current JSON to new file"),!file_busy&&self.saved_preset_file(SavedSource::Current).is_some(),|this,cx|this.save_preset_file(SavedSource::Current,cx),cx))
                .child(self.button("preset-file-save-original",self.label("Сохранить исходный JSON в новый файл","Save original JSON to new file"),!file_busy&&self.saved_preset_file(SavedSource::Original).is_some(),|this,cx|this.save_preset_file(SavedSource::Original,cx),cx)))
            .when_some(self.preset_files.candidate(binding.as_ref()),|el,file|{
                let preset = file.preset();
                let comparison = self.import_comparison();
                let admissible = comparison.as_ref().and_then(|review| review.admission()).cloned();
                let unavailable = comparison.is_none();
                el.child(status("preset-file-preview",format!("{} · v{} · {}",preset.name(),preset.schema_version(),self.label("Только локальный запрос","Local intent only"))))
                .child(readonly_json(ReadonlyJsonSource::PresetFile,self.label("Проверенный JSON файла (предпросмотр)","Validated file JSON (preview)"),file.text(),self.english,cx,self))
                .child(div().id("preset-file-compare-panel").accessibility_id("preset-file-compare-panel").role(Role::Group)
                    .aria_label(self.label("Сравнение перед импортом","Compare before importing"))
                    .flex().flex_col().gap_1()
                    .child(field_label(self.label("Сохранённый выбранный профиль → файл","Selected saved profile → file")))
                    .child(self.label("Только различия заявленных полей. Черновик, игра, замеры и совместимость с игрой не проверяются. Импорт отдельным профилем не меняет выбранный и его черновик.","Typed requested-field changes only. No draft, game, measurements or game compatibility check. Import as new does not change the selected profile or its draft."))
                    .when_some(comparison, |el, review| el
                        .child(status("preset-file-compare-status", review.status(self.english)))
                        .child(status("preset-file-compare-schema-note", review.schema_label(self.english)))
                        .child(status("preset-file-compare-name-note", review.name_label(self.english)))
                        .child(status("preset-file-compare-capacity", review.capacity_label(self.english)))
                        .when(review.admission().is_none(), |el| el.child(status("preset-file-import-unavailable",self.label("Импорт сейчас недоступен. Предпросмотр остаётся только для чтения.","Import is unavailable now. The preview remains read only."))))
                        .children(review.rows(self.english).map(|(id,label)| {
                            let id=SharedString::from(id);
                            div().id(id.clone()).accessibility_id(id).role(Role::Status).aria_label(label.clone()).text_color(rgb(0xbacdcb)).child(label)
                        })))
                    .when(unavailable, |el| el.child(status("preset-file-compare-status",self.label("Сравнение и импорт недоступны: нужна текущая подтверждённая квитанция каталога и тот же файл.","Comparison and import unavailable: a current confirmed catalogue receipt and the same file are required.")))))
                .child(self.button("preset-file-import",self.label("Импортировать файл как новый профиль","Import file as new profile"),!file_busy&&admissible.is_some(),move|this,cx| {
                    if let Some(binding)=admissible.as_ref() {
                        this.import_preset_file(binding,cx);
                    } else {
                        this.stale_action=true;
                    }
                },cx))
            })
    }
    fn saved_comparison_panel(&self) -> impl IntoElement {
        let comparison = crate::preset_compare::Comparison::current(&self.state);
        let unavailable = comparison.is_none();
        let title = self.label(
            "Сохранённый пресет и неизменяемый оригинал",
            "Saved preset vs immutable original",
        );
        div().id("preset-compare-panel").accessibility_id("preset-compare-panel").role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1().child(title)
            .child(self.label("Только подтверждённые сохранённые значения: оригинал → сохранённый. Черновик, применённые эффекты и замеры сюда не входят. Отсутствие поля v1 не означает выключенный эффект.","Confirmed saved values only: original → saved. No draft, applied effects or measured performance. An absent v1 field does not mean an effect is off."))
            .when_some(comparison,|el,comparison|el.child(status("preset-compare-status",comparison.status(self.english)))
                .children(comparison.rows(self.english).map(|(id,label)|status(id,label))))
            .when(unavailable,|el|el.child(status("preset-compare-status",self.label("Сравнение недоступно: нужна текущая подтверждённая локальная квитанция.","Comparison unavailable: a current confirmed local receipt is required."))))
    }
    fn draft_comparison_panel(&self, scope: Scope, cx: &Context<Self>) -> impl IntoElement {
        let (panel_id, status_id, title, explanation, unavailable, exact_editor) = match scope {
            Scope::Local => (
                "preset-draft-panel", "preset-draft-status",
                self.label("Различия черновика перед сохранением", "Draft changes before Save"),
                self.label("Сохранённые значения → текущий черновик. Только различия полей; форматирование JSON не сравнивается. Ничего не сохраняется автоматически.", "Saved values → current draft. Typed field changes only; JSON formatting is not compared. Nothing is saved automatically."),
                self.label("Сравнение черновика недоступно: нужна текущая подтверждённая пользовательская версия и корректный связанный черновик.", "Draft comparison unavailable: current confirmed custom profile and valid bound draft required."),
                self.local_editor.read(cx).text == self.state.local_draft.text,
            ),
            Scope::Runtime => (
                "runtime-draft-panel", "runtime-draft-status",
                self.label("Различия намерения перед отправкой", "Intent changes before Send"),
                self.label("Текущая прочитанная или подтверждённая конфигурация стенда → черновик. Это запрос, не применённые эффекты или замеры. Ничего не отправляется автоматически.", "Current read or acknowledged lab configuration → draft. Requested values, not applied effects or measurements. Nothing is sent automatically."),
                self.label("Сравнение намерения недоступно: нужна текущая подтверждённая конфигурация стенда и корректный связанный черновик.", "Intent comparison unavailable: current confirmed lab configuration and valid bound draft required."),
                self.runtime_editor.read(cx).text == self.state.runtime.draft.text,
            ),
        };
        let comparison = exact_editor
            .then(|| crate::preset_compare::DraftComparison::current(&self.state, scope))
            .flatten();
        let absent = comparison.is_none();
        div()
            .id(panel_id)
            .accessibility_id(panel_id)
            .role(Role::Group)
            .aria_label(title)
            .flex()
            .flex_col()
            .gap_1()
            .child(title)
            .child(explanation)
            .when_some(comparison, |el, comparison| {
                el.child(status(status_id, comparison.status(self.english)))
                    .children(comparison.rows(self.english).map(|(id, label)| {
                        let id = SharedString::from(id);
                        div()
                            .id(id.clone())
                            .accessibility_id(id)
                            .role(Role::Status)
                            .aria_label(label.clone())
                            .text_color(rgb(0xbacdcb))
                            .child(label)
                    }))
            })
            .when(absent, |el| el.child(status(status_id, unavailable)))
    }
    fn release_preflight_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let role = self.release.role();
        let editor = self.release_receipt.read(cx);
        let valid = release_preflight::expected(role, &editor.text).is_some();
        let ready = valid && self.release.can_start() && !self.diagnostics.busy();
        panel()
            .id("release-preflight")
            .role(Role::Group)
            .aria_label(self.label("Проверка файла выпуска", "Release artifact preflight"))
            .child(heading(
                "release-preflight-title",
                self.label("Проверка файла выпуска", "Release artifact preflight"),
            ))
            .child(self.label(
                "Введите данные из отдельной квитанции выпуска, не из самого файла.",
                "Enter the expected values from a separate receipt, not from the artifact.",
            ))
            .child(row().children([ArtifactRole::Manager, ArtifactRole::Setup].map(|choice| {
                let id = match choice {
                    ArtifactRole::Manager => "release-role-manager",
                    ArtifactRole::Setup => "release-role-setup",
                };
                self.button(
                    id,
                    release_preflight::filename(choice),
                    role != choice,
                    move |this, _| this.release.select_role(choice),
                    cx,
                )
            })))
            .child(format!(
                "{}: {}",
                self.label("Ожидаемое имя", "Expected filename"),
                release_preflight::filename(role),
            ))
            .child(field_label(self.label(
                "Формат: А.Б.В.Г байты SHA-256 (64 строчных hex-символа), через пробел",
                "Format: A.B.C.D bytes SHA-256 (64 lowercase hex characters), space-separated",
            )))
            .child(self.release_receipt.clone())
            .child(self.button(
                "release-artifact-choose",
                self.label("Выбрать и проверить файл", "Select and check artifact"),
                ready,
                Self::choose_release_artifact,
                cx,
            ))
            .when(self.release.busy(), |el| {
                el.child(status(
                    "release-artifact-busy",
                    self.label(
                        "Дождитесь завершения выбора или проверки.",
                        "Waiting for selection or verification to finish.",
                    ),
                ))
            })
            .when_some(self.release.outcome(editor.edit_generation()), |el, outcome| {
                el.child(status("release-artifact-status", outcome.status(self.english)))
            })
            .child(self.label(
                "Только чтение, подпись проверяется по кешу Windows. Это не разрешение на запуск, установку или выпуск.",
                "Read-only, using Windows cached trust. This does not authorize launch, installation or release.",
            ))
    }
    fn history_preview_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let binding = self.history_binding(cx);
        let view_status = self.history_preview.status(binding.as_ref());
        let receipt = self.history_preview.receipt(binding.as_ref());
        let title = self.label(
            "Предпросмотр исторической версии",
            "Historical revision preview",
        );
        div().id("history-preview-panel").accessibility_id("history-preview-panel").role(Role::Group).aria_label(title)
            .flex().flex_col().gap_1().child(title)
            .child(self.label("Только чтение. Восстановление — отдельная команда: она публикует новую ревизию со всем содержимым старой записи, включая каталог и выбор. Поздние профили могут исчезнуть из активного каталога, но прежние ревизии сохраняются.","Read only. Restore is a separate action: it publishes a new revision with the entire earlier record, including catalogue and selection. Later profiles may no longer be in the active catalogue; previous revisions are preserved."))
            .child(self.label("Нужна текущая подтверждённая локальная квитанция и более ранняя версия.","A current confirmed local receipt and an earlier revision are required."))
            .child(self.button("preset-preview-revision",self.label("Предпросмотр версии (только чтение)","Preview revision (read only)"),binding.is_some()&&!self.history_preview.busy(),Self::preview_history,cx))
            .child(status("history-preview-status",view_status.label(self.english)))
            .when_some(receipt,|el,preview|{
                let historical=&preview.historical;
                let old_mode=if historical.profiles.is_empty(){self.label("Одиночный пресет","Legacy single preset")}else{self.label("Каталог","Catalogue")};
                let current_mode=if preview.current_mode=="legacy"{self.label("Одиночный пресет","Legacy single preset")}else{self.label("Каталог","Catalogue")};
                let selected=historical.current_json.as_deref().and_then(|text|gge_presets::Preset::from_json(text.as_bytes()).ok());
                el.child(status("history-preview-revisions",format!("{}: {} · {}: {}",self.label("Текущая ревизия","Current revision"),preview.current_revision,self.label("Историческая ревизия","Historical revision"),historical.revision)))
                    .child(status("history-preview-catalogue",format!("{}: {} → {} · {}: {} → {}",self.label("Тип записи при отдельном восстановлении","Record type if separately restored"),current_mode,old_mode,self.label("Профилей в каталоге","Catalogue profile count"),preview.current_profile_count,historical.profiles.len())))
                    .when_some(selected,|el,preset|el.child(status("history-preview-selected",format!("{}: {} · v{}",self.label("Исторический выбранный пресет","Historical selected preset"),preset.name(),preset.schema_version()))))
                    .children(historical.profiles.iter().map(|profile|div().child(format!("{} · v{}{}",profile.name,profile.schema_version,if Some(&profile.id)==historical.selected_profile.as_ref(){" ✓"}else{""}))))
                    .child(status("history-preview-absent",format!("{}: {}",self.label("Текущие профили, отсутствующие в старой записи","Current profiles absent from the earlier record"),preview.absent_profiles.len())))
                    .children(preview.absent_profiles.iter().cloned().map(|name|div().child(name)))
                    .child(history_json_view("history-preview-current",self.label("Исторический сохранённый JSON (только чтение)","Historical saved JSON (read only)"),historical.current_json.as_deref().unwrap_or("")))
                    .child(history_json_view("history-preview-original",self.label("Исторический исходный JSON (только чтение)","Historical original JSON (read only)"),historical.original_json.as_deref().unwrap_or("")))
                    .child(self.label("Ничего не восстановлено и не отправлено в движок. Подтверждение публикует отдельную локальную версию всего каталога.","Nothing restored or sent to the engine. Confirmation publishes a separate local revision of the entire catalogue."))
                    .child(row()
                        .child(self.button("preset-rollback",self.label("Подтвердить восстановление отдельной версией","Confirm restore as a new separate revision"),!self.preset_files.busy() && preview.current_revision < gge_presets::storage::MAX_REVISIONS,Self::confirm_rollback,cx))
                        .child(self.button("preset-rollback-cancel",self.label("Отменить восстановление","Cancel restore"),true,Self::cancel_rollback,cx)))
            })
    }
    fn inactive_duplicate_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let binding = self.inactive_duplicate_context(cx);
        let snapshot = self.state.local_snapshot.as_ref();
        div().id("preset-inactive-duplicate").accessibility_id("preset-inactive-duplicate")
            .role(Role::Group).aria_label(self.label("Дублирование другого сохранённого пресета","Duplicate another saved preset"))
            .flex().flex_col().gap_1()
            .child(field_label(self.label("Дублировать другой сохранённый профиль","Duplicate another saved profile")))
            .child(self.label("Выше введите имя новой копии. Копируется сохранённая версия выбранной строки, не текущий редактор. Активный профиль и черновик не переключаются.","Enter the new copy's name above. Copies the saved version of that row, not the current editor. Active profile and draft are not switched."))
            .child(row().children(snapshot.into_iter().flat_map(|s| s.profiles.iter().filter(move |r| Some(&r.id) != s.active_profile.as_ref())).map(|profile| {
                let profile = profile.clone();
                let bound = binding.clone();
                let suffix = if profile.builtin {
                    self.label("встроенный","built-in")
                } else {
                    &profile.id[profile.id.len().saturating_sub(8)..]
                };
                let label = format!("{}: {} · v{} · {suffix}", self.label("Дублировать сохранённый","Duplicate saved"), profile.name, profile.schema_version);
                self.button(
                    format!("preset-duplicate-saved-{}",profile.id),
                    label,
                    bound.is_some(),
                    move |this,cx| {
                        if let Some(binding) = bound.as_ref() {
                            this.duplicate_inactive_saved(binding,&profile,cx);
                        } else {
                            this.stale_action = true;
                        }
                    },
                    cx,
                )
            })))
    }

    fn profile_selection_panel(
        &self,
        snapshot: &preset_store::LocalSnapshot,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let filter = self.profile_filter_binding(cx);
        let matches = snapshot
            .profiles
            .iter()
            .filter(|row| filter.matches(row))
            .count();
        let outside = snapshot
            .profiles
            .iter()
            .any(|row| Some(&row.id) == snapshot.active_profile.as_ref() && !filter.matches(row));
        let binding = self
            .state
            .confirmed_saved_comparison_snapshot()
            .and_then(|_| self.state.preset_file_binding());
        let rename_context = self.inactive_rename_context(cx);
        let enabled = filter.qualified() && !self.state.local_busy();
        let count = format!(
            "{}: {matches} {} {} · {}",
            self.label("Совпадений", "Matches"),
            self.label("из", "of"),
            snapshot.profiles.len(),
            if outside {
                self.label(
                    "Выбранный профиль вне фильтра: показан",
                    "Selected profile outside filter: shown",
                )
            } else {
                self.label(
                    "Выбранный профиль соответствует фильтру",
                    "Selected profile matches filter",
                )
            }
        );
        div()
            .id("preset-filter-panel")
            .accessibility_id("preset-filter-panel")
            .role(Role::Group)
            .aria_label(self.label("Выбор профиля и поиск", "Profile selection and search"))
            .flex()
            .flex_col()
            .gap_1()
            .child(field_label(
                self.label("Выбранный профиль", "Selected profile"),
            ))
            .child(self.profile_filter.clone())
            .child(
                row().children(ProfileFilterKind::ALL.into_iter().map(|kind| {
                    let name = match kind {
                        ProfileFilterKind::All => self.label("Все", "All"),
                        ProfileFilterKind::Builtin => self.label("Встроенные", "Built-in"),
                        ProfileFilterKind::Custom => self.label("Пользовательские", "Custom"),
                        ProfileFilterKind::V1 => "v1",
                        ProfileFilterKind::V2 => "v2",
                    };
                    self.button(
                        format!("preset-filter-{}", kind.id()),
                        name,
                        enabled && kind != filter.kind,
                        move |this, cx| this.set_profile_filter(kind, cx),
                        cx,
                    )
                })),
            )
            .child(self.button(
                "preset-filter-clear",
                self.label("Очистить имя и категорию", "Clear name and category"),
                enabled && (!filter.query.is_empty() || filter.kind != ProfileFilterKind::All),
                Self::clear_profile_filter,
                cx,
            ))
            .child(status("preset-filter-status", count))
            .when(!filter.qualified(), |el| {
                el.child(status(
                    "preset-filter-unavailable",
                    self.label(
                        "Действия фильтра недоступны.",
                        "Filter actions unavailable.",
                    ),
                ))
            })
            .child(
                row().children(
                    snapshot
                        .profiles
                        .iter()
                        .filter(|profile| {
                            filter.matches(profile)
                                || Some(&profile.id) == snapshot.active_profile.as_ref()
                        })
                        .map(|profile| {
                            let profile = profile.clone();
                            let selected = Some(&profile.id) == snapshot.active_profile.as_ref();
                            let matched = filter.matches(&profile);
                            let label = format!(
                                "{} · v{}{} · {}{}",
                                profile.name,
                                profile.schema_version,
                                if selected { " ✓" } else { "" },
                                if profile.builtin {
                                    self.label("встроенный", "built-in").to_owned()
                                } else {
                                    profile.id[profile.id.len().saturating_sub(8)..].to_owned()
                                },
                                if selected && !matched {
                                    self.label(" · вне фильтра", " · outside filter")
                                } else {
                                    ""
                                }
                            );
                            let rendered = filter.clone();
                            let catalogue = binding.clone();
                            let rename = rename_context.clone();
                            let reviewed = profile.clone();
                            let rename_id = format!("profile-rename-inactive-{}", profile.id);
                            let rename_label = rename.as_ref().map_or_else(
                                || {
                                    format!(
                                        "{} · {}",
                                        self.label("Переименовать невыбранный", "Rename inactive"),
                                        profile.name
                                    )
                                },
                                |binding| {
                                    format!(
                                        "{} · {} → {}",
                                        self.label("Переименовать невыбранный", "Rename inactive"),
                                        profile.name,
                                        binding.name
                                    )
                                },
                            );
                            let show_rename = !profile.builtin && !selected;
                            let rename_enabled = enabled
                                && matched
                                && rename.as_ref().is_some_and(|binding| {
                                    binding.name != profile.name
                                        && binding.catalogue.profile != profile.id
                                });
                            row()
                                .child(self.button(
                                    format!("profile-{}", profile.id),
                                    label,
                                    enabled && matched && !selected && catalogue.is_some(),
                                    move |this, cx| {
                                        if let Some(catalogue) = catalogue.as_ref() {
                                            this.select_filtered_profile(
                                                &rendered, catalogue, &profile, cx,
                                            );
                                        } else {
                                            this.stale_action = true;
                                        }
                                    },
                                    cx,
                                ))
                                .when(show_rename, |el| {
                                    el.child(self.button(
                                        rename_id,
                                        rename_label,
                                        rename_enabled,
                                        move |this, cx| {
                                            if let Some(binding) = rename.as_ref() {
                                                this.rename_inactive_saved(binding, &reviewed, cx);
                                            } else {
                                                this.stale_action = true;
                                            }
                                        },
                                        cx,
                                    ))
                                })
                        }),
                ),
            )
            .child(self.label("Для переименования невыбранного профиля введите новое имя в поле ниже, затем нажмите его отдельную кнопку. Выбранный профиль и черновик не меняются.","To rename an inactive profile, enter a new name below and choose its separate action. The selected profile and draft do not change."))
    }

    fn preset_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.state.local_busy();
        let snapshot = self.state.local_snapshot.as_ref();
        let active = snapshot.and_then(|s| {
            s.profiles
                .iter()
                .find(|row| Some(&row.id) == s.active_profile.as_ref())
        });
        let catalog = snapshot.is_some_and(|s| s.mode == "catalog");
        let editable = !busy && active.is_some_and(|a| !a.builtin);
        let can_inspect_v2 = !busy && active.is_some_and(|a| a.schema_version == 2);
        let v2 = editable && can_inspect_v2;
        let name = &self.name.read(cx).text;
        let valid_name = !name.is_empty() && name.len() <= gge_presets::MAX_NAME_BYTES;
        let valid_json =
            gge_presets::Preset::from_json(self.state.local_draft.text.as_bytes()).is_ok();
        panel().id("preset-panel").role(Role::Group).aria_label(self.label("Локальные пресеты","Local presets"))
            .child(heading("preset-title",self.label("Локальные пресеты","Local presets")))
            .child(self.label("Сохранение меняет только локальные настройки. Без подтверждённого движка ничего не применяется.","Saving changes local intent only. Nothing is applied without a confirmed engine."))
            .child(row().child(self.button("preset-open",self.label("Открыть / инициализировать","Open / initialize"),!busy,Self::open_local,cx))
                .child(self.button("preset-recovery",self.label("Читать последнюю валидную копию","Read last valid copy"),!busy,|this,cx|this.recover_local(None,cx),cx)))
            .child(status("preset-status",self.state.local_status(self.english)))
            .when_some(self.readonly_copy_request, |el, (generation, source)| el.child(status("readonly-json-copy-receipt", format!("{}: {} · {}: {generation}", self.label("Последний запрос копирования JSON", "Last read-only JSON copy requested"), source.id(), self.label("Запрос", "Request")))))
            .when_some(snapshot,|el,s|{
                let mut el=el.child(status("preset-local-receipt",format!("{}: {} · {}: {}",self.label("Ревизия","Revision"),s.revision,self.label("Локальная квитанция","Local receipt"),match s.durability{Some("file_synced_and_visible")=>self.label("Файл синхронизирован, публикация видима","File synced and publication visible"),Some("file_and_directory_synced")=>self.label("Файл и каталог синхронизированы","File and directory synced"),_=>"—"})));
                if s.mode=="legacy"{el=el.child(self.label("Старый одиночный пресет. Миграция только по вашему запросу.","Legacy single preset. Migration only on your request."))
                    .child(self.button("preset-init-catalog",self.label("Мигрировать в каталог","Migrate to catalogue"),!busy,|this,cx|this.change_local(Operation::InitializeCatalog,cx),cx));}
                if catalog{el=el.child(self.profile_selection_panel(s,cx))
                    .child(self.safety_profile_panel(cx))
                    .child(self.removal_panel(cx))
                    .child(field_label(self.label("Имя нового / выбранного пресета","Name for a new / selected preset"))).child(self.name.clone())
                    .child(self.inactive_duplicate_panel(cx))
                    .child(row()
                        .child(self.button("preset-create",self.label("Создать","Create"),!busy&&valid_name,Self::create_local,cx))
                        .child(self.button("preset-duplicate",self.label("Дублировать","Duplicate"),!busy&&valid_name&&active.is_some(),Self::duplicate_local,cx))
                        .child(self.button("preset-rename",self.label("Переименовать","Rename"),editable&&valid_name,Self::rename_local,cx))
                        .child(self.button("preset-reset",self.label("Сбросить выбранный","Reset selected"),editable,Self::reset_local,cx))
                        .child(self.button("preset-migrate",self.label("Мигрировать выбранный","Migrate selected"),editable&&active.is_some_and(|a|a.schema_version==1),Self::migrate_local,cx)))
                    .child(self.effects("preset-effects",self.local_effect,can_inspect_v2,false,cx))
                    .child(self.parameter_panel(Scope::Local,cx))
                    .child(self.button("preset-reset-effect",self.label("Сбросить эффект","Reset effect"),v2,Self::reset_local_effect,cx))
                    .child(self.preset_file_panel(cx))
                    .child(self.inactive_saved_panel(cx));
                }
                el.child(field_label(self.label("Версия для восстановления","Revision to restore"))).child(self.rollback.clone())
                    .child(self.history_preview_panel(cx))
                    .child(self.button("preset-exports",self.label("Сохранённый JSON / исходный JSON","Saved JSON / original JSON"),true,|this,_|this.show_local_exports = !this.show_local_exports,cx))
                    .when(self.show_local_exports,|el|el.child(readonly_json(ReadonlyJsonSource::LocalCurrent,self.label("Сохранённый JSON (экспорт)","Saved JSON (export)"),s.current_json.as_deref().unwrap_or(""),self.english,cx,self))
                       .child(readonly_json(ReadonlyJsonSource::LocalOriginal,self.label("Исходный JSON (сравнение)","Original JSON (compare)"),s.original_json.as_deref().unwrap_or(""),self.english,cx,self))
                       .child(self.saved_comparison_panel())
                       .child(self.button("preset-use-saved",if self.state.local_draft.dirty{self.label("Проверить замену черновика","Review replacing draft with saved JSON")}else{self.label("Заменить черновик сохранённым JSON","Replace draft with saved JSON")},!busy&&s.current_json.is_some()&&self.can_replace_draft(DraftReplacementKind::LocalSaved,cx),Self::use_saved,cx)))
                    .when(self.draft_replacement.as_ref().is_some_and(|review|review.kind().is_local()),|el|el.child(self.draft_replacement_panel(true,cx)))
                    .child(field_label(if self.state.local_draft.dirty{self.label("JSON · Несохранённый черновик","JSON · Unsaved draft")}else{self.label("JSON для локального сохранения или импорта","JSON for local save or import")}))
                    .child(self.local_editor.clone())
                    .when(self.state.local_draft.dirty&&!self.state.can_save_local(),|el|el.child(status("preset-stale",self.label("Черновик относится к другому профилю или ревизии, либо JSON некорректен. Черновик сохранён.","Draft is stale or invalid. It remains in the editor."))))
                    .when_some(self.state.keep_draft_revision().filter(|_| self.local_editor.read(cx).text == self.state.local_draft.text),|el,revision|el
                        .child(status("preset-keep-draft-status",format!("{}: {revision}. {}",self.label("Выбранный профиль не изменился, ревизия","Selected profile unchanged, revision"),self.label("Можно сохранить черновик в редакторе для этой ревизии. Записи в каталог не будет, сохранение отдельно.","Keep the draft in the editor for this revision. Nothing is written; Save remains separate."))))
                        .child(self.button("preset-keep-draft",self.label("Оставить черновик для неизменённого профиля","Keep draft on unchanged profile"),true,Self::keep_local_draft,cx)))
                    .child(self.label("Числа JSON — запрос, не замеренные FPS/VRAM.","JSON numbers are requests, not measured FPS or VRAM."))
                    .child(self.draft_comparison_panel(Scope::Local,cx))
                    .child(row().child(self.button("preset-save",self.label("Сохранить выбранный","Save selected"),editable&&self.state.can_save_local(),Self::save_local,cx))
                         .child(self.button("preset-import",self.label("Импортировать как новый","Import as new"),!busy&&catalog&&valid_json,Self::import_local,cx)))
                    .when(!s.gates.is_empty(),|el|el.child(self.button("preset-gates",self.label("Доступность","Availability"),true,|this,_|this.show_local_gates = !this.show_local_gates,cx))
                        .when(self.show_local_gates,|el|el.children(s.gates.iter().map(|g|div().child(format!("{} · {}: {} · {}: {} · {}",g.id,self.label("Запрошено","Requested"),self.yes_no(g.requested),self.label("После master","After master"),self.yes_no(g.effective),if g.disposition=="off"{self.label("Выкл.","Off")}else{self.label("Недоступно: нет подтверждённого движка и входов","Unavailable: no confirmed engine or inputs")}))))))
            })
            .when(snapshot.is_none()&&self.state.local_draft.dirty,|el|el.child(field_label(self.label("Несохранённый черновик (только чтение)","Unsaved draft (read only)"))).child(self.local_editor.clone()))
            .when_some(self.state.recovery.as_ref(),|el,r|el.child(format!("{} · {}",self.label("Последняя валидная локальная копия (только чтение)","Last valid local copy (read only)"),r.revision))
                .child(row().children(r.profiles.iter().map(|profile|{let target=profile.id.clone();let selected=Some(&target)==r.selected_profile.as_ref();self.button(format!("recovery-{target}"),format!("{} · v{}{}",profile.name,profile.schema_version,if selected{" ✓"}else{""}),!busy&&!selected,move|this,cx|this.recover_local(Some(target.clone()),cx),cx)})))
                .child(readonly_json(ReadonlyJsonSource::RecoveryCurrent,self.label("Сохранённый JSON","Saved JSON"),r.current_json.as_deref().unwrap_or(""),self.english,cx,self))
                .child(readonly_json(ReadonlyJsonSource::RecoveryOriginal,self.label("Исходный JSON","Original JSON"),r.original_json.as_deref().unwrap_or(""),self.english,cx,self)))
    }
    fn yes_no(&self, value: bool) -> &'static str {
        if value {
            self.label("Да", "Yes")
        } else {
            self.label("Нет", "No")
        }
    }
    fn imported_lab_sample_label(&self, sample: &gge_ipc::diagnostics::ImportedSample) -> String {
        use gge_ipc::diagnostics::RawGpuOutcome;
        let raw = sample.raw;
        let evidence = match raw.outcome {
            RawGpuOutcome::Interval {
                start_tick,
                end_tick,
                frequency_hz,
            } => format!(
                "{} ns · ticks {start_tick}..{end_tick} · {frequency_hz} Hz",
                sample.elapsed_ns.expect("validated exact interval")
            ),
            RawGpuOutcome::Discarded { reason } => format!(
                "{}: {reason:?}",
                self.label(
                    "Отброшено, время недоступно",
                    "Discarded, timing unavailable"
                )
            ),
            RawGpuOutcome::Skipped { reason } => format!(
                "{}: {reason:?}",
                self.label("Пропущено, время недоступно", "Skipped, timing unavailable")
            ),
            RawGpuOutcome::Unavailable { reason } => {
                format!("{}: {reason:?}", self.label("Недоступно", "Unavailable"))
            }
            RawGpuOutcome::Pending => self
                .label("Ожидает, время недоступно", "Pending, timing unavailable")
                .to_owned(),
        };
        format!(
            "{} {} · {} {} · {evidence}",
            self.label("Кадр стенда", "Lab frame"),
            raw.frame_index,
            self.label("Проход", "Pass"),
            raw.pass_index
        )
    }
    fn imported_lab_graph(
        &self,
        report: &gge_ipc::diagnostics::ImportedLabReport,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use gge_ipc::diagnostics::{Backend, MAX_PASS_INDEX, RawGpuOutcome};
        let lab = &self.lab_diagnostics;
        let mut group = div().id("imported-lab-graph").accessibility_id("imported-lab-graph").role(Role::Group)
            .aria_label(self.label("График заявленных интервалов отдельного стенда", "Reported standalone lab timing graph"))
            .flex().flex_col().gap_2()
            .child(self.label("Заявленные интервалы, источник не подтверждён; не игровой GPU, не FPS и не суммарное время эффекта.", "Reported intervals, source unauthenticated; not game GPU, FPS or aggregate effect timing."));
        let Some(plot) = lab.graph_plot() else {
            return group.child(status(
                "imported-lab-graph-scale",
                self.label(
                    "Нет заявленных строк для графика.",
                    "No reported rows to plot.",
                ),
            ));
        };
        let source = match report.adapter().map(|a| a.backend) {
            Some(Backend::Warp) => self.label(
                "Неподтверждённый источник · WARP (программный адаптер)",
                "Unauthenticated source · WARP (software adapter)",
            ),
            Some(Backend::Hardware) => self.label(
                "Неподтверждённый источник · аппаратный адаптер (заявлено)",
                "Unauthenticated source · Hardware adapter (reported)",
            ),
            None => self.label(
                "Неподтверждённый источник · адаптер недоступен",
                "Unauthenticated source · adapter unavailable",
            ),
        };
        let series = plot.series;
        let enabled = !lab.busy();
        group = group
            .child(status("imported-lab-graph-source", source))
            .child(field_label(
                self.label("Эффект (только заявленные)", "Effect (reported only)"),
            ))
            .child(
                row().children(
                    gge_presets::EffectId::ALL
                        .into_iter()
                        .filter(|effect| {
                            report
                                .samples()
                                .iter()
                                .any(|sample| sample.raw.effect == *effect)
                        })
                        .map(|effect| {
                            let selected = effect == series.effect;
                            let label = format!(
                                "{} {}{}",
                                self.label("Эффект", "Effect"),
                                effect.as_str(),
                                if selected {
                                    self.label(" (выбран)", " (selected)")
                                } else {
                                    ""
                                }
                            );
                            self.button(
                                format!("imported-lab-graph-effect-{}", effect.as_str()),
                                label,
                                enabled && !selected,
                                move |this, _| {
                                    if !this.lab_diagnostics.select_graph_effect(effect) {
                                        this.stale_action = true;
                                    }
                                },
                                cx,
                            )
                        }),
                ),
            )
            .child(field_label(
                self.label("Проход (только заявленные)", "Pass (reported only)"),
            ))
            .child(
                row().children(
                    (0..=MAX_PASS_INDEX)
                        .filter(|pass| {
                            report.samples().iter().any(|sample| {
                                sample.raw.effect == series.effect && sample.raw.pass_index == *pass
                            })
                        })
                        .map(|pass| {
                            let selected = pass == series.pass;
                            let label = format!(
                                "{} {pass}{}",
                                self.label("Проход", "Pass"),
                                if selected {
                                    self.label(" (выбран)", " (selected)")
                                } else {
                                    ""
                                }
                            );
                            self.button(
                                format!("imported-lab-graph-pass-{pass}"),
                                label,
                                enabled && !selected,
                                move |this, _| {
                                    if !this.lab_diagnostics.select_graph_pass(pass) {
                                        this.stale_action = true;
                                    }
                                },
                                cx,
                            )
                        }),
                ),
            );
        let scale = if let Some(max) = plot.max_ns {
            format!(
                "{} 0..{max} ns",
                self.label("Заявленная шкала времени", "Reported elapsed scale")
            )
        } else {
            self.label("Числовая шкала недоступна", "No numeric scale")
                .to_owned()
        };
        let scale = format!(
            "{} · {} {} · {} {}..{} · {scale}",
            series.effect.as_str(),
            self.label("Проход", "Pass"),
            series.pass,
            self.label("Кадры стенда", "Lab frames"),
            plot.first_frame,
            plot.last_frame
        );
        const DISCARDED_COLOR: u32 = 0xf18a7e;
        const SKIPPED_COLOR: u32 = 0xf4cb7a;
        const PENDING_COLOR: u32 = 0xa2c5ef;
        const UNAVAILABLE_COLOR: u32 = 0xb9a6d8;
        // Plot pixel coordinates are strictly bounded integers. No line joins,
        // zero-fill, interpolation or float duration arithmetic.
        let chart = div()
            .relative()
            .w(px(280.))
            .h(px(156.))
            .rounded_md()
            .bg(rgb(0x10191d))
            .when(plot.max_ns.is_some(), |chart| {
                chart.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .top(px(8. + f32::from(lab_diagnostics::TIMING_SPAN_PX)))
                        .w(px(f32::from(lab_diagnostics::FRAME_SPAN_PX)))
                        .h(px(1.))
                        .bg(rgb(0x64807f)),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .top(px(140.))
                    .w(px(f32::from(lab_diagnostics::FRAME_SPAN_PX)))
                    .h(px(1.))
                    .bg(rgb(0x645b48)),
            )
            .children(plot.points.iter().map(|point| {
                let raw = point.sample.raw;
                let id = SharedString::from(format!(
                    "imported-lab-graph-point-{}-{}-{}",
                    raw.effect.as_str(),
                    raw.frame_index,
                    raw.pass_index
                ));
                let numeric = point.y.is_some();
                let detail = self.imported_lab_sample_label(&point.sample);
                let label = format!(
                    "{} · {detail}",
                    if numeric {
                        self.label("Точка", "Point")
                    } else {
                        self.label("Разрыв (нет времени)", "Gap (no timing)")
                    }
                );
                let color = match raw.outcome {
                    RawGpuOutcome::Interval { .. } => 0x89e4c8,
                    RawGpuOutcome::Discarded { .. } => DISCARDED_COLOR,
                    RawGpuOutcome::Skipped { .. } => SKIPPED_COLOR,
                    RawGpuOutcome::Pending => PENDING_COLOR,
                    RawGpuOutcome::Unavailable { .. } => UNAVAILABLE_COLOR,
                };
                let x = 8. + f32::from(point.x) - 3.;
                let y = point.y.map_or(140., |y| 8. + f32::from(y)) - 3.;
                div()
                    .id(id.clone())
                    .accessibility_id(id)
                    .role(Role::Group)
                    .aria_label(label)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(7.))
                    .h(px(7.))
                    .bg(rgb(color))
                    .when(numeric, |el| el.rounded_full())
            }));
        let missing_legend = [
            (DISCARDED_COLOR, self.label("Отброшено", "Discarded")),
            (SKIPPED_COLOR, self.label("Пропущено", "Skipped")),
            (PENDING_COLOR, self.label("Ожидает", "Pending")),
            (UNAVAILABLE_COLOR, self.label("Недоступно", "Unavailable")),
        ];
        group.child(status("imported-lab-graph-scale", scale))
            .child(chart)
            .child(row().children(missing_legend.into_iter().map(|(color, label)| {
                div().flex().gap_1().items_center()
                    .child(div().w(px(7.)).h(px(7.)).bg(rgb(color)))
                    .child(field_label(label))
            })))
            .child(field_label(self.label("Круги — заявленные интервалы (ноль на нижней оси); квадраты в отдельной нижней полосе — без времени. Пустые кадры не заполнены; точки могут перекрываться на экране. Точные исходные строки ниже.", "Circles are reported intervals (zero on the lower numeric axis); squares in the separate lower lane have no timing. Unreported frames stay blank; points may overlap at screen resolution. Exact raw rows below.")))
    }
    fn memory_segment_panel(
        &self,
        id: &'static str,
        title: &'static str,
        segment: gge_ipc::diagnostics::ImportedMemorySegment,
    ) -> impl IntoElement {
        use gge_ipc::diagnostics::ImportedMemorySegment;
        let mut group = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(title)
            .flex()
            .flex_col()
            .gap_1()
            .child(title);
        let segment_status = match segment {
            ImportedMemorySegment::Reported(_) => self
                .label(
                    "Заявленное наблюдение процесса",
                    "Reported process observation",
                )
                .to_owned(),
            ImportedMemorySegment::NativeQueryFailed(hr) => format!(
                "{} · HRESULT {hr}",
                self.label(
                    "Недоступно: отказ запроса DXGI",
                    "Unavailable: DXGI query failed"
                )
            ),
            ImportedMemorySegment::ZeroBudget => self
                .label(
                    "Недоступно: DXGI вернул нулевой бюджет; числового наблюдения нет.",
                    "Unavailable: zero DXGI budget; no numeric observation.",
                )
                .to_owned(),
        };
        let status_id = SharedString::from(format!("{id}-status"));
        group = group.child(
            div()
                .id(status_id.clone())
                .accessibility_id(status_id)
                .role(Role::Status)
                .aria_label(segment_status.clone())
                .child(segment_status),
        );
        if let ImportedMemorySegment::Reported(info) = segment {
            for (field, label, bytes) in [
                (
                    "budget",
                    self.label("Бюджет", "Budget"),
                    info.budget_bytes.get(),
                ),
                (
                    "usage",
                    self.label("Текущее использование процесса", "Current process usage"),
                    info.current_usage_bytes,
                ),
                (
                    "available-reservation",
                    self.label("Доступно для резервирования", "Available for reservation"),
                    info.available_for_reservation_bytes,
                ),
                (
                    "reservation",
                    self.label("Текущее резервирование", "Current reservation"),
                    info.current_reservation_bytes,
                ),
            ] {
                let id = SharedString::from(format!("{id}-{field}"));
                let label = format!("{label}: {bytes} {}", self.label("байт", "bytes"));
                group = group.child(
                    div()
                        .id(id.clone())
                        .accessibility_id(id)
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .child(label),
                );
            }
        }
        group
    }
    fn imported_memory_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        use gge_ipc::diagnostics::{
            Backend, ImportedMemoryAdapter, ImportedMemoryObservation, ImportedMemoryUnavailable,
        };
        use lab_diagnostics::MemoryStatus;
        let lab = &self.lab_diagnostics;
        let detail = match lab.memory_status() {
            MemoryStatus::Empty => {
                self.label("Отчёт памяти не выбран.", "No memory report selected.")
            }
            MemoryStatus::Choosing => self.label(
                "Выберите отдельный JSON памяти.",
                "Choose standalone memory JSON.",
            ),
            MemoryStatus::Reading => self.label(
                "Проверяем выбранные данные…",
                "Checking selected memory data…",
            ),
            MemoryStatus::Ready => self.label(
                "Структура отчёта памяти проверена. Источник не подтверждён.",
                "Memory report structure checked. Source unauthenticated.",
            ),
            MemoryStatus::Canceled => self.label(
                "Выбор отчёта памяти отменён.",
                "Memory report selection canceled.",
            ),
            MemoryStatus::Refused => self.label(
                "Отчёт памяти отклонён; прежнее наблюдение скрыто.",
                "Memory report refused; prior observation retired.",
            ),
        };
        panel().id("imported-memory-panel").accessibility_id("imported-memory-panel").role(Role::Group)
            .aria_label(self.label("Отдельный отчёт бюджета видеопамяти", "Standalone video-memory budget report"))
            .child(self.label("Заявленное разовое наблюдение процесса отдельного D3D11-стенда после его собственных отправок и сбора запросов. Источник не подтверждён. Это не текущий runtime, не общий объём VRAM, не физическая резидентность, FPS или данные GTA.", "Reported one-shot process observation of a standalone D3D11 lab after its own submissions and bounded query collection. Source unauthenticated. Not current runtime, total VRAM, physical residency, FPS or GTA data."))
            .child(self.button("imported-memory-open", self.label("Открыть отчёт бюджета видеопамяти", "Open standalone memory budget report"), !lab.busy(), Self::import_memory_diagnostics, cx))
            .child(status("imported-memory-status", detail))
            .when_some(lab.memory_report(), |el, report| {
                let requested = match report.requested_driver() {
                    Backend::Warp => "WARP",
                    Backend::Hardware => self.label("Аппаратный", "Hardware"),
                };
                let observed = match report.observation() {
                    ImportedMemoryObservation::Hardware { .. } => Some(ImportedMemoryAdapter::Hardware),
                    ImportedMemoryObservation::Unavailable { observed_adapter, .. } => observed_adapter,
                };
                let observed = match observed {
                    Some(ImportedMemoryAdapter::Hardware) => self.label("аппаратный (заявлено)", "hardware (reported)"),
                    Some(ImportedMemoryAdapter::Software) => self.label("программный (заявлено)", "software (reported)"),
                    None => self.label("недоступно", "unavailable"),
                };
                let el = el.child(status("imported-memory-source", format!("{} · {}: {requested} · {}: {observed}", self.label("Неподтверждённый источник", "Unauthenticated source"), self.label("Запрошенный драйвер", "Requested driver"), self.label("Наблюдаемый адаптер", "Observed adapter"))));
                match report.observation() {
                    ImportedMemoryObservation::Hardware { local, non_local } => el
                        .child(self.label("Независимые сегменты node 0. Не суммировать и не считать их выделенной физической VRAM.", "Independent node 0 segments. Do not sum or infer dedicated physical VRAM."))
                        .child(self.memory_segment_panel("imported-memory-local", "LOCAL", local))
                        .child(self.memory_segment_panel("imported-memory-non-local", "NON_LOCAL", non_local)),
                    ImportedMemoryObservation::Unavailable { reason, .. } => {
                        let label = match reason {
                            ImportedMemoryUnavailable::DeviceRemoved(hr) => format!("{} · HRESULT {hr}", self.label("Устройство удалено", "Device removed")),
                            ImportedMemoryUnavailable::AdapterIdentityFailed(hr) => format!("{} · HRESULT {hr}", self.label("Идентификация адаптера не удалась", "Adapter identity failed")),
                            ImportedMemoryUnavailable::BackendMismatch => self.label("Несоответствие запрошенного и наблюдаемого адаптера", "Requested/observed adapter mismatch").to_owned(),
                            ImportedMemoryUnavailable::SoftwareAdapter => self.label("Программный адаптер (WARP); числовых данных памяти нет.", "Software adapter (WARP); no numeric memory observation.").to_owned(),
                            ImportedMemoryUnavailable::Adapter3Unavailable(hr) => format!("{} · HRESULT {hr}", self.label("IDXGIAdapter3 недоступен", "IDXGIAdapter3 unavailable")),
                        };
                        el.child(status("imported-memory-unavailable", label))
                    }
                }
            })
    }
    fn imported_lab_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        use gge_ipc::diagnostics::{Backend, FeatureLevel};
        let lab = &self.lab_diagnostics;
        let text = match lab.status {
            LabStatus::Empty => self.label(
                "Отдельный отчёт не выбран.",
                "No standalone report selected.",
            ),
            LabStatus::ChoosingImport => self.label(
                "Выберите отдельный JSON отчёт.",
                "Choose standalone JSON report.",
            ),
            LabStatus::Reading => {
                self.label("Проверяем выбранные данные…", "Checking selected data…")
            }
            LabStatus::Ready => self.label(
                "Проверена структура импортированного отчёта. Источник не подтверждён.",
                "Imported report structure checked. Source unauthenticated.",
            ),
            LabStatus::CopyRequested => self.label(
                "Запрошено копирование импортированного JSON.",
                "Imported JSON copy requested.",
            ),
            LabStatus::CsvCopyRequested => self.label(
                "Запрошено копирование заявленных таймингов CSV.",
                "Reported timing CSV copy requested.",
            ),
            LabStatus::ChoosingExport => {
                self.label("Выберите новый JSON.", "Choose a new JSON destination.")
            }
            LabStatus::Writing => self.label("Сохраняем новый JSON…", "Saving new JSON…"),
            LabStatus::Saved => self.label(
                "Новый файл сохранён и проверен.",
                "New file saved and verified.",
            ),
            LabStatus::PreparingCsvExport => {
                self.label("Подготавливаем новый CSV…", "Preparing new CSV…")
            }
            LabStatus::WritingCsv => self.label("Сохраняем новый CSV…", "Saving new CSV…"),
            LabStatus::CsvSaved => self.label(
                "Новый CSV сохранён и проверен.",
                "New CSV file saved and verified.",
            ),
            LabStatus::Canceled => self.label("Выбор отменён.", "Selection canceled."),
            LabStatus::Refused => self.label(
                "Операция отклонена; данные и существующие файлы не изменены.",
                "Operation refused; source and existing files unchanged.",
            ),
            LabStatus::Uncertain => self.label(
                "Запись не подтверждена; возможен неполный новый файл.",
                "Write unconfirmed; a partial new file may exist.",
            ),
        };
        panel().id("imported-lab-panel").accessibility_id("imported-lab-panel").role(Role::Group)
            .aria_label(self.label("Отдельный импортированный стенд", "Separate imported lab"))
            .child(self.label("Импортированный источник не подтверждён. Только заявленные измерения отдельного стенда; не текущая сессия runtime, не игровой GPU, FPS или VRAM.", "Imported source unauthenticated. Reported standalone lab measurements only; not the current runtime session, game GPU, FPS or VRAM."))
            .child(self.button("imported-lab-open", self.label("Открыть отчёт отдельного стенда", "Open standalone lab report"), !lab.busy(), Self::import_lab_diagnostics, cx))
            .child(status("imported-lab-status", text))
            .when_some(lab.report(), |el, report| {
                let adapter = if let Some(a) = report.adapter() {
                    let backend = match a.backend { Backend::Warp => self.label("WARP (программный адаптер)", "WARP (software adapter)"), Backend::Hardware => self.label("Аппаратный адаптер (заявлено)", "Hardware adapter (reported)") };
                    let fl = match a.feature_level { FeatureLevel::L11_0 => "11_0", FeatureLevel::L11_1 => "11_1" };
                    format!("{}: {backend} · D3D11 FL {fl}", self.label("Неподтверждённый источник", "Unauthenticated source"))
                } else {
                    format!("{}: {:?}", self.label("Заявленные измерения недоступны", "Reported measurements unavailable"), report.unavailable().expect("closed unavailable report"))
                };
                el.child(status("imported-lab-source", adapter))
                    .child(self.imported_lab_graph(report, cx))
                    .children(gge_presets::EffectId::ALL.into_iter().zip(report.counts()).map(|(effect, counts)| {
                        let measured = if counts.valid != 0 {
                            self.label("Заявленные действительные интервалы", "Reported valid intervals")
                        } else if *counts == gge_ipc::diagnostics::ImportedCounts::default() {
                            self.label("Не измерялось", "Not measured")
                        } else {
                            self.label("Нет действительных интервалов", "No valid intervals")
                        };
                        let label = format!("{} · {measured} · {}: {} · {}: {} · {}: {} · {}: {} · {}: {}", effect.as_str(), self.label("Действительные", "Valid"), counts.valid, self.label("Отброшено", "Discarded"), counts.discarded, self.label("Пропущено", "Skipped"), counts.skipped, self.label("Недоступно", "Unavailable"), counts.unavailable, self.label("Ожидает", "Pending"), counts.pending);
                        let id = SharedString::from(format!("imported-lab-effect-{}", effect.as_str()));
                        div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(label.clone()).child(label)
                            .children(report.samples().iter().filter(|sample| sample.raw.effect == effect).map(|sample| {
                                let raw = sample.raw;
                                let label = self.imported_lab_sample_label(sample);
                                let id=SharedString::from(format!("imported-lab-sample-{}-{}-{}", effect.as_str(), raw.frame_index, raw.pass_index));
                                div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(label.clone()).child(label)
                            }))
                    }))
            })
            .child(row()
                .child(self.button("imported-lab-copy", self.label("Копировать импортированный JSON", "Copy imported JSON"), lab.can_export(), Self::copy_imported_lab, cx))
                .child(self.button("imported-lab-copy-csv", self.label("Копировать заявленные тайминги CSV", "Copy reported timing CSV"), lab.can_export(), Self::copy_imported_timing_csv, cx))
                .child(self.button("imported-lab-save", self.label("Сохранить новый импортированный JSON", "Save new imported JSON"), lab.can_export(), Self::save_imported_lab, cx)))
            .child(self.label("Или явно сохраните новый файл только в папке Документы текущего пользователя. Имя: 1–64 латинских букв, цифр, - или _, окончание .json или .csv для заявленных таймингов. Без пути или замены файла.", "Or explicitly save a new file only in the current user's Documents folder. Filename: 1–64 ASCII letters, digits, - or _, ending .json or .csv for reported timings. No path or overwrite."))
            .child(self.imported_lab_name.clone())
            .child(status("imported-lab-export-name-status", if lab_diagnostics::DocumentName::parse(&self.imported_lab_name.read(cx).text).is_some() || lab_diagnostics::CsvDocumentName::parse(&self.imported_lab_name.read(cx).text).is_some() {
                self.label("Имя допустимо; только новый файл.", "Filename accepted; new file only.")
            } else {
                self.label("Введите допустимое имя нового JSON или CSV.", "Enter a valid new JSON or CSV filename.")
            }))
            .child(row()
                .child(self.button("imported-lab-save-documents", self.label("Сохранить новый JSON в Документах", "Save new JSON in Documents"), self.can_edit_imported_lab_name() && lab_diagnostics::DocumentName::parse(&self.imported_lab_name.read(cx).text).is_some(), Self::save_imported_lab_documents, cx))
                .child(self.button("imported-lab-save-csv-documents", self.label("Сохранить новый CSV таймингов в Документах", "Save new timing CSV in Documents"), self.can_edit_imported_lab_name() && lab_diagnostics::CsvDocumentName::parse(&self.imported_lab_name.read(cx).text).is_some(), Self::save_imported_csv_documents, cx)))
    }
    fn advanced_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let available = self.state.runtime.target().is_some() && !self.state.runtime_busy();
        let export = self.state.can_export_diagnostics();
        let report = self.state.advanced.report.as_ref();
        let unavailable = self.label("Недоступно", "Unavailable");
        let text = match self.state.advanced.status {
            ReportStatus::NotRead => self.label(
                "Нет свежего отчёта. Явно прочитайте стенд.",
                "No current report. Explicitly read the lab.",
            ),
            ReportStatus::Collecting => self.label(
                "Чтение трёх коррелированных ответов…",
                "Reading three correlated replies…",
            ),
            ReportStatus::Ready => self.label(
                "Отчёт собственного стенда готов.",
                "Owned-lab report ready.",
            ),
            ReportStatus::CopyRequested => self.label(
                "Запрошено копирование очищенного отчёта.",
                "Redacted report copy requested.",
            ),
            ReportStatus::Unavailable => self.label(
                "Нет согласованных данных; подключитесь и сверяйте состояние.",
                "No coherent data; reconnect and compare state.",
            ),
            ReportStatus::Choosing => self.label(
                "Выберите новую папку и имя JSON.",
                "Choose a new JSON destination.",
            ),
            ReportStatus::Writing => self.label(
                "Проверяем и сохраняем новый файл…",
                "Verifying and saving a new file…",
            ),
            ReportStatus::Saved => self.label(
                "Новый файл сохранён и проверен.",
                "New file saved and verified.",
            ),
            ReportStatus::Canceled => self.label("Выбор файла отменён.", "File choice canceled."),
            ReportStatus::Refused => self.label(
                "Запись отклонена; существующие файлы не заменены.",
                "Write refused; existing files not replaced.",
            ),
            ReportStatus::Uncertain => self.label(
                "Запись не подтверждена. Возможен неполный новый файл; проверьте его явно.",
                "Write unconfirmed. A partial new file may exist; inspect it explicitly.",
            ),
        };
        let frame = |value: Option<u64>| {
            value
                .map(|n| n.to_string())
                .unwrap_or_else(|| unavailable.to_owned())
        };
        panel().id("advanced-panel").role(Role::Group).aria_label(self.label("Расширенная диагностика","Advanced diagnostics"))
            .child(self.button("advanced-toggle",self.label("Расширенная диагностика","Advanced diagnostics"),true,|this,_|this.show_advanced_diagnostics= !this.show_advanced_diagnostics,cx))
            .when(self.show_advanced_diagnostics, |el| el
                .child(self.label("Только проверенные данные собственного стенда; JSON не содержит идентификаторов сессии, запросов, профилей, конфигурации или путей. Нет автоматического экспорта.", "Only checked owned-lab data; JSON excludes session and request IDs, profiles, configuration and paths. No automatic export."))
                .child(self.button("advanced-read",self.label("Прочитать диагностический отчёт","Read diagnostic report"),available,Self::read_advanced_diagnostics,cx))
                .child(status("advanced-status",text))
                .when_some(report, |el, r| {
                    let summary = format!("{}: {} · {}: {} · {}: {} · {}: {} · CPU submit, ns: {} · Master: {}",
                        self.label("Ревизия runtime","Runtime revision"),r.target.revision,
                        self.label("Кадр состояния","Status frame"),frame(r.status_frame),
                        self.label("Кадр метрик","Metrics frame"),frame(r.metrics_frame),
                        self.label("Отправлено кадров","Frames submitted"),r.submitted_frames,
                        frame(r.cpu_submit_ns),self.yes_no(r.master_requested));
                    el.child(div().id("advanced-observation").accessibility_id("advanced-observation").role(Role::Group).aria_label(summary.clone()).child(summary))
                        .children(r.effects.iter().map(|row|{
                            let label=format!("{} · {}: {} · {}: {} · {} · {}: {}",
                                row.id,self.label("Запрошено","Requested"),self.yes_no(row.requested),
                                self.label("После master","After master"),self.yes_no(row.effective),
                                self.label("Недоступно: нет подтверждённого эффекта","Unavailable: no confirmed effect"),
                                self.label("Игровые эффекты применены","Game effects applied"),self.yes_no(false));
                            let id=SharedString::from(format!("advanced-effect-{}",row.id));
                            div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(label.clone()).child(label)
                        }))
                })
                .child(self.label("Текущая сессия runtime: GPU per-effect / FPS / VRAM недоступно (нет связанного замера)", "Current runtime session: GPU per-effect / FPS / VRAM unavailable (no linked measurement)"))
                .child(row()
                    .child(self.button("advanced-copy",self.label("Копировать очищенный JSON","Copy redacted JSON"),export,Self::copy_advanced_diagnostics,cx))
                    .child(self.button("advanced-save",self.label("Сохранить новый JSON","Save new JSON"),export,Self::save_advanced_diagnostics,cx)))
                .child(self.imported_lab_panel(cx))
                .child(self.imported_memory_panel(cx))
            )
    }
    fn owned_gpu_history_panel(
        &self,
        history: &crate::owned_gpu_history::GpuHistory,
    ) -> impl IntoElement {
        use crate::owned_gpu_history::{FRAME_SPAN, ReadOutcome, TIMING_SPAN};
        let title = self.label(
            "Недавние явные наблюдения этого стенда",
            "Recent explicit observations of this lab",
        );
        let mut group = div().id("lab-gpu-history").accessibility_id("lab-gpu-history")
            .role(Role::Group).aria_label(title).flex().flex_col().gap_2()
            .child(field_label(title))
            .child(status("lab-gpu-history-count", format!(
                "{}: {} · {}: {}",
                self.label("Калиброванные кадры", "Calibrated frames"),
                history.samples().len(),
                self.label("Чтения", "Reads"),
                history.reads().len(),
            )))
            .child(self.label("До 32 различных калиброванных кадров и 32 чтений этой сессии и ревизии. Графики собственных интервалов без Present; не весь кадр, не FPS, не VRAM и не игра. Только явные запросы; нет автоматического опроса.", "Up to 32 distinct calibrated frames and 32 reads of this session and revision. Owned intervals without Present; not whole-frame timing, FPS, VRAM or the game. Explicit reads only; no automatic polling."));
        for (backend, backend_id, backend_label) in [
            (
                OwnedGpuBackend::Warp,
                "warp",
                self.label("WARP (программный)", "WARP (software)"),
            ),
            (
                OwnedGpuBackend::Hardware,
                "hardware",
                self.label("Аппаратный D3D11", "D3D11 hardware"),
            ),
        ] {
            for (route, route_id) in [(OwnedGpuRoute::Cold, "Cold"), (OwnedGpuRoute::Warm, "Warm")]
            {
                let Some(plot) = history.plot(backend, route) else {
                    continue;
                };
                let series_id =
                    SharedString::from(format!("lab-gpu-history-series-{backend_id}-{route_id}"));
                let scale = format!(
                    "{backend_label} · {route_id} · {} {}..{} · 0..{} ns",
                    self.label("Кадры замера", "Sample frames"),
                    plot.first,
                    plot.last,
                    plot.max_ns,
                );
                let points = div().relative().w(px(280.)).h(px(128.)).rounded_md().bg(rgb(0x10191d))
                    .child(div().absolute().left(px(8.)).top(px(8. + f32::from(TIMING_SPAN)))
                        .w(px(f32::from(FRAME_SPAN))).h(px(1.)).bg(rgb(0x64807f)))
                    .children(plot.points.iter().map(|point| {
                        let sample = point.receipt.sample;
                        let id = SharedString::from(format!("lab-gpu-history-point-{backend_id}-{route_id}-{}", sample.frame_id));
                        let detail = format!(
                            "{backend_label} · {route_id} · {}: {} · {}: {} · ticks {}..{} @ {} Hz · {} ns",
                            self.label("Кадр замера", "Sample frame"),
                            sample.frame_id,
                            self.label("Ревизия", "Revision"),
                            sample.revision,
                            sample.start_tick, sample.end_tick, sample.frequency_hz,
                            point.receipt.elapsed_ns,
                        );
                        div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(detail)
                            .absolute().left(px(8. + f32::from(point.x) - 3.))
                            .top(px(8. + f32::from(point.y) - 3.)).w(px(7.)).h(px(7.))
                            .bg(rgb(0x89e4c8)).rounded_full()
                    }));
                group = group.child(
                    div()
                        .id(series_id.clone())
                        .accessibility_id(series_id)
                        .role(Role::Group)
                        .aria_label(scale.clone())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(field_label(&scale))
                        .child(points)
                        .children(plot.points.iter().map(|point| {
                            let sample = point.receipt.sample;
                            div().text_sm().child(format!(
                                "{} {} · ticks {}..{} @ {} Hz · {} ns",
                                self.label("Кадр замера", "Sample frame"),
                                sample.frame_id,
                                sample.start_tick,
                                sample.end_tick,
                                sample.frequency_hz,
                                point.receipt.elapsed_ns,
                            ))
                        })),
                );
            }
        }
        group.child(field_label(self.label("Точка — отдельный калиброванный кадр; ноль на нижней оси. Пустые кадры не заполнены. Чтения ниже — не кадры замера и не длительности.", "A point is one calibrated sample frame; zero lies on the bottom axis. Missing frames stay blank. Reads below are not sample frames or durations.")))
            .children(history.reads().iter().enumerate().map(|(index, read)| {
                let id = SharedString::from(format!("lab-gpu-history-read-{index}"));
                let frame = read.read_frame.map_or_else(
                    || self.label("Кадр чтения недоступен", "Read frame unavailable").to_owned(),
                    |frame| format!("{}: {frame}", self.label("Кадр чтения", "Read frame")),
                );
                let outcome = match read.outcome {
                    ReadOutcome::Unavailable => self.label("Наблюдение недоступно", "Observation unavailable").to_owned(),
                    ReadOutcome::Refused => self.label("Коррелированный отказ без кадра", "Correlated refusal without a frame").to_owned(),
                    ReadOutcome::Settled { snapshot_frame, backend, capture_state, attempt } => {
                        let backend = match backend {
                            Some(OwnedGpuBackend::Warp) => self.label("WARP (программный)", "WARP (software)"),
                            Some(OwnedGpuBackend::Hardware) => self.label("Аппаратный D3D11", "D3D11 hardware"),
                            None => self.label("Адаптер недоступен", "Backend unavailable"),
                        };
                        let capture = match capture_state {
                            OwnedGpuCaptureState::Disabled => self.label("Отключено", "Disabled"),
                            OwnedGpuCaptureState::WaitingForAuto => self.label("Ожидание Auto", "Waiting for Auto"),
                            OwnedGpuCaptureState::Collecting => self.label("Сбор", "Collecting"),
                            OwnedGpuCaptureState::ActiveTarget => self.label("Цель сбора достигнута", "Capture target reached"),
                            OwnedGpuCaptureState::AttemptCap => self.label("Лимит попыток достигнут", "Attempt limit reached"),
                            OwnedGpuCaptureState::OwnerStopped => self.label("Сбор остановлен", "Capture stopped"),
                            OwnedGpuCaptureState::Retired => self.label("Запросы недоступны", "Queries unavailable"),
                        };
                        let attempt = match attempt {
                            Some(OwnedGpuAttemptOutcome::Calibrated) => self.label("Калибрована", "Calibrated"),
                            Some(OwnedGpuAttemptOutcome::Pending) => self.label("Ожидание", "Pending"),
                            Some(OwnedGpuAttemptOutcome::Skipped) => self.label("Пропущена", "Skipped"),
                            Some(OwnedGpuAttemptOutcome::Discarded) => self.label("Отклонена", "Discarded"),
                            Some(OwnedGpuAttemptOutcome::Unavailable) => self.label("Недоступна", "Unavailable"),
                            None => self.label("Нет", "None"),
                        };
                        format!("{}: {snapshot_frame} · {backend} · {capture} · {}: {attempt}",
                            self.label("Завершённое наблюдение", "Settled observation"),
                            self.label("Последняя попытка", "Latest attempt"))
                    }
                };
                let label = format!("{frame} · {outcome}");
                div().id(id.clone()).accessibility_id(id).role(Role::Group).aria_label(label.clone()).text_sm().child(label)
            }))
    }

    fn owned_gpu_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let title = self.label(
            "Тайминг собственного графа автоэкспозиции",
            "Owned exposure graph timing",
        );
        let el = div()
            .id("owned-gpu-timing")
            .accessibility_id("owned-gpu-timing")
            .role(Role::Group)
            .aria_label(title)
            .flex()
            .flex_col()
            .gap_1()
            .child(field_label(title))
            .child(self.label(
                "Только собственный стенд, без Present. Не весь кадр, не FPS, не VRAM и не измерение игры.",
                "Owned lab only, without Present. Not the whole frame, FPS, VRAM or game performance.",
            ))
            .child(self.button(
                "lab-read-gpu-timing",
                self.label("Прочитать GPU-тайминг", "Read GPU timing"),
                !self.state.runtime_busy() && self.state.runtime.target().is_some(),
                Self::read_owned_gpu_metrics,
                cx,
            ))
            .when_some(self.state.gpu_history(), |el, history| el.child(self.owned_gpu_history_panel(history)));
        match self.state.gpu_observation() {
            Some(GpuObservation::Reading) => el.child(status(
                "lab-gpu-timing-status",
                self.label("Чтение наблюдения…", "Reading observation…"),
            )),
            Some(GpuObservation::Unavailable) => el.child(status(
                "lab-gpu-timing-status",
                self.label("Тайминг недоступен.", "Timing unavailable."),
            )),
            Some(GpuObservation::Ready(reading)) => {
                let snapshot = reading.snapshot();
                let capture = match snapshot.capture_state {
                    OwnedGpuCaptureState::Disabled => self.label("Отключено", "Disabled"),
                    OwnedGpuCaptureState::WaitingForAuto => {
                        self.label("Ожидание Auto", "Waiting for Auto")
                    }
                    OwnedGpuCaptureState::Collecting => self.label("Сбор", "Collecting"),
                    OwnedGpuCaptureState::ActiveTarget => {
                        self.label("Цель сбора достигнута", "Capture target reached")
                    }
                    OwnedGpuCaptureState::AttemptCap => {
                        self.label("Лимит попыток достигнут", "Attempt limit reached")
                    }
                    OwnedGpuCaptureState::OwnerStopped => {
                        self.label("Сбор остановлен", "Capture stopped")
                    }
                    OwnedGpuCaptureState::Retired => {
                        self.label("Запросы недоступны", "Queries unavailable")
                    }
                };
                let backend = match snapshot.backend {
                    Some(OwnedGpuBackend::Warp) => {
                        self.label("WARP (программный)", "WARP (software)")
                    }
                    Some(OwnedGpuBackend::Hardware) => {
                        self.label("Аппаратный D3D11", "D3D11 hardware")
                    }
                    None => self.label("Недоступен", "Unavailable"),
                };
                let attempt = match snapshot.latest_attempt.map(|a| a.outcome) {
                    Some(OwnedGpuAttemptOutcome::Calibrated) => {
                        self.label("Калибрована", "Calibrated")
                    }
                    Some(OwnedGpuAttemptOutcome::Pending) => self.label("Ожидание", "Pending"),
                    Some(OwnedGpuAttemptOutcome::Skipped) => self.label("Пропущена", "Skipped"),
                    Some(OwnedGpuAttemptOutcome::Discarded) => self.label("Отклонена", "Discarded"),
                    Some(OwnedGpuAttemptOutcome::Unavailable) => {
                        self.label("Недоступна", "Unavailable")
                    }
                    None => self.label("Нет", "None"),
                };
                let el = el
                    .child(status("lab-gpu-timing-status", capture))
                    .child(format!(
                        "{}: {backend} · {}: {attempt}",
                        self.label("Драйвер", "Backend"),
                        self.label("Последняя попытка", "Latest attempt"),
                    ))
                    .child(format!(
                        "{}: {} · {}: {} · {}: {}",
                        self.label("Завершённое наблюдение", "Settled observation"),
                        snapshot.frame_id,
                        self.label("Ревизия", "Revision"),
                        snapshot.revision,
                        self.label("Кадр чтения", "Read frame"),
                        reading.read_frame(),
                    ));
                if let Some(sample) = snapshot.latest_calibrated
                    && snapshot.backend.is_some()
                    && let Some(ns) = sample.elapsed_ns()
                {
                    let route = match sample.route {
                        OwnedGpuRoute::Cold => "Cold",
                        OwnedGpuRoute::Warm => "Warm",
                        OwnedGpuRoute::Original => {
                            return el.child(self.label(
                                "Калиброванный интервал недоступен.",
                                "No calibrated interval available.",
                            ));
                        }
                    };
                    let freshness = match sample.freshness {
                        OwnedGpuFreshness::ExactAcceptedFrame => self.label(
                            "Для завершённого наблюдения, не кадра чтения",
                            "Settled observation, not the read frame",
                        ),
                        OwnedGpuFreshness::EarlierSameRevisionAndRoute => self.label(
                            "Ранее в той же ревизии и режиме",
                            "Earlier in the same revision and route",
                        ),
                        OwnedGpuFreshness::Historical => {
                            self.label("Историческое измерение", "Historical observation")
                        }
                    };
                    el.child(status(
                        "lab-gpu-calibrated",
                        format!(
                            "{}: {}.{:06} ms ({ns} ns) · {route} · {}: {} · {}: {}",
                            self.label(
                                "Последний калиброванный интервал",
                                "Last calibrated interval"
                            ),
                            ns / 1_000_000,
                            ns % 1_000_000,
                            self.label("Кадр стенда", "Lab frame"),
                            sample.frame_id,
                            self.label("Ревизия", "Revision"),
                            sample.revision,
                        ),
                    ))
                    .child(freshness)
                } else {
                    el.child(self.label(
                        "Калиброванный интервал недоступен.",
                        "No calibrated interval available.",
                    ))
                }
            }
            _ => el.child(status(
                "lab-gpu-timing-status",
                self.label("Не запрошено.", "Not read."),
            )),
        }
    }
    fn runtime_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let runtime = &self.state.runtime;
        let current = runtime.current.as_ref();
        let busy = self.state.runtime_busy();
        let available = current.is_some() && !busy;
        let local_v2 = self
            .state
            .local_snapshot
            .as_ref()
            .and_then(|s| s.current_json.as_ref())
            .is_some_and(|text| {
                gge_ipc::protocol::ConfigDocument::from_json(text.as_bytes()).is_ok()
            });
        panel().id("runtime-panel").role(Role::Group).aria_label(self.label("Нативный стенд GGE","GGE native lab"))
            .child(heading("lab-title",self.label("Нативный стенд GGE","GGE native lab")))
            .child(self.label("Только явно запущенный собственный стенд D3D11. Это не GTA V, не подключение к игре и не включение игровых эффектов.","Only an explicitly started owned D3D11 lab peer. This is not GTA V, a game attachment, or active game effects."))
            .child(row()
                 .child(self.button("lab-connect",self.label("Подключиться к стенду","Connect to lab"),current.is_none()&&!busy,Self::connect,cx))
                 .child(self.button("lab-refresh",self.label("Прочитать состояние стенда","Read lab state"),available,Self::refresh_runtime,cx))
                 .child(self.button("lab-disconnect",self.label("Отключиться от стенда","Disconnect from lab"),current.is_some()||busy,Self::disconnect,cx)))
            .child(status("lab-status",self.state.runtime_status(self.english)))
            .when_some(current,|el,_|el
                 .child(div().id("lab-session").accessibility_id("lab-session").role(Role::Group).aria_label(runtime.session_receipt(self.english)).child(runtime.session_receipt(self.english)))
                 .when_some(runtime.last_ack.as_ref(),|el,_|el.child(div().id("lab-ack").accessibility_id("lab-ack").role(Role::Group).aria_label(runtime.ack_receipt(self.english)).child(runtime.ack_receipt(self.english))))
                 .child(self.button("lab-metrics",self.label("Наблюдения собственного стенда / Запросы и доступность","Owned-lab observations / Intent and availability"),true,|this,_|this.show_runtime_metrics = !this.show_runtime_metrics,cx))
                 .when(self.show_runtime_metrics,|el|el.when_some(runtime.snapshot.as_ref(),|el,s|el
                      .child(format!("{}: {}",self.label("Master (запрошено)","Master (requested)"),self.yes_no(s.master_requested)))
                      .child(format!("{}: {}",self.label("Отправлено кадров","Frames submitted"),s.submitted_frames))
                      .child(format!("CPU submit, ns: {}",s.cpu_submit_ns.as_deref().unwrap_or(self.label("Недоступно","Unavailable"))))
                      .child(self.label("GPU-эффекты / FPS / VRAM: недоступно","GPU effects / FPS / VRAM: unavailable"))
                      .children(s.effects.iter().map(|g|div().child(format!("{} · {}: {} · {}: {} · {} · {}: {}",g.id,self.label("Запрошено","Requested"),self.yes_no(g.requested),self.label("После master","After master"),self.yes_no(g.effective),self.label("Недоступно: нет подтверждённого эффекта","Unavailable: no confirmed effect"),self.label("Игровые эффекты применены","Game effects applied"),self.yes_no(g.applied))))))
                      .when(runtime.snapshot.is_none(),|el|el.child(self.label("Новые метрики и доступность требуют повторной явной проверки стенда.","New metrics and availability require another explicit lab check.")))
                      .child(self.owned_gpu_panel(cx)))
                 .child(field_label(if runtime.draft.dirty{self.label("JSON намерения runtime (v2) · Черновик","Runtime intent JSON (v2) · Draft")}else{self.label("JSON намерения runtime (v2)","Runtime intent JSON (v2)")}))
                 .child(self.runtime_editor.clone())
                 .when(runtime.draft.dirty&&!runtime.can_apply(),|el|el.child(status("runtime-stale",self.label("Черновик относится к другой сессии или ревизии, либо JSON некорректен. Явно загрузите актуальный JSON.","Draft is stale or invalid. Explicitly load current JSON for a new request."))))
                 .child(self.draft_comparison_panel(Scope::Runtime,cx))
                 .child(row()
                    .child(self.button("lab-use-runtime",if runtime.draft.dirty{self.label("Проверить замену текущим JSON runtime","Review loading current runtime JSON")}else{self.label("Загрузить текущий JSON runtime","Load current runtime JSON")},available&&self.can_replace_draft(DraftReplacementKind::RuntimeCurrent,cx),Self::use_runtime,cx))
                    .child(self.button("lab-use-local",if runtime.draft.dirty{self.label("Проверить замену локальным пресетом v2","Review loading saved local v2 preset")}else{self.label("Загрузить сохранённый локальный пресет v2","Load saved local v2 preset")},available&&!self.state.local_busy()&&local_v2&&self.can_replace_draft(DraftReplacementKind::RuntimeLocalSaved,cx),Self::use_local_runtime,cx))
                    .child(self.button("lab-apply",self.label("Отправить намерение","Send intent"),available&&runtime.can_apply(),Self::apply_runtime,cx)))
                 .when(self.draft_replacement.as_ref().is_some_and(|review|!review.kind().is_local()),|el|el.child(self.draft_replacement_panel(false,cx)))
                 .child(self.effects("lab-effects",self.runtime_effect,available,true,cx))
                 .child(self.parameter_panel(Scope::Runtime,cx))
                 .child(self.button("lab-reset",self.label("Сбросить эффект на стенде","Reset effect in lab"),available,Self::reset_effect,cx))
                 .child(self.label("Сохраняется подтверждённый снимок runtime в выбранный пользовательский профиль v2, а не черновик.","Save uses the acknowledged runtime snapshot, not the editor draft, in the selected existing custom v2 profile."))
                 .child(self.state.capture_target().map(|target|{
                     let name=self.state.local_snapshot.as_ref().and_then(|s|s.profiles.iter().find(|p|p.id==target.profile)).map(|p|p.name.as_str()).unwrap_or("");
                     let suffix=&target.profile[target.profile.len().saturating_sub(8)..];
                     format!("{}: {name} · {suffix} · {}: {}",self.label("Локальная цель","Local destination"),self.label("Локальная ревизия","Local revision"),target.revision)
                 }).unwrap_or_else(||self.label("Нет выбранного пользовательского профиля v2.","No existing custom v2 profile selected.").to_owned()))
                 .child(self.button("lab-capture",self.label("Сохранить снимок стенда в выбранный локальный пресет","Save lab snapshot to selected local preset"),available&&!self.state.local_busy()&&self.state.capture_target().is_some(),Self::capture_runtime,cx)))
            .when(current.is_none()&&runtime.draft.dirty,|el|el.child(field_label(self.label("Черновик (только чтение)","Draft (read only)"))).child(self.runtime_editor.clone()))
    }
}
impl Desktop {
    fn navigate(&self, section: WorkspaceSection, window: &mut Window, cx: &mut Context<Self>) {
        // Navigation changes only the view. Never invoke a bound product
        // action, clear its receipt, change editor state or start a worker.
        window.focus(&self.workspace_focus[section.index()], cx);
        self.workspace_scroll.scroll_to_top_of_item(section.index());
        cx.notify();
    }

    fn navigation_button(&self, section: WorkspaceSection, cx: &Context<Self>) -> impl IntoElement {
        let id = section.nav_id();
        let label = section.label(self.english);
        let this = cx.entity().downgrade();
        let element = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label)
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(0x355456))
            .bg(rgb(0x244449))
            .text_color(rgb(0xd4f3ea))
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .hover(|style| style.bg(rgb(0x35646a)))
            .focus(|style| style.border_color(rgb(0x81d8bd)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.navigate(section, window, cx);
            }))
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.navigate(section, window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.navigate(section, window, cx));
            })
            .child(label);
        crate::semantics::Semantic::new(element, false, false)
    }

    fn workspace_navigation(&self, narrow: bool, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id("workspace-navigation")
            .accessibility_id("workspace-navigation")
            .role(Role::Group)
            .aria_label(self.label("Переход к разделу", "Jump to section"))
            .flex()
            .flex_shrink_0()
            .bg(rgb(0x162429))
            .gap_2()
            .when(narrow, |el| el.flex_wrap().p_2())
            .when(!narrow, |el| {
                el.w(px(208.))
                    .p_5()
                    .flex_col()
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0x89e4c8))
                            .child("GGE"),
                    )
                    .child(self.label("Менеджер графики", "Graphics manager"))
                    .child(div().mt_4().text_color(rgb(0x93aeb0)).child("GTA V Legacy"))
                    .child("Windows x64 / D3D11")
            })
            .children(
                WorkspaceSection::ALL
                    .into_iter()
                    .map(|section| self.navigation_button(section, cx)),
            )
    }

    fn workspace_section(
        &self,
        section: WorkspaceSection,
        content: impl IntoElement,
    ) -> impl IntoElement {
        let id = section.section_id();
        div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(section.label(self.english))
            .track_focus(&self.workspace_focus[section.index()])
            .tab_stop(false)
            .flex()
            .flex_col()
            .flex_shrink_0()
            .focus(|style| style.bg(rgb(0x162429)))
            .child(content)
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.configure_editors(cx);
        let narrow = window.viewport_size().width < px(740.);
        div().id("manager").role(Role::Application).aria_label("GGE Manager").track_focus(&self.focus)
            .on_action(cx.listener(|_,_:&TabNext,window,cx|window.focus_next(cx)))
            .on_action(cx.listener(|_,_:&TabPrevious,window,cx|window.focus_prev(cx)))
            .size_full().flex().bg(rgb(0x10191d)).text_color(rgb(0xf0f6f5))
            .when(narrow, |el| el.flex_col())
            .child(self.workspace_navigation(narrow, cx))
            .child(div().id("main").accessibility_id("manager-main").role(Role::Document).aria_label(self.label("Рабочая область GGE","GGE workspace")).flex_1().overflow_y_scroll().track_scroll(&self.workspace_scroll).flex().flex_col().p_5().gap_4()
                .child(self.workspace_section(WorkspaceSection::Home, div().flex().flex_col().gap_4()
                .child(row().justify_between().child(heading("home-heading",self.label("Локальная копия игры","Local game installation")))
                    .child(self.button("language",self.label("Switch to English","Переключить на русский"),true,Self::toggle_language,cx)))
                .child(div().flex().flex_col().gap_1()
                    .child(status("language-preference-status",self.language_status()))
                    .child(self.button("language-remember",self.label("Запомнить язык локально","Remember language locally"),self.can_remember_language(),{
                        let generation=self.language_generation;
                        let expected=self.language_snapshot.clone();
                        move|this,cx|this.remember_language(generation,expected.as_ref(),cx)
                    },cx)))
                .child(status("engine-status",self.label("Движок не подключён","Engine disconnected")))
                .when(self.stale_action,|el|el.child(status("stale-action",self.label("Состояние изменилось. Действие отклонено, сначала проверьте текущий выбор.","State changed. Action refused; review the current selection first."))))
                .child(self.game_panel(cx))
                ))
                .child(self.workspace_section(WorkspaceSection::Lab, self.runtime_panel(cx)))
                .child(self.workspace_section(WorkspaceSection::Presets, self.preset_panel(cx)))
                .child(self.workspace_section(WorkspaceSection::Diagnostics, self.advanced_panel(cx)))
                .child(self.workspace_section(WorkspaceSection::Release, div().flex().flex_col().gap_4()
                .child(self.button("release-preflight-toggle",self.label("Проверить файл выпуска","Check release artifact"),true,Self::toggle_release_preflight,cx))
                .when(self.show_release_preflight,|el|el.child(self.release_preflight_panel(cx)))
                .child(self.button("check-details",self.label("Что проверяет менеджер?","What does the manager check?"),true,|this,_|this.show_details = !this.show_details,cx))
                .when(self.show_details,|el|el.child(self.label("Локальный статус менеджера не означает подключение к игре. Менеджер не меняет файлы игры. Отдельно можно явно подключиться к собственному стенду; это не подтверждает FPS или активные игровые эффекты.","Local Manager status does not mean a game connection. The Manager does not change game files. A separate owned lab connection can be requested explicitly; this does not establish game FPS or active game effects.")))
                )))
    }
}
pub(crate) fn run() -> std::process::ExitCode {
    let Ok(platform) = gpui_platform_windows::WindowsPlatform::new(false) else {
        let _ = writeln!(
            std::io::stderr().lock(),
            "GGE_STARTUP role=manager stage=platform result=error"
        );
        return std::process::ExitCode::FAILURE;
    };
    let opened = std::rc::Rc::new(std::cell::Cell::new(false));
    let completed = opened.clone();
    gpui::Application::with_platform(std::rc::Rc::new(platform)).run(move |cx: &mut App| {
        // GPUI may start headless if the current window station is not
        // interactive; Manager requires a genuinely connected native window.
        if cx.graphical_environment().is_none() {
            let _ = writeln!(
                std::io::stderr().lock(),
                "GGE_STARTUP role=manager stage=windowing result=error"
            );
            cx.quit();
            return;
        }
        editor::bind(cx);
        cx.bind_keys([
            KeyBinding::new("tab", TabNext, None),
            KeyBinding::new("shift-tab", TabPrevious, None),
        ]);
        let bounds = Bounds::centered(None, size(px(1080.), px(780.)), cx);
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(440.), px(380.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("GGE Manager".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Desktop::new(window, cx)),
        );
        // The returned task completes only after native creation and initial
        // draw. Its error must not leave the application running invisibly.
        cx.spawn(async move |cx| match open.await {
            Ok(_) => {
                completed.set(true);
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "GGE_STARTUP role=manager stage=window result=ok"
                );
                cx.update(|app| app.activate(true));
            }
            Err(_) => {
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "GGE_STARTUP role=manager stage=window result=error"
                );
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
    if opened.get() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
