//! Closed P02.5 owned-harness IPC wire. Framing and correlation are pure;
//! authentication, bounded queues, real frame-boundary commits and durable
//! Manager-local persistence belong to separate adapters. A wire ACK is not
//! evidence of a GTA build, installed module, or an applied GPU effect.
use gge_presets::{EffectId, Preset};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::value::RawValue;
use std::fmt;
use std::io::{self, Read};

mod owned_gpu_metrics;
pub use owned_gpu_metrics::{
    OwnedGpuAttempt, OwnedGpuAttemptOutcome, OwnedGpuBackend, OwnedGpuCaptureState,
    OwnedGpuFreshness, OwnedGpuObservation, OwnedGpuReceipt, OwnedGpuRoute, OwnedGpuSample,
    OwnedGpuSnapshot, OwnedGpuUnavailableReason,
};

pub const PROTOCOL_VERSION: u32 = 1;
/// Protocol v1 accepts only explicit v2 settings, never implicit migration.
pub const CONFIG_SCHEMA_VERSION: u32 = 2;
/// Body length, excluding the four-byte little-endian prefix.
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const FRAME_PREFIX_BYTES: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolError {
    #[serde(rename = "protocol_mismatch")]
    VersionMismatch,
    FrameTooLarge,
    InvalidFrame,
    Truncated,
    Io,
    InvalidDocument,
    InvalidRequest,
    InvalidResponse,
    CorrelationMismatch,
    SessionMismatch,
    RevisionMismatch,
    InvalidId,
    InvalidConfig,
}
impl ProtocolError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VersionMismatch => "protocol_mismatch",
            Self::FrameTooLarge => "frame_too_large",
            Self::InvalidFrame => "invalid_frame",
            Self::Truncated => "truncated",
            Self::Io => "io",
            Self::InvalidDocument => "invalid_document",
            Self::InvalidRequest => "invalid_request",
            Self::InvalidResponse => "invalid_response",
            Self::CorrelationMismatch => "correlation_mismatch",
            Self::SessionMismatch => "session_mismatch",
            Self::RevisionMismatch => "revision_mismatch",
            Self::InvalidId => "invalid_id",
            Self::InvalidConfig => "invalid_config",
        }
    }
}
impl fmt::Display for ProtocolError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}
impl std::error::Error for ProtocolError {}

/// Opaque runtime instance/epoch, not an authentication credential. Native transport
/// establishes the peer identity. Zero and alternate textual spellings are refused.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct SessionId([u8; 16]);
impl SessionId {
    pub fn from_bytes(bytes: [u8; 16]) -> Result<Self, ProtocolError> {
        if bytes == [0; 16] {
            Err(ProtocolError::InvalidId)
        } else {
            Ok(Self(bytes))
        }
    }
    pub const fn as_bytes(self) -> [u8; 16] {
        self.0
    }
    pub fn parse(token: &str) -> Result<Self, ProtocolError> {
        fn digit(c: u8) -> Option<u8> {
            match c {
                b'0'..=b'9' => Some(c - b'0'),
                b'a'..=b'f' => Some(c - b'a' + 10),
                _ => None,
            }
        }
        if token.len() != 32 {
            return Err(ProtocolError::InvalidId);
        }
        let mut bytes = [0; 16];
        for (byte, pair) in bytes.iter_mut().zip(token.as_bytes().as_chunks::<2>().0) {
            *byte = (digit(pair[0]).ok_or(ProtocolError::InvalidId)? << 4)
                | digit(pair[1]).ok_or(ProtocolError::InvalidId)?;
        }
        Self::from_bytes(bytes)
    }
    pub fn as_token(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        self.0
            .iter()
            .flat_map(|b| {
                [
                    HEX[(b >> 4) as usize] as char,
                    HEX[(b & 15) as usize] as char,
                ]
            })
            .collect()
    }
}
impl fmt::Debug for SessionId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("SessionId(<opaque>)")
    }
}
impl Serialize for SessionId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_token())
    }
}

/// A validated exact-version local preset document. JSON is embedded as an object,
/// not an escaped string, and received raw bytes are validated by the v2 codec
/// before canonical encoding. No arbitrary Value normalization erases duplicates.
#[derive(Clone)]
pub struct ConfigDocument {
    preset: Preset,
    json: Box<RawValue>,
}
impl ConfigDocument {
    pub fn from_json(bytes: &[u8]) -> Result<Self, ProtocolError> {
        let p = Preset::from_json(bytes).map_err(|_| ProtocolError::InvalidConfig)?;
        Self::from_preset(&p)
    }
    pub fn from_preset(preset: &Preset) -> Result<Self, ProtocolError> {
        if preset.schema_version() != CONFIG_SCHEMA_VERSION {
            return Err(ProtocolError::InvalidConfig);
        }
        let encoded = preset.to_json().map_err(|_| ProtocolError::InvalidConfig)?;
        let text = String::from_utf8(encoded).map_err(|_| ProtocolError::InvalidConfig)?;
        let json = RawValue::from_string(text).map_err(|_| ProtocolError::InvalidConfig)?;
        Ok(Self {
            preset: preset.clone(),
            json,
        })
    }
    pub fn preset(&self) -> &Preset {
        &self.preset
    }
    pub fn as_json(&self) -> &str {
        self.json.get()
    }
}
impl PartialEq for ConfigDocument {
    fn eq(&self, other: &Self) -> bool {
        self.as_json() == other.as_json()
    }
}
impl fmt::Debug for ConfigDocument {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("ConfigDocument")
            .field("schema_version", &CONFIG_SCHEMA_VERSION)
            .field("bytes", &self.as_json().len())
            .finish_non_exhaustive()
    }
}
impl Serialize for ConfigDocument {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.json.serialize(s)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Command {
    GetStatus,
    GetCapabilities,
    GetMetrics,
    /// Optional exact previously settled owned exposure diagnostic; no
    /// capture activation, GPU polling or additional runtime authority.
    GetOwnedExposureGpuMetricsV1,
    GetConfig,
    ApplyConfig {
        expected_revision: u64,
        config: ConfigDocument,
    },
    /// Capture the exact runtime configuration on a real frame boundary.
    /// The Manager alone owns local profile/store identity and durable CAS.
    SavePreset {
        expected_revision: u64,
    },
    ResetEffect {
        expected_revision: u64,
        #[serde(serialize_with = "serialize_effect")]
        effect: EffectId,
    },
}
impl Command {
    pub const fn expected_revision(&self) -> Option<u64> {
        match self {
            Self::ApplyConfig {
                expected_revision, ..
            }
            | Self::SavePreset { expected_revision }
            | Self::ResetEffect {
                expected_revision, ..
            } => Some(*expected_revision),
            _ => None,
        }
    }
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::GetStatus => "get_status",
            Self::GetCapabilities => "get_capabilities",
            Self::GetMetrics => "get_metrics",
            Self::GetOwnedExposureGpuMetricsV1 => "get_owned_exposure_gpu_metrics_v1",
            Self::GetConfig => "get_config",
            Self::ApplyConfig { .. } => "apply_config",
            Self::SavePreset { .. } => "save_preset",
            Self::ResetEffect { .. } => "reset_effect",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Request {
    protocol_version: u32,
    request_id: u64,
    session: Option<SessionId>,
    command: Command,
}
impl Request {
    pub fn new(
        request_id: u64,
        session: Option<SessionId>,
        command: Command,
    ) -> Result<Self, ProtocolError> {
        if request_id == 0 {
            return Err(ProtocolError::InvalidId);
        }
        // Only a read-only status discovery may bootstrap an unknown epoch; null
        // is an explicit wire value, never a wildcard for another operation.
        if session.is_none() && !matches!(&command, Command::GetStatus) {
            return Err(ProtocolError::InvalidRequest);
        }
        Ok(Self {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            session,
            command,
        })
    }
    pub const fn protocol_version(&self) -> u32 {
        self.protocol_version
    }
    pub const fn request_id(&self) -> u64 {
        self.request_id
    }
    pub const fn session(&self) -> Option<SessionId> {
        self.session
    }
    pub const fn command(&self) -> &Command {
        &self.command
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeScope {
    OwnedHarness,
}
impl RuntimeScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OwnedHarness => "owned_harness",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Unavailable,
}
impl Availability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct CapabilityRow {
    #[serde(serialize_with = "serialize_effect")]
    pub effect: EffectId,
    pub requested: bool,
    pub effective: bool,
    pub availability: Availability,
    pub applied: bool,
}
/// Production evidence remains unavailable for all Legacy effects. The owned
/// harness has real submission/frame-boundary state, not verified game inputs.
pub fn capability_rows(preset: &Preset) -> Vec<CapabilityRow> {
    gge_presets::capability::production_gate(preset)
        .into_iter()
        .map(|d| CapabilityRow {
            effect: d.effect,
            requested: d.requested,
            effective: d.effective,
            availability: Availability::Unavailable,
            applied: false,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    ProtocolMismatch,
    SessionMismatch,
    Conflict,
    Unavailable,
    Timeout,
    Uncertain,
    Busy,
    Capacity,
    Replay,
}
impl ErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::SessionMismatch => "session_mismatch",
            Self::Conflict => "conflict",
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::Uncertain => "uncertain",
            Self::Busy => "busy",
            Self::Capacity => "capacity",
            Self::Replay => "replay",
        }
    }
}

/// No fabricated FPS, game support, video measurements or successful effect application.
/// AppliedConfig and EffectReset acknowledge only the owned runtime configuration commit.
/// PresetSnapshot acknowledges capture, *not* durable saving.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reply {
    Status {
        scope: RuntimeScope,
        frame_id: Option<u64>,
        master_requested: bool,
        applied: bool,
    },
    Capabilities {
        effects: Vec<CapabilityRow>,
    },
    Metrics {
        frame_id: Option<u64>,
        submitted_frames: u64,
        cpu_submit_ns: Option<u64>,
    },
    OwnedExposureGpuMetricsV1 {
        read_frame: u64,
        observation: OwnedGpuObservation,
    },
    Config {
        config: ConfigDocument,
    },
    AppliedConfig {
        frame_id: u64,
        config: ConfigDocument,
    },
    EffectReset {
        frame_id: u64,
        #[serde(serialize_with = "serialize_effect")]
        effect: EffectId,
        config: ConfigDocument,
    },
    PresetSnapshot {
        frame_id: u64,
        config: ConfigDocument,
    },
    Error {
        code: ErrorCode,
    },
}
impl Reply {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Status { .. } => "status",
            Self::Capabilities { .. } => "capabilities",
            Self::Metrics { .. } => "metrics",
            Self::OwnedExposureGpuMetricsV1 { .. } => "owned_exposure_gpu_metrics_v1",
            Self::Config { .. } => "config",
            Self::AppliedConfig { .. } => "applied_config",
            Self::EffectReset { .. } => "effect_reset",
            Self::PresetSnapshot { .. } => "preset_snapshot",
            Self::Error { .. } => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Response {
    protocol_version: u32,
    request_id: u64,
    session: SessionId,
    runtime_revision: u64,
    reply: Reply,
}
impl Response {
    pub fn new(
        request_id: u64,
        session: SessionId,
        runtime_revision: u64,
        reply: Reply,
    ) -> Result<Self, ProtocolError> {
        if request_id == 0 {
            return Err(ProtocolError::InvalidId);
        }
        validate_reply(&reply, runtime_revision)?;
        Ok(Self {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            session,
            runtime_revision,
            reply,
        })
    }
    pub const fn protocol_version(&self) -> u32 {
        self.protocol_version
    }
    pub const fn request_id(&self) -> u64 {
        self.request_id
    }
    pub const fn session(&self) -> SessionId {
        self.session
    }
    pub const fn runtime_revision(&self) -> u64 {
        self.runtime_revision
    }
    pub const fn reply(&self) -> &Reply {
        &self.reply
    }
}

fn validate_reply(reply: &Reply, runtime_revision: u64) -> Result<(), ProtocolError> {
    let valid = match reply {
        Reply::Status {
            frame_id, applied, ..
        } => !*applied && *frame_id != Some(0),
        Reply::Capabilities { effects } => {
            // A single master switch controls effective intent for every wanted effect.
            let effective_master = effects
                .iter()
                .find(|row| row.requested)
                .map(|row| row.effective);
            effects.len() == EffectId::ALL.len()
                && effects.iter().zip(EffectId::ALL).all(|(row, id)| {
                    row.effect == id
                        && !row.applied
                        && row.availability == Availability::Unavailable
                        && if row.requested {
                            Some(row.effective) == effective_master
                        } else {
                            !row.effective
                        }
                })
        }
        Reply::Metrics {
            frame_id,
            submitted_frames,
            cpu_submit_ns,
        } => match frame_id {
            None => *submitted_frames == 0 && cpu_submit_ns.is_none(),
            Some(id) => *id > 0 && *submitted_frames > 0 && *id >= *submitted_frames,
        },
        Reply::OwnedExposureGpuMetricsV1 {
            read_frame,
            observation,
        } => observation.valid_for_reply(*read_frame, runtime_revision),
        Reply::AppliedConfig { frame_id, .. }
        | Reply::EffectReset { frame_id, .. }
        | Reply::PresetSnapshot { frame_id, .. } => *frame_id > 0,
        Reply::Config { .. } | Reply::Error { .. } => true,
    };
    if valid {
        Ok(())
    } else {
        Err(ProtocolError::InvalidResponse)
    }
}

/// Correlate a decoded reply with the exact request. Never adopt a response epoch
/// from an error. A correlated SessionMismatch error carrying the peer's current
/// epoch is accepted only as a refusal, not as permission to resend/adopt it.
/// A caller must treat any Error reply as an error (never a successful ACK).
pub fn validate_response(request: &Request, response: &Response) -> Result<(), ProtocolError> {
    if request.request_id != response.request_id {
        return Err(ProtocolError::CorrelationMismatch);
    }
    validate_reply(&response.reply, response.runtime_revision)?;
    if let Some(session) = request.session
        && session != response.session
        && !matches!(
            &response.reply,
            Reply::Error {
                code: ErrorCode::SessionMismatch
            }
        )
    {
        return Err(ProtocolError::SessionMismatch);
    }
    // Error replies carry no ACK/config/snapshot; reject stale success above.
    if matches!(&response.reply, Reply::Error { .. }) {
        return Ok(());
    }
    match (&request.command, &response.reply) {
        (Command::GetStatus, Reply::Status { .. })
        | (Command::GetCapabilities, Reply::Capabilities { .. })
        | (Command::GetMetrics, Reply::Metrics { .. })
        | (Command::GetOwnedExposureGpuMetricsV1, Reply::OwnedExposureGpuMetricsV1 { .. })
        | (Command::GetConfig, Reply::Config { .. }) => Ok(()),
        (
            Command::ApplyConfig {
                expected_revision,
                config: expected,
            },
            Reply::AppliedConfig { config: actual, .. },
        ) => {
            if expected_revision.checked_add(1) != Some(response.runtime_revision) {
                return Err(ProtocolError::RevisionMismatch);
            }
            if expected != actual {
                return Err(ProtocolError::CorrelationMismatch);
            }
            Ok(())
        }
        (
            Command::ResetEffect {
                expected_revision,
                effect: expected,
            },
            Reply::EffectReset { effect: actual, .. },
        ) => {
            if expected_revision.checked_add(1) != Some(response.runtime_revision) {
                return Err(ProtocolError::RevisionMismatch);
            }
            if expected != actual {
                return Err(ProtocolError::CorrelationMismatch);
            }
            Ok(())
        }
        (Command::SavePreset { expected_revision }, Reply::PresetSnapshot { .. }) => {
            if *expected_revision == response.runtime_revision {
                Ok(())
            } else {
                Err(ProtocolError::RevisionMismatch)
            }
        }
        _ => Err(ProtocolError::CorrelationMismatch),
    }
}

// Use exact raw nested JSON for tagged commands/replies. Serde internally-tagged
// enum deserialization can buffer nested maps; a Value would silently collapse
// duplicates before the preset or nested schema sees them. Decode the tag first,
// then a separately deny-unknown-fields object for that specific operation.
fn enum_string<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let raw = String::deserialize(d)?;
    T::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&raw))
}
fn required_option<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d)
}
fn serialize_effect<S: Serializer>(id: &EffectId, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(id.as_str())
}
fn deserialize_effect<'de, D: Deserializer<'de>>(d: D) -> Result<EffectId, D::Error> {
    let raw = String::deserialize(d)?;
    EffectId::ALL
        .into_iter()
        .find(|e| e.as_str() == raw)
        .ok_or_else(|| serde::de::Error::custom("invalid effect identifier"))
}
fn parse_object<T: DeserializeOwned>(text: &str) -> Result<T, ProtocolError> {
    if !text.trim_ascii_start().starts_with('{') {
        return Err(ProtocolError::InvalidDocument);
    }
    serde_json::from_str(text).map_err(|_| ProtocolError::InvalidDocument)
}
fn config(raw: &RawValue) -> Result<ConfigDocument, ProtocolError> {
    ConfigDocument::from_json(raw.get().as_bytes())
}

#[derive(Deserialize)]
struct Header {
    protocol_version: u32,
}
fn checked_body(bytes: &[u8]) -> Result<&str, ProtocolError> {
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    if bytes.is_empty() {
        return Err(ProtocolError::InvalidFrame);
    }
    // The entire framed body is one object, without bytes outside its braces.
    // Insignificant whitespace inside the object remains valid JSON.
    if bytes.first() != Some(&b'{') || bytes.last() != Some(&b'}') {
        return Err(ProtocolError::InvalidDocument);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ProtocolError::InvalidDocument)?;
    let header: Header = parse_object(text)?;
    if header.protocol_version != PROTOCOL_VERSION {
        return Err(ProtocolError::VersionMismatch);
    }
    Ok(text)
}
fn encode_body<T: Serialize>(message: &T) -> Result<Vec<u8>, ProtocolError> {
    let body = serde_json::to_vec(message).map_err(|_| ProtocolError::InvalidDocument)?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok(body)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestWire {
    #[serde(rename = "protocol_version")]
    _protocol_version: u32,
    request_id: u64,
    #[serde(deserialize_with = "required_option")]
    session: Option<String>,
    command: Box<RawValue>,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    GetStatus,
    GetCapabilities,
    GetMetrics,
    GetOwnedExposureGpuMetricsV1,
    GetConfig,
    ApplyConfig,
    SavePreset,
    ResetEffect,
}
#[derive(Deserialize)]
struct MethodHeader {
    #[serde(deserialize_with = "enum_string")]
    method: Method,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArguments {
    #[serde(rename = "method", deserialize_with = "enum_string")]
    _method: Method,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyWire {
    #[serde(rename = "method", deserialize_with = "enum_string")]
    _method: Method,
    expected_revision: u64,
    config: Box<RawValue>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveWire {
    #[serde(rename = "method", deserialize_with = "enum_string")]
    _method: Method,
    expected_revision: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetWire {
    #[serde(rename = "method", deserialize_with = "enum_string")]
    _method: Method,
    expected_revision: u64,
    #[serde(deserialize_with = "deserialize_effect")]
    effect: EffectId,
}
fn decode_command(raw: &str) -> Result<Command, ProtocolError> {
    let header: MethodHeader = parse_object(raw)?;
    Ok(match header.method {
        Method::GetStatus
        | Method::GetCapabilities
        | Method::GetMetrics
        | Method::GetOwnedExposureGpuMetricsV1
        | Method::GetConfig => {
            let _: NoArguments = parse_object(raw)?;
            match header.method {
                Method::GetStatus => Command::GetStatus,
                Method::GetCapabilities => Command::GetCapabilities,
                Method::GetMetrics => Command::GetMetrics,
                Method::GetOwnedExposureGpuMetricsV1 => Command::GetOwnedExposureGpuMetricsV1,
                Method::GetConfig => Command::GetConfig,
                _ => unreachable!("closed no-arguments methods"),
            }
        }
        Method::ApplyConfig => {
            let w: ApplyWire = parse_object(raw)?;
            Command::ApplyConfig {
                expected_revision: w.expected_revision,
                config: config(&w.config)?,
            }
        }
        Method::SavePreset => {
            let w: SaveWire = parse_object(raw)?;
            Command::SavePreset {
                expected_revision: w.expected_revision,
            }
        }
        Method::ResetEffect => {
            let w: ResetWire = parse_object(raw)?;
            Command::ResetEffect {
                expected_revision: w.expected_revision,
                effect: w.effect,
            }
        }
    })
}

pub fn encode_request(request: &Request) -> Result<Vec<u8>, ProtocolError> {
    encode_body(request)
}
pub fn decode_request(bytes: &[u8]) -> Result<Request, ProtocolError> {
    let w: RequestWire = parse_object(checked_body(bytes)?)?;
    let session = w.session.as_deref().map(SessionId::parse).transpose()?;
    Request::new(w.request_id, session, decode_command(w.command.get())?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResponseWire {
    #[serde(rename = "protocol_version")]
    _protocol_version: u32,
    request_id: u64,
    session: String,
    runtime_revision: u64,
    reply: Box<RawValue>,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReplyKind {
    Status,
    Capabilities,
    Metrics,
    OwnedExposureGpuMetricsV1,
    Config,
    AppliedConfig,
    EffectReset,
    PresetSnapshot,
    Error,
}
#[derive(Deserialize)]
struct ReplyHeader {
    #[serde(deserialize_with = "enum_string")]
    kind: ReplyKind,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    #[serde(deserialize_with = "enum_string")]
    scope: RuntimeScope,
    #[serde(deserialize_with = "required_option")]
    frame_id: Option<u64>,
    master_requested: bool,
    applied: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapabilityWire {
    #[serde(deserialize_with = "deserialize_effect")]
    effect: EffectId,
    requested: bool,
    effective: bool,
    #[serde(deserialize_with = "enum_string")]
    availability: Availability,
    applied: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapabilitiesWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    effects: Vec<Box<RawValue>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricsWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    #[serde(deserialize_with = "required_option")]
    frame_id: Option<u64>,
    submitted_frames: u64,
    #[serde(deserialize_with = "required_option")]
    cpu_submit_ns: Option<u64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnedGpuMetricsWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    read_frame: u64,
    observation: Box<RawValue>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    config: Box<RawValue>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AckWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    frame_id: u64,
    config: Box<RawValue>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResetAckWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    frame_id: u64,
    #[serde(deserialize_with = "deserialize_effect")]
    effect: EffectId,
    config: Box<RawValue>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorWire {
    #[serde(rename = "kind", deserialize_with = "enum_string")]
    _kind: ReplyKind,
    #[serde(deserialize_with = "enum_string")]
    code: ErrorCode,
}
fn decode_reply(raw: &str) -> Result<Reply, ProtocolError> {
    let header: ReplyHeader = parse_object(raw)?;
    Ok(match header.kind {
        ReplyKind::Status => {
            let w: StatusWire = parse_object(raw)?;
            Reply::Status {
                scope: w.scope,
                frame_id: w.frame_id,
                master_requested: w.master_requested,
                applied: w.applied,
            }
        }
        ReplyKind::Capabilities => {
            let w: CapabilitiesWire = parse_object(raw)?;
            if w.effects.len() != EffectId::ALL.len() {
                return Err(ProtocolError::InvalidResponse);
            }
            let effects = w
                .effects
                .iter()
                .map(|row| {
                    let r: CapabilityWire = parse_object(row.get())?;
                    Ok(CapabilityRow {
                        effect: r.effect,
                        requested: r.requested,
                        effective: r.effective,
                        availability: r.availability,
                        applied: r.applied,
                    })
                })
                .collect::<Result<_, ProtocolError>>()?;
            Reply::Capabilities { effects }
        }
        ReplyKind::Metrics => {
            let w: MetricsWire = parse_object(raw)?;
            Reply::Metrics {
                frame_id: w.frame_id,
                submitted_frames: w.submitted_frames,
                cpu_submit_ns: w.cpu_submit_ns,
            }
        }
        ReplyKind::OwnedExposureGpuMetricsV1 => {
            let w: OwnedGpuMetricsWire = parse_object(raw)?;
            Reply::OwnedExposureGpuMetricsV1 {
                read_frame: w.read_frame,
                observation: owned_gpu_metrics::decode(w.observation.get())?,
            }
        }
        ReplyKind::Config => {
            let w: ConfigWire = parse_object(raw)?;
            Reply::Config {
                config: config(&w.config)?,
            }
        }
        ReplyKind::AppliedConfig | ReplyKind::PresetSnapshot => {
            let w: AckWire = parse_object(raw)?;
            let config = config(&w.config)?;
            match header.kind {
                ReplyKind::AppliedConfig => Reply::AppliedConfig {
                    frame_id: w.frame_id,
                    config,
                },
                ReplyKind::PresetSnapshot => Reply::PresetSnapshot {
                    frame_id: w.frame_id,
                    config,
                },
                _ => unreachable!("closed ACK kinds"),
            }
        }
        ReplyKind::EffectReset => {
            let w: ResetAckWire = parse_object(raw)?;
            Reply::EffectReset {
                frame_id: w.frame_id,
                effect: w.effect,
                config: config(&w.config)?,
            }
        }
        ReplyKind::Error => {
            let w: ErrorWire = parse_object(raw)?;
            Reply::Error { code: w.code }
        }
    })
}
pub fn encode_response(response: &Response) -> Result<Vec<u8>, ProtocolError> {
    validate_reply(&response.reply, response.runtime_revision)?;
    encode_body(response)
}
pub fn decode_response(bytes: &[u8]) -> Result<Response, ProtocolError> {
    let w: ResponseWire = parse_object(checked_body(bytes)?)?;
    Response::new(
        w.request_id,
        SessionId::parse(&w.session)?,
        w.runtime_revision,
        decode_reply(w.reply.get())?,
    )
}

fn frame_length(prefix: [u8; 4]) -> Result<usize, ProtocolError> {
    let size = u32::from_le_bytes(prefix) as usize;
    if size == 0 {
        return Err(ProtocolError::InvalidFrame);
    }
    if size > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    Ok(size)
}
/// Encode one exact bounded payload; callers use the typed JSON encoder first.
pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    if payload.is_empty() {
        return Err(ProtocolError::InvalidFrame);
    }
    if payload.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    let mut frame = Vec::with_capacity(FRAME_PREFIX_BYTES + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}
/// Decode one complete frame buffer. Trailing bytes are rejected, not ignored.
pub fn frame_payload(frame: &[u8]) -> Result<&[u8], ProtocolError> {
    let (prefix, body) = frame
        .split_at_checked(FRAME_PREFIX_BYTES)
        .ok_or(ProtocolError::Truncated)?;
    let size = frame_length(prefix.try_into().map_err(|_| ProtocolError::Truncated)?)?;
    if body.len() < size {
        return Err(ProtocolError::Truncated);
    }
    if body.len() > size {
        return Err(ProtocolError::InvalidFrame);
    }
    Ok(body)
}
/// Stream exactly one frame. A clean EOF before any prefix byte is None;
/// truncated prefix/body, invalid size, other IO, and excess lengths are typed
/// failures. The owner transport provides independent deadlines/cancellation.
pub fn read_frame(reader: &mut impl Read) -> Result<Option<Vec<u8>>, ProtocolError> {
    let mut prefix = [0u8; FRAME_PREFIX_BYTES];
    let mut offset = 0;
    while offset < prefix.len() {
        match reader.read(&mut prefix[offset..]) {
            Ok(0) if offset == 0 => return Ok(None),
            Ok(0) => return Err(ProtocolError::Truncated),
            Ok(n) => offset += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
            Err(_) => return Err(ProtocolError::Io),
        }
    }
    let size = frame_length(prefix)?;
    let mut payload = vec![0u8; size];
    reader.read_exact(&mut payload).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            ProtocolError::Truncated
        } else {
            ProtocolError::Io
        }
    })?;
    Ok(Some(payload))
}

#[cfg(test)]
mod tests;
