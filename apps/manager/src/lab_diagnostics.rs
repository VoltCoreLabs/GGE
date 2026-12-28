//! Explicit, read-only import of a separate, unauthenticated owned lab report.
//! No runtime session target, device observation, game authority or input path
//! appears in the presentation/export. Only one chooser/worker per operation.
use crate::advanced_diagnostics::{ExportBytes, ReportStatus};
use crate::selected_json::{self, Kind};
#[cfg(test)]
use gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES;
use gge_ipc::diagnostics::{ImportedLabReport, ImportedVideoMemoryReport};
use std::path::Path;

mod timing_graph;
pub(crate) use timing_graph::{FRAME_SPAN_PX, SeriesKey, TIMING_SPAN_PX, TimingPlot};

/// A new Documents leaf, never an arbitrary path. The narrow portable spelling
/// is intentional: one ASCII stem, no dot/space/path/device/ADS aliases.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DocumentName(String);
impl DocumentName {
    pub(crate) const MAX_BYTES: usize = 64 + 5;
    pub(crate) fn parse(text: &str) -> Option<Self> {
        valid_document_name(text, ".json").then(|| Self(text.to_owned()))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
/// Separate closed CSV filename; it cannot enter the JSON writer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CsvDocumentName(String);
impl CsvDocumentName {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        valid_document_name(text, ".csv").then(|| Self(text.to_owned()))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}
fn valid_document_name(text: &str, suffix: &str) -> bool {
    let Some(stem) = text.strip_suffix(suffix) else {
        return false;
    };
    if !(1..=64).contains(&stem.len())
        || !stem.as_bytes()[0].is_ascii_alphanumeric()
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return false;
    }
    let upper = stem.to_ascii_uppercase();
    !(matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].into_iter().any(|prefix| {
            upper
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.len() == 1 && tail.as_bytes()[0].is_ascii_digit())
        }))
}

/// Opaque CSV only from the strict already-validated imported lab report.
/// It contains no arbitrary caller bytes, path, live target or authority.
pub(crate) struct TimingCsv(String);
impl TimingCsv {
    pub(crate) fn from_imported(report: &ImportedLabReport) -> Option<Self> {
        let csv = report.timing_csv()?;
        (!csv.is_empty() && csv.len() <= gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES)
            .then_some(Self(csv))
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Empty,
    ChoosingImport,
    Reading,
    Ready,
    CopyRequested,
    CsvCopyRequested,
    ChoosingExport,
    Writing,
    Saved,
    PreparingCsvExport,
    WritingCsv,
    CsvSaved,
    Canceled,
    Refused,
    Uncertain,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MemoryStatus {
    #[default]
    Empty,
    Choosing,
    Reading,
    Ready,
    Canceled,
    Refused,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ticket(u64);
#[derive(Default)]
pub(crate) struct LabDiagnostics {
    sequence: u64,
    pub(crate) status: Status,
    report: Option<ImportedLabReport>,
    graph: timing_graph::Selection,
    memory_status: MemoryStatus,
    memory_report: Option<ImportedVideoMemoryReport>,
}
impl LabDiagnostics {
    pub(crate) fn binding(&self) -> (u64, Status) {
        (self.sequence, self.status)
    }
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self.memory_status,
            MemoryStatus::Choosing | MemoryStatus::Reading
        ) || matches!(
            self.status,
            Status::ChoosingImport
                | Status::Reading
                | Status::ChoosingExport
                | Status::Writing
                | Status::PreparingCsvExport
                | Status::WritingCsv
        )
    }
    pub(crate) fn memory_binding(&self) -> (u64, MemoryStatus) {
        (self.sequence, self.memory_status)
    }
    pub(crate) fn memory_status(&self) -> MemoryStatus {
        self.memory_status
    }
    pub(crate) fn memory_report(&self) -> Option<ImportedVideoMemoryReport> {
        (self.memory_status == MemoryStatus::Ready)
            .then_some(self.memory_report)
            .flatten()
    }
    /// Share the existing monotonic worker lease. Only the previous memory
    /// selection retires; the independent timeline/CSV report stays intact.
    pub(crate) fn begin_memory_import(&mut self) -> Option<Ticket> {
        if self.busy() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.memory_status = MemoryStatus::Choosing;
        self.memory_report = None;
        Some(Ticket(self.sequence))
    }
    pub(crate) fn admit_memory_read(&mut self, ticket: Ticket) -> bool {
        if self.memory_binding() != (ticket.0, MemoryStatus::Choosing) {
            return false;
        }
        self.memory_status = MemoryStatus::Reading;
        true
    }
    pub(crate) fn finish_memory_import(
        &mut self,
        ticket: Ticket,
        result: Option<Result<ImportedVideoMemoryReport, ()>>,
    ) {
        if !matches!(self.memory_binding(), (sequence, MemoryStatus::Choosing | MemoryStatus::Reading) if sequence == ticket.0)
        {
            return;
        }
        self.memory_status = match result {
            Some(Ok(report)) if self.memory_status == MemoryStatus::Reading => {
                self.memory_report = Some(report);
                MemoryStatus::Ready
            }
            Some(_) => MemoryStatus::Refused,
            None => MemoryStatus::Canceled,
        };
    }
    pub(crate) fn graph_binding(&self) -> (u64, Option<SeriesKey>) {
        self.graph.binding()
    }
    pub(crate) fn graph_plot(&self) -> Option<TimingPlot> {
        self.graph.plot(self.report.as_ref()?)
    }
    pub(crate) fn select_graph_effect(&mut self, effect: gge_presets::EffectId) -> bool {
        if self.busy() {
            return false;
        }
        self.report
            .as_ref()
            .is_some_and(|report| self.graph.select_effect(report, effect))
    }
    pub(crate) fn select_graph_pass(&mut self, pass: u8) -> bool {
        if self.busy() {
            return false;
        }
        self.report
            .as_ref()
            .is_some_and(|report| self.graph.select_pass(report, pass))
    }
    pub(crate) fn report(&self) -> Option<&ImportedLabReport> {
        self.report.as_ref()
    }
    pub(crate) fn can_export(&self) -> bool {
        !self.busy() && self.report.is_some()
    }
    fn begin(&mut self, status: Status) -> Option<Ticket> {
        if self.busy() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        self.status = status;
        Some(Ticket(self.sequence))
    }
    fn is(&self, ticket: Ticket, status: Status) -> bool {
        self.binding() == (ticket.0, status)
    }
    pub(crate) fn begin_import(&mut self) -> Option<Ticket> {
        let ticket = self.begin(Status::ChoosingImport)?;
        self.report = None; // old data cannot remain actionable on failed replacement
        self.graph.retire();
        Some(ticket)
    }
    pub(crate) fn admit_read(&mut self, ticket: Ticket) -> bool {
        if !self.is(ticket, Status::ChoosingImport) {
            return false;
        }
        self.status = Status::Reading;
        true
    }
    pub(crate) fn finish_import(
        &mut self,
        ticket: Ticket,
        result: Option<Result<ImportedLabReport, ()>>,
    ) {
        if !self.is(ticket, Status::Reading) && !self.is(ticket, Status::ChoosingImport) {
            return;
        }
        self.status = match result {
            Some(Ok(report)) if self.is(ticket, Status::Reading) => {
                self.graph.initialize(&report);
                self.report = Some(report);
                Status::Ready
            }
            Some(_) => Status::Refused,
            None => Status::Canceled,
        };
    }
    pub(crate) fn copy(&mut self) -> Option<ExportBytes> {
        if !self.can_export() {
            return None;
        }
        let export = ExportBytes::from_imported(self.report.as_ref()?)?;
        self.status = Status::CopyRequested;
        Some(export)
    }
    pub(crate) fn copy_timing_csv(&mut self) -> Option<String> {
        if !self.can_export() {
            return None;
        }
        let csv = TimingCsv::from_imported(self.report.as_ref()?)?;
        self.status = Status::CsvCopyRequested;
        Some(csv.0)
    }
    pub(crate) fn begin_csv_export(&mut self) -> Option<Ticket> {
        if !self.can_export() {
            return None;
        }
        self.begin(Status::PreparingCsvExport)
    }
    pub(crate) fn admit_csv_write(&mut self, ticket: Ticket) -> Option<TimingCsv> {
        if !self.is(ticket, Status::PreparingCsvExport) {
            return None;
        }
        let csv = TimingCsv::from_imported(self.report.as_ref()?)?;
        self.status = Status::WritingCsv;
        Some(csv)
    }
    pub(crate) fn finish_csv_export(&mut self, ticket: Ticket, status: ReportStatus) {
        if !self.is(ticket, Status::PreparingCsvExport) && !self.is(ticket, Status::WritingCsv) {
            return;
        }
        self.status = match status {
            ReportStatus::Saved if self.is(ticket, Status::WritingCsv) => Status::CsvSaved,
            ReportStatus::Uncertain if self.is(ticket, Status::WritingCsv) => Status::Uncertain,
            ReportStatus::Canceled => Status::Canceled,
            _ => Status::Refused,
        };
    }
    pub(crate) fn begin_export(&mut self) -> Option<Ticket> {
        if !self.can_export() {
            return None;
        }
        self.begin(Status::ChoosingExport)
    }
    pub(crate) fn admit_write(&mut self, ticket: Ticket) -> Option<ExportBytes> {
        if !self.is(ticket, Status::ChoosingExport) {
            return None;
        }
        let export = ExportBytes::from_imported(self.report.as_ref()?)?;
        self.status = Status::Writing;
        Some(export)
    }
    pub(crate) fn finish_export(&mut self, ticket: Ticket, status: ReportStatus) {
        if !self.is(ticket, Status::ChoosingExport) && !self.is(ticket, Status::Writing) {
            return;
        }
        self.status = match status {
            ReportStatus::Saved if self.is(ticket, Status::Writing) => Status::Saved,
            ReportStatus::Uncertain if self.is(ticket, Status::Writing) => Status::Uncertain,
            ReportStatus::Canceled => Status::Canceled,
            _ => Status::Refused,
        };
    }
}
/// Exactly the selected existing ordinary local .json file. NativeRoot rejects
/// links/aliases, ADS path syntax, noncanonical prefixes and foreign namespace;
/// the held file verifies all identities and absence of named streams before
/// and after bounded reading. Never opens a writer or stores the selected path.
pub(crate) fn read_selected(path: &Path) -> Result<ImportedLabReport, ()> {
    let data = selected_json::read_selected(path, Kind::OwnedLab)?;
    ImportedLabReport::parse_stdout(&data).map_err(|_| ())
}

/// Separate exact selected memory envelope, never a timeline or preset.
pub(crate) fn read_memory_selected(path: &Path) -> Result<ImportedVideoMemoryReport, ()> {
    let data = selected_json::read_selected(path, Kind::OwnedMemory)?;
    ImportedVideoMemoryReport::parse_stdout(&data).map_err(|_| ())
}

#[cfg(test)]
mod tests;
