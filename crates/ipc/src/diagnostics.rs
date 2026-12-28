//! Bounded allowlist-only diagnostic JSON for the owned laboratory. This pure
//! serializer does not collect host information, read files, upload, install,
//! apply game effects, or establish that a reported measurement occurred.
use crate::protocol::{
    Availability, Command, ErrorCode, ProtocolError, Reply, Request, Response, RuntimeScope,
    validate_response,
};
use gge_presets::EffectId;
use serde::{Serialize, Serializer};
use std::{fmt, io};

mod import;
pub use import::{ImportedAdapter, ImportedCounts, ImportedLabReport, ImportedSample};
mod memory_import;
pub use memory_import::{
    ImportedMemoryAdapter, ImportedMemoryObservation, ImportedMemorySegment,
    ImportedMemoryUnavailable, ImportedSegmentMemory, ImportedVideoMemoryReport,
    MAX_VIDEO_MEMORY_REPORT_BYTES,
};

pub const DIAGNOSTIC_SCHEMA_VERSION: u32 = 1;
pub const MAX_RAW_SAMPLES: usize = 512;
pub const MAX_PASS_INDEX: u8 = 15;
pub const MAX_DIAGNOSTIC_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticError {
    Protocol(ProtocolError),
    RuntimeRefused(ErrorCode),
    WrongRead,
    IncoherentRuntime,
    ImplausibleFrame,
    BackendMismatch,
    InvalidAdapterClass,
    InvalidBuildEvidence,
    SampleLimit,
    InvalidPass,
    InvalidEffect,
    DuplicateOrUnorderedSample,
    InvalidInterval,
    InvalidNativeFailure,
    InvalidImport,
    SizeLimit,
    Allocation,
    Serialization,
}
impl fmt::Display for DiagnosticError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Protocol(error) => error.as_str(),
            Self::RuntimeRefused(error) => error.as_str(),
            Self::WrongRead => "wrong diagnostic read reply",
            Self::IncoherentRuntime => "incoherent owned runtime reads",
            Self::ImplausibleFrame => "implausible runtime frame and revision",
            Self::BackendMismatch => "diagnostic adapter backend mismatch",
            Self::InvalidAdapterClass => "invalid nonidentifying adapter class",
            Self::InvalidBuildEvidence => "invalid diagnostic build evidence",
            Self::SampleLimit => "diagnostic raw sample limit exceeded",
            Self::InvalidPass => "diagnostic effect pass index exceeds bound",
            Self::InvalidEffect => "unknown diagnostic effect",
            Self::DuplicateOrUnorderedSample => "duplicate or unordered raw sample",
            Self::InvalidInterval => "invalid raw query interval",
            Self::InvalidNativeFailure => "invalid native query failure HRESULT",
            Self::InvalidImport => "invalid or noncanonical standalone owned lab report",
            Self::SizeLimit => "diagnostic JSON size exceeded",
            Self::Allocation => "unable to reserve bounded diagnostic JSON memory",
            Self::Serialization => "unable to serialize diagnostic JSON",
        })
    }
}
impl std::error::Error for DiagnosticError {}
impl From<ProtocolError> for DiagnosticError {
    fn from(error: ProtocolError) -> Self {
        Self::Protocol(error)
    }
}

/// Decimal strings keep exact 64-bit counters/ticks and wider derived duration
/// arithmetic intact even for consumers with only IEEE-754 JSON number support.
#[derive(Clone, Copy)]
struct Decimal(u128);
impl From<u64> for Decimal {
    fn from(value: u64) -> Self {
        Self(u128::from(value))
    }
}
impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}
struct EffectCode(EffectId);
impl Serialize for EffectCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.as_str())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeUnavailable {
    Disconnected,
    NotRead,
    Timeout,
    Refused,
    Uncertain,
    Incoherent,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LabUnavailable {
    NotCollected,
    NotMeasured,
    Unsupported,
    Refused,
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum MissingValue {
    NoSubmittedFrame,
    NotReported,
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum FrameDto {
    Observed { frame_id: Decimal },
    Unavailable { reason: MissingValue },
}
fn frame(value: Option<u64>) -> FrameDto {
    match value {
        Some(value) => FrameDto::Observed {
            frame_id: value.into(),
        },
        None => FrameDto::Unavailable {
            reason: MissingValue::NoSubmittedFrame,
        },
    }
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum CpuDto {
    Reported { nanoseconds: Decimal },
    Unavailable { reason: MissingValue },
}
#[derive(Serialize)]
struct RuntimeEffectDto {
    effect: EffectCode,
    requested: bool,
    effective_intent: bool,
    availability: Availability,
    applied: bool,
}
#[derive(Serialize)]
struct RuntimeObservedDto {
    session_scope: &'static str,
    // Raw epoch and request IDs are checked above this DTO and never exported.
    runtime_revision: Decimal,
    status_frame: FrameDto,
    metrics_frame: FrameDto,
    submitted_frames: Decimal,
    cpu_submit: CpuDto,
    master_requested: bool,
    effects: Vec<RuntimeEffectDto>,
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum RuntimeDto {
    Unavailable { reason: RuntimeUnavailable },
    ReportedOwnedHarness { observation: RuntimeObservedDto },
}
/// A report-local projection, deliberately not the wire response, config, or
/// persistent session identifier. Only validated typed replies can populate it.
pub struct RuntimeReport(RuntimeDto);

/// Exact request and correlated response from the owned runtime reader. A pure
/// exporter checks them, not native peer identity; that remains transport-owned.
#[derive(Clone, Copy)]
pub struct Exchange<'a> {
    pub request: &'a Request,
    pub response: &'a Response,
}
fn validate_exchange(exchange: Exchange<'_>) -> Result<(), DiagnosticError> {
    validate_response(exchange.request, exchange.response)?;
    if let Reply::Error { code } = exchange.response.reply() {
        return Err(DiagnosticError::RuntimeRefused(*code));
    }
    Ok(())
}

impl RuntimeReport {
    pub fn unavailable(reason: RuntimeUnavailable) -> Self {
        Self(RuntimeDto::Unavailable { reason })
    }
    /// Require three distinct, exact, successful status/capability/metrics reads
    /// for the *same* owned runtime epoch and revision. The adapter issues them
    /// in that order; any changed revision needs a fresh coherent read set.
    /// Do not serialize the input request/reply objects or their opaque tokens.
    pub fn from_owned_reads(
        status: Exchange<'_>,
        capabilities: Exchange<'_>,
        metrics: Exchange<'_>,
    ) -> Result<Self, DiagnosticError> {
        for exchange in [status, capabilities, metrics] {
            validate_exchange(exchange)?;
        }
        if !matches!(status.request.command(), Command::GetStatus)
            || !matches!(capabilities.request.command(), Command::GetCapabilities)
            || !matches!(metrics.request.command(), Command::GetMetrics)
        {
            return Err(DiagnosticError::WrongRead);
        }
        let ids = [
            status.request.request_id(),
            capabilities.request.request_id(),
            metrics.request.request_id(),
        ];
        if ids[0] == ids[1] || ids[0] == ids[2] || ids[1] == ids[2] {
            return Err(DiagnosticError::IncoherentRuntime);
        }
        let revision = status.response.runtime_revision();
        let session = status.response.session();
        if [capabilities, metrics].iter().any(|exchange| {
            exchange.response.session() != session
                || exchange.request.session() != Some(session)
                || exchange.response.runtime_revision() != revision
        }) {
            return Err(DiagnosticError::IncoherentRuntime);
        }
        let Reply::Status {
            scope: RuntimeScope::OwnedHarness,
            frame_id: status_frame,
            master_requested,
            applied: false,
        } = status.response.reply()
        else {
            return Err(DiagnosticError::WrongRead);
        };
        let Reply::Capabilities { effects } = capabilities.response.reply() else {
            return Err(DiagnosticError::WrongRead);
        };
        let Reply::Metrics {
            frame_id: metrics_frame,
            submitted_frames,
            cpu_submit_ns,
        } = metrics.response.reply()
        else {
            return Err(DiagnosticError::WrongRead);
        };
        // Current owned harness admits at most one runtime revision per real
        // submitted frame. Frame IDs may have gaps; do not turn submitted count
        // or CPU submit duration into actual Present count or FPS.
        if revision > status_frame.unwrap_or(0)
            || revision > *submitted_frames
            || *metrics_frame < *status_frame
        {
            return Err(DiagnosticError::ImplausibleFrame);
        }
        let mut rows = Vec::new();
        rows.try_reserve_exact(EffectId::ALL.len())
            .map_err(|_| DiagnosticError::Allocation)?;
        if effects.len() != EffectId::ALL.len() {
            return Err(DiagnosticError::IncoherentRuntime);
        }
        for (row, effect) in effects.iter().zip(EffectId::ALL) {
            if row.effect != effect
                || row.applied
                || row.availability != Availability::Unavailable
                || row.effective != (row.requested && *master_requested)
            {
                return Err(DiagnosticError::IncoherentRuntime);
            }
            rows.push(RuntimeEffectDto {
                effect: EffectCode(effect),
                requested: row.requested,
                effective_intent: row.effective,
                availability: row.availability,
                applied: false,
            });
        }
        let cpu_submit = match cpu_submit_ns {
            Some(value) => CpuDto::Reported {
                nanoseconds: (*value).into(),
            },
            None => CpuDto::Unavailable {
                reason: if *submitted_frames == 0 {
                    MissingValue::NoSubmittedFrame
                } else {
                    MissingValue::NotReported
                },
            },
        };
        Ok(Self(RuntimeDto::ReportedOwnedHarness {
            observation: RuntimeObservedDto {
                session_scope: "current_report_local_owned_session",
                runtime_revision: revision.into(),
                status_frame: frame(*status_frame),
                metrics_frame: frame(*metrics_frame),
                submitted_frames: (*submitted_frames).into(),
                cpu_submit,
                master_requested: *master_requested,
                effects: rows,
            },
        }))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Hardware,
    Warp,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum FeatureLevel {
    #[serde(rename = "11_0")]
    L11_0,
    #[serde(rename = "11_1")]
    L11_1,
}
/// The only adapter classification allowed by the default export. No adapter
/// name/driver text, subsystem ID, LUID, serial, machine identifier or free text.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AdapterClass {
    NotReported,
    Pci { vendor_id: u16, device_id: u16 },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct AdapterInfo {
    backend: Backend,
    software_adapter: bool,
    feature_level: FeatureLevel,
    class: AdapterClass,
}
impl AdapterInfo {
    pub fn new(
        backend: Backend,
        software_adapter: bool,
        feature_level: FeatureLevel,
        class: AdapterClass,
    ) -> Result<Self, DiagnosticError> {
        if software_adapter != (backend == Backend::Warp) {
            return Err(DiagnosticError::BackendMismatch);
        }
        if matches!(
            class,
            AdapterClass::Pci { vendor_id: 0, .. } | AdapterClass::Pci { device_id: 0, .. }
        ) {
            return Err(DiagnosticError::InvalidAdapterClass);
        }
        Ok(Self {
            backend,
            software_adapter,
            feature_level,
            class,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscardReason {
    ClockDisjoint,
    ZeroFrequency,
    ReversedTicks,
    PassFailed,
    PassUnwound,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    RingFull,
    DuplicateOrOlder,
    NoDispatch,
    EffectDisabled,
    InputUnavailable,
    Unsupported,
}
/// Closed native query unavailability categories. A failure HRESULT is a typed
/// numeric code only on the variants whose actual native source supplies it.
/// No free text, untrusted path, general exception or successful HRESULT.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum QueryUnavailable {
    InitSlotCountOutOfRange,
    InitNotImmediateContext,
    InitMissingQuery,
    InitNativeFailure { hresult: i32 },
    NativeQueriesUnavailable { hresult: i32 },
    AbandonedNativeQueryFailure { hresult: i32 },
    SubmissionUnavailable,
    UnresolvedTeardownTimeout,
}
impl QueryUnavailable {
    fn validate(self) -> Result<(), DiagnosticError> {
        match self {
            Self::InitNativeFailure { hresult }
            | Self::NativeQueriesUnavailable { hresult }
            | Self::AbandonedNativeQueryFailure { hresult }
                if hresult >= 0 =>
            {
                Err(DiagnosticError::InvalidNativeFailure)
            }
            _ => Ok(()),
        }
    }
}
/// Raw query outcome, with no arbitrary text or caller-supplied duration. A
/// discarded, skipped or pending interval has no numeric timing values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RawGpuOutcome {
    Interval {
        start_tick: u64,
        end_tick: u64,
        frequency_hz: u64,
    },
    Discarded {
        reason: DiscardReason,
    },
    Skipped {
        reason: SkipReason,
    },
    Unavailable {
        reason: QueryUnavailable,
    },
    Pending,
}
/// One bounded effect-pass receipt in the *separate* reported owned laboratory
/// interval set. `frame_index` may start at zero; it is not a game Present ID.
/// Pass ordinals are a fixed local adapter contract, never arbitrary pass labels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RawGpuSample {
    pub effect: EffectId,
    pub frame_index: u64,
    pub pass_index: u8,
    pub outcome: RawGpuOutcome,
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum RawOutcomeDto {
    Interval {
        start_tick: Decimal,
        end_tick: Decimal,
        frequency_hz: Decimal,
        elapsed_ns: Decimal,
    },
    Discarded {
        reason: DiscardReason,
    },
    Skipped {
        reason: SkipReason,
    },
    Unavailable {
        #[serde(flatten)]
        reason: QueryUnavailable,
    },
    Pending,
}
#[derive(Serialize)]
struct RawSampleDto {
    effect: EffectCode,
    frame_index: Decimal,
    pass_index: u8,
    outcome: RawOutcomeDto,
}
#[derive(Clone, Copy, Default, Serialize)]
struct Counts {
    valid: u16,
    discarded: u16,
    skipped: u16,
    unavailable: u16,
    pending: u16,
}
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum TimingState {
    NotMeasured,
    NoValidInterval,
    RawIntervalsAvailable,
}
#[derive(Serialize)]
struct EffectTimingDto {
    effect: EffectCode,
    state: TimingState,
    counts: Counts,
}
#[derive(Serialize)]
struct LabObservedDto {
    source: &'static str,
    linked_to_runtime_session: bool,
    is_performance_benchmark: bool,
    adapter: AdapterInfo,
    summary: Vec<EffectTimingDto>,
    raw_samples: Vec<RawSampleDto>,
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum LabDto {
    Unavailable { reason: LabUnavailable },
    ReportedOwnedLab { observation: LabObservedDto },
}
/// A report from the future explicit owned query adapter. The pure codec does
/// not certify the caller's samples as actual GPU execution: their provenance
/// remains reported (and distinct from the current IPC runtime session).
pub struct LabReport(LabDto);
impl LabReport {
    pub fn unavailable(reason: LabUnavailable) -> Self {
        Self(LabDto::Unavailable { reason })
    }
    pub fn reported(
        adapter: AdapterInfo,
        samples: &[RawGpuSample],
    ) -> Result<Self, DiagnosticError> {
        if samples.len() > MAX_RAW_SAMPLES {
            return Err(DiagnosticError::SampleLimit);
        }
        let mut raw = Vec::new();
        raw.try_reserve_exact(samples.len())
            .map_err(|_| DiagnosticError::Allocation)?;
        let mut summary = Vec::new();
        summary
            .try_reserve_exact(EffectId::ALL.len())
            .map_err(|_| DiagnosticError::Allocation)?;
        let mut counts = [Counts::default(); EffectId::ALL.len()];
        let mut previous = None;
        for sample in samples {
            if sample.pass_index > MAX_PASS_INDEX {
                return Err(DiagnosticError::InvalidPass);
            }
            let effect = EffectId::ALL
                .iter()
                .position(|id| *id == sample.effect)
                .ok_or(DiagnosticError::InvalidEffect)?;
            let order = (effect, sample.frame_index, sample.pass_index);
            if previous.is_some_and(|last| last >= order) {
                return Err(DiagnosticError::DuplicateOrUnorderedSample);
            }
            previous = Some(order);
            // All counts bounded by MAX_RAW_SAMPLES (<u16::MAX).
            let count = &mut counts[effect];
            let outcome = match sample.outcome {
                RawGpuOutcome::Interval {
                    start_tick,
                    end_tick,
                    frequency_hz,
                } => {
                    let ticks = end_tick
                        .checked_sub(start_tick)
                        .ok_or(DiagnosticError::InvalidInterval)?;
                    // Same exact flooring contract as the native profiler. Even
                    // extreme u64 ticks preserve exact arithmetic; no float/NaN.
                    let elapsed = u128::from(ticks)
                        .checked_mul(1_000_000_000)
                        .and_then(|ns| ns.checked_div(u128::from(frequency_hz)))
                        .ok_or(DiagnosticError::InvalidInterval)?;
                    count.valid += 1;
                    RawOutcomeDto::Interval {
                        start_tick: start_tick.into(),
                        end_tick: end_tick.into(),
                        frequency_hz: frequency_hz.into(),
                        elapsed_ns: Decimal(elapsed),
                    }
                }
                RawGpuOutcome::Discarded { reason } => {
                    count.discarded += 1;
                    RawOutcomeDto::Discarded { reason }
                }
                RawGpuOutcome::Skipped { reason } => {
                    count.skipped += 1;
                    RawOutcomeDto::Skipped { reason }
                }
                RawGpuOutcome::Unavailable { reason } => {
                    reason.validate()?;
                    count.unavailable += 1;
                    RawOutcomeDto::Unavailable { reason }
                }
                RawGpuOutcome::Pending => {
                    count.pending += 1;
                    RawOutcomeDto::Pending
                }
            };
            raw.push(RawSampleDto {
                effect: EffectCode(sample.effect),
                frame_index: sample.frame_index.into(),
                pass_index: sample.pass_index,
                outcome,
            });
        }
        for (effect, counts) in EffectId::ALL.into_iter().zip(counts) {
            let state = if counts.valid != 0 {
                TimingState::RawIntervalsAvailable
            } else if counts.discarded != 0
                || counts.skipped != 0
                || counts.unavailable != 0
                || counts.pending != 0
            {
                TimingState::NoValidInterval
            } else {
                TimingState::NotMeasured
            };
            summary.push(EffectTimingDto {
                effect: EffectCode(effect),
                state,
                counts,
            });
        }
        Ok(Self(LabDto::ReportedOwnedLab {
            observation: LabObservedDto {
                source: "reported_owned_lab_query_receipts",
                linked_to_runtime_session: false,
                is_performance_benchmark: false,
                adapter,
                summary,
                raw_samples: raw,
            },
        }))
    }
}

struct HexDigest<const N: usize>([u8; N]);
impl<const N: usize> Serialize for HexDigest<N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use fmt::Write;
        let mut hex = String::new();
        for byte in self.0 {
            write!(&mut hex, "{byte:02x}").map_err(serde::ser::Error::custom)?;
        }
        serializer.serialize_str(&hex)
    }
}
/// Optional supplied artifact identities, not signatures or runtime authority.
/// No path, URL, arbitrary build label or caller-provided string is accepted.
#[derive(Serialize)]
pub struct BuildEvidence {
    code_git_sha: HexDigest<20>,
    artifact_sha256: HexDigest<32>,
}
impl BuildEvidence {
    pub fn new(code_git_sha: [u8; 20], artifact_sha256: [u8; 32]) -> Result<Self, DiagnosticError> {
        if code_git_sha == [0; 20] || artifact_sha256 == [0; 32] {
            return Err(DiagnosticError::InvalidBuildEvidence);
        }
        Ok(Self {
            code_git_sha: HexDigest(code_git_sha),
            artifact_sha256: HexDigest(artifact_sha256),
        })
    }
}
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum BuildDto<'a> {
    Reported { evidence: &'a BuildEvidence },
    Unavailable { reason: &'static str },
}
#[derive(Serialize)]
struct GameDto {
    status: &'static str,
    reason: &'static str,
    fps: &'static str,
    effects_applied: &'static str,
}
#[derive(Serialize)]
struct Envelope<'a> {
    schema_version: u32,
    privacy: &'static str,
    build: BuildDto<'a>,
    runtime: &'a RuntimeDto,
    lab: &'a LabDto,
    game: GameDto,
}

/// Deterministic compact bounded JSON bytes (no filesystem, network or writer
/// argument). All values are static allowlist fields or checked typed numbers.
/// Caller action/file selection and actual native recorder integration are future
/// product work; this function never performs export to disk or transmits data.
pub fn export_json(
    runtime: &RuntimeReport,
    lab: &LabReport,
    build: Option<&BuildEvidence>,
) -> Result<Vec<u8>, DiagnosticError> {
    struct BoundedOutput {
        bytes: Vec<u8>,
        exceeded: bool,
    }
    impl io::Write for BoundedOutput {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > MAX_DIAGNOSTIC_BYTES.saturating_sub(self.bytes.len()) {
                self.exceeded = true;
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            self.bytes.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = BoundedOutput {
        bytes: Vec::new(),
        exceeded: false,
    };
    output
        .bytes
        .try_reserve_exact(MAX_DIAGNOSTIC_BYTES)
        .map_err(|_| DiagnosticError::Allocation)?;
    let envelope = Envelope {
        schema_version: DIAGNOSTIC_SCHEMA_VERSION,
        privacy: "allowlist_no_unique_session_or_paths",
        build: match build {
            Some(evidence) => BuildDto::Reported { evidence },
            None => BuildDto::Unavailable {
                reason: "not_provided",
            },
        },
        runtime: &runtime.0,
        lab: &lab.0,
        game: GameDto {
            status: "unavailable",
            reason: "owned_laboratory_only",
            fps: "unavailable",
            effects_applied: "unavailable",
        },
    };
    if serde_json::to_writer(&mut output, &envelope).is_err() {
        return Err(if output.exceeded {
            DiagnosticError::SizeLimit
        } else {
            DiagnosticError::Serialization
        });
    }
    Ok(output.bytes)
}

#[cfg(test)]
mod tests;
