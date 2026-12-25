//! Bounded evidence for the original, fixed, owned 12-frame query fixture.
//! A report is an interval receipt, never FPS, a physical benchmark, or GTA data.
use crate::{Discard, Poll, Sample, Submission};
use std::{fmt::Write as _, io};

pub const FIXTURE_FRAMES: usize = 12;
pub const WORKLOAD: &str = "rgba8_clear_512x512_x16";
pub const CSV_HEADER: &str = "frame,backend,workload,status,start_tick,end_tick,frequency_hz,elapsed_ns,adapter_name_utf8_hex,adapter_vendor_id,adapter_device_id,adapter_subsys_id,adapter_revision,software_adapter,feature_level,pending_observations_run";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    Hardware,
    Warp,
}
impl Backend {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hardware => "hardware",
            Self::Warp => "warp",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeatureLevel {
    L11_0,
    L11_1,
}
impl FeatureLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L11_0 => "11_0",
            Self::L11_1 => "11_1",
        }
    }
}

/// Adapter metadata observed through the owned device's IDXGIDevice/IDXGIAdapter1.
/// No process-specific path, adapter LUID, user identifier, or GPU performance value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdapterMetadata {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub software: bool,
    pub feature_level: FeatureLevel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdapterEvidence {
    backend: Backend,
    metadata: AdapterMetadata,
}
impl AdapterEvidence {
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    pub(crate) fn checked(
        backend: Backend,
        metadata: AdapterMetadata,
    ) -> Result<Self, ReportError> {
        if metadata.software != (backend == Backend::Warp) {
            return Err(ReportError::BackendMismatch);
        }
        // DXGI_ADAPTER_DESC1 contains at most 128 UTF-16 code units. A valid
        // UTF-8 conversion cannot exceed 3 bytes per UTF-16 code unit.
        if metadata.name.is_empty()
            || metadata.name.len() > 384
            || metadata.name.chars().any(char::is_control)
        {
            return Err(ReportError::InvalidAdapterName);
        }
        Ok(Self { backend, metadata })
    }
    pub fn backend(&self) -> Backend {
        self.backend
    }
    pub fn metadata(&self) -> &AdapterMetadata {
        &self.metadata
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportError {
    BackendMismatch,
    InvalidAdapterName,
    UnexpectedSubmission,
    UnexpectedTerminal,
    InvalidSample,
    Incomplete,
    CountOverflow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FrameState {
    NotSubmitted,
    Pending,
    Valid(Sample),
    Discarded(Discard),
    SkippedFull,
}

/// This collector is used only by the explicit standalone fixture, off the
/// renderer hot path. It does not poll, submit, allocate queries, or invent times.
pub struct ReportBuilder {
    adapter: AdapterEvidence,
    frames: [FrameState; FIXTURE_FRAMES],
    next_submission: usize,
    pending_observations: usize,
}
impl ReportBuilder {
    pub fn new(adapter: AdapterEvidence) -> Self {
        Self {
            adapter,
            frames: [FrameState::NotSubmitted; FIXTURE_FRAMES],
            next_submission: 0,
            pending_observations: 0,
        }
    }
    // The test workload intentionally submits three frames to a two-slot ring,
    // then drains. The third frame must render normally but have no GPU sample.
    pub fn observe_submission(
        &mut self,
        frame: u64,
        status: Submission,
    ) -> Result<(), ReportError> {
        let i = usize::try_from(frame).map_err(|_| ReportError::UnexpectedSubmission)?;
        if i >= FIXTURE_FRAMES || i != self.next_submission {
            return Err(ReportError::UnexpectedSubmission);
        }
        self.frames[i] = match (i % 3, status) {
            (2, Submission::SkippedFull) => FrameState::SkippedFull,
            (0 | 1, Submission::Recorded) => FrameState::Pending,
            _ => return Err(ReportError::UnexpectedSubmission),
        };
        self.next_submission += 1;
        Ok(())
    }
    pub fn observe_terminal(&mut self, result: Poll) -> Result<(), ReportError> {
        let (frame, state) = match result {
            Poll::Ready(sample) if sample.elapsed_ns().is_some() => {
                (sample.frame, FrameState::Valid(sample))
            }
            Poll::Ready(_) => return Err(ReportError::InvalidSample),
            Poll::Discarded {
                frame,
                reason:
                    reason @ (Discard::ClockDisjoint | Discard::ZeroFrequency | Discard::ReversedTicks),
            } => (frame, FrameState::Discarded(reason)),
            // This particular fixture always returns Ok. A callback failure or
            // nonterminal ring status is not a successful completed receipt.
            _ => return Err(ReportError::UnexpectedTerminal),
        };
        let first = self.frames.iter().position(|f| *f == FrameState::Pending);
        let i = usize::try_from(frame).map_err(|_| ReportError::UnexpectedTerminal)?;
        if first != Some(i) {
            return Err(ReportError::UnexpectedTerminal);
        }
        self.frames[i] = state;
        Ok(())
    }
    pub fn observe_pending_count(&mut self, count: usize) -> Result<(), ReportError> {
        self.pending_observations = self
            .pending_observations
            .checked_add(count)
            .ok_or(ReportError::CountOverflow)?;
        Ok(())
    }
    pub fn finish(self) -> Result<FixtureReport, ReportError> {
        if self.next_submission != FIXTURE_FRAMES
            || self
                .frames
                .iter()
                .any(|f| matches!(f, FrameState::NotSubmitted | FrameState::Pending))
        {
            return Err(ReportError::Incomplete);
        }
        Ok(FixtureReport {
            adapter: self.adapter,
            frames: self.frames,
            pending_observations: self.pending_observations,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub valid: usize,
    pub discarded: usize,
    pub skipped_full: usize,
    pub pending_observations: usize,
}

pub struct FixtureReport {
    adapter: AdapterEvidence,
    frames: [FrameState; FIXTURE_FRAMES],
    pending_observations: usize,
}
impl FixtureReport {
    pub fn adapter(&self) -> &AdapterEvidence {
        &self.adapter
    }
    pub fn counts(&self) -> Counts {
        let mut counts = Counts {
            pending_observations: self.pending_observations,
            ..Counts::default()
        };
        for row in self.frames {
            match row {
                FrameState::Valid(_) => counts.valid += 1,
                FrameState::Discarded(_) => counts.discarded += 1,
                FrameState::SkippedFull => counts.skipped_full += 1,
                FrameState::NotSubmitted | FrameState::Pending => {
                    unreachable!("complete report invariant")
                }
            }
        }
        counts
    }
    /// A canonical, bounded, frame-id sorted CSV. Preserve the previous eight
    /// timing columns. Adapter names are exact lowercase hex UTF-8, not unescaped
    /// external text in a CSV cell. Invalid/unsampled rows have no timing fields.
    pub fn write_csv(&self, mut out: impl io::Write) -> io::Result<()> {
        let metadata = self.adapter.metadata();
        let mut name = String::new();
        for byte in metadata.name.bytes() {
            write!(&mut name, "{byte:02x}").expect("String formatting is infallible");
        }
        writeln!(out, "{CSV_HEADER}")?;
        for (frame, state) in self.frames.iter().enumerate() {
            write!(
                out,
                "{frame},{},{WORKLOAD},",
                self.adapter.backend().as_str()
            )?;
            match state {
                FrameState::Valid(s) => write!(
                    out,
                    "valid,{},{},{},{},",
                    s.start_tick,
                    s.end_tick,
                    s.frequency_hz,
                    s.elapsed_ns().expect("validated interval")
                )?,
                FrameState::Discarded(why) => write!(out, "{why:?},,,,,")?,
                FrameState::SkippedFull => write!(out, "skipped_full,,,,,")?,
                FrameState::NotSubmitted | FrameState::Pending => {
                    unreachable!("complete report invariant")
                }
            }
            writeln!(
                out,
                "{name},{},{},{},{},{},{},{}",
                metadata.vendor_id,
                metadata.device_id,
                metadata.subsys_id,
                metadata.revision,
                metadata.software,
                metadata.feature_level.as_str(),
                self.pending_observations
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn metadata(software: bool) -> AdapterMetadata {
        AdapterMetadata {
            name: "Fixture, \"adapter\"".to_owned(),
            vendor_id: 1,
            device_id: 2,
            subsys_id: 3,
            revision: 4,
            software,
            feature_level: FeatureLevel::L11_1,
        }
    }
    fn builder() -> ReportBuilder {
        ReportBuilder::new(AdapterEvidence::checked(Backend::Warp, metadata(true)).unwrap())
    }
    fn valid(frame: u64, start_tick: u64, end_tick: u64, frequency_hz: u64) -> Poll {
        Poll::Ready(Sample {
            frame,
            start_tick,
            end_tick,
            frequency_hz,
        })
    }
    #[test]
    fn mode_and_adapter_metadata_are_closed() {
        assert_eq!(
            AdapterEvidence::checked(Backend::Hardware, metadata(true)),
            Err(ReportError::BackendMismatch)
        );
        assert_eq!(
            AdapterEvidence::checked(Backend::Warp, metadata(false)),
            Err(ReportError::BackendMismatch)
        );
        let mut bad = metadata(true);
        for name in [String::new(), "a\nb".into(), "a".repeat(385)] {
            bad.name = name;
            assert_eq!(
                AdapterEvidence::checked(Backend::Warp, bad.clone()),
                Err(ReportError::InvalidAdapterName)
            );
        }
    }
    #[test]
    fn missing_duplicate_reordered_and_invalid_receipts_refuse() {
        let mut b = builder();
        assert_eq!(
            b.observe_submission(1, Submission::Recorded),
            Err(ReportError::UnexpectedSubmission)
        );
        assert_eq!(
            b.observe_submission(0, Submission::SkippedFull),
            Err(ReportError::UnexpectedSubmission)
        );
        b.observe_submission(0, Submission::Recorded).unwrap();
        assert_eq!(
            b.observe_submission(0, Submission::Recorded),
            Err(ReportError::UnexpectedSubmission)
        );
        b.observe_submission(1, Submission::Recorded).unwrap();
        assert_eq!(
            b.observe_terminal(valid(1, 0, 1, 1)),
            Err(ReportError::UnexpectedTerminal)
        );
        assert_eq!(
            b.observe_terminal(valid(0, 0, 1, 0)),
            Err(ReportError::InvalidSample)
        );
        assert_eq!(
            b.observe_terminal(valid(0, 2, 1, 1)),
            Err(ReportError::InvalidSample)
        );
        assert_eq!(
            b.observe_terminal(Poll::Pending { frame: 0 }),
            Err(ReportError::UnexpectedTerminal)
        );
        assert_eq!(
            b.observe_terminal(Poll::Discarded {
                frame: 0,
                reason: Discard::PassFailed
            }),
            Err(ReportError::UnexpectedTerminal)
        );
        b.observe_terminal(valid(0, 1, 1, 1)).unwrap();
        assert_eq!(
            b.observe_terminal(valid(0, 1, 1, 1)),
            Err(ReportError::UnexpectedTerminal)
        );
        assert!(matches!(b.finish(), Err(ReportError::Incomplete)));
    }
    #[test]
    fn complete_raw_report_preserves_zero_tick_invalid_and_unsampled_rows() {
        let mut b = builder();
        for i in 0..FIXTURE_FRAMES as u64 {
            if i % 3 == 2 {
                b.observe_submission(i, Submission::SkippedFull).unwrap();
            } else {
                b.observe_submission(i, Submission::Recorded).unwrap();
                if i == 1 {
                    b.observe_terminal(Poll::Discarded {
                        frame: i,
                        reason: Discard::ClockDisjoint,
                    })
                    .unwrap();
                } else {
                    b.observe_terminal(valid(i, u64::MAX - 3, u64::MAX - 3, 2_000_000))
                        .unwrap();
                }
            }
        }
        b.observe_pending_count(12).unwrap();
        let r = b.finish().unwrap();
        assert_eq!(
            r.counts(),
            Counts {
                valid: 7,
                discarded: 1,
                skipped_full: 4,
                pending_observations: 12
            }
        );
        let mut out = Vec::new();
        r.write_csv(&mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<_> = out.lines().collect();
        assert_eq!(lines.len(), FIXTURE_FRAMES + 1);
        assert_eq!(lines[0], CSV_HEADER);
        for (i, line) in lines[1..].iter().enumerate() {
            let fields: Vec<_> = line.split(',').collect();
            assert_eq!(fields.len(), 16);
            assert_eq!(fields[0], i.to_string());
            assert_eq!(
                &fields[8..],
                &[
                    "466978747572652c20226164617074657222",
                    "1",
                    "2",
                    "3",
                    "4",
                    "true",
                    "11_1",
                    "12"
                ]
            );
            if fields[3] == "valid" {
                assert_eq!(fields[7], "0");
            } else {
                assert_eq!(&fields[4..8], &["", "", "", ""]);
            }
        }
    }
    #[test]
    fn complete_all_invalid_receipt_preserves_each_reason_without_numeric_timing() {
        let mut b = builder();
        let reasons = [
            Discard::ClockDisjoint,
            Discard::ZeroFrequency,
            Discard::ReversedTicks,
        ];
        let mut recorded = 0;
        for frame in 0..FIXTURE_FRAMES as u64 {
            if frame % 3 == 2 {
                b.observe_submission(frame, Submission::SkippedFull)
                    .unwrap();
            } else {
                b.observe_submission(frame, Submission::Recorded).unwrap();
                b.observe_terminal(Poll::Discarded {
                    frame,
                    reason: reasons[recorded % reasons.len()],
                })
                .unwrap();
                recorded += 1;
            }
        }
        let report = b.finish().unwrap();
        assert_eq!(
            report.counts(),
            Counts {
                valid: 0,
                discarded: 8,
                skipped_full: 4,
                pending_observations: 0
            }
        );
        let mut csv = Vec::new();
        report.write_csv(&mut csv).unwrap();
        let csv = String::from_utf8(csv).unwrap();
        let mut actual = Vec::new();
        for line in csv.lines().skip(1) {
            let fields: Vec<_> = line.split(',').collect();
            assert_eq!(fields.len(), 16);
            assert_eq!(&fields[4..8], &["", "", "", ""]);
            actual.push(fields[3]);
        }
        assert_eq!(
            actual,
            [
                "ClockDisjoint",
                "ZeroFrequency",
                "skipped_full",
                "ReversedTicks",
                "ClockDisjoint",
                "skipped_full",
                "ZeroFrequency",
                "ReversedTicks",
                "skipped_full",
                "ClockDisjoint",
                "ZeroFrequency",
                "skipped_full"
            ]
        );
    }
}
