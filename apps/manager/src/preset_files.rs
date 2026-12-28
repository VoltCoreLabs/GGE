//! A user-selected validated file is a separate preview, never the active
//! profile or its draft. Only an explicit new-profile CAS consumes a preview.
//! Local file export uses an opaque canonical preset, not diagnostic bytes.
use crate::{
    advanced_diagnostics::ReportStatus,
    preset_store::{InactiveSavedPreview, LocalError, ProfileRow},
    selected_json::{self, Kind},
};
use gge_presets::Preset;
use std::{path::Path, sync::Arc};

pub(crate) struct PresetFile {
    preset: Preset,
    canonical: String,
}
impl PresetFile {
    fn parse(bytes: &[u8]) -> Result<Self, ()> {
        let preset = Preset::from_json(bytes).map_err(|_| ())?;
        let canonical = String::from_utf8(preset.to_json().map_err(|_| ())?).map_err(|_| ())?;
        Ok(Self { preset, canonical })
    }
    pub(crate) fn from_saved(text: &str) -> Option<Self> {
        let file = Self::parse(text.as_bytes()).ok()?;
        (file.canonical == text).then_some(file)
    }
    pub(crate) fn text(&self) -> &str {
        &self.canonical
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        self.canonical.as_bytes()
    }
    pub(crate) fn preset(&self) -> &Preset {
        &self.preset
    }
}
pub(crate) fn read_selected(path: &Path) -> Result<PresetFile, ()> {
    PresetFile::parse(&selected_json::read_selected(path, Kind::Preset)?)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CatalogBinding {
    pub(crate) store: String,
    pub(crate) revision: u16,
    pub(crate) profile: String,
    pub(crate) request_sequence: u64,
}
/// Exact logical selected receipt plus requested inactive source row.
/// Used only for the shared preview/export lease, never shown or exported.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InactiveBinding {
    pub(crate) catalogue: CatalogBinding,
    pub(crate) row: ProfileRow,
    pub(crate) rows: Vec<ProfileRow>,
    pub(crate) active_current: String,
    pub(crate) active_original: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SavedSource {
    Current,
    Original,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Empty,
    ChoosingImport,
    Reading,
    ReadingInactive,
    Ready,
    InactiveReady,
    ImportRequested,
    ChoosingExport,
    Writing,
    Saved,
    SavedPrior,
    Canceled,
    Refused,
    Uncertain,
    Stale,
}
impl Status {
    pub(crate) fn label(self, en: bool) -> &'static str {
        let (ru, english) = match self {
            Self::Empty => ("Файл пресета не выбран.", "No preset file selected."),
            Self::ChoosingImport => ("Выберите файл пресета.", "Choose a preset file."),
            Self::Reading => (
                "Проверяем выбранный файл (только чтение).",
                "Checking the selected file (read only).",
            ),
            Self::ReadingInactive => (
                "Проверяем сохранённые копии неактивного профиля (только чтение).",
                "Checking inactive saved profile copies (read only).",
            ),
            Self::InactiveReady => (
                "Сохранённые копии проверены; можно явно экспортировать любую.",
                "Saved copies verified; either may be explicitly exported.",
            ),
            Self::Ready => (
                "Проверенный JSON готов к импорту отдельным новым профилем.",
                "Validated JSON ready to import as a separate new profile.",
            ),
            Self::ImportRequested => (
                "Импорт запрошен; результат — в локальной квитанции.",
                "Import requested; see the local receipt for the outcome.",
            ),
            Self::ChoosingExport => (
                "Выберите новое имя JSON в папке Документы.",
                "Choose a new JSON filename in Documents.",
            ),
            Self::Writing => (
                "Запись выбранной сохранённой копии в новый файл.",
                "Writing the selected saved copy to a new file.",
            ),
            Self::Saved => (
                "Новый файл выбранной сохранённой копии записан и проверен.",
                "New file of the selected saved copy written and verified.",
            ),
            Self::SavedPrior => (
                "Новый файл ранее выбранной копии записан; текущий выбор изменился.",
                "New file of the earlier selected copy written; current selection changed.",
            ),
            Self::Canceled => ("Операция отменена.", "Operation canceled."),
            Self::Refused => (
                "Файл или операция отклонены; ничего не подтверждено.",
                "File or operation refused; nothing confirmed.",
            ),
            Self::Uncertain => (
                "Запись не подтверждена; возможный файл оставлен без удаления.",
                "Write unconfirmed; any possible file was left in place.",
            ),
            Self::Stale => (
                "Каталог или выбор изменился; выберите файл заново.",
                "Catalogue or selection changed; choose the file again.",
            ),
        };
        if en { english } else { ru }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ticket(u64);
#[derive(Default)]
pub(crate) struct PresetFiles {
    sequence: u64,
    status: Status,
    bound: Option<CatalogBinding>,
    invalidated: bool,
    candidate: Option<PresetFile>,
    inactive_bound: Option<InactiveBinding>,
    inactive: Option<Arc<InactiveSavedPreview>>,
    inactive_source: Option<SavedSource>,
    inactive_canceled: bool,
}
impl PresetFiles {
    pub(crate) fn binding(&self) -> (u64, Status, bool) {
        (self.sequence, self.status, self.invalidated)
    }
    pub(crate) fn status(&self) -> Status {
        self.status
    }
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self.status,
            Status::ChoosingImport
                | Status::Reading
                | Status::ReadingInactive
                | Status::ChoosingExport
                | Status::Writing
        )
    }
    pub(crate) fn candidate(&self, current: Option<&CatalogBinding>) -> Option<&PresetFile> {
        (self.status == Status::Ready && self.current(current))
            .then_some(self.candidate.as_ref())
            .flatten()
    }
    fn current(&self, current: Option<&CatalogBinding>) -> bool {
        !self.invalidated && self.bound.is_some() && self.bound.as_ref() == current
    }
    fn is(&self, ticket: Ticket, status: Status) -> bool {
        self.sequence == ticket.0 && self.status == status
    }
    /// A busy worker remains leased until settlement, even if its catalogue
    /// authority is retired during the prompt or native read/write.
    pub(crate) fn retire_if_stale(&mut self, current: Option<&CatalogBinding>) {
        if self.bound.is_some() && self.bound.as_ref() != current {
            self.invalidated = true;
            self.candidate = None;
            self.inactive = None;
            if matches!(self.status, Status::Ready | Status::InactiveReady) {
                self.status = Status::Stale;
                self.bound = None;
                self.clear_inactive();
            }
        }
    }

    fn clear_inactive(&mut self) {
        self.inactive_bound = None;
        self.inactive = None;
        self.inactive_source = None;
        self.inactive_canceled = false;
    }

    pub(crate) fn inactive_bound(&self) -> Option<&InactiveBinding> {
        self.inactive_bound.as_ref()
    }

    fn current_inactive(&self, current: Option<&InactiveBinding>) -> bool {
        !self.invalidated
            && self.inactive_bound.is_some()
            && self.inactive_bound.as_ref() == current
            && self.current(current.map(|b| &b.catalogue))
    }

    pub(crate) fn retire_inactive_if_stale(&mut self, current: Option<&InactiveBinding>) {
        if self.inactive_bound.is_some() && self.inactive_bound.as_ref() != current {
            self.invalidated = true;
            self.inactive = None;
            if self.status == Status::InactiveReady {
                self.status = Status::Stale;
                self.bound = None;
                self.clear_inactive();
            }
        }
    }

    pub(crate) fn begin_inactive(&mut self, current: InactiveBinding) -> Option<Ticket> {
        let ticket = self.begin(current.catalogue.clone(), Status::ReadingInactive)?;
        self.inactive_bound = Some(current);
        Some(ticket)
    }

    pub(crate) fn finish_inactive(
        &mut self,
        ticket: Ticket,
        current: Option<&InactiveBinding>,
        result: Result<InactiveSavedPreview, LocalError>,
    ) {
        if !self.is(ticket, Status::ReadingInactive) {
            return;
        }
        self.status = if self.inactive_canceled {
            Status::Canceled
        } else if !self.current_inactive(current) {
            Status::Stale
        } else {
            match result {
                Ok(preview) if current.is_some_and(|b| preview.matches_binding(b)) => {
                    self.inactive = Some(Arc::new(preview));
                    Status::InactiveReady
                }
                _ => Status::Refused,
            }
        };
        if self.status != Status::InactiveReady {
            self.bound = None;
            self.clear_inactive();
        }
    }

    pub(crate) fn cancel_inactive(&mut self) -> bool {
        match self.status {
            Status::ReadingInactive => {
                self.invalidated = true;
                self.inactive_canceled = true;
                self.inactive = None;
                // Keep the worker lease until actual settlement.
                true
            }
            Status::InactiveReady => {
                self.status = Status::Canceled;
                self.bound = None;
                self.clear_inactive();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn inactive_candidate(
        &self,
        current: Option<&InactiveBinding>,
    ) -> Option<&Arc<InactiveSavedPreview>> {
        (self.status == Status::InactiveReady && self.current_inactive(current))
            .then_some(self.inactive.as_ref())
            .flatten()
    }

    pub(crate) fn begin_inactive_export(
        &mut self,
        current: &InactiveBinding,
        source: SavedSource,
        preview: &Arc<InactiveSavedPreview>,
    ) -> Option<Ticket> {
        if !self
            .inactive_candidate(Some(current))
            .is_some_and(|exact| Arc::ptr_eq(exact, preview))
        {
            return None;
        }
        let Some(next) = self.sequence.checked_add(1) else {
            self.status = Status::Refused;
            self.bound = None;
            self.clear_inactive();
            return None;
        };
        self.sequence = next;
        self.status = Status::ChoosingExport;
        self.inactive_source = Some(source);
        Some(Ticket(self.sequence))
    }

    pub(crate) fn admit_inactive_write(
        &mut self,
        ticket: Ticket,
        current: Option<&InactiveBinding>,
        source: SavedSource,
        preview: &Arc<InactiveSavedPreview>,
    ) -> bool {
        if !self.is(ticket, Status::ChoosingExport)
            || !self.current_inactive(current)
            || self.inactive_source != Some(source)
            || !self
                .inactive
                .as_ref()
                .is_some_and(|exact| Arc::ptr_eq(exact, preview))
        {
            return false;
        }
        self.inactive = None; // The admitted worker now owns the immutable reviewed source.
        self.status = Status::Writing;
        true
    }

    fn begin(&mut self, current: CatalogBinding, status: Status) -> Option<Ticket> {
        if self.busy() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.status = status;
        self.bound = Some(current);
        self.invalidated = false;
        self.candidate = None;
        self.clear_inactive();
        Some(Ticket(self.sequence))
    }
    pub(crate) fn begin_import(&mut self, current: CatalogBinding) -> Option<Ticket> {
        self.begin(current, Status::ChoosingImport)
    }
    pub(crate) fn begin_export(&mut self, current: CatalogBinding) -> Option<Ticket> {
        self.begin(current, Status::ChoosingExport)
    }
    pub(crate) fn admit_read(&mut self, ticket: Ticket, current: Option<&CatalogBinding>) -> bool {
        if !self.is(ticket, Status::ChoosingImport) || !self.current(current) {
            return false;
        }
        self.status = Status::Reading;
        true
    }
    pub(crate) fn finish_import(
        &mut self,
        ticket: Ticket,
        current: Option<&CatalogBinding>,
        result: Option<Result<PresetFile, ()>>,
    ) {
        if !self.is(ticket, Status::ChoosingImport) && !self.is(ticket, Status::Reading) {
            return;
        }
        self.status = if !self.current(current) {
            Status::Stale
        } else {
            match result {
                Some(Ok(file)) if self.status == Status::Reading => {
                    self.candidate = Some(file);
                    Status::Ready
                }
                Some(_) => Status::Refused,
                None => Status::Canceled,
            }
        };
        if self.status != Status::Ready {
            self.bound = None;
            self.candidate = None;
        }
    }
    pub(crate) fn take_import(&mut self, current: Option<&CatalogBinding>) -> Option<String> {
        self.candidate(current)?;
        let file = self.candidate.take()?;
        self.bound = None;
        self.status = Status::ImportRequested;
        Some(file.canonical)
    }
    pub(crate) fn refuse_request(&mut self) {
        if self.status == Status::ImportRequested {
            self.status = Status::Refused;
        }
    }
    pub(crate) fn admit_write(&mut self, ticket: Ticket, current: Option<&CatalogBinding>) -> bool {
        if self.inactive_bound.is_some()
            || !self.is(ticket, Status::ChoosingExport)
            || !self.current(current)
        {
            return false;
        }
        self.status = Status::Writing;
        true
    }
    pub(crate) fn finish_export(
        &mut self,
        ticket: Ticket,
        current: Option<&CatalogBinding>,
        outcome: ReportStatus,
    ) {
        if !self.is(ticket, Status::ChoosingExport) && !self.is(ticket, Status::Writing) {
            return;
        }
        let same = self.current(current);
        self.status = match outcome {
            ReportStatus::Saved if self.status == Status::Writing => {
                if same {
                    Status::Saved
                } else {
                    Status::SavedPrior
                }
            }
            ReportStatus::Uncertain if self.status == Status::Writing => Status::Uncertain,
            _ if !same => Status::Stale,
            ReportStatus::Canceled => Status::Canceled,
            _ => Status::Refused,
        };
        self.bound = None;
        self.candidate = None;
        self.clear_inactive();
    }
}
