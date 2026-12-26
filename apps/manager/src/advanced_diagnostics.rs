//! Report-local, explicitly requested read-only diagnostic projection. Wire
//! session/request identifiers are correlation inputs, never export fields.
use crate::{runtime_live::BridgeError, state::Target};
use gge_ipc::{
    diagnostics::{Exchange, LabReport, LabUnavailable, RuntimeReport, export_json},
    protocol::{Reply, Request, Response, SessionId},
};
use std::sync::Arc;

/// Opaque allowlist-only bytes. No arbitrary text/path can become an export.
#[derive(Clone, Debug)]
pub(crate) struct ExportBytes(Arc<str>);
impl ExportBytes {
    /// Existing exporter accepts only canonical bytes from the strict imported
    /// owned-lab projection; no path or untrusted source text is retained.
    pub(crate) fn from_imported(report: &gge_ipc::diagnostics::ImportedLabReport) -> Option<Self> {
        Some(Self(
            std::str::from_utf8(report.canonical_bytes()).ok()?.into(),
        ))
    }
    pub(crate) fn text(&self) -> &str {
        &self.0
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}
#[derive(Clone, Debug)]
pub(crate) struct EffectRow {
    pub(crate) id: &'static str,
    pub(crate) requested: bool,
    pub(crate) effective: bool,
}
#[derive(Clone, Debug)]
pub(crate) struct AdvancedReport {
    pub(crate) target: Target,
    pub(crate) status_frame: Option<u64>,
    pub(crate) metrics_frame: Option<u64>,
    pub(crate) submitted_frames: u64,
    pub(crate) cpu_submit_ns: Option<u64>,
    pub(crate) master_requested: bool,
    pub(crate) effects: Vec<EffectRow>,
    export: ExportBytes,
}
impl AdvancedReport {
    pub(crate) fn export(&self) -> ExportBytes {
        self.export.clone()
    }
    pub(crate) fn from_exchanges(
        target: Target,
        status: &(Request, Response),
        capabilities: &(Request, Response),
        metrics: &(Request, Response),
    ) -> Result<Self, BridgeError> {
        let session = SessionId::parse(&target.session).map_err(|_| BridgeError::Invalid)?;
        let revision: u64 = target.revision.parse().map_err(|_| BridgeError::Invalid)?;
        if revision.to_string() != target.revision {
            return Err(BridgeError::Invalid);
        }
        for (request, response) in [status, capabilities, metrics] {
            if request.session() != Some(session) || response.session() != session {
                return Err(BridgeError::SessionMismatch);
            }
            if response.runtime_revision() != revision {
                return Err(BridgeError::Conflict);
            }
        }
        fn exchange(pair: &(Request, Response)) -> Exchange<'_> {
            Exchange {
                request: &pair.0,
                response: &pair.1,
            }
        }
        let report = RuntimeReport::from_owned_reads(
            exchange(status),
            exchange(capabilities),
            exchange(metrics),
        )
        .map_err(|_| BridgeError::Unavailable)?;
        let Reply::Status {
            frame_id: status_frame,
            master_requested,
            ..
        } = status.1.reply()
        else {
            return Err(BridgeError::Unavailable);
        };
        let Reply::Capabilities { effects } = capabilities.1.reply() else {
            return Err(BridgeError::Unavailable);
        };
        let Reply::Metrics {
            frame_id: metrics_frame,
            submitted_frames,
            cpu_submit_ns,
        } = metrics.1.reply()
        else {
            return Err(BridgeError::Unavailable);
        };
        let export = export_json(
            &report,
            &LabReport::unavailable(LabUnavailable::NotCollected),
            None,
        )
        .map_err(|_| BridgeError::Unavailable)?;
        let text = String::from_utf8(export).map_err(|_| BridgeError::Unavailable)?;
        Ok(Self {
            target,
            status_frame: *status_frame,
            metrics_frame: *metrics_frame,
            submitted_frames: *submitted_frames,
            cpu_submit_ns: *cpu_submit_ns,
            master_requested: *master_requested,
            effects: effects
                .iter()
                .map(|row| EffectRow {
                    id: row.effect.as_str(),
                    requested: row.requested,
                    effective: row.effective,
                })
                .collect(),
            export: ExportBytes(text.into()),
        })
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ReportStatus {
    #[default]
    NotRead,
    Collecting,
    Ready,
    CopyRequested,
    Unavailable,
    Choosing,
    Writing,
    Saved,
    Canceled,
    Refused,
    Uncertain,
}
#[derive(Default)]
pub(crate) struct Advanced {
    pub(crate) report: Option<AdvancedReport>,
    pub(crate) status: ReportStatus,
}
impl Advanced {
    pub(crate) fn clear(&mut self, status: ReportStatus) {
        self.report = None;
        self.status = status;
    }
}
#[cfg(test)]
pub(crate) fn fixture_report(target: Target) -> AdvancedReport {
    use gge_ipc::protocol::{Command, RuntimeScope, capability_rows};
    use gge_presets::{BuiltinProfile, Preset};
    let epoch = SessionId::parse(&target.session).unwrap();
    let revision: u64 = target.revision.parse().unwrap();
    let frame = revision.max(1);
    let response = |id, reply| Response::new(id, epoch, revision, reply).unwrap();
    let request = |id, command| Request::new(id, Some(epoch), command).unwrap();
    let preset = Preset::builtin(BuiltinProfile::Natural).unwrap();
    let status = (
        request(1, Command::GetStatus),
        response(
            1,
            Reply::Status {
                scope: RuntimeScope::OwnedHarness,
                frame_id: Some(frame),
                master_requested: preset.master_requested(),
                applied: false,
            },
        ),
    );
    let caps = (
        request(2, Command::GetCapabilities),
        response(
            2,
            Reply::Capabilities {
                effects: capability_rows(&preset),
            },
        ),
    );
    let metrics = (
        request(3, Command::GetMetrics),
        response(
            3,
            Reply::Metrics {
                frame_id: Some(frame),
                submitted_frames: frame,
                cpu_submit_ns: Some(0),
            },
        ),
    );
    AdvancedReport::from_exchanges(target, &status, &caps, &metrics).unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_report_is_allowlist_only_and_preserves_measured_zero() {
        let target = Target {
            session: "0123456789abcdef0123456789abcdef".into(),
            revision: "1".into(),
        };
        let report = fixture_report(target.clone());
        assert_eq!(report.target, target);
        assert_eq!(report.cpu_submit_ns, Some(0));
        assert_eq!(report.effects.len(), 11);
        let export = report.export();
        let value: serde_json::Value = serde_json::from_slice(export.bytes()).unwrap();
        assert_eq!(value["runtime"]["status"], "reported_owned_harness");
        assert_eq!(
            value["runtime"]["observation"]["cpu_submit"]["nanoseconds"],
            "0"
        );
        assert_eq!(value["lab"]["status"], "unavailable");
        assert!(!export.text().contains(&target.session));
        for forbidden in [
            "\"request_id\"",
            "\"session_id\"",
            "\"profile\"",
            "\"path\"",
            "\"config\"",
        ] {
            assert!(!export.text().contains(forbidden), "{forbidden}");
        }
    }
}
