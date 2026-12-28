//! Read-only import of the exact standalone owned G01 process memory receipt.
//! Structural validation is not source authentication, live telemetry, total
//! VRAM, physical residency, game evidence, or permission to reserve memory.
use super::{Backend, DiagnosticError};
use serde_json::Value;
use std::num::NonZeroU64;

pub const MAX_VIDEO_MEMORY_REPORT_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportedMemoryAdapter {
    Hardware,
    Software,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportedMemoryUnavailable {
    DeviceRemoved(i32),
    AdapterIdentityFailed(i32),
    BackendMismatch,
    SoftwareAdapter,
    Adapter3Unavailable(i32),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImportedSegmentMemory {
    pub budget_bytes: NonZeroU64,
    pub current_usage_bytes: u64,
    pub available_for_reservation_bytes: u64,
    pub current_reservation_bytes: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportedMemorySegment {
    Reported(ImportedSegmentMemory),
    NativeQueryFailed(i32),
    ZeroBudget,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportedMemoryObservation {
    Hardware {
        local: ImportedMemorySegment,
        non_local: ImportedMemorySegment,
    },
    Unavailable {
        observed_adapter: Option<ImportedMemoryAdapter>,
        reason: ImportedMemoryUnavailable,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImportedVideoMemoryReport {
    requested: Backend,
    observation: ImportedMemoryObservation,
}
impl ImportedVideoMemoryReport {
    pub fn requested_driver(self) -> Backend {
        self.requested
    }
    pub fn observation(self) -> ImportedMemoryObservation {
        self.observation
    }
    /// Exact compact producer JSON, with at most one optional stdout LF/CRLF.
    /// No arbitrary paths, IDs, free text, unknown keys or invented totals.
    pub fn parse_stdout(bytes: &[u8]) -> Result<Self, DiagnosticError> {
        let bytes = bytes
            .strip_suffix(b"\r\n")
            .or_else(|| bytes.strip_suffix(b"\n"))
            .unwrap_or(bytes);
        if bytes.is_empty() || bytes.len() > MAX_VIDEO_MEMORY_REPORT_BYTES {
            return Err(DiagnosticError::SizeLimit);
        }
        let root: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        if !exact_keys(
            &root,
            &[
                "schema",
                "scope",
                "producer",
                "sample_boundary",
                "requested_driver",
                "observation",
            ],
        ) || root["schema"].as_str() != Some("owned_video_memory_v1")
            || root["scope"].as_str() != Some("owned_d3d11_process_node0")
            || root["producer"].as_str() != Some("owned_g01_diagnostic")
            || root["sample_boundary"].as_str()
                != Some("after_owned_submissions_and_bounded_profile_collection")
        {
            return Err(invalid());
        }
        let requested = match root["requested_driver"].as_str() {
            Some("warp") => Backend::Warp,
            Some("hardware") => Backend::Hardware,
            _ => return Err(invalid()),
        };
        let observed = &root["observation"];
        let observation = match observed["status"].as_str() {
            Some("hardware_segments")
                if requested == Backend::Hardware
                    && exact_keys(
                        observed,
                        &["status", "observed_adapter", "local", "non_local"],
                    )
                    && observed["observed_adapter"].as_str() == Some("hardware") =>
            {
                ImportedMemoryObservation::Hardware {
                    local: segment(&observed["local"])?,
                    non_local: segment(&observed["non_local"])?,
                }
            }
            Some("unavailable")
                if exact_keys(observed, &["status", "observed_adapter", "reason"]) =>
            {
                let observed_adapter = match &observed["observed_adapter"] {
                    Value::Null => None,
                    value => Some(match value.as_str() {
                        Some("hardware") => ImportedMemoryAdapter::Hardware,
                        Some("software") => ImportedMemoryAdapter::Software,
                        _ => return Err(invalid()),
                    }),
                };
                let expected = match requested {
                    Backend::Warp => ImportedMemoryAdapter::Software,
                    Backend::Hardware => ImportedMemoryAdapter::Hardware,
                };
                let reason = &observed["reason"];
                let reason = match reason["kind"].as_str() {
                    Some("device_removed") if exact_keys(reason, &["kind", "native_hresult"]) => {
                        ImportedMemoryUnavailable::DeviceRemoved(native_hresult(
                            &reason["native_hresult"],
                        )?)
                    }
                    Some("adapter_identity_failed")
                        if observed_adapter.is_none()
                            && exact_keys(reason, &["kind", "native_hresult"]) =>
                    {
                        ImportedMemoryUnavailable::AdapterIdentityFailed(native_hresult(
                            &reason["native_hresult"],
                        )?)
                    }
                    Some("backend_mismatch")
                        if observed_adapter.is_some_and(|adapter| adapter != expected)
                            && exact_keys(reason, &["kind"]) =>
                    {
                        ImportedMemoryUnavailable::BackendMismatch
                    }
                    Some("software_adapter")
                        if requested == Backend::Warp
                            && observed_adapter == Some(ImportedMemoryAdapter::Software)
                            && exact_keys(reason, &["kind"]) =>
                    {
                        ImportedMemoryUnavailable::SoftwareAdapter
                    }
                    Some("adapter3_unavailable")
                        if requested == Backend::Hardware
                            && observed_adapter == Some(ImportedMemoryAdapter::Hardware)
                            && exact_keys(reason, &["kind", "native_hresult"]) =>
                    {
                        ImportedMemoryUnavailable::Adapter3Unavailable(native_hresult(
                            &reason["native_hresult"],
                        )?)
                    }
                    _ => return Err(invalid()),
                };
                ImportedMemoryObservation::Unavailable {
                    observed_adapter,
                    reason,
                }
            }
            _ => return Err(invalid()),
        };
        // Separate producer and Manager binaries may resolve serde_json
        // with or without preserve_order. Admit only the exact two producer
        // encodings (insertion order or recursively sorted object keys), not
        // arbitrary input ordering or whitespace. Typed re-emission also
        // rejects duplicate keys lost by the Value parser.
        let report = Self {
            requested,
            observation,
        };
        if report.canonical_json(Order::Producer).as_bytes() != bytes
            && report.canonical_json(Order::Sorted).as_bytes() != bytes
        {
            return Err(invalid());
        }
        Ok(report)
    }
    fn canonical_json(self, order: Order) -> String {
        let observation = match self.observation {
            ImportedMemoryObservation::Hardware { local, non_local } => object(
                order,
                [
                    ("status", literal("hardware_segments")),
                    ("observed_adapter", literal("hardware")),
                    ("local", segment_json(local, order)),
                    ("non_local", segment_json(non_local, order)),
                ],
            ),
            ImportedMemoryObservation::Unavailable {
                observed_adapter,
                reason,
            } => {
                let adapter = match observed_adapter {
                    Some(ImportedMemoryAdapter::Hardware) => literal("hardware"),
                    Some(ImportedMemoryAdapter::Software) => literal("software"),
                    None => "null".to_owned(),
                };
                let (kind, native) = match reason {
                    ImportedMemoryUnavailable::DeviceRemoved(hr) => ("device_removed", Some(hr)),
                    ImportedMemoryUnavailable::AdapterIdentityFailed(hr) => {
                        ("adapter_identity_failed", Some(hr))
                    }
                    ImportedMemoryUnavailable::BackendMismatch => ("backend_mismatch", None),
                    ImportedMemoryUnavailable::SoftwareAdapter => ("software_adapter", None),
                    ImportedMemoryUnavailable::Adapter3Unavailable(hr) => {
                        ("adapter3_unavailable", Some(hr))
                    }
                };
                let reason = match native {
                    Some(hr) => object(
                        order,
                        [("kind", literal(kind)), ("native_hresult", hr.to_string())],
                    ),
                    None => object(order, [("kind", literal(kind))]),
                };
                object(
                    order,
                    [
                        ("status", literal("unavailable")),
                        ("observed_adapter", adapter),
                        ("reason", reason),
                    ],
                )
            }
        };
        let requested = match self.requested {
            Backend::Hardware => "hardware",
            Backend::Warp => "warp",
        };
        object(
            order,
            [
                ("schema", literal("owned_video_memory_v1")),
                ("scope", literal("owned_d3d11_process_node0")),
                ("producer", literal("owned_g01_diagnostic")),
                (
                    "sample_boundary",
                    literal("after_owned_submissions_and_bounded_profile_collection"),
                ),
                ("requested_driver", literal(requested)),
                ("observation", observation),
            ],
        )
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Order {
    Producer,
    Sorted,
}
/// These helpers emit only fixed ASCII keys/labels and validated integer
/// tokens. Never pass arbitrary source strings or serialize untrusted Value.
fn literal(value: &'static str) -> String {
    format!("\"{value}\"")
}
fn decimal_json(value: u64) -> String {
    format!("\"{value}\"")
}
fn object<const N: usize>(order: Order, mut fields: [(&'static str, String); N]) -> String {
    if order == Order::Sorted {
        fields.sort_unstable_by_key(|(key, _)| *key);
    }
    let body = fields
        .into_iter()
        .map(|(key, value)| format!("\"{key}\":{value}"))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{body}}}")
}
fn segment_json(segment: ImportedMemorySegment, order: Order) -> String {
    match segment {
        ImportedMemorySegment::Reported(info) => object(
            order,
            [
                ("status", literal("reported")),
                ("budget_bytes", decimal_json(info.budget_bytes.get())),
                (
                    "current_usage_bytes",
                    decimal_json(info.current_usage_bytes),
                ),
                (
                    "available_for_reservation_bytes",
                    decimal_json(info.available_for_reservation_bytes),
                ),
                (
                    "current_reservation_bytes",
                    decimal_json(info.current_reservation_bytes),
                ),
            ],
        ),
        ImportedMemorySegment::NativeQueryFailed(hr) => object(
            order,
            [
                ("status", literal("unavailable")),
                ("reason", literal("native_query_failed")),
                ("native_hresult", hr.to_string()),
            ],
        ),
        ImportedMemorySegment::ZeroBudget => object(
            order,
            [
                ("status", literal("unavailable")),
                ("reason", literal("zero_budget")),
            ],
        ),
    }
}
fn invalid() -> DiagnosticError {
    DiagnosticError::InvalidImport
}
fn exact_keys(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
    })
}
fn decimal(value: &Value) -> Result<u64, DiagnosticError> {
    let text = value.as_str().ok_or_else(invalid)?;
    if text.is_empty()
        || text.len() > 20
        || !text.bytes().all(|b| b.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return Err(invalid());
    }
    text.parse().map_err(|_| invalid())
}
fn native_hresult(value: &Value) -> Result<i32, DiagnosticError> {
    value
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .filter(|v| *v < 0)
        .ok_or_else(invalid)
}
fn segment(value: &Value) -> Result<ImportedMemorySegment, DiagnosticError> {
    match value["status"].as_str() {
        Some("reported")
            if exact_keys(
                value,
                &[
                    "status",
                    "budget_bytes",
                    "current_usage_bytes",
                    "available_for_reservation_bytes",
                    "current_reservation_bytes",
                ],
            ) =>
        {
            Ok(ImportedMemorySegment::Reported(ImportedSegmentMemory {
                budget_bytes: NonZeroU64::new(decimal(&value["budget_bytes"])?)
                    .ok_or_else(invalid)?,
                current_usage_bytes: decimal(&value["current_usage_bytes"])?,
                available_for_reservation_bytes: decimal(
                    &value["available_for_reservation_bytes"],
                )?,
                current_reservation_bytes: decimal(&value["current_reservation_bytes"])?,
            }))
        }
        Some("unavailable") => match value["reason"].as_str() {
            Some("native_query_failed")
                if exact_keys(value, &["status", "reason", "native_hresult"]) =>
            {
                Ok(ImportedMemorySegment::NativeQueryFailed(native_hresult(
                    &value["native_hresult"],
                )?))
            }
            Some("zero_budget") if exact_keys(value, &["status", "reason"]) => {
                Ok(ImportedMemorySegment::ZeroBudget)
            }
            _ => Err(invalid()),
        },
        _ => Err(invalid()),
    }
}
