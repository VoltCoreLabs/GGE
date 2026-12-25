//! Bounded ordered raw native-call receipt model. Native adapter supplies actual
//! HRESULT and monotonic boundary samples. No display/presentation inference.
use std::{
    ffi::OsString,
    io::{self, Write},
    sync::atomic::{AtomicU64, Ordering},
};
const MAX_EVENTS: usize = 32;
pub(super) const OCCLUDED: i32 = 0x087a0001;
pub(super) const FIRST: [u32; 2] = [37, 19];
pub(super) const SECOND: [u32; 2] = [83, 41];
pub(super) const PLANNED: u32 = 12;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Driver {
    Warp,
    Hardware,
}
impl Driver {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, &'static str> {
        let mut a = args.into_iter();
        let d = match a.next().as_deref().and_then(|s| s.to_str()) {
            Some("--warp") => Self::Warp,
            Some("--hardware") => Self::Hardware,
            _ => return Err("exactly one --warp or --hardware required"),
        };
        if a.next().is_some() {
            return Err("no other arguments");
        }
        Ok(d)
    }
    fn token(self) -> &'static str {
        match self {
            Self::Warp => "warp",
            Self::Hardware => "hardware",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Metadata {
    pub driver: Driver,
    pub software: bool,
    pub feature_level: &'static str,
    pub vendor: u32,
    pub device: u32,
    pub planned_calls: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stop {
    Complete,
    NativePresentFailure,
    UnexpectedPresentStatus,
    ClockInvalid,
    ResizeFailure,
    ResizeUnexpected,
    ResizeMismatch,
    PreparationFailed,
    HealthFailed,
    Deadline,
    Integrity,
}
impl Stop {
    fn token(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::NativePresentFailure => "present_failed",
            Self::UnexpectedPresentStatus => "unexpected_present_status",
            Self::ClockInvalid => "clock_invalid",
            Self::ResizeFailure => "resize_failed",
            Self::ResizeUnexpected => "unexpected_resize_status",
            Self::ResizeMismatch => "resize_extent_mismatch",
            Self::PreparationFailed => "preparation_failed",
            Self::HealthFailed => "device_health_failed",
            Self::Deadline => "deadline",
            Self::Integrity => "integrity_failure",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Outcome {
    Accepted,
    Occluded,
    Failure,
    Unexpected,
}
impl Outcome {
    fn from_hresult(hr: i32) -> Self {
        match hr {
            0 => Self::Accepted,
            OCCLUDED => Self::Occluded,
            hr if hr < 0 => Self::Failure,
            _ => Self::Unexpected,
        }
    }
    fn token(self) -> &'static str {
        match self {
            Self::Accepted => "accepted_s_ok",
            Self::Occluded => "occluded",
            Self::Failure => "native_failure",
            Self::Unexpected => "unexpected_status",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Ticket {
    owner: u64,
    sequence: u64,
    generation: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PresentRow {
    attempt: u32,
    hr: i32,
    outcome: Outcome,
    start: Option<u128>,
    end: Option<u128>,
    duration: Option<u128>,
    adjacent: Option<u128>,
    clock_valid: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Present(PresentRow),
    Resize {
        requested: [u32; 2],
        observed: Option<[u32; 2]>,
        hr: i32,
        completed: bool,
    },
    SuspendZero,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Row {
    sequence: u64,
    before: u64,
    after: u64,
    extent: [u32; 2],
    event: Event,
}
fn valid_extent(extent: [u32; 2]) -> bool {
    extent.into_iter().all(|v| (1..=16384).contains(&v))
}

pub(super) struct Trace {
    owner: u64,
    generation: u64,
    extent: [u32; 2],
    suspended: bool,
    stopped: Option<Stop>,
    pending: Option<Ticket>,
    previous_accepted: Option<u128>,
    last_end: Option<u128>,
    attempts: u32,
    rows: Vec<Row>,
}
impl Trace {
    pub fn new(extent: [u32; 2]) -> Result<Self, &'static str> {
        if !valid_extent(extent) {
            return Err("invalid initial native extent");
        }
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| "trace owner exhausted")?;
        Ok(Self {
            owner,
            generation: 1,
            extent,
            suspended: false,
            stopped: None,
            pending: None,
            previous_accepted: None,
            last_end: None,
            attempts: 0,
            rows: Vec::with_capacity(MAX_EVENTS),
        })
    }
    fn boundary(&self) -> Result<(), &'static str> {
        if self.stopped.is_some() {
            return Err("trace stopped");
        }
        if self.pending.is_some() {
            return Err("native Present still outstanding");
        }
        if self.rows.len() >= MAX_EVENTS {
            return Err("trace event capacity exhausted");
        }
        Ok(())
    }
    fn sequence(&self) -> u64 {
        self.rows.len() as u64 + 1
    }
    pub fn reserve_present(&mut self, extent: [u32; 2]) -> Result<Ticket, &'static str> {
        self.boundary()?;
        if self.suspended || extent != self.extent {
            return Err("suspended or stale surface cannot Present");
        }
        let ticket = Ticket {
            owner: self.owner,
            sequence: self.sequence(),
            generation: self.generation,
        };
        self.pending = Some(ticket);
        Ok(ticket)
    }
    /// The reserved owner could not prepare the actual backbuffer and never
    /// called Present. Retire this trace without fabricating a native attempt.
    pub fn cancel_before_call(&mut self, ticket: Ticket) -> Result<(), &'static str> {
        if self.pending != Some(ticket) {
            return Err("foreign/stale Present ticket");
        }
        self.pending = None;
        self.abort(Stop::PreparationFailed);
        Ok(())
    }
    pub fn admit_resize(
        &self,
        native_current: [u32; 2],
        requested: [u32; 2],
    ) -> Result<(), &'static str> {
        self.boundary()?;
        if native_current != self.extent || !valid_extent(requested) {
            return Err("invalid/stale resize preparation");
        }
        Ok(())
    }
    pub fn admit_suspend_zero(&self, native_current: [u32; 2]) -> Result<(), &'static str> {
        self.boundary()?;
        if self.suspended || native_current != self.extent {
            return Err("invalid/stale zero-layout preparation");
        }
        Ok(())
    }
    /// A valid reservation precedes the real native call. Complete once with
    /// exactly its actual raw HRESULT and immediately adjacent clock samples.
    /// Even a bad clock retains the real HRESULT but no numeric duration/interval.
    pub fn complete_present(
        &mut self,
        ticket: Ticket,
        start: Option<u128>,
        end: Option<u128>,
        hr: i32,
    ) -> Result<Outcome, &'static str> {
        if self.pending != Some(ticket) {
            return Err("foreign/stale Present ticket");
        }
        let outcome = Outcome::from_hresult(hr);
        let duration = start.zip(end).and_then(|(a, b)| {
            if self.last_end.is_some_and(|last| a < last) {
                None
            } else {
                b.checked_sub(a)
            }
        });
        let clock_valid = duration.is_some();
        let adjacent = if outcome == Outcome::Accepted && clock_valid {
            self.previous_accepted
                .zip(start)
                .and_then(|(a, b)| b.checked_sub(a))
        } else {
            None
        };
        self.previous_accepted = if outcome == Outcome::Accepted && clock_valid {
            start
        } else {
            None
        };
        if clock_valid {
            self.last_end = end;
        }
        self.attempts += 1;
        let sequence = self.sequence();
        self.rows.push(Row {
            sequence,
            before: self.generation,
            after: self.generation,
            extent: self.extent,
            event: Event::Present(PresentRow {
                attempt: self.attempts,
                hr,
                outcome,
                start,
                end,
                duration,
                adjacent,
                clock_valid,
            }),
        });
        self.pending = None;
        self.stopped = if !clock_valid {
            Some(Stop::ClockInvalid)
        } else {
            match outcome {
                Outcome::Failure => Some(Stop::NativePresentFailure),
                Outcome::Unexpected => Some(Stop::UnexpectedPresentStatus),
                _ => None,
            }
        };
        Ok(outcome)
    }
    /// Real zero client extent means no Present or ResizeBuffers(auto-size).
    /// Preserve actual old chain extent and break interval continuity.
    pub fn suspend_zero(&mut self, observed_chain_extent: [u32; 2]) -> Result<(), &'static str> {
        self.admit_suspend_zero(observed_chain_extent)?;
        self.rows.push(Row {
            sequence: self.sequence(),
            before: self.generation,
            after: self.generation,
            extent: self.extent,
            event: Event::SuspendZero,
        });
        self.suspended = true;
        self.previous_accepted = None;
        Ok(())
    }
    /// Exact actual raw ResizeBuffers HRESULT and separately observed extent.
    /// Only S_OK plus matching positive native extent publishes a fresh epoch.
    /// Failure/unknown status/mismatched observation stops, never relabels old.
    pub fn observe_resize(
        &mut self,
        requested: [u32; 2],
        observed: Option<[u32; 2]>,
        hr: i32,
    ) -> Result<(), &'static str> {
        self.admit_resize(self.extent, requested)?;
        let before = self.generation;
        let completed = hr == 0 && observed == Some(requested);
        if completed {
            self.generation = self
                .generation
                .checked_add(1)
                .ok_or("generation exhausted")?;
            self.extent = requested;
            self.suspended = false;
        } else {
            self.stopped = Some(if hr < 0 {
                Stop::ResizeFailure
            } else if hr > 0 {
                Stop::ResizeUnexpected
            } else {
                Stop::ResizeMismatch
            });
        }
        self.rows.push(Row {
            sequence: self.sequence(),
            before,
            after: self.generation,
            extent: self.extent,
            event: Event::Resize {
                requested,
                observed,
                hr,
                completed,
            },
        });
        self.previous_accepted = None;
        Ok(())
    }
    pub fn stop(&self) -> Option<Stop> {
        self.stopped
    }
    pub fn abort(&mut self, stop: Stop) {
        if self.stopped.is_none() {
            self.stopped = Some(stop);
        }
        self.previous_accepted = None;
    }
    pub fn attempts(&self) -> u32 {
        self.attempts
    }
    pub fn write_csv(
        &self,
        out: &mut impl Write,
        meta: Metadata,
        pixel_witnesses: u32,
    ) -> io::Result<()> {
        if self.pending.is_some()
            || meta.software != (meta.driver == Driver::Warp)
            || !matches!(meta.feature_level, "11_0" | "11_1")
            || meta.planned_calls > MAX_EVENTS as u32
            || pixel_witnesses != self.attempts
        {
            return Err(io::Error::other(
                "unsettled trace or inconsistent native metadata",
            ));
        }
        let stop = self
            .stopped
            .ok_or_else(|| io::Error::other("trace has no terminal state"))?;
        if self.attempts > meta.planned_calls
            || (stop == Stop::Complete && self.attempts != meta.planned_calls)
        {
            return Err(io::Error::other("incoherent attempt count"));
        }
        writeln!(
            out,
            "schema,workload,requested_driver,observed_software,feature_level,vendor_id,device_id,planned_present_calls,attempted_present_calls,pixel_witnesses,run_stop,event_sequence,event_kind,surface_generation_before,surface_generation_after,chain_width,chain_height,observed_client_width,observed_client_height,resize_requested_width,resize_requested_height,resize_observed_width,resize_observed_height,present_attempt,present_start_ns,present_end_ns,cpu_present_call_ns,dxgi_hresult,present_outcome,clock_valid,adjacent_accepted_call_start_interval_ns"
        )?;
        fn n<T: ToString>(v: Option<T>) -> String {
            v.map(|v| v.to_string()).unwrap_or_default()
        }
        for row in &self.rows {
            let mut fields = vec![
                "1".to_owned(),
                "owned_hidden_present_calls".to_owned(),
                meta.driver.token().to_owned(),
                meta.software.to_string(),
                meta.feature_level.to_owned(),
                meta.vendor.to_string(),
                meta.device.to_string(),
                meta.planned_calls.to_string(),
                self.attempts.to_string(),
                pixel_witnesses.to_string(),
                stop.token().to_owned(),
                row.sequence.to_string(),
            ];
            let kind = match row.event {
                Event::Present(_) => "present",
                Event::Resize {
                    completed: true, ..
                } => "resize_completed",
                Event::Resize { .. } => "resize_refused",
                Event::SuspendZero => "suspend_zero",
            };
            fields.extend([
                kind.to_owned(),
                row.before.to_string(),
                row.after.to_string(),
                row.extent[0].to_string(),
                row.extent[1].to_string(),
            ]);
            let mut extra = vec![String::new(); 14];
            match row.event {
                Event::Present(p) => {
                    extra[6] = p.attempt.to_string();
                    extra[7] = n(p.start);
                    extra[8] = n(p.end);
                    extra[9] = n(p.duration);
                    extra[10] = p.hr.to_string();
                    extra[11] = p.outcome.token().to_owned();
                    extra[12] = p.clock_valid.to_string();
                    extra[13] = n(p.adjacent);
                }
                Event::Resize {
                    requested,
                    observed,
                    hr,
                    ..
                } => {
                    extra[0] = requested[0].to_string();
                    extra[1] = requested[1].to_string();
                    extra[2] = requested[0].to_string();
                    extra[3] = requested[1].to_string();
                    extra[4] = n(observed.map(|v| v[0]));
                    extra[5] = n(observed.map(|v| v[1]));
                    extra[10] = hr.to_string();
                }
                Event::SuspendZero => {
                    extra[0] = "0".into();
                    extra[1] = "0".into();
                }
            }
            fields.extend(extra);
            writeln!(out, "{}", fields.join(","))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "trace_tests.rs"]
mod tests;
