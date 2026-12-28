//! Native state machine shared by every GPUI control. A deadline abandons authority,
//! not the actual worker. Exact tickets and the shared local lease remain held until
//! native settlement, and stale workers can never retarget a dirty editor.
use crate::advanced_diagnostics::{Advanced, AdvancedReport, ExportBytes, ReportStatus};
use crate::owned_gpu_history::GpuHistory;
use crate::parameter_controls::{Reason, Scope};
use crate::preset_store::{LocalError, LocalSnapshot, ProfileRow, RecoveryExport};
use crate::runtime_live::{
    BridgeError, LocalPersist, OwnedGpuRead, OwnedGpuReading, RuntimeAck, RuntimeSnapshot,
    SaveOutcome,
};
use gge_ipc::protocol::ConfigDocument;
use gge_presets::{
    EffectId, Preset, SCHEMA_VERSION,
    parameter_edit::{Setting, Value},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DraftBase {
    Local(u16),
    RuntimeSnapshot(String),
    RuntimeAck(String),
}
/// A read-only pair qualified against the current successful receipt and
/// exact editor origin. It confers no Save/Send permission.
pub(crate) struct DraftComparisonSource<'a> {
    pub base: DraftBase,
    pub baseline: &'a str,
    pub draft: &'a str,
}

pub(crate) struct ParameterView {
    pub preset: Preset,
    pub baseline: Option<Preset>,
}
impl ParameterView {
    pub(crate) fn writable(&self) -> bool {
        self.baseline.is_some()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LocalOrigin {
    pub store: String,
    pub revision: u16,
    pub profile: String,
}
/// In-memory copy of a dirty draft and its two exact saved sources at a
/// confirmed custom profile, before starting one local request. It carries
/// no storage handle or permission to write.
struct KeepDraftSource {
    origin: LocalOrigin,
    row: ProfileRow,
    saved: String,
    original: String,
    draft: String,
    generation: u64,
}
struct KeepDraftPending {
    ticket: Ticket,
    source: KeepDraftSource,
}
struct KeepDraftOffer {
    ticket: Ticket,
    current: LocalOrigin,
    source: KeepDraftSource,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Target {
    pub session: String,
    pub revision: String,
}
#[derive(Clone, Debug)]
pub(crate) struct Draft<T> {
    pub text: String,
    pub origin: Option<T>,
    pub dirty: bool,
    /// Every explicit or authoritative load binds a new generation, even if
    /// the JSON bytes are unchanged. Retained dirty drafts keep their generation.
    pub generation: u64,
}
impl<T> Default for Draft<T> {
    fn default() -> Self {
        Self {
            text: String::new(),
            origin: None,
            dirty: false,
            generation: 0,
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Current {
    pub session: String,
    pub revision: String,
    pub config: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RuntimeAction {
    Connect,
    Refresh,
    Apply,
    Reset(EffectId),
    Capture,
    Diagnostics,
    ExportDiagnostics,
    ReadGpuMetrics,
}
impl RuntimeAction {
    fn is_mutation(self) -> bool {
        !matches!(
            self,
            Self::Connect
                | Self::Refresh
                | Self::Diagnostics
                | Self::ExportDiagnostics
                | Self::ReadGpuMetrics
        )
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ticket {
    sequence: u64,
    generation: u64,
}
#[derive(Clone, Copy, Debug)]
struct Active {
    ticket: Ticket,
    runtime: Option<RuntimeAction>,
    expired: bool,
}
#[derive(Default)]
struct Requests {
    sequence: u64,
    generation: u64,
    active: Option<Active>,
}
impl Requests {
    fn start(&mut self, runtime: Option<RuntimeAction>) -> Option<Ticket> {
        if self.active.is_some() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        let ticket = Ticket {
            sequence: self.sequence,
            generation: self.generation,
        };
        self.active = Some(Active {
            ticket,
            runtime,
            expired: false,
        });
        Some(ticket)
    }
    fn current(&self, ticket: Ticket) -> bool {
        self.active
            .is_some_and(|a| a.ticket == ticket && !a.expired)
            && ticket.generation == self.generation
    }
    fn expire(&mut self, ticket: Ticket) -> Option<Active> {
        if !self.current(ticket) {
            return None;
        }
        let active = self.active.as_mut()?;
        active.expired = true;
        Some(*active)
    }
    fn invalidate(&mut self) {
        if let Some(active) = self.active.as_mut() {
            active.expired = true;
        }
        self.generation = self.generation.saturating_add(1);
    }
    fn finish(&mut self, ticket: Ticket) -> Option<Active> {
        if self.active.is_some_and(|a| a.ticket == ticket) {
            self.active.take()
        } else {
            None
        }
    }
}
#[derive(Default)]
pub(crate) struct RuntimeState {
    pub current: Option<Current>,
    pub snapshot: Option<RuntimeSnapshot>,
    pub draft: Draft<Target>,
    pub last_ack: Option<RuntimeAck>,
    gpu_read_floor: Option<(Target, u64)>,
    gpu_history: GpuHistory,
}
impl RuntimeState {
    pub(crate) fn target(&self) -> Option<Target> {
        self.current.as_ref().map(|c| Target {
            session: c.session.clone(),
            revision: c.revision.clone(),
        })
    }
    /// Only actual same-epoch, same-resulting-revision receipts may bound a
    /// later read. The separate historical sample frame is not this floor.
    pub(crate) fn known_gpu_frame_floor(&self, target: &Target) -> Option<u64> {
        if self.target().as_ref() != Some(target) {
            return None;
        }
        let frames = self
            .snapshot
            .as_ref()
            .filter(|s| s.session_id == target.session && s.runtime_revision == target.revision)
            .into_iter()
            .flat_map(|s| [s.status_frame_id.as_deref(), s.metrics_frame_id.as_deref()])
            .flatten()
            .filter_map(number);
        let ack = self
            .last_ack
            .as_ref()
            .filter(|a| a.session_id == target.session && a.runtime_revision == target.revision)
            .and_then(|a| number(&a.frame_id));
        let gpu = self
            .gpu_read_floor
            .as_ref()
            .filter(|(prior, _)| prior == target)
            .map(|(_, frame)| *frame);
        frames
            .chain(ack)
            .chain(gpu)
            .filter(|frame| *frame > 0)
            .max()
    }

    fn record_gpu_read_frame(&mut self, target: &Target, frame: u64) -> bool {
        if frame == 0
            || self.target().as_ref() != Some(target)
            || self
                .known_gpu_frame_floor(target)
                .is_some_and(|floor| frame <= floor)
        {
            return false;
        }
        self.gpu_read_floor = Some((target.clone(), frame));
        true
    }

    fn retain_current_gpu_floor(&mut self) {
        let target = self.target();
        self.gpu_history.retain_target(target.as_ref());
        if self
            .gpu_read_floor
            .as_ref()
            .is_some_and(|(prior, _)| self.target().as_ref() != Some(prior))
        {
            self.gpu_read_floor = None;
        }
    }

    fn disconnect(&mut self) {
        self.gpu_read_floor = None;
        self.gpu_history.retain_target(None);
        self.current = None;
        self.snapshot = None;
        self.last_ack = None;
    }
    pub(crate) fn load_draft(&mut self, text: Option<String>) {
        if let Some(current) = self.current.as_ref() {
            let dirty = text.is_some();
            self.draft = Draft {
                text: text.unwrap_or_else(|| current.config.clone()),
                origin: self.target(),
                dirty,
                generation: self
                    .draft
                    .generation
                    .checked_add(1)
                    .expect("runtime draft generation exhausted"),
            };
        }
    }
    pub(crate) fn can_apply(&self) -> bool {
        self.target().is_some()
            && self.target() == self.draft.origin
            && ConfigDocument::from_json(self.draft.text.as_bytes()).is_ok()
    }
    fn accept_snapshot(&mut self, snapshot: RuntimeSnapshot) {
        let session = snapshot.session_id.clone();
        let same = self
            .last_ack
            .as_ref()
            .is_some_and(|a| a.session_id == session);
        self.current = Some(Current {
            session,
            revision: snapshot.runtime_revision.clone(),
            config: snapshot.config_json.clone(),
        });
        self.snapshot = Some(snapshot);
        self.retain_current_gpu_floor();
        if !same {
            self.last_ack = None;
        }
        if !self.draft.dirty {
            self.load_draft(None);
        }
    }
    fn accept_ack(&mut self, ack: RuntimeAck) {
        let apply = ack.operation == "apply_config";
        self.current = Some(Current {
            session: ack.session_id.clone(),
            revision: ack.runtime_revision.clone(),
            config: ack.config_json.clone(),
        });
        self.snapshot = None;
        self.last_ack = Some(ack);
        self.retain_current_gpu_floor();
        if !self.draft.dirty || apply {
            self.load_draft(None);
        }
    }
    pub(crate) fn session_receipt(&self, en: bool) -> String {
        self.current
            .as_ref()
            .map(|c| {
                format!(
                    "{}: {} · {}: {}",
                    if en {
                        "Lab session"
                    } else {
                        "Сессия стенда"
                    },
                    c.session,
                    if en {
                        "Runtime revision"
                    } else {
                        "Ревизия runtime"
                    },
                    c.revision
                )
            })
            .unwrap_or_default()
    }
    pub(crate) fn ack_receipt(&self, en: bool) -> String {
        self.last_ack.as_ref().map(|a|{
            let (ack,operation,request,expected,revision,frame,applied,no)=if en {
                ("Last acknowledgement", match a.operation {"reset_effect"=>"Effect reset","save_preset"=>"Snapshot for save",_=>"Intent"},"Request ID","Expected revision","Runtime revision","ACK frame","Game effects applied","No")
            }else{
                ("Последнее подтверждение",match a.operation{"reset_effect"=>"Сброс эффекта","save_preset"=>"Снимок для сохранения",_=>"Намерение"},"ID запроса","Ожидалась ревизия","Ревизия runtime","Кадр ACK","Игровые эффекты применены","Нет")
            };
            let effect=a.effect.map_or_else(String::new,|e|format!(" ({e})"));
            format!("{ack}: {operation}{effect} · {request}: {} · {expected}: {} · {revision}: {} · {frame}: {} · {applied}: {no}",a.request_id,a.expected_revision,a.runtime_revision,a.frame_id)
        }).unwrap_or_default()
    }
}
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
enum LocalMessage {
    #[default]
    Empty,
    Checking,
    Loaded,
    Saved,
    Unchanged,
    Recovery,
    Error(LocalError),
}
#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
enum RuntimeMessage {
    #[default]
    Disconnected,
    Checking,
    Pending,
    Connected,
    Acknowledged,
    Captured,
    CapturedUnchanged,
    CapturedLocalFailed(LocalError),
    DisconnectedPending,
    Error(BridgeError),
}

#[derive(Default)]
pub(crate) enum GpuObservation {
    #[default]
    NotRead,
    Reading,
    Unavailable,
    Ready(OwnedGpuReading),
}

/// A visible control's immutable authority at render time. A delayed input
/// cannot be rebound to a replacement store, profile, revision or session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ActionBinding {
    local: Option<(String, u16, Option<String>)>,
    recovery: Option<(u16, Option<String>)>,
    runtime: Option<Target>,
    capture: Option<LocalOrigin>,
    local_seq: u64,
    runtime_seq: u64,
    runtime_generation: u64,
    local_draft_generation: u64,
    runtime_draft_generation: u64,
    local_busy: bool,
    runtime_busy: bool,
    advanced_status: ReportStatus,
}
/// Only explicit replacement of the currently shown unsaved draft. These
/// are not store operations, runtime commands, or serialized preferences.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DraftReplacementKind {
    LocalSaved,
    RuntimeCurrent,
    RuntimeLocalSaved,
}
impl DraftReplacementKind {
    pub(crate) const fn is_local(self) -> bool {
        matches!(self, Self::LocalSaved)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum ReplacementOrigin {
    Local(Option<LocalOrigin>),
    Runtime(Option<Target>),
}
/// One immutable, in-process review. No caller can replace its admitted bytes.
pub(crate) struct DraftReplacement {
    kind: DraftReplacementKind,
    authority: ActionBinding,
    origin: ReplacementOrigin,
    draft: String,
    source: String,
    runtime_config: Option<String>,
    editor_generation: u64,
}
impl DraftReplacement {
    pub(crate) const fn kind(&self) -> DraftReplacementKind {
        self.kind
    }
}
struct ReplacementParts<'a> {
    origin: ReplacementOrigin,
    draft: &'a str,
    source: &'a str,
    runtime_config: Option<&'a str>,
}

#[derive(Default)]
pub(crate) struct ManagerState {
    pub local_snapshot: Option<LocalSnapshot>,
    pub recovery: Option<RecoveryExport>,
    pub local_draft: Draft<LocalOrigin>,
    keep_draft_pending: Option<KeepDraftPending>,
    keep_draft_offer: Option<KeepDraftOffer>,
    pub runtime: RuntimeState,
    pub(crate) advanced: Advanced,
    gpu_observation: GpuObservation,
    local_request: Requests,
    runtime_request: Requests,
    local_lease: bool,
    local_message: LocalMessage,
    runtime_message: RuntimeMessage,
}
impl ManagerState {
    pub(crate) fn action_binding(&self) -> ActionBinding {
        ActionBinding {
            local: self
                .local_snapshot
                .as_ref()
                .map(|s| (s.store_id.clone(), s.revision, s.active_profile.clone())),
            recovery: self
                .recovery
                .as_ref()
                .map(|r| (r.revision, r.selected_profile.clone())),
            runtime: self.runtime.target(),
            capture: self.capture_target(),
            local_seq: self.local_request.sequence,
            runtime_seq: self.runtime_request.sequence,
            runtime_generation: self.runtime_request.generation,
            local_draft_generation: self.local_draft.generation,
            runtime_draft_generation: self.runtime.draft.generation,
            local_busy: self.local_busy(),
            runtime_busy: self.runtime_busy(),
            advanced_status: self.advanced.status,
        }
    }
    /// Only the latest successful local observation may project saved versus
    /// original. A retained UI snapshot after a failed action remains visible
    /// elsewhere but is not a fresh comparison receipt.
    pub(crate) fn confirmed_saved_comparison_snapshot(&self) -> Option<&LocalSnapshot> {
        if self.local_busy()
            || !matches!(
                self.local_message,
                LocalMessage::Loaded | LocalMessage::Saved | LocalMessage::Unchanged
            )
        {
            return None;
        }
        let snapshot = self.local_snapshot.as_ref()?;
        (snapshot.revision > 0 && valid_local(snapshot)).then_some(snapshot)
    }
    /// Current authoritative baseline only. A stale/invalid draft, failed
    /// receipt or any unsettled local/runtime operation cannot be previewed.
    pub(crate) fn draft_comparison_source(
        &self,
        scope: Scope,
    ) -> Option<DraftComparisonSource<'_>> {
        if self.local_busy() || self.runtime_busy() {
            return None;
        }
        match scope {
            Scope::Local => {
                let receipt = self.confirmed_saved_comparison_snapshot()?;
                let origin = self.local_origin()?;
                if self.local_draft.origin.as_ref() != Some(&origin) {
                    return None;
                }
                Some(DraftComparisonSource {
                    base: DraftBase::Local(receipt.revision),
                    baseline: receipt.current_json.as_deref()?,
                    draft: &self.local_draft.text,
                })
            }
            Scope::Runtime => {
                let target = self.runtime.target()?;
                if self.runtime.draft.origin.as_ref() != Some(&target) {
                    return None;
                }
                let (base, current) = self.confirmed_runtime_source()?;
                Some(DraftComparisonSource {
                    base,
                    baseline: &current.config,
                    draft: &self.runtime.draft.text,
                })
            }
        }
    }

    /// The exact successful runtime receipt, independent of the draft's
    /// provenance. A dirty stale draft can be reviewed for replacement, but
    /// cannot authorize Send or be used as evidence for the source.
    fn confirmed_runtime_source(&self) -> Option<(DraftBase, &Current)> {
        if self.local_busy() || self.runtime_busy() {
            return None;
        }
        let target = self.runtime.target()?;
        let current = self.runtime.current.as_ref()?;
        let base = match self.runtime_message {
            RuntimeMessage::Connected => {
                let snapshot = self.runtime.snapshot.as_ref()?;
                if !valid_runtime(snapshot)
                    || snapshot.session_id != target.session
                    || snapshot.runtime_revision != target.revision
                    || snapshot.config_json != current.config
                {
                    return None;
                }
                DraftBase::RuntimeSnapshot(target.revision)
            }
            RuntimeMessage::Acknowledged
            | RuntimeMessage::Captured
            | RuntimeMessage::CapturedUnchanged => {
                let ack = self.runtime.last_ack.as_ref()?;
                if self.runtime.snapshot.is_some()
                    || ack.session_id != target.session
                    || ack.runtime_revision != target.revision
                    || ack.config_json != current.config
                {
                    return None;
                }
                let action = match (self.runtime_message, ack.operation) {
                    (RuntimeMessage::Acknowledged, "apply_config") => RuntimeAction::Apply,
                    (RuntimeMessage::Acknowledged, "reset_effect") => RuntimeAction::Reset(
                        EffectId::ALL
                            .into_iter()
                            .find(|e| Some(e.as_str()) == ack.effect)?,
                    ),
                    (
                        RuntimeMessage::Captured | RuntimeMessage::CapturedUnchanged,
                        "save_preset",
                    ) => RuntimeAction::Capture,
                    _ => return None,
                };
                let prior = Target {
                    session: target.session,
                    revision: ack.expected_revision.clone(),
                };
                if !matches_ack(ack, &prior, action) {
                    return None;
                }
                DraftBase::RuntimeAck(target.revision)
            }
            _ => return None,
        };
        Some((base, current))
    }

    fn replacement_parts(&self, kind: DraftReplacementKind) -> Option<ReplacementParts<'_>> {
        if self.local_busy() || self.runtime_busy() {
            return None;
        }
        if kind.is_local() {
            let draft = &self.local_draft;
            if !draft.dirty
                || draft.generation == u64::MAX
                || draft.text.len() > gge_presets::MAX_DOCUMENT_BYTES
            {
                return None;
            }
            let receipt = self.confirmed_saved_comparison_snapshot()?;
            return Some(ReplacementParts {
                origin: ReplacementOrigin::Local(draft.origin.clone()),
                draft: &draft.text,
                source: receipt.current_json.as_deref()?,
                runtime_config: None,
            });
        }
        let draft = &self.runtime.draft;
        if !draft.dirty
            || draft.generation == u64::MAX
            || draft.text.len() > gge_presets::MAX_DOCUMENT_BYTES
        {
            return None;
        }
        let (_, runtime) = self.confirmed_runtime_source()?;
        let source = if kind == DraftReplacementKind::RuntimeCurrent {
            runtime.config.as_str()
        } else {
            self.confirmed_saved_comparison_snapshot()?
                .current_json
                .as_deref()?
        };
        ConfigDocument::from_json(source.as_bytes()).ok()?;
        Some(ReplacementParts {
            origin: ReplacementOrigin::Runtime(draft.origin.clone()),
            draft: &draft.text,
            source,
            runtime_config: Some(&runtime.config),
        })
    }

    pub(crate) fn can_review_draft_replacement(
        &self,
        kind: DraftReplacementKind,
        editor_text: &str,
        editor_generation: u64,
    ) -> bool {
        editor_generation != u64::MAX
            && self
                .replacement_parts(kind)
                .is_some_and(|p| p.draft == editor_text)
    }

    pub(crate) fn review_draft_replacement(
        &self,
        kind: DraftReplacementKind,
        editor_text: &str,
        editor_generation: u64,
    ) -> Option<DraftReplacement> {
        let p = self.replacement_parts(kind)?;
        if p.draft != editor_text || editor_generation == u64::MAX {
            return None;
        }
        Some(DraftReplacement {
            kind,
            authority: self.action_binding(),
            origin: p.origin,
            draft: p.draft.to_owned(),
            source: p.source.to_owned(),
            runtime_config: p.runtime_config.map(str::to_owned),
            editor_generation,
        })
    }

    pub(crate) fn matches_draft_replacement(
        &self,
        review: &DraftReplacement,
        editor_text: &str,
        editor_generation: u64,
    ) -> bool {
        editor_generation != u64::MAX
            && editor_generation == review.editor_generation
            && editor_text == review.draft
            && self.action_binding() == review.authority
            && self.replacement_parts(review.kind).is_some_and(|p| {
                p.origin == review.origin
                    && p.draft == review.draft
                    && p.source == review.source
                    && p.runtime_config == review.runtime_config.as_deref()
            })
    }

    /// The only use of this review consumes it after exact requalification.
    /// These are the existing explicit in-memory loads, not a Save or Send.
    pub(crate) fn confirm_draft_replacement(
        &mut self,
        review: DraftReplacement,
        editor_text: &str,
        editor_generation: u64,
    ) -> bool {
        if !self.matches_draft_replacement(&review, editor_text, editor_generation) {
            return false;
        }
        match review.kind {
            DraftReplacementKind::LocalSaved => self.load_local_draft(),
            DraftReplacementKind::RuntimeCurrent => self.runtime.load_draft(None),
            DraftReplacementKind::RuntimeLocalSaved => self.runtime.load_draft(Some(review.source)),
        }
        true
    }

    /// Read-only current receipt for the explicitly offline support projection.
    /// No recovery guess, stale worker or confirmed lab connection is used.
    pub(crate) fn offline_support_snapshot(&self) -> Option<&LocalSnapshot> {
        if self.local_busy()
            || self.runtime_busy()
            || self.runtime.current.is_some()
            || !matches!(
                self.local_message,
                LocalMessage::Loaded | LocalMessage::Saved | LocalMessage::Unchanged
            )
        {
            return None;
        }
        let snapshot = self.local_snapshot.as_ref()?;
        valid_local(snapshot).then_some(snapshot)
    }
    /// A preview has no local write lease and does not change the current
    /// message. It binds only the latest successful receipt, exact store,
    /// requested old revision and current input editor generation.
    pub(crate) fn history_preview_binding(
        &self,
        revision: u16,
        editor_generations: [u64; 5],
    ) -> Option<crate::history_preview::Binding> {
        if self.local_busy()
            || !matches!(
                self.local_message,
                LocalMessage::Loaded | LocalMessage::Saved | LocalMessage::Unchanged
            )
        {
            return None;
        }
        let snapshot = self.local_snapshot.as_ref()?;
        if revision == 0 || revision >= snapshot.revision || !valid_local(snapshot) {
            return None;
        }
        Some(crate::history_preview::Binding {
            store: snapshot.store_id.clone(),
            current_revision: snapshot.revision,
            revision,
            active_profile: snapshot.active_profile.clone(),
            local_sequence: self.local_request.sequence,
            editor_generations,
        })
    }
    pub(crate) fn local_editor_enabled(&self) -> bool {
        !self.local_busy()
            && self
                .local_snapshot
                .as_ref()
                .is_some_and(|s| s.mode == "catalog")
    }
    pub(crate) fn runtime_editor_enabled(&self) -> bool {
        !self.runtime_busy() && self.runtime.current.is_some()
    }
    pub(crate) fn local_busy(&self) -> bool {
        self.local_lease
    }
    pub(crate) fn runtime_busy(&self) -> bool {
        self.runtime_request.active.is_some()
    }
    pub(crate) fn local_origin(&self) -> Option<LocalOrigin> {
        let s = self.local_snapshot.as_ref()?;
        let profile = s.active_profile.clone()?;
        (s.mode == "catalog"
            && s.profiles
                .iter()
                .any(|row| row.id == profile && !row.builtin))
        .then(|| LocalOrigin {
            store: s.store_id.clone(),
            revision: s.revision,
            profile,
        })
    }
    fn invalidate_draft_keep(&mut self) {
        self.keep_draft_pending = None;
        self.keep_draft_offer = None;
    }

    /// The editor observer is called for user edits as well as authoritative
    /// loads. A true byte change retires both pending and ready proof even if
    /// the editor subsequently returns to its former bytes.
    pub(crate) fn edit_local_text(&mut self, text: &str) -> bool {
        if self.local_draft.text == text {
            return false;
        }
        self.invalidate_draft_keep();
        self.local_draft.text = text.to_owned();
        self.local_draft.dirty = true;
        true
    }

    fn keep_source_before_request(&self) -> Option<KeepDraftSource> {
        if self.runtime_busy() || !self.local_draft.dirty {
            return None;
        }
        let snapshot = self.confirmed_saved_comparison_snapshot()?;
        let origin = self.local_origin()?;
        if self.local_draft.origin.as_ref() != Some(&origin) {
            return None;
        }
        let row = snapshot
            .profiles
            .iter()
            .find(|r| r.id == origin.profile && !r.builtin)?;
        let draft = Preset::from_json(self.local_draft.text.as_bytes()).ok()?;
        if draft.schema_version() != row.schema_version {
            return None;
        }
        Some(KeepDraftSource {
            origin,
            row: row.clone(),
            saved: snapshot.current_json.clone()?,
            original: snapshot.original_json.clone()?,
            draft: self.local_draft.text.clone(),
            generation: self.local_draft.generation,
        })
    }

    fn keep_current_for(&self, source: &KeepDraftSource) -> Option<LocalOrigin> {
        if self.runtime_busy()
            || !self.local_draft.dirty
            || self.local_draft.origin.as_ref() != Some(&source.origin)
            || self.local_draft.generation != source.generation
            || self.local_draft.text != source.draft
            || self.local_draft.generation.checked_add(1).is_none()
        {
            return None;
        }
        let snapshot = self.confirmed_saved_comparison_snapshot()?;
        let current = self.local_origin()?;
        if current.store != source.origin.store
            || current.profile != source.origin.profile
            || source.origin.revision.checked_add(1) != Some(current.revision)
            || snapshot.current_json.as_deref() != Some(source.saved.as_str())
            || snapshot.original_json.as_deref() != Some(source.original.as_str())
            || snapshot.profiles.iter().find(|r| r.id == current.profile) != Some(&source.row)
            || Preset::from_json(self.local_draft.text.as_bytes())
                .ok()?
                .schema_version()
                != source.row.schema_version
        {
            return None;
        }
        Some(current)
    }

    /// Only the one exact completed adjacent request may offer an explicit
    /// rebind. A new lease, editor change or uncertain receipt cannot inherit it.
    pub(crate) fn keep_draft_revision(&self) -> Option<u16> {
        let offer = self.keep_draft_offer.as_ref()?;
        if self.local_request.sequence != offer.ticket.sequence
            || self.local_request.generation != offer.ticket.generation
            || self.keep_current_for(&offer.source).as_ref() != Some(&offer.current)
        {
            return None;
        }
        Some(offer.current.revision)
    }

    pub(crate) fn keep_local_draft(&mut self) -> bool {
        if self.keep_draft_revision().is_none() {
            return false;
        }
        let Some(offer) = self.keep_draft_offer.take() else {
            return false;
        };
        let Some(generation) = self.local_draft.generation.checked_add(1) else {
            return false;
        };
        // Same user intent, explicitly rebound to the current identical
        // logical baseline. Save remains a separate existing CAS operation.
        self.local_draft.origin = Some(offer.current);
        self.local_draft.generation = generation;
        self.invalidate_draft_keep();
        true
    }

    pub(crate) fn load_local_draft(&mut self) {
        self.invalidate_draft_keep();
        self.local_draft = Draft {
            text: self
                .local_snapshot
                .as_ref()
                .and_then(|s| s.current_json.clone())
                .unwrap_or_default(),
            origin: self.local_origin(),
            dirty: false,
            generation: self
                .local_draft
                .generation
                .checked_add(1)
                .expect("local draft generation exhausted"),
        };
    }
    pub(crate) fn can_save_local(&self) -> bool {
        self.local_origin().is_some()
            && self.local_origin() == self.local_draft.origin
            && Preset::from_json(self.local_draft.text.as_bytes()).is_ok()
    }
    /// One authoritative view of the typed draft. The immutable built-in view
    /// uses saved bytes, never an arbitrary raw editor import candidate.
    pub(crate) fn parameter_view(&self, scope: Scope) -> Result<ParameterView, Reason> {
        let v2 = |text: &str| {
            let preset = Preset::from_json(text.as_bytes()).map_err(|_| Reason::Invalid)?;
            if preset.schema_version() != SCHEMA_VERSION {
                return Err(Reason::Legacy);
            }
            Ok(preset)
        };
        match scope {
            Scope::Local => {
                if self.local_busy() {
                    return Err(Reason::Busy);
                }
                let s = self.local_snapshot.as_ref().ok_or(Reason::NoSource)?;
                let profile = s
                    .profiles
                    .iter()
                    .find(|p| Some(&p.id) == s.active_profile.as_ref())
                    .ok_or(Reason::NoSource)?;
                if profile.schema_version != SCHEMA_VERSION {
                    return Err(Reason::Legacy);
                }
                if profile.builtin {
                    return Ok(ParameterView {
                        preset: v2(s.current_json.as_deref().ok_or(Reason::NoSource)?)?,
                        baseline: None,
                    });
                }
                let target = self.capture_target().ok_or(Reason::NoSource)?;
                if self.local_draft.origin.as_ref() != Some(&target) {
                    return Err(Reason::Stale);
                }
                let preset = v2(&self.local_draft.text)?;
                let baseline = Preset::from_json(
                    s.original_json
                        .as_deref()
                        .ok_or(Reason::NoSource)?
                        .as_bytes(),
                )
                .map_err(|_| Reason::Invalid)?;
                Ok(ParameterView {
                    preset,
                    baseline: Some(baseline),
                })
            }
            Scope::Runtime => {
                if self.runtime_busy() {
                    return Err(Reason::Busy);
                }
                let target = self.runtime.target().ok_or(Reason::NoSource)?;
                if self.runtime.draft.origin.as_ref() != Some(&target) {
                    return Err(Reason::Stale);
                }
                // Same v2 codec and exact revision binding as Send intent.
                if !self.runtime.can_apply() {
                    return Err(Reason::Invalid);
                }
                let current = self.runtime.current.as_ref().ok_or(Reason::NoSource)?;
                Ok(ParameterView {
                    preset: v2(&self.runtime.draft.text)?,
                    baseline: Some(v2(&current.config)?),
                })
            }
        }
    }

    /// Edit only the current exact draft; no worker, save, IPC, or ACK is
    /// started here. Reset copies one field from the validated original/current
    /// source. A failed operation leaves raw bytes and generation untouched.
    pub(crate) fn edit_parameter(
        &mut self,
        scope: Scope,
        setting: Setting,
        value: Option<Value>,
    ) -> bool {
        let Ok(view) = self.parameter_view(scope) else {
            return false;
        };
        let Some(baseline) = view.baseline else {
            return false;
        };
        let updated = match value {
            Some(value) => view.preset.with_setting(setting, value),
            None => view.preset.reset_setting(setting, &baseline),
        };
        let Ok(updated) = updated else {
            return false;
        };
        if updated == view.preset {
            return true;
        }
        let Some(text) = updated
            .to_json()
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            return false;
        };
        fn replace<T>(draft: &mut Draft<T>, text: String) -> bool {
            let Some(generation) = draft.generation.checked_add(1) else {
                return false;
            };
            draft.text = text;
            draft.generation = generation;
            draft.dirty = true;
            true
        }
        match scope {
            Scope::Local => {
                let changed = replace(&mut self.local_draft, text);
                if changed {
                    self.invalidate_draft_keep();
                }
                changed
            }
            Scope::Runtime => replace(&mut self.runtime.draft, text),
        }
    }
    pub(crate) fn begin_local(&mut self) -> Option<Ticket> {
        if self.local_lease {
            return None;
        }
        // Capture the last confirmed receipt before Checking replaces it.
        // Do not retain an old offer across a new admitted lease.
        let source = self.keep_source_before_request();
        let ticket = self.local_request.start(None)?;
        self.invalidate_draft_keep();
        self.keep_draft_pending = source.map(|source| KeepDraftPending { ticket, source });
        self.local_lease = true;
        self.local_message = LocalMessage::Checking;
        Some(ticket)
    }
    fn accept_local(&mut self, snapshot: LocalSnapshot, explicit_save: bool) {
        self.invalidate_draft_keep();
        self.local_message = match snapshot.persistence {
            "saved" => LocalMessage::Saved,
            "unchanged" => LocalMessage::Unchanged,
            _ => LocalMessage::Loaded,
        };
        self.local_snapshot = Some(snapshot);
        self.recovery = None;
        if !self.local_draft.dirty || explicit_save {
            self.load_local_draft();
        }
    }
    fn fail_local(&mut self, error: LocalError) {
        self.invalidate_draft_keep();
        self.local_message = LocalMessage::Error(error);
        self.recovery = None;
        if matches!(
            error,
            LocalError::Conflict
                | LocalError::Unavailable
                | LocalError::Uncertain
                | LocalError::Superseded
        ) {
            self.local_snapshot = None;
        }
    }
    pub(crate) fn expire_local(&mut self, ticket: Ticket) -> bool {
        if self.local_request.expire(ticket).is_none() {
            return false;
        }
        self.fail_local(LocalError::Uncertain);
        true
    }
    pub(crate) fn finish_local(
        &mut self,
        ticket: Ticket,
        result: Result<LocalSnapshot, LocalError>,
        explicit_save: bool,
    ) {
        let current = self.local_request.current(ticket);
        if self.local_request.finish(ticket).is_none() {
            return;
        }
        self.local_lease = false;
        if !current {
            return;
        }
        let pending = self
            .keep_draft_pending
            .take()
            .filter(|p| p.ticket == ticket);
        match result {
            Ok(s) if valid_local(&s) => {
                self.accept_local(s, explicit_save);
                if !explicit_save
                    && let Some(pending) = pending
                    && let Some(current) = self.keep_current_for(&pending.source)
                {
                    self.keep_draft_offer = Some(KeepDraftOffer {
                        ticket,
                        current,
                        source: pending.source,
                    });
                }
            }
            Ok(_) => self.fail_local(LocalError::Uncertain),
            Err(error) => self.fail_local(error),
        }
    }
    pub(crate) fn finish_recovery(
        &mut self,
        ticket: Ticket,
        result: Result<RecoveryExport, LocalError>,
    ) {
        let current = self.local_request.current(ticket);
        if self.local_request.finish(ticket).is_none() {
            return;
        }
        self.local_lease = false;
        if !current {
            return;
        }
        self.invalidate_draft_keep();
        self.local_snapshot = None;
        match result {
            Ok(recovery) if valid_recovery(&recovery) => {
                self.recovery = Some(recovery);
                self.local_message = LocalMessage::Recovery;
            }
            Ok(_) => self.fail_local(LocalError::Uncertain),
            Err(error) => self.fail_local(error),
        }
    }
    /// Read-only file work binds the actual catalogue and its local request
    /// sequence. Unlike the custom-only Save origin, this may be a built-in
    /// selected profile: external import creates a separate custom identity.
    pub(crate) fn preset_file_binding(&self) -> Option<crate::preset_files::CatalogBinding> {
        if self.local_busy() {
            return None;
        }
        let snapshot = self.local_snapshot.as_ref()?;
        let profile = snapshot.active_profile.as_ref()?;
        (snapshot.mode == "catalog"
            && snapshot.revision > 0
            && snapshot.profiles.iter().any(|row| &row.id == profile))
        .then(|| crate::preset_files::CatalogBinding {
            store: snapshot.store_id.clone(),
            revision: snapshot.revision,
            profile: profile.clone(),
            request_sequence: self.local_request.sequence,
        })
    }
    pub(crate) fn removal_binding(
        &self,
        profile: &str,
        editor_generations: [u64; 5],
    ) -> Option<crate::profile_removal::Binding> {
        let snapshot = self.confirmed_saved_comparison_snapshot()?;
        let catalogue = self.preset_file_binding()?;
        if snapshot.revision >= gge_presets::storage::MAX_REVISIONS || catalogue.profile == profile
        {
            return None;
        }
        let row = snapshot
            .profiles
            .iter()
            .find(|row| row.id == profile && !row.builtin)?;
        Some(crate::profile_removal::Binding {
            catalogue,
            profile: row.id.clone(),
            name: row.name.clone(),
            editor_generations,
            draft_generation: self.local_draft.generation,
        })
    }
    pub(crate) fn capture_target(&self) -> Option<LocalOrigin> {
        let target = self.local_origin()?;
        self.local_snapshot
            .as_ref()?
            .profiles
            .iter()
            .any(|row| row.id == target.profile && row.schema_version == 2)
            .then_some(target)
    }
    pub(crate) fn gpu_history(&self) -> Option<&GpuHistory> {
        self.runtime.target()?;
        if self
            .runtime_request
            .active
            .is_some_and(|active| active.runtime != Some(RuntimeAction::ReadGpuMetrics))
        {
            return None;
        }
        Some(&self.runtime.gpu_history)
    }

    pub(crate) fn gpu_observation(&self) -> Option<&GpuObservation> {
        let target = self.runtime.target()?;
        match &self.gpu_observation {
            GpuObservation::Ready(reading) if reading.target() != &target => None,
            observation => Some(observation),
        }
    }

    pub(crate) fn begin_runtime(&mut self, action: RuntimeAction) -> Option<Ticket> {
        if self.runtime_busy()
            || action == RuntimeAction::Connect && self.runtime.current.is_some()
            || action == RuntimeAction::Refresh && self.runtime.current.is_none()
            || action.is_mutation() && self.runtime.target().is_none()
            || action == RuntimeAction::Apply && !self.runtime.can_apply()
            || matches!(
                action,
                RuntimeAction::Diagnostics | RuntimeAction::ReadGpuMetrics
            ) && self.runtime.target().is_none()
            || action == RuntimeAction::ExportDiagnostics && !self.can_export_diagnostics()
        {
            return None;
        }
        if action == RuntimeAction::Capture && (self.local_lease || self.capture_target().is_none())
        {
            return None;
        }
        let ticket = self.runtime_request.start(Some(action))?;
        self.gpu_observation = GpuObservation::NotRead;
        if action == RuntimeAction::ReadGpuMetrics {
            self.gpu_observation = GpuObservation::Reading;
            return Some(ticket);
        }
        if action == RuntimeAction::Capture {
            self.invalidate_draft_keep();
            self.local_lease = true;
        }
        if action == RuntimeAction::Diagnostics {
            self.advanced.clear(ReportStatus::Collecting);
            return Some(ticket);
        }
        if action == RuntimeAction::ExportDiagnostics {
            self.advanced.status = ReportStatus::Choosing;
            return Some(ticket);
        }
        self.advanced.clear(ReportStatus::NotRead);
        self.runtime_message = if action.is_mutation() {
            RuntimeMessage::Pending
        } else {
            RuntimeMessage::Checking
        };
        Some(ticket)
    }
    pub(crate) fn expire_runtime(&mut self, ticket: Ticket) -> bool {
        let Some(active) = self.runtime_request.expire(ticket) else {
            return false;
        };
        let action = active.runtime.expect("runtime action");
        self.gpu_observation = GpuObservation::NotRead;
        self.runtime.gpu_history.retain_target(None);
        if action == RuntimeAction::ExportDiagnostics {
            self.advanced.clear(ReportStatus::Uncertain);
            return true;
        }
        self.advanced.clear(ReportStatus::Unavailable);
        self.runtime.disconnect();
        self.runtime_message = RuntimeMessage::Error(if action.is_mutation() {
            BridgeError::Uncertain
        } else {
            BridgeError::Timeout
        });
        if action == RuntimeAction::Capture {
            self.fail_local(LocalError::Uncertain);
        }
        true
    }
    pub(crate) fn disconnect(&mut self) {
        self.invalidate_draft_keep();
        self.gpu_observation = GpuObservation::NotRead;
        let active = self.runtime_request.active;
        self.advanced.clear(
            if active.is_some_and(|a| a.runtime == Some(RuntimeAction::ExportDiagnostics)) {
                ReportStatus::Uncertain
            } else {
                ReportStatus::NotRead
            },
        );
        self.runtime_request.invalidate();
        self.runtime.disconnect();
        if active.is_some_and(|a| a.runtime == Some(RuntimeAction::Capture)) {
            self.fail_local(LocalError::Uncertain);
        }
        self.runtime_message = if active.is_some() {
            RuntimeMessage::DisconnectedPending
        } else {
            RuntimeMessage::Disconnected
        };
    }
    fn finish_runtime(&mut self, ticket: Ticket) -> Option<RuntimeAction> {
        let current = self.runtime_request.current(ticket);
        let action = self.runtime_request.finish(ticket)?.runtime?;
        if action == RuntimeAction::Capture {
            self.local_lease = false;
        }
        current.then_some(action)
    }
    pub(crate) fn finish_gpu_metrics(
        &mut self,
        ticket: Ticket,
        target: &Target,
        result: Result<OwnedGpuRead, BridgeError>,
    ) {
        if self.finish_runtime(ticket) != Some(RuntimeAction::ReadGpuMetrics) {
            return;
        }
        let current = self.runtime.target().as_ref() == Some(target);
        match result {
            Ok(OwnedGpuRead::Unavailable { read_frame })
                if current
                    && read_frame
                        .is_none_or(|frame| self.runtime.record_gpu_read_frame(target, frame)) =>
            {
                self.runtime
                    .gpu_history
                    .record_unavailable(target, read_frame);
                self.gpu_observation = GpuObservation::Unavailable;
            }
            Ok(OwnedGpuRead::Settled(reading))
                if current
                    && reading.target() == target
                    && self
                        .runtime
                        .record_gpu_read_frame(target, reading.read_frame())
                    && self.runtime.gpu_history.record_settled(
                        target,
                        reading.read_frame(),
                        *reading.snapshot(),
                    ) =>
            {
                self.gpu_observation = GpuObservation::Ready(reading);
            }
            result => {
                // Transport loss/old-method EOF, stale receipt or malformed
                // reply cannot preserve an unqualified connection or GPU row.
                self.gpu_observation = GpuObservation::NotRead;
                self.advanced.clear(ReportStatus::Unavailable);
                self.runtime.disconnect();
                self.runtime_message =
                    RuntimeMessage::Error(result.err().unwrap_or(BridgeError::Conflict));
            }
        }
    }

    pub(crate) fn finish_diagnostics(
        &mut self,
        ticket: Ticket,
        target: &Target,
        result: Result<AdvancedReport, BridgeError>,
    ) {
        if self.finish_runtime(ticket) != Some(RuntimeAction::Diagnostics) {
            return;
        }
        match result {
            Ok(report)
                if self.runtime.target().as_ref() == Some(target) && &report.target == target =>
            {
                self.advanced.report = Some(report);
                self.advanced.status = ReportStatus::Ready;
            }
            result => {
                self.advanced.clear(ReportStatus::Unavailable);
                self.runtime.disconnect();
                self.runtime_message =
                    RuntimeMessage::Error(result.err().unwrap_or(BridgeError::Conflict));
            }
        }
    }
    pub(crate) fn can_export_diagnostics(&self) -> bool {
        !self.runtime_busy()
            && self
                .advanced
                .report
                .as_ref()
                .is_some_and(|r| self.runtime.target().as_ref() == Some(&r.target))
    }
    pub(crate) fn copy_diagnostics(&mut self) -> Option<ExportBytes> {
        if !self.can_export_diagnostics() {
            return None;
        }
        let bytes = self.advanced.report.as_ref()?.export();
        self.advanced.status = ReportStatus::CopyRequested;
        Some(bytes)
    }
    pub(crate) fn begin_diagnostic_write(&mut self, ticket: Ticket) -> Option<ExportBytes> {
        if !self.runtime_request.current(ticket)
            || self.runtime_request.active?.runtime != Some(RuntimeAction::ExportDiagnostics)
            || self.advanced.status != ReportStatus::Choosing
        {
            return None;
        }
        let report = self.advanced.report.as_ref()?;
        if self.runtime.target().as_ref() != Some(&report.target) {
            return None;
        }
        let bytes = report.export();
        self.advanced.status = ReportStatus::Writing;
        Some(bytes)
    }
    pub(crate) fn finish_diagnostic_export(&mut self, ticket: Ticket, outcome: ReportStatus) {
        if self.finish_runtime(ticket) != Some(RuntimeAction::ExportDiagnostics) {
            return;
        }
        // Only a writer admitted for this exact ticket may report a completed save.
        let valid = match self.advanced.status {
            ReportStatus::Choosing => {
                matches!(outcome, ReportStatus::Canceled | ReportStatus::Refused)
            }
            ReportStatus::Writing => matches!(
                outcome,
                ReportStatus::Saved | ReportStatus::Refused | ReportStatus::Uncertain
            ),
            _ => false,
        };
        self.advanced.status = if valid {
            outcome
        } else {
            ReportStatus::Uncertain
        };
    }
    pub(crate) fn finish_query(
        &mut self,
        ticket: Ticket,
        expected: Option<&str>,
        result: Result<RuntimeSnapshot, BridgeError>,
    ) {
        if !matches!(
            self.finish_runtime(ticket),
            Some(RuntimeAction::Connect | RuntimeAction::Refresh)
        ) {
            return;
        }
        match result {
            Ok(snapshot)
                if valid_runtime(&snapshot)
                    && expected.is_none_or(|epoch| epoch == snapshot.session_id) =>
            {
                self.runtime.accept_snapshot(snapshot);
                self.runtime_message = RuntimeMessage::Connected;
            }
            Ok(snapshot) => {
                self.runtime.disconnect();
                self.runtime_message = RuntimeMessage::Error(
                    if expected.is_some_and(|epoch| epoch != snapshot.session_id) {
                        BridgeError::SessionMismatch
                    } else {
                        BridgeError::Unavailable
                    },
                );
            }
            Err(error) => {
                self.runtime.disconnect();
                self.runtime_message = RuntimeMessage::Error(error);
            }
        }
    }
    pub(crate) fn finish_ack(
        &mut self,
        ticket: Ticket,
        target: &Target,
        result: Result<RuntimeAck, BridgeError>,
    ) {
        let Some(action) = self.finish_runtime(ticket) else {
            return;
        };
        match result {
            Ok(ack)
                if matches!(action, RuntimeAction::Apply | RuntimeAction::Reset(_))
                    && self.runtime.target().as_ref() == Some(target)
                    && matches_ack(&ack, target, action) =>
            {
                self.runtime.accept_ack(ack);
                self.runtime_message = RuntimeMessage::Acknowledged;
            }
            Ok(_) => {
                self.runtime.disconnect();
                self.runtime_message = RuntimeMessage::Error(BridgeError::Uncertain);
            }
            Err(error) => {
                self.runtime.disconnect();
                self.runtime_message = RuntimeMessage::Error(error);
            }
        }
    }
    pub(crate) fn finish_capture(
        &mut self,
        ticket: Ticket,
        target: &Target,
        local: &LocalOrigin,
        result: Result<SaveOutcome, BridgeError>,
    ) {
        if self.finish_runtime(ticket) != Some(RuntimeAction::Capture) {
            return;
        }
        match result {
            Ok(outcome)
                if self.runtime.target().as_ref() == Some(target)
                    && self.capture_target().as_ref() == Some(local)
                    && matches_ack(&outcome.ack, target, RuntimeAction::Capture) =>
            {
                let receipt = match outcome.local {
                    LocalPersist::Receipt { snapshot }
                        if matches_local_receipt(&outcome.ack, &snapshot, local) =>
                    {
                        Ok(*snapshot)
                    }
                    LocalPersist::Failed { code } => Err(code),
                    _ => Err(LocalError::Uncertain),
                };
                self.runtime.accept_ack(outcome.ack);
                match receipt {
                    Ok(snapshot) => {
                        self.runtime_message = if snapshot.persistence == "saved" {
                            RuntimeMessage::Captured
                        } else {
                            RuntimeMessage::CapturedUnchanged
                        };
                        self.accept_local(snapshot, false);
                    }
                    Err(error) => {
                        self.fail_local(error);
                        self.local_snapshot = None;
                        self.runtime_message = RuntimeMessage::CapturedLocalFailed(error);
                    }
                }
            }
            Ok(_) => {
                self.runtime.disconnect();
                self.runtime_message = RuntimeMessage::Error(BridgeError::Uncertain);
                self.fail_local(LocalError::Uncertain);
            }
            Err(error) => {
                self.runtime.disconnect();
                self.runtime_message = RuntimeMessage::Error(error);
                self.local_snapshot = None;
                self.fail_local(local_error(error).unwrap_or(LocalError::Uncertain));
            }
        }
    }
    pub(crate) fn local_status(&self, en: bool) -> String {
        let pair = match self.local_message {
            LocalMessage::Empty => ("Нет локальной версии", "No local revision"),
            LocalMessage::Checking => ("Проверяем хранилище…", "Checking the store…"),
            LocalMessage::Loaded => ("Локальная версия прочитана", "Local revision loaded"),
            LocalMessage::Saved => ("Локальная версия сохранена", "Local revision saved"),
            LocalMessage::Unchanged => ("Изменений нет", "No changes"),
            LocalMessage::Recovery => (
                "Последняя валидная локальная копия (только чтение)",
                "Last valid local copy (read only)",
            ),
            LocalMessage::Error(LocalError::Uncertain) => (
                "Исход сохранения не подтверждён. Не повторяйте действие; откройте хранилище для сверки.",
                "The write outcome is unconfirmed. Do not retry; reopen the store to inspect.",
            ),
            LocalMessage::Error(LocalError::Conflict) => (
                "Версия изменилась. Черновик сохранён; откройте хранилище.",
                "Revision changed. Draft retained; reopen the store.",
            ),
            LocalMessage::Error(LocalError::Invalid) => (
                "Неверные данные или недопустимое действие.",
                "Invalid data or operation.",
            ),
            LocalMessage::Error(LocalError::Unavailable) => (
                "Хранилище недоступно или повреждено. Не перезаписываем данные.",
                "The store is unavailable or damaged. No data are overwritten.",
            ),
            LocalMessage::Error(LocalError::Capacity) => (
                "Лимит хранилища. История не удалена.",
                "Storage limit reached. History has not been deleted.",
            ),
            LocalMessage::Error(LocalError::ImmutableBuiltin) => (
                "Встроенные профили неизменяемы; создайте копию.",
                "Built-in profiles are immutable; create a copy.",
            ),
            LocalMessage::Error(LocalError::Superseded) => (
                "Сохранение состоялось, но версия уже изменилась; откройте хранилище для сверки.",
                "The write completed but a later revision exists; reopen the store to inspect.",
            ),
        };
        let mut text = if en { pair.1 } else { pair.0 }.to_owned();
        if self.local_request.active.is_some_and(|a| a.expired) {
            text.push_str(if en {
                " Native operation still settling."
            } else {
                " Нативная операция ещё завершается."
            });
        }
        text
    }
    pub(crate) fn runtime_status(&self, en: bool) -> String {
        let pair = match self.runtime_message {
            RuntimeMessage::Disconnected => ("Нет соединения со стендом.", "No lab connection."),
            RuntimeMessage::Checking => ("Проверяем локальный стенд…", "Checking the local lab…"),
            RuntimeMessage::Pending => (
                "Запрос отправлен. Ожидаем подтверждение границы кадра…",
                "Request sent. Waiting for frame-boundary acknowledgement…",
            ),
            RuntimeMessage::Connected => ("Состояние стенда прочитано.", "Lab state loaded."),
            RuntimeMessage::Acknowledged => (
                "Запрос конфигурации подтверждён стендом; игровые эффекты не применены.",
                "Configuration intent acknowledged by the lab; game effects are not applied.",
            ),
            RuntimeMessage::Captured => (
                "Снимок стенда подтверждён и сохранён локально.",
                "Lab snapshot acknowledged and saved locally.",
            ),
            RuntimeMessage::CapturedUnchanged => (
                "Снимок подтверждён; сохранённый локальный профиль уже совпадает.",
                "Snapshot acknowledged; the selected local profile already matches.",
            ),
            RuntimeMessage::CapturedLocalFailed(_) => (
                "Снимок стенда подтверждён, локальное сохранение не подтверждено.",
                "Lab snapshot acknowledged; local save was not confirmed.",
            ),
            RuntimeMessage::DisconnectedPending => (
                "Соединение забыто; прежний запрос мог завершиться. Не повторяйте действие, сначала сверяйте состояние.",
                "Connection forgotten; the prior request may have completed. Do not retry it; reconcile first.",
            ),
            RuntimeMessage::Error(BridgeError::Uncertain) => (
                "Исход запроса не подтверждён. Не повторяйте его; подключитесь и сверяйте состояние.",
                "Request outcome unconfirmed. Do not retry; connect and compare first.",
            ),
            RuntimeMessage::Error(BridgeError::Disconnected) => {
                ("Нет соединения со стендом.", "No lab connection.")
            }
            RuntimeMessage::Error(BridgeError::Timeout) => (
                "Стенд не ответил вовремя. Сверьте состояние.",
                "Lab response timed out. Reconcile state.",
            ),
            RuntimeMessage::Error(BridgeError::Conflict) => (
                "Ревизия runtime изменилась. Черновик сохранён; сначала сверяйте состояние.",
                "Runtime revision changed. Draft retained; reconcile first.",
            ),
            RuntimeMessage::Error(BridgeError::SessionMismatch) => (
                "Сессия стенда изменилась. Подключитесь явно.",
                "Lab session changed. Explicitly reconnect.",
            ),
            RuntimeMessage::Error(BridgeError::VersionMismatch) => (
                "Версия протокола не совпадает. Соединение не принято.",
                "Protocol version mismatch. Connection refused.",
            ),
            RuntimeMessage::Error(BridgeError::PeerMismatch) => (
                "Локальный процесс не прошёл проверку.",
                "The local process failed verification.",
            ),
            RuntimeMessage::Error(BridgeError::Invalid) => (
                "Некорректный запрос или пресет.",
                "Invalid request or preset.",
            ),
            RuntimeMessage::Error(BridgeError::Replay) => (
                "Повторный запрос отклонён. Сначала сверяйте состояние.",
                "Repeated request rejected. Reconcile first.",
            ),
            RuntimeMessage::Error(BridgeError::Busy) => (
                "Стенд или локальная операция заняты.",
                "The lab or local operation is busy.",
            ),
            RuntimeMessage::Error(BridgeError::Capacity) => (
                "Лимит запросов или ревизий.",
                "Request or revision limit reached.",
            ),
            RuntimeMessage::Error(_) => (
                "Нет подтверждённых данных от стенда.",
                "No verified lab response.",
            ),
        };
        let mut text = if en { pair.1 } else { pair.0 }.to_owned();
        if let RuntimeMessage::CapturedLocalFailed(error) = self.runtime_message {
            let reason = match error {
                LocalError::Invalid => {
                    if en {
                        "Invalid local target"
                    } else {
                        "Неверная локальная цель"
                    }
                }
                LocalError::Unavailable => {
                    if en {
                        "Local store unavailable"
                    } else {
                        "Хранилище недоступно"
                    }
                }
                LocalError::Conflict => {
                    if en {
                        "Local revision or selected profile changed"
                    } else {
                        "Локальная версия или профиль изменились"
                    }
                }
                LocalError::Capacity => {
                    if en {
                        "Local capacity limit"
                    } else {
                        "Лимит локального хранилища"
                    }
                }
                LocalError::ImmutableBuiltin => {
                    if en {
                        "Built-in profile immutable"
                    } else {
                        "Встроенный профиль неизменяем"
                    }
                }
                LocalError::Uncertain => {
                    if en {
                        "Local outcome uncertain"
                    } else {
                        "Исход локального сохранения не подтверждён"
                    }
                }
                LocalError::Superseded => {
                    if en {
                        "Local receipt superseded"
                    } else {
                        "Локальная версия уже изменилась"
                    }
                }
            };
            text.push_str(" · ");
            text.push_str(reason);
        }
        if self.runtime_request.active.is_some_and(|a| a.expired) {
            text.push_str(if en {
                " Native request still settling."
            } else {
                " Нативный запрос ещё завершается."
            });
        }
        text
    }
}
fn hex_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && id.bytes().any(|c| c != b'0')
}
fn number(value: &str) -> Option<u64> {
    (value.len() <= 20
        && !value.is_empty()
        && (value.len() == 1 || !value.starts_with('0'))
        && value.bytes().all(|c| c.is_ascii_digit()))
    .then(|| value.parse().ok())
    .flatten()
}
fn valid_local(s: &LocalSnapshot) -> bool {
    if s.schema_version != 1
        || !hex_id(&s.store_id)
        || s.runtime_link != "not_connected"
        || s.applied
        || s.revision > gge_presets::storage::MAX_REVISIONS
        || !s.profiles.iter().all(valid_profile)
        || s.durability
            .is_some_and(|v| !matches!(v, "file_synced_and_visible" | "file_and_directory_synced"))
        || !matches!(s.persistence, "loaded" | "saved" | "unchanged")
        || (s.persistence == "saved") != s.durability.is_some()
    {
        return false;
    }
    if s.mode == "empty" {
        return s.revision == 0
            && s.active_profile.is_none()
            && s.profiles.is_empty()
            && s.gates.is_empty()
            && s.current_json.is_none()
            && s.original_json.is_none();
    }
    if s.revision == 0
        || s.gates.len() != EffectId::ALL.len()
        || !s
            .current_json
            .as_ref()
            .is_some_and(|v| Preset::from_json(v.as_bytes()).is_ok())
        || !s
            .original_json
            .as_ref()
            .is_some_and(|v| Preset::from_json(v.as_bytes()).is_ok())
    {
        return false;
    }
    let Some(preset) = s
        .current_json
        .as_ref()
        .and_then(|json| Preset::from_json(json.as_bytes()).ok())
    else {
        return false;
    };
    if !s
        .gates
        .iter()
        .zip(gge_presets::capability::production_gate(&preset))
        .all(|(g, e)| {
            g.id == e.effect.as_str()
                && g.applied == e.applied
                && g.requested == e.requested
                && g.effective == e.effective
                && g.availability == e.availability.as_str()
                && g.disposition == e.disposition.as_str()
                && g.evidence == e.evidence.as_str()
        })
    {
        return false;
    }
    if s.mode == "legacy" {
        return s.active_profile.is_none() && s.profiles.is_empty();
    }
    s.mode == "catalog"
        && s.profiles.len() <= 35
        && s.profiles.iter().filter(|p| p.builtin).count() == 3
        && s.active_profile.as_ref().is_some_and(|id| {
            s.profiles.iter().any(|p| {
                p.id == *id
                    && p.schema_version == preset.schema_version()
                    && p.name == preset.name()
            })
        })
        && s.profiles
            .iter()
            .map(|p| &p.id)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == s.profiles.len()
}
fn valid_runtime(s: &RuntimeSnapshot) -> bool {
    let Some(submitted) = number(&s.submitted_frames) else {
        return false;
    };
    let optional = |v: &Option<String>, positive: bool| {
        v.as_ref()
            .is_none_or(|v| number(v).is_some_and(|n| !positive || n > 0))
    };
    if s.protocol_version != 1
        || s.scope != "owned_harness"
        || !hex_id(&s.session_id)
        || number(&s.runtime_revision).is_none()
        || s.applied
        || !optional(&s.status_frame_id, true)
        || !optional(&s.metrics_frame_id, true)
        || !optional(&s.cpu_submit_ns, false)
    {
        return false;
    }
    let metrics = s.metrics_frame_id.as_deref().and_then(number);
    if submitted == 0 && (metrics.is_some() || s.cpu_submit_ns.is_some())
        || submitted > 0 && metrics.is_none_or(|n| n < submitted)
        || s.status_frame_id
            .as_deref()
            .and_then(number)
            .is_some_and(|n| metrics.is_none_or(|m| n > m))
    {
        return false;
    }
    let Ok(preset) = Preset::from_json(s.config_json.as_bytes()) else {
        return false;
    };
    preset.schema_version() == 2
        && preset.master_requested() == s.master_requested
        && s.effects.len() == EffectId::ALL.len()
        && s.effects.iter().zip(EffectId::ALL).all(|(row, e)| {
            row.id == e.as_str()
                && !row.applied
                && row.availability == "unavailable"
                && row.requested == preset.effect_intent(e)
                && row.effective == (row.requested && s.master_requested)
        })
}
fn matches_ack(a: &RuntimeAck, target: &Target, action: RuntimeAction) -> bool {
    let (method, effect, delta) = match action {
        RuntimeAction::Apply => ("apply_config", None, 1),
        RuntimeAction::Reset(e) => ("reset_effect", Some(e.as_str()), 1),
        RuntimeAction::Capture => ("save_preset", None, 0),
        _ => return false,
    };
    a.protocol_version == 1
        && a.scope == "owned_harness"
        && !a.applied
        && hex_id(&a.session_id)
        && a.session_id == target.session
        && a.expected_revision == target.revision
        && a.operation == method
        && a.effect == effect
        && number(&a.request_id).is_some_and(|n| n > 0)
        && number(&a.frame_id).is_some_and(|n| n > 0)
        && number(&a.expected_revision)
            .and_then(|n| n.checked_add(delta))
            .is_some_and(|n| number(&a.runtime_revision) == Some(n))
        && ConfigDocument::from_json(a.config_json.as_bytes()).is_ok()
}

fn local_error(error: BridgeError) -> Option<LocalError> {
    match error {
        BridgeError::LocalInvalid => Some(LocalError::Invalid),
        BridgeError::LocalUnavailable => Some(LocalError::Unavailable),
        BridgeError::LocalConflict => Some(LocalError::Conflict),
        BridgeError::LocalImmutable => Some(LocalError::ImmutableBuiltin),
        BridgeError::LocalCapacity => Some(LocalError::Capacity),
        BridgeError::LocalUncertain => Some(LocalError::Uncertain),
        BridgeError::LocalSuperseded => Some(LocalError::Superseded),
        _ => None,
    }
}
fn valid_profile(row: &ProfileRow) -> bool {
    use gge_presets::catalog::ProfileId;
    ProfileId::parse(&row.id).is_some_and(|id| row.builtin == matches!(id, ProfileId::Builtin(_)))
        && matches!(row.schema_version, 1 | 2)
        && !row.name.is_empty()
        && row.name.len() <= gge_presets::MAX_NAME_BYTES
}
fn valid_recovery(r: &RecoveryExport) -> bool {
    if r.schema_version != 1
        || !r.read_only
        || r.revision > gge_presets::storage::MAX_REVISIONS
        || r.profiles.len() > 35
        || !r.profiles.iter().all(valid_profile)
        || r.profiles
            .iter()
            .map(|p| &p.id)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != r.profiles.len()
    {
        return false;
    }
    if r.revision == 0 {
        return r.current_json.is_none()
            && r.original_json.is_none()
            && r.selected_profile.is_none()
            && r.profiles.is_empty();
    }
    if !r
        .current_json
        .as_ref()
        .is_some_and(|s| Preset::from_json(s.as_bytes()).is_ok())
        || !r
            .original_json
            .as_ref()
            .is_some_and(|s| Preset::from_json(s.as_bytes()).is_ok())
    {
        return false;
    }
    if r.profiles.is_empty() {
        r.selected_profile.is_none()
    } else {
        r.profiles.iter().filter(|row| row.builtin).count() == 3
            && r.selected_profile
                .as_ref()
                .is_some_and(|id| r.profiles.iter().any(|row| row.id == *id))
    }
}
pub(crate) fn valid_historical_preview(preview: &crate::preset_store::HistoryPreview) -> bool {
    let historical = &preview.historical;
    if !hex_id(&preview.store)
        || historical.revision == 0
        || historical.revision >= preview.current_revision
        || preview.current_revision > gge_presets::storage::MAX_REVISIONS
        || !matches!(preview.current_mode, "legacy" | "catalog")
        || preview.current_profile_count > 35
        || preview.absent_profiles.len() > preview.current_profile_count
        || !valid_recovery(historical)
    {
        return false;
    }
    if (preview.current_mode == "legacy") != (preview.current_profile_count == 0) {
        return false;
    }
    let parse = |text: &str| {
        let preset = Preset::from_json(text.as_bytes()).ok()?;
        (preset.to_json().ok()?.as_slice() == text.as_bytes()).then_some(preset)
    };
    let Some(current) = historical.current_json.as_deref().and_then(parse) else {
        return false;
    };
    if historical
        .original_json
        .as_deref()
        .and_then(parse)
        .is_none()
    {
        return false;
    }
    if historical.profiles.is_empty() {
        historical.selected_profile.is_none() && historical.current_json == historical.original_json
    } else {
        historical.selected_profile.as_ref().is_some_and(|id| {
            historical.profiles.iter().any(|p| {
                &p.id == id
                    && p.schema_version == current.schema_version()
                    && p.name == current.name()
            })
        })
    }
}
fn matches_local_receipt(ack: &RuntimeAck, snapshot: &LocalSnapshot, target: &LocalOrigin) -> bool {
    if !valid_local(snapshot)
        || snapshot.mode != "catalog"
        || snapshot.store_id != target.store
        || snapshot.active_profile.as_ref() != Some(&target.profile)
        || !snapshot
            .profiles
            .iter()
            .any(|p| p.id == target.profile && !p.builtin && p.schema_version == 2)
    {
        return false;
    }
    let revision = match snapshot.persistence {
        "saved" => target.revision.checked_add(1),
        "unchanged" => Some(target.revision),
        _ => None,
    };
    if revision != Some(snapshot.revision) {
        return false;
    }
    let Ok(captured) = Preset::from_json(ack.config_json.as_bytes()) else {
        return false;
    };
    let Some(saved) = snapshot
        .current_json
        .as_ref()
        .and_then(|s| Preset::from_json(s.as_bytes()).ok())
    else {
        return false;
    };
    captured.schema_version() == 2
        && saved.schema_version() == 2
        && captured
            .with_name(saved.name())
            .ok()
            .is_some_and(|doc| doc.to_json().ok() == saved.to_json().ok())
}

#[cfg(test)]
mod tests;
