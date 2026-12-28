//! Explicit owned-lab runtime bridge. The frontend cannot name an endpoint, process,
//! service, arbitrary command or filesystem path. Native callers use the fixed local
//! transport, correlated typed receipts and the existing independent local preset CAS.
use crate::preset_store::{self, LocalError, LocalSnapshot, RuntimeSaveTarget};
use gge_ipc::protocol::{
    self, Availability, Command, ConfigDocument, ErrorCode, OwnedGpuObservation, OwnedGpuSnapshot,
    ProtocolError, Reply, Request, Response, RuntimeScope, SessionId,
};
use gge_ipc::transport::{self, TransportError};
use gge_presets::EffectId;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

// Independent Manager processes/restarts must not predictably reuse 1..n in the
// same runtime epoch replay window. Native random seed + checked monotonic IDs.
static NEXT_REQUEST: OnceLock<AtomicU64> = OnceLock::new();
fn request_id() -> Result<u64, BridgeError> {
    let counter = NEXT_REQUEST.get_or_init(|| {
        let uuid = uuid::Uuid::new_v4();
        let bytes: [u8; 8] = uuid.as_bytes()[..8].try_into().expect("eight UUID bytes");
        AtomicU64::new((u64::from_le_bytes(bytes) & (u64::MAX >> 1)).max(1))
    });
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| BridgeError::Capacity)
}
const SCOPE: &str = RuntimeScope::OwnedHarness.as_str();
const VERSION: u32 = protocol::PROTOCOL_VERSION;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BridgeError {
    Invalid,
    Disconnected,
    PeerMismatch,
    Timeout,
    VersionMismatch,
    SessionMismatch,
    Conflict,
    Unavailable,
    Busy,
    Capacity,
    Replay,
    Uncertain,
    LocalInvalid,
    LocalUnavailable,
    LocalConflict,
    LocalImmutable,
    LocalCapacity,
    LocalUncertain,
    LocalSuperseded,
}
fn local_error(e: LocalError) -> BridgeError {
    match e {
        LocalError::Invalid => BridgeError::LocalInvalid,
        LocalError::Unavailable => BridgeError::LocalUnavailable,
        LocalError::Conflict => BridgeError::LocalConflict,
        LocalError::ImmutableBuiltin => BridgeError::LocalImmutable,
        LocalError::Capacity => BridgeError::LocalCapacity,
        LocalError::Uncertain => BridgeError::LocalUncertain,
        LocalError::Superseded => BridgeError::LocalSuperseded,
    }
}
fn remote_error(e: ErrorCode) -> BridgeError {
    match e {
        ErrorCode::InvalidRequest => BridgeError::Invalid,
        ErrorCode::ProtocolMismatch => BridgeError::VersionMismatch,
        ErrorCode::SessionMismatch => BridgeError::SessionMismatch,
        ErrorCode::Conflict => BridgeError::Conflict,
        ErrorCode::Unavailable => BridgeError::Unavailable,
        ErrorCode::Timeout => BridgeError::Timeout,
        ErrorCode::Uncertain => BridgeError::Uncertain,
        ErrorCode::Busy => BridgeError::Busy,
        ErrorCode::Capacity => BridgeError::Capacity,
        ErrorCode::Replay => BridgeError::Replay,
    }
}
fn protocol_error(e: ProtocolError, mutating: bool) -> BridgeError {
    match e {
        ProtocolError::VersionMismatch => BridgeError::VersionMismatch,
        ProtocolError::SessionMismatch => BridgeError::SessionMismatch,
        ProtocolError::InvalidRequest | ProtocolError::InvalidConfig | ProtocolError::InvalidId => {
            BridgeError::Invalid
        }
        _ if mutating => BridgeError::Uncertain,
        _ => BridgeError::Unavailable,
    }
}
// Any post-send mutation ambiguity requires explicit reconnect/reconciliation.
fn transport_error(e: TransportError, mutating: bool) -> BridgeError {
    match e {
        TransportError::Unavailable => BridgeError::Disconnected,
        TransportError::PeerMismatch => BridgeError::PeerMismatch,
        TransportError::EndpointBusy => BridgeError::Busy,
        TransportError::Timeout => BridgeError::Timeout,
        TransportError::Uncertain => BridgeError::Uncertain,
        TransportError::VersionMismatch if !mutating => BridgeError::VersionMismatch,
        _ if mutating => BridgeError::Uncertain,
        _ => BridgeError::Unavailable,
    }
}

// Closed object boundary: serde structs otherwise accept positional arrays. Preserve
// duplicate/unknown fields rather than normalizing into a permissive JSON Value first.
fn map_only<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct MapOnly<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for MapOnly<T> {
        type Value = T;
        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("a runtime request object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(MapOnly(std::marker::PhantomData))
}
#[derive(Debug, Deserialize)]
#[serde(transparent)]
struct Target(#[serde(deserialize_with = "map_only")] TargetFields);
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TargetFields {
    session_id: String,
    expected_revision: String,
}
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub(crate) struct ApplyRequest(#[serde(deserialize_with = "map_only")] ApplyFields);
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ApplyFields {
    target: Target,
    json: String,
}
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub(crate) struct ResetRequest(#[serde(deserialize_with = "map_only")] ResetFields);
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ResetFields {
    target: Target,
    effect: String,
}
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub(crate) struct SaveRequest(#[serde(deserialize_with = "map_only")] SaveFields);
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SaveFields {
    target: Target,
    local: RuntimeSaveTarget,
}

impl Target {
    fn new(session_id: String, expected_revision: String) -> Self {
        Self(TargetFields {
            session_id,
            expected_revision,
        })
    }
}
impl ApplyRequest {
    pub(crate) fn new(session: String, revision: String, json: String) -> Self {
        Self(ApplyFields {
            target: Target::new(session, revision),
            json,
        })
    }
}
impl ResetRequest {
    pub(crate) fn new(session: String, revision: String, effect: EffectId) -> Self {
        Self(ResetFields {
            target: Target::new(session, revision),
            effect: effect.as_str().to_owned(),
        })
    }
}
impl SaveRequest {
    pub(crate) fn new(session: String, revision: String, local: RuntimeSaveTarget) -> Self {
        Self(SaveFields {
            target: Target::new(session, revision),
            local,
        })
    }
}

// Native labels deliberately preserve full u64 observations without rounding.
fn decimal(value: &str) -> Result<u64, BridgeError> {
    if value.is_empty()
        || value.len() > 20
        || !value.bytes().all(|b| b.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return Err(BridgeError::Invalid);
    }
    value.parse().map_err(|_| BridgeError::Invalid)
}
fn session(value: &str) -> Result<SessionId, BridgeError> {
    SessionId::parse(value).map_err(|_| BridgeError::Invalid)
}
fn target(t: &Target) -> Result<(SessionId, u64), BridgeError> {
    Ok((session(&t.0.session_id)?, decimal(&t.0.expected_revision)?))
}
fn label(value: Option<u64>) -> Option<String> {
    value.map(|n| n.to_string())
}
fn issue_exchange(
    epoch: Option<SessionId>,
    command: Command,
    mutating: bool,
) -> Result<(Request, Response), BridgeError> {
    let id = request_id()?;
    let request = Request::new(id, epoch, command).map_err(|e| protocol_error(e, false))?;
    let response = transport::request(&request).map_err(|e| transport_error(e, mutating))?;
    protocol::validate_response(&request, &response).map_err(|e| protocol_error(e, mutating))?;
    if let Reply::Error { code } = response.reply() {
        return Err(remote_error(*code));
    }
    Ok((request, response))
}
fn issue(
    epoch: Option<SessionId>,
    command: Command,
    mutating: bool,
) -> Result<Response, BridgeError> {
    issue_exchange(epoch, command, mutating).map(|(_, response)| response)
}
pub(crate) fn collect_diagnostics(
    target: crate::state::Target,
) -> Result<crate::advanced_diagnostics::AdvancedReport, BridgeError> {
    let epoch = session(&target.session)?;
    let revision = decimal(&target.revision)?;
    let observed = |command| {
        let pair = issue_exchange(Some(epoch), command, false)?;
        same_snapshot(&pair.1, epoch, revision)?;
        Ok::<_, BridgeError>(pair)
    };
    let status = observed(Command::GetStatus)?;
    let caps = observed(Command::GetCapabilities)?;
    let metrics = observed(Command::GetMetrics)?;
    crate::advanced_diagnostics::AdvancedReport::from_exchanges(target, &status, &caps, &metrics)
}
/// New optional route only: distinguish an authenticated, correlated
/// Unavailable reply from transport/protocol loss. The old v1 decoder may
/// close on an unknown method without any correlated error receipt.
#[derive(Clone, Debug)]
pub(crate) enum OwnedGpuRead {
    Unavailable { read_frame: Option<u64> },
    Settled(OwnedGpuReading),
}

#[derive(Clone, Debug)]
pub(crate) struct OwnedGpuReading {
    target: crate::state::Target,
    read_frame: u64,
    snapshot: OwnedGpuSnapshot,
}

impl OwnedGpuReading {
    #[cfg(test)]
    pub(crate) fn fixture(
        target: crate::state::Target,
        read_frame: u64,
        snapshot: OwnedGpuSnapshot,
    ) -> Self {
        assert!(snapshot.is_valid() && snapshot.frame_id.checked_add(1) == Some(read_frame));
        Self {
            target,
            read_frame,
            snapshot,
        }
    }

    pub(crate) fn target(&self) -> &crate::state::Target {
        &self.target
    }

    pub(crate) fn read_frame(&self) -> u64 {
        self.read_frame
    }

    pub(crate) fn snapshot(&self) -> &OwnedGpuSnapshot {
        &self.snapshot
    }
}

pub(crate) fn read_owned_gpu(
    target: crate::state::Target,
    known_frame_floor: Option<u64>,
) -> Result<OwnedGpuRead, BridgeError> {
    let epoch = session(&target.session)?;
    let revision = decimal(&target.revision)?;
    let request = Request::new(
        request_id()?,
        Some(epoch),
        Command::GetOwnedExposureGpuMetricsV1,
    )
    .map_err(|e| protocol_error(e, false))?;
    let response = transport::request(&request).map_err(|e| transport_error(e, false))?;
    protocol::validate_response(&request, &response).map_err(|e| protocol_error(e, false))?;
    same_snapshot(&response, epoch, revision)?;
    // Every successful read consumes a new actual owner frame. Old
    // calibrated samples may legitimately be earlier than this floor.
    if let Reply::OwnedExposureGpuMetricsV1 { read_frame, .. } = response.reply()
        && known_frame_floor.is_some_and(|floor| *read_frame <= floor)
    {
        return Err(BridgeError::Conflict);
    }
    match response.reply() {
        Reply::Error {
            code: ErrorCode::Unavailable,
        } => Ok(OwnedGpuRead::Unavailable { read_frame: None }),
        Reply::OwnedExposureGpuMetricsV1 {
            read_frame,
            observation: OwnedGpuObservation::Unavailable { .. },
        } => Ok(OwnedGpuRead::Unavailable {
            read_frame: Some(*read_frame),
        }),
        Reply::Error { code } => Err(remote_error(*code)),
        Reply::OwnedExposureGpuMetricsV1 {
            read_frame,
            observation: OwnedGpuObservation::Settled { snapshot },
        } if snapshot.frame_id.checked_add(1) == Some(*read_frame)
            && snapshot.revision == revision =>
        {
            Ok(OwnedGpuRead::Settled(OwnedGpuReading {
                target,
                read_frame: *read_frame,
                snapshot: *snapshot,
            }))
        }
        _ => Err(BridgeError::Unavailable),
    }
}

fn same_snapshot(
    response: &Response,
    expected: SessionId,
    revision: u64,
) -> Result<(), BridgeError> {
    if response.session() != expected {
        return Err(BridgeError::SessionMismatch);
    }
    if response.runtime_revision() != revision {
        return Err(BridgeError::Conflict);
    }
    Ok(())
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EffectRow {
    pub(crate) id: &'static str,
    pub(crate) requested: bool,
    pub(crate) effective: bool,
    pub(crate) availability: &'static str,
    pub(crate) applied: bool,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeSnapshot {
    pub(crate) protocol_version: u32,
    pub(crate) scope: &'static str,
    pub(crate) session_id: String,
    pub(crate) runtime_revision: String,
    pub(crate) status_frame_id: Option<String>,
    pub(crate) master_requested: bool,
    pub(crate) applied: bool,
    pub(crate) metrics_frame_id: Option<String>,
    pub(crate) submitted_frames: String,
    pub(crate) cpu_submit_ns: Option<String>,
    pub(crate) config_json: String,
    pub(crate) effects: Vec<EffectRow>,
}
/// All four real query methods, one consistent session and config revision. The frame
/// observations may legitimately differ in time; never combine or derive game FPS.
fn read_snapshot(expected: Option<SessionId>) -> Result<RuntimeSnapshot, BridgeError> {
    let status = issue(expected, Command::GetStatus, false)?;
    let epoch = status.session();
    let revision = status.runtime_revision();
    let Reply::Status {
        scope,
        frame_id,
        master_requested,
        applied,
    } = status.reply()
    else {
        return Err(BridgeError::Unavailable);
    };
    if *scope != RuntimeScope::OwnedHarness || *applied {
        return Err(BridgeError::Unavailable);
    }
    let capabilities = issue(Some(epoch), Command::GetCapabilities, false)?;
    same_snapshot(&capabilities, epoch, revision)?;
    let Reply::Capabilities { effects } = capabilities.reply() else {
        return Err(BridgeError::Unavailable);
    };
    let metrics = issue(Some(epoch), Command::GetMetrics, false)?;
    same_snapshot(&metrics, epoch, revision)?;
    let Reply::Metrics {
        frame_id: metrics_frame_id,
        submitted_frames,
        cpu_submit_ns,
    } = metrics.reply()
    else {
        return Err(BridgeError::Unavailable);
    };
    // Metrics follows status on the same monotonic owner/epoch/revision. A gap
    // between frame ID and submission count is valid; backwards or impossible
    // counts/timestamps are not coherent observations.
    let coherent_metrics = match (*metrics_frame_id, *submitted_frames, *cpu_submit_ns) {
        (None, 0, None) => frame_id.is_none(),
        (Some(measured), count, _) if count > 0 && measured >= count => {
            frame_id.is_none_or(|status_frame| status_frame <= measured)
        }
        _ => false,
    };
    if !coherent_metrics {
        return Err(BridgeError::Unavailable);
    }
    let config = issue(Some(epoch), Command::GetConfig, false)?;
    same_snapshot(&config, epoch, revision)?;
    let Reply::Config { config } = config.reply() else {
        return Err(BridgeError::Unavailable);
    };
    if config.preset().master_requested() != *master_requested
        || effects.len() != EffectId::ALL.len()
    {
        return Err(BridgeError::Unavailable);
    }
    let mut rows = Vec::with_capacity(effects.len());
    for (row, id) in effects.iter().zip(EffectId::ALL) {
        let requested = config.preset().effect_intent(id);
        if row.effect != id
            || row.requested != requested
            || row.effective != (requested && *master_requested)
            || row.availability != Availability::Unavailable
            || row.applied
        {
            return Err(BridgeError::Unavailable);
        }
        rows.push(EffectRow {
            id: id.as_str(),
            requested,
            effective: row.effective,
            availability: "unavailable",
            applied: false,
        });
    }
    Ok(RuntimeSnapshot {
        protocol_version: VERSION,
        scope: SCOPE,
        session_id: epoch.as_token(),
        runtime_revision: revision.to_string(),
        status_frame_id: label(*frame_id),
        master_requested: *master_requested,
        applied: false,
        metrics_frame_id: label(*metrics_frame_id),
        submitted_frames: submitted_frames.to_string(),
        cpu_submit_ns: label(*cpu_submit_ns),
        config_json: config.as_json().to_owned(),
        effects: rows,
    })
}
pub(crate) fn connect() -> Result<RuntimeSnapshot, BridgeError> {
    read_snapshot(None)
}
pub(crate) fn refresh(epoch: &str) -> Result<RuntimeSnapshot, BridgeError> {
    read_snapshot(Some(session(epoch)?))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeAck {
    pub(crate) protocol_version: u32,
    pub(crate) scope: &'static str,
    pub(crate) session_id: String,
    pub(crate) request_id: String,
    pub(crate) expected_revision: String,
    pub(crate) runtime_revision: String,
    pub(crate) frame_id: String,
    pub(crate) operation: &'static str,
    pub(crate) effect: Option<&'static str>,
    pub(crate) config_json: String,
    pub(crate) applied: bool,
}
fn ack(
    response: &Response,
    expected_revision: u64,
    operation: &'static str,
    frame: u64,
    config: &ConfigDocument,
    effect: Option<EffectId>,
) -> RuntimeAck {
    RuntimeAck {
        protocol_version: VERSION,
        scope: SCOPE,
        session_id: response.session().as_token(),
        request_id: response.request_id().to_string(),
        expected_revision: expected_revision.to_string(),
        runtime_revision: response.runtime_revision().to_string(),
        frame_id: frame.to_string(),
        operation,
        effect: effect.map(EffectId::as_str),
        config_json: config.as_json().to_owned(),
        applied: false,
    }
}
pub(crate) fn apply(request: ApplyRequest) -> Result<RuntimeAck, BridgeError> {
    let request = request.0;
    let (epoch, revision) = target(&request.target)?;
    let config =
        ConfigDocument::from_json(request.json.as_bytes()).map_err(|_| BridgeError::Invalid)?;
    let response = issue(
        Some(epoch),
        Command::ApplyConfig {
            expected_revision: revision,
            config,
        },
        true,
    )?;
    let Reply::AppliedConfig { frame_id, config } = response.reply() else {
        return Err(BridgeError::Uncertain);
    };
    Ok(ack(
        &response,
        revision,
        "apply_config",
        *frame_id,
        config,
        None,
    ))
}
pub(crate) fn reset(request: ResetRequest) -> Result<RuntimeAck, BridgeError> {
    let request = request.0;
    let (epoch, revision) = target(&request.target)?;
    let effect = EffectId::ALL
        .into_iter()
        .find(|e| e.as_str() == request.effect)
        .ok_or(BridgeError::Invalid)?;
    let response = issue(
        Some(epoch),
        Command::ResetEffect {
            expected_revision: revision,
            effect,
        },
        true,
    )?;
    let Reply::EffectReset {
        frame_id,
        effect,
        config,
    } = response.reply()
    else {
        return Err(BridgeError::Uncertain);
    };
    Ok(ack(
        &response,
        revision,
        "reset_effect",
        *frame_id,
        config,
        Some(*effect),
    ))
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum LocalPersist {
    Receipt { snapshot: Box<LocalSnapshot> },
    Failed { code: LocalError },
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaveOutcome {
    pub(crate) ack: RuntimeAck,
    pub(crate) local: LocalPersist,
}
/// Capture at the runtime frame boundary, then independently publish the returned
/// exact v2 config into the explicitly selected existing custom local profile by CAS.
/// If disk fails after capture, return that ACK separately. Never silently retry.
pub(crate) fn save(root: &Path, request: SaveRequest) -> Result<SaveOutcome, BridgeError> {
    let request = request.0;
    let (epoch, revision) = target(&request.target)?;
    preset_store::validate_runtime_target(root, &request.local).map_err(local_error)?;
    let response = issue(
        Some(epoch),
        Command::SavePreset {
            expected_revision: revision,
        },
        true,
    )?;
    finish_capture(root, &request.local, epoch, revision, &response)
}
// Correlation already passed on the actual transport response; also bind it at this
// local publication boundary. A partial failure retains the genuine runtime ACK.
fn finish_capture(
    root: &Path,
    local_target: &RuntimeSaveTarget,
    epoch: SessionId,
    revision: u64,
    response: &Response,
) -> Result<SaveOutcome, BridgeError> {
    same_snapshot(response, epoch, revision)?;
    let Reply::PresetSnapshot { frame_id, config } = response.reply() else {
        return Err(BridgeError::Uncertain);
    };
    let ack = ack(response, revision, "save_preset", *frame_id, config, None);
    let local = match preset_store::save_runtime_preset(root, local_target, config.preset()) {
        Ok(snapshot) => LocalPersist::Receipt {
            snapshot: Box::new(snapshot),
        },
        Err(code) => LocalPersist::Failed { code },
    };
    Ok(SaveOutcome { ack, local })
}

#[cfg(test)]
mod tests;
