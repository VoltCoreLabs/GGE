//! Optional bounded owned exposure GPU observation. V1 CPU metrics and the
//! original methods are unchanged. These values are not game/display/FPS or
//! effect-application authority, and contain no native owner/session handles.
use super::{ProtocolError, enum_string, parse_object};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnedGpuRoute {
    Original,
    Cold,
    Warm,
}
impl OwnedGpuRoute {
    fn active(self) -> bool {
        matches!(self, Self::Cold | Self::Warm)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnedGpuBackend {
    Hardware,
    Warp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnedGpuCaptureState {
    Disabled,
    WaitingForAuto,
    Collecting,
    ActiveTarget,
    AttemptCap,
    OwnerStopped,
    Retired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnedGpuAttemptOutcome {
    Calibrated,
    Pending,
    Discarded,
    Skipped,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnedGpuFreshness {
    ExactAcceptedFrame,
    EarlierSameRevisionAndRoute,
    Historical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnedGpuUnavailableReason {
    NoSettledSnapshot,
    PriorFrameMismatch,
    RevisionChanged,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedGpuReceipt {
    pub frame_id: u64,
    pub revision: u64,
    #[serde(deserialize_with = "enum_string")]
    pub route: OwnedGpuRoute,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedGpuAttempt {
    pub ordinal: u8,
    pub intended_frame: u64,
    #[serde(deserialize_with = "optional_object")]
    pub accepted: Option<OwnedGpuReceipt>,
    #[serde(deserialize_with = "enum_string")]
    pub outcome: OwnedGpuAttemptOutcome,
}

/// Exact raw graph-only calibrated aggregate for a particular accepted
/// owned frame. No numeric duration may be attached to a noninterval.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedGpuSample {
    pub frame_id: u64,
    pub revision: u64,
    #[serde(deserialize_with = "enum_string")]
    pub route: OwnedGpuRoute,
    pub start_tick: u64,
    pub end_tick: u64,
    pub frequency_hz: u64,
    #[serde(deserialize_with = "enum_string")]
    pub freshness: OwnedGpuFreshness,
}
impl OwnedGpuSample {
    pub fn elapsed_ns(self) -> Option<u128> {
        let ticks = self.end_tick.checked_sub(self.start_tick)?;
        (u128::from(ticks) * 1_000_000_000).checked_div(u128::from(self.frequency_hz))
    }

    fn receipt(self) -> OwnedGpuReceipt {
        OwnedGpuReceipt {
            frame_id: self.frame_id,
            revision: self.revision,
            route: self.route,
        }
    }
}

// Required field with either explicit null or an exact JSON object. A derived
// struct alone would also accept its positional sequence representation.
fn optional_object<'de, D, T>(de: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    Option::<Box<RawValue>>::deserialize(de)?
        .map(|raw| parse_object(raw.get()).map_err(serde::de::Error::custom))
        .transpose()
}

fn optional_backend<'de, D>(de: D) -> Result<Option<OwnedGpuBackend>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(de)?
        .map(|raw| {
            OwnedGpuBackend::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&raw))
        })
        .transpose()
}

/// A copy of one actual previously settled owner frame, not the later IPC
/// read boundary. Backend is absent only for disabled capture. Old sample
/// freshness is relative to this snapshot, not the later read frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnedGpuSnapshot {
    pub frame_id: u64,
    pub revision: u64,
    #[serde(deserialize_with = "enum_string")]
    pub route: OwnedGpuRoute,
    #[serde(deserialize_with = "optional_backend")]
    pub backend: Option<OwnedGpuBackend>,
    #[serde(deserialize_with = "enum_string")]
    pub capture_state: OwnedGpuCaptureState,
    #[serde(deserialize_with = "optional_object")]
    pub latest_attempt: Option<OwnedGpuAttempt>,
    #[serde(deserialize_with = "optional_object")]
    pub latest_calibrated: Option<OwnedGpuSample>,
}
impl OwnedGpuSnapshot {
    fn matches_receipt(self, receipt: OwnedGpuReceipt) -> bool {
        receipt.frame_id != 0
            && receipt.frame_id <= self.frame_id
            && receipt.revision <= self.revision
            && (receipt.frame_id != self.frame_id
                || (receipt.revision == self.revision && receipt.route == self.route))
    }
    fn freshness(self, sample: OwnedGpuSample) -> OwnedGpuFreshness {
        if self.capture_state == OwnedGpuCaptureState::Retired {
            return OwnedGpuFreshness::Historical;
        }
        if sample.frame_id == self.frame_id {
            OwnedGpuFreshness::ExactAcceptedFrame
        } else if sample.revision == self.revision && sample.route == self.route {
            OwnedGpuFreshness::EarlierSameRevisionAndRoute
        } else {
            OwnedGpuFreshness::Historical
        }
    }

    /// Closed data validation only. The actual owner separately attests
    /// the native sample's provenance at its settled frame boundary.
    pub fn is_valid(self) -> bool {
        if self.frame_id == 0 {
            return false;
        }
        if self.capture_state == OwnedGpuCaptureState::Disabled {
            return self.backend.is_none()
                && self.latest_attempt.is_none()
                && self.latest_calibrated.is_none();
        }
        if self.backend.is_none() {
            return false;
        }
        if self.capture_state == OwnedGpuCaptureState::WaitingForAuto {
            return self.route == OwnedGpuRoute::Original
                && self.latest_attempt.is_none()
                && self.latest_calibrated.is_none();
        }

        if let Some(attempt) = self.latest_attempt {
            if attempt.ordinal >= 64
                || attempt.intended_frame == 0
                || attempt.intended_frame > self.frame_id
                || attempt.accepted.is_some_and(|receipt| {
                    receipt.frame_id != attempt.intended_frame || !self.matches_receipt(receipt)
                })
            {
                return false;
            }
            if self.capture_state == OwnedGpuCaptureState::Retired
                && attempt.outcome == OwnedGpuAttemptOutcome::Pending
            {
                return false;
            }
            if matches!(
                attempt.outcome,
                OwnedGpuAttemptOutcome::Pending
                    | OwnedGpuAttemptOutcome::Calibrated
                    | OwnedGpuAttemptOutcome::Discarded
            ) && !attempt.accepted.is_some_and(|r| r.route.active())
            {
                return false;
            }
            if attempt.outcome == OwnedGpuAttemptOutcome::Calibrated
                && self.latest_calibrated.map(OwnedGpuSample::receipt) != attempt.accepted
            {
                return false;
            }
        }
        if let Some(sample) = self.latest_calibrated {
            let Some(attempt) = self.latest_attempt else {
                return false;
            };
            if !self.matches_receipt(sample.receipt())
                || !sample.route.active()
                || sample.elapsed_ns().is_none()
                || sample.freshness != self.freshness(sample)
                || sample.frame_id > attempt.intended_frame
                || attempt
                    .accepted
                    .is_some_and(|r| sample.revision > r.revision)
                || (sample.frame_id == attempt.intended_frame
                    && (attempt.outcome != OwnedGpuAttemptOutcome::Calibrated
                        || attempt.accepted != Some(sample.receipt())))
            {
                return false;
            }
        }
        true
    }
}

/// A separately versioned optional method, with explicit absence of prior
/// settled data. Unavailability never has a numeric sample or a guessed
/// adapter. The ordinary v1 Metrics reply is not extended.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OwnedGpuObservation {
    Unavailable { reason: OwnedGpuUnavailableReason },
    Settled { snapshot: OwnedGpuSnapshot },
}
impl OwnedGpuObservation {
    pub(super) fn valid_for_reply(self, read_frame: u64, revision: u64) -> bool {
        read_frame != 0
            && match self {
                Self::Unavailable { .. } => true,
                Self::Settled { snapshot } => {
                    snapshot.is_valid()
                        && snapshot.frame_id.checked_add(1) == Some(read_frame)
                        && snapshot.revision == revision
                }
            }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ObservationKind {
    Unavailable,
    Settled,
}
#[derive(Deserialize)]
struct ObservationHeader {
    #[serde(deserialize_with = "enum_string")]
    status: ObservationKind,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UnavailableWire {
    #[serde(rename = "status", deserialize_with = "enum_string")]
    _status: ObservationKind,
    #[serde(deserialize_with = "enum_string")]
    reason: OwnedGpuUnavailableReason,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettledWire {
    #[serde(rename = "status", deserialize_with = "enum_string")]
    _status: ObservationKind,
    snapshot: Box<RawValue>,
}
/// Decode tagged nested objects with their exact raw keys, not a Value map
/// that could collapse duplicate fields.
pub(super) fn decode(raw: &str) -> Result<OwnedGpuObservation, ProtocolError> {
    let header: ObservationHeader = parse_object(raw)?;
    Ok(match header.status {
        ObservationKind::Unavailable => {
            let body: UnavailableWire = parse_object(raw)?;
            OwnedGpuObservation::Unavailable {
                reason: body.reason,
            }
        }
        ObservationKind::Settled => {
            let body: SettledWire = parse_object(raw)?;
            OwnedGpuObservation::Settled {
                snapshot: parse_object(body.snapshot.get())?,
            }
        }
    })
}
