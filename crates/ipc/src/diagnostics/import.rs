//! Explicit import of the exact standalone owned_diagnostics stdout envelope.
//! Canonical re-encoding is the validation boundary, not a signature or proof
//! that the externally supplied raw GPU queries actually occurred.
use super::*;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportedCounts {
    pub valid: u16,
    pub discarded: u16,
    pub skipped: u16,
    pub unavailable: u16,
    pub pending: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportedAdapter {
    pub backend: Backend,
    pub feature_level: FeatureLevel,
    pub class: AdapterClass,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImportedSample {
    pub raw: RawGpuSample,
    pub elapsed_ns: Option<u128>,
}
/// A checked representation of reported, unauthenticated lab observations.
/// No live session, game, benchmark, artifact or device authority is imported.
#[derive(Debug)]
pub struct ImportedLabReport {
    canonical: Vec<u8>,
    adapter: Option<ImportedAdapter>,
    unavailable: Option<LabUnavailable>,
    counts: [ImportedCounts; EffectId::ALL.len()],
    samples: Vec<ImportedSample>,
}
impl ImportedLabReport {
    /// A compact canonical envelope, with at most a single optional stdout LF
    /// or CRLF. Exact re-encoding rejects duplicate keys, unknown fields,
    /// forged summaries/durations, noncanonical numbers/strings and all other
    /// envelope kinds, including the separate common-bracket aggregate format.
    pub fn parse_stdout(bytes: &[u8]) -> Result<Self, DiagnosticError> {
        let bytes = bytes
            .strip_suffix(b"\r\n")
            .or_else(|| bytes.strip_suffix(b"\n"))
            .unwrap_or(bytes);
        if bytes.is_empty() || bytes.len() > MAX_DIAGNOSTIC_BYTES {
            return Err(DiagnosticError::SizeLimit);
        }
        let root: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let lab = &root["lab"];
        let mut result = Self {
            canonical: Vec::new(),
            adapter: None,
            unavailable: None,
            counts: [ImportedCounts::default(); EffectId::ALL.len()],
            samples: Vec::new(),
        };
        let report = match lab["status"].as_str() {
            Some("unavailable") => {
                let missing = match lab["reason"].as_str() {
                    Some("not_collected") => LabUnavailable::NotCollected,
                    Some("not_measured") => LabUnavailable::NotMeasured,
                    Some("unsupported") => LabUnavailable::Unsupported,
                    Some("refused") => LabUnavailable::Refused,
                    _ => return Err(invalid()),
                };
                result.unavailable = Some(missing);
                LabReport::unavailable(missing)
            }
            Some("reported_owned_lab") => {
                let observed = &lab["observation"];
                let a = &observed["adapter"];
                let backend = match a["backend"].as_str() {
                    Some("warp") => Backend::Warp,
                    Some("hardware") => Backend::Hardware,
                    _ => return Err(invalid()),
                };
                let feature_level = match a["feature_level"].as_str() {
                    Some("11_0") => FeatureLevel::L11_0,
                    Some("11_1") => FeatureLevel::L11_1,
                    _ => return Err(invalid()),
                };
                let class = match a["class"]["status"].as_str() {
                    Some("not_reported") => AdapterClass::NotReported,
                    Some("pci") => AdapterClass::Pci {
                        vendor_id: number(&a["class"]["vendor_id"])?,
                        device_id: number(&a["class"]["device_id"])?,
                    },
                    _ => return Err(invalid()),
                };
                let validated = AdapterInfo::new(
                    backend,
                    a["software_adapter"].as_bool().ok_or_else(invalid)?,
                    feature_level,
                    class,
                )?;
                result.adapter = Some(ImportedAdapter {
                    backend,
                    feature_level,
                    class,
                });
                let raw = observed["raw_samples"].as_array().ok_or_else(invalid)?;
                if raw.len() > MAX_RAW_SAMPLES {
                    return Err(DiagnosticError::SampleLimit);
                }
                let mut samples = Vec::new();
                samples
                    .try_reserve_exact(raw.len())
                    .map_err(|_| DiagnosticError::Allocation)?;
                for row in raw {
                    let effect = EffectId::ALL
                        .into_iter()
                        .find(|e| row["effect"].as_str() == Some(e.as_str()))
                        .ok_or(DiagnosticError::InvalidEffect)?;
                    samples.push(RawGpuSample {
                        effect,
                        frame_index: decimal(&row["frame_index"])?,
                        pass_index: number(&row["pass_index"])?,
                        outcome: outcome(&row["outcome"])?,
                    });
                }
                // The original serializer validates ordering, uniqueness, pass
                // limits, discarded/native failure classes and exact u128 ticks.
                let report = LabReport::reported(validated, &samples)?;
                let LabDto::ReportedOwnedLab { observation } = &report.0 else {
                    unreachable!()
                };
                for (into, from) in result.counts.iter_mut().zip(&observation.summary) {
                    let c = from.counts;
                    *into = ImportedCounts {
                        valid: c.valid,
                        discarded: c.discarded,
                        skipped: c.skipped,
                        unavailable: c.unavailable,
                        pending: c.pending,
                    };
                }
                result
                    .samples
                    .try_reserve_exact(samples.len())
                    .map_err(|_| DiagnosticError::Allocation)?;
                for (raw, computed) in samples.into_iter().zip(&observation.raw_samples) {
                    let elapsed_ns = match &computed.outcome {
                        RawOutcomeDto::Interval { elapsed_ns, .. } => Some(elapsed_ns.0),
                        _ => None,
                    };
                    result.samples.push(ImportedSample { raw, elapsed_ns });
                }
                report
            }
            _ => return Err(invalid()),
        };
        let canonical = export_json(
            &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
            &report,
            None,
        )?;
        // Never preserve input fields, even if an untrusted JSON parser accepts
        // duplicate names. Every byte must match the reconstructed projection.
        if canonical != bytes {
            return Err(invalid());
        }
        result.canonical = canonical;
        Ok(result)
    }
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical
    }
    pub fn adapter(&self) -> Option<ImportedAdapter> {
        self.adapter
    }
    pub fn unavailable(&self) -> Option<LabUnavailable> {
        self.unavailable
    }
    pub fn counts(&self) -> &[ImportedCounts; EffectId::ALL.len()] {
        &self.counts
    }
    pub fn samples(&self) -> &[ImportedSample] {
        &self.samples
    }
}
fn invalid() -> DiagnosticError {
    DiagnosticError::InvalidImport
}
fn decimal(value: &Value) -> Result<u64, DiagnosticError> {
    let s = value.as_str().ok_or_else(invalid)?;
    let number: u64 = s.parse().map_err(|_| invalid())?;
    if number.to_string() != s {
        return Err(invalid());
    }
    Ok(number)
}
fn number<T: TryFrom<u64>>(value: &Value) -> Result<T, DiagnosticError> {
    T::try_from(value.as_u64().ok_or_else(invalid)?).map_err(|_| invalid())
}
fn hresult(value: &Value) -> Result<i32, DiagnosticError> {
    i32::try_from(value.as_i64().ok_or_else(invalid)?).map_err(|_| invalid())
}
fn outcome(v: &Value) -> Result<RawGpuOutcome, DiagnosticError> {
    let reason = v["reason"].as_str();
    Ok(match v["status"].as_str() {
        Some("interval") => RawGpuOutcome::Interval {
            start_tick: decimal(&v["start_tick"])?,
            end_tick: decimal(&v["end_tick"])?,
            frequency_hz: decimal(&v["frequency_hz"])?,
        },
        Some("discarded") => RawGpuOutcome::Discarded {
            reason: match reason {
                Some("clock_disjoint") => DiscardReason::ClockDisjoint,
                Some("zero_frequency") => DiscardReason::ZeroFrequency,
                Some("reversed_ticks") => DiscardReason::ReversedTicks,
                Some("pass_failed") => DiscardReason::PassFailed,
                Some("pass_unwound") => DiscardReason::PassUnwound,
                _ => return Err(invalid()),
            },
        },
        Some("skipped") => RawGpuOutcome::Skipped {
            reason: match reason {
                Some("ring_full") => SkipReason::RingFull,
                Some("duplicate_or_older") => SkipReason::DuplicateOrOlder,
                Some("no_dispatch") => SkipReason::NoDispatch,
                Some("effect_disabled") => SkipReason::EffectDisabled,
                Some("input_unavailable") => SkipReason::InputUnavailable,
                Some("unsupported") => SkipReason::Unsupported,
                _ => return Err(invalid()),
            },
        },
        Some("unavailable") => RawGpuOutcome::Unavailable {
            reason: match reason {
                Some("init_slot_count_out_of_range") => QueryUnavailable::InitSlotCountOutOfRange,
                Some("init_not_immediate_context") => QueryUnavailable::InitNotImmediateContext,
                Some("init_missing_query") => QueryUnavailable::InitMissingQuery,
                Some("init_native_failure") => QueryUnavailable::InitNativeFailure {
                    hresult: hresult(&v["hresult"])?,
                },
                Some("native_queries_unavailable") => QueryUnavailable::NativeQueriesUnavailable {
                    hresult: hresult(&v["hresult"])?,
                },
                Some("abandoned_native_query_failure") => {
                    QueryUnavailable::AbandonedNativeQueryFailure {
                        hresult: hresult(&v["hresult"])?,
                    }
                }
                Some("submission_unavailable") => QueryUnavailable::SubmissionUnavailable,
                Some("unresolved_teardown_timeout") => QueryUnavailable::UnresolvedTeardownTimeout,
                _ => return Err(invalid()),
            },
        },
        Some("pending") => RawGpuOutcome::Pending,
        _ => return Err(invalid()),
    })
}

#[cfg(test)]
mod tests;
