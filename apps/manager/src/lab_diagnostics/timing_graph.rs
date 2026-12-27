//! Read-only plot of selected, reported standalone intervals. The importer
//! owns validation. This projection neither aggregates nor authenticates data.
use gge_ipc::diagnostics::{ImportedLabReport, ImportedSample};
use gge_presets::EffectId;

pub(crate) const FRAME_SPAN_PX: u16 = 260;
pub(crate) const TIMING_SPAN_PX: u16 = 110;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SeriesKey {
    pub effect: EffectId,
    pub pass: u8,
}

#[derive(Default)]
pub(super) struct Selection {
    generation: u64,
    series: Option<SeriesKey>,
}
impl Selection {
    pub(super) fn binding(&self) -> (u64, Option<SeriesKey>) {
        (self.generation, self.series)
    }
    pub(super) fn retire(&mut self) {
        self.series = None;
    }
    pub(super) fn initialize(&mut self, report: &ImportedLabReport) {
        self.series = report.samples().first().map(|sample| SeriesKey {
            effect: sample.raw.effect,
            pass: sample.raw.pass_index,
        });
    }
    fn select(&mut self, series: SeriesKey) -> bool {
        if self.series == Some(series) {
            return false;
        }
        let Some(next) = self.generation.checked_add(1) else {
            return false;
        };
        self.generation = next;
        self.series = Some(series);
        true
    }
    pub(super) fn select_effect(&mut self, report: &ImportedLabReport, effect: EffectId) -> bool {
        let Some(sample) = report.samples().iter().find(|row| row.raw.effect == effect) else {
            return false;
        };
        self.select(SeriesKey {
            effect,
            pass: sample.raw.pass_index,
        })
    }
    pub(super) fn select_pass(&mut self, report: &ImportedLabReport, pass: u8) -> bool {
        let Some(current) = self.series else {
            return false;
        };
        let next = SeriesKey {
            effect: current.effect,
            pass,
        };
        report
            .samples()
            .iter()
            .any(|row| row.raw.effect == next.effect && row.raw.pass_index == next.pass)
            && self.select(next)
    }
    pub(super) fn plot(&self, report: &ImportedLabReport) -> Option<TimingPlot> {
        TimingPlot::new(report, self.series?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PlotPoint {
    pub sample: ImportedSample,
    pub x: u16,
    /// Top-down pixel position in the numeric plot. Missing outcomes have no
    /// position on this axis (they belong in a separate nonnumeric lane).
    pub y: Option<u16>,
}
pub(crate) struct TimingPlot {
    pub series: SeriesKey,
    pub first_frame: u64,
    pub last_frame: u64,
    /// None means no numeric scale. Some(0) means real measured zero only.
    pub max_ns: Option<u128>,
    pub points: Vec<PlotPoint>,
}
impl TimingPlot {
    fn new(report: &ImportedLabReport, series: SeriesKey) -> Option<Self> {
        let rows: Vec<_> = report
            .samples()
            .iter()
            .copied()
            .filter(|row| row.raw.effect == series.effect && row.raw.pass_index == series.pass)
            .collect();
        let first_frame = rows.first()?.raw.frame_index;
        let last_frame = rows.last()?.raw.frame_index;
        let max_ns = rows.iter().filter_map(|row| row.elapsed_ns).max();
        let span = u128::from(last_frame - first_frame);
        // Existing validated rows are strictly ordered/unique within each
        // series. We preserve actual frame spacing instead of ordinal bins.
        let points = rows
            .into_iter()
            .map(|sample| {
                let x = ratio(
                    u128::from(sample.raw.frame_index - first_frame),
                    span,
                    FRAME_SPAN_PX,
                );
                let y = sample.elapsed_ns.map(|ns| {
                    TIMING_SPAN_PX
                        - ratio(
                            ns,
                            max_ns.expect("valid sample supplies numeric scale"),
                            TIMING_SPAN_PX,
                        )
                });
                PlotPoint { sample, x, y }
            })
            .collect();
        Some(Self {
            series,
            first_frame,
            last_frame,
            max_ns,
            points,
        })
    }
}

/// Both domains are already bounded: frame spans are u64 and durations at
/// most u64::MAX * 1_000_000_000 ns. Multiplying by the fixed pixel spans
/// cannot overflow u128. No conversion to float until final bounded pixels.
fn ratio(value: u128, max: u128, pixels: u16) -> u16 {
    let scaled = (value * u128::from(pixels)).checked_div(max).unwrap_or(0);
    u16::try_from(scaled).expect("bounded plot coordinate")
}
