//! Explicit, read-only import of a separate, unauthenticated owned lab report.
//! No runtime session target, device observation, game authority or input path
//! appears in the presentation/export. Only one chooser/worker per operation.
use crate::advanced_diagnostics::{ExportBytes, ReportStatus};
use crate::selected_json::{self, Kind};
use gge_ipc::diagnostics::ImportedLabReport;
#[cfg(test)]
use gge_ipc::diagnostics::MAX_DIAGNOSTIC_BYTES;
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
        let stem = text.strip_suffix(".json")?;
        if !(1..=64).contains(&stem.len())
            || !stem.as_bytes()[0].is_ascii_alphanumeric()
            || !stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        let upper = stem.to_ascii_uppercase();
        if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ["COM", "LPT"].into_iter().any(|prefix| {
                upper
                    .strip_prefix(prefix)
                    .is_some_and(|tail| tail.len() == 1 && tail.as_bytes()[0].is_ascii_digit())
            })
        {
            return None;
        }
        Some(Self(text.to_owned()))
    }
    pub(crate) fn as_str(&self) -> &str {
        &self.0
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
    Canceled,
    Refused,
    Uncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ticket(u64);
#[derive(Default)]
pub(crate) struct LabDiagnostics {
    sequence: u64,
    pub(crate) status: Status,
    report: Option<ImportedLabReport>,
    graph: timing_graph::Selection,
}
impl LabDiagnostics {
    pub(crate) fn binding(&self) -> (u64, Status) {
        (self.sequence, self.status)
    }
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self.status,
            Status::ChoosingImport | Status::Reading | Status::ChoosingExport | Status::Writing
        )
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
        let csv = self.report.as_ref()?.timing_csv()?;
        self.status = Status::CsvCopyRequested;
        Some(csv)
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

#[cfg(test)]
mod tests;
