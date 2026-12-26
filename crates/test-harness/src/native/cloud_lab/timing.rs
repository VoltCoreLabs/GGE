//! Explicit raw query receipts. No waits or polling loops in record/poll_frame.
use gge_profiler::{
    Poll, Submission,
    d3d11::{InitError, TimestampRing},
};
use std::{
    collections::BTreeMap,
    fmt::Write,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext;

#[derive(Clone, Copy, Debug)]
enum Row {
    Pending,
    NoDispatch,
    Submission(Submission),
    Terminal(Poll),
    InitUnavailable(InitError),
    NativeUnavailable(i32),
    DrainTimeout,
    Abandoned(i32),
}
struct Pass<'a> {
    ring: Option<TimestampRing<'a>>,
    unavailable: Option<Row>,
    rows: BTreeMap<u64, Row>,
}
impl<'a> Pass<'a> {
    fn new(ctx: &'a ID3D11DeviceContext) -> Self {
        let mut pass = Self::deferred();
        pass.initialize(ctx);
        pass
    }
    fn deferred() -> Self {
        Self {
            ring: None,
            unavailable: None,
            rows: BTreeMap::new(),
        }
    }
    fn initialized(&self) -> bool {
        self.ring.is_some() || self.unavailable.is_some()
    }
    fn initialize(&mut self, ctx: &'a ID3D11DeviceContext) {
        if self.initialized() {
            return;
        }
        // SAFETY: this dedicated lab serializes one context and never opens two disjoint
        // intervals at the same time. Query creation failure is explicit, never a fake zero.
        // Earlier NoDispatch rows, if any, remain untouched.
        match unsafe { TimestampRing::new(ctx, 8) } {
            Ok(r) => self.ring = Some(r),
            Err(e) => self.unavailable = Some(Row::InitUnavailable(e)),
        }
    }
    fn admit(&self, frame: u64) -> Result<(), String> {
        if frame == 0
            || self
                .rows
                .last_key_value()
                .is_some_and(|(&last, _)| frame <= last)
        {
            return Err("duplicate or older cloud profiling frame".into());
        }
        Ok(())
    }
    fn complete(&mut self, frame: u64, poll: Poll) -> Result<(), String> {
        let row = self
            .rows
            .get_mut(&frame)
            .ok_or("query completed unknown frame")?;
        if !matches!(row, Row::Pending) {
            return Err("query completed non-pending frame".into());
        }
        *row = Row::Terminal(poll);
        Ok(())
    }
    fn record<T>(
        &mut self,
        frame: u64,
        work: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        self.admit(frame)?;
        let (result, row) = if let Some(ring) = self.ring.as_mut() {
            let (result, s) = ring.record(frame, |_| work());
            (
                result,
                if s == Submission::Recorded {
                    Row::Pending
                } else {
                    Row::Submission(s)
                },
            )
        } else {
            let row = self
                .unavailable
                .ok_or("missing query availability reason")?;
            (work(), row)
        };
        self.rows.insert(frame, row);
        result
    }
    fn off(&mut self, frame: u64) -> Result<(), String> {
        self.admit(frame)?;
        self.rows.insert(frame, Row::NoDispatch);
        Ok(())
    }
    fn poll(&mut self) -> Result<(), String> {
        let Some(ring) = self.ring.as_mut() else {
            return Ok(());
        };
        let result = ring.poll_oldest();
        match result {
            Poll::Empty => {
                if self.pending() {
                    return Err("query ring empty with pending frame".into());
                }
            }
            Poll::Pending { frame } => {
                if !matches!(self.rows.get(&frame), Some(Row::Pending)) {
                    return Err("query pending unknown or terminal frame".into());
                }
            }
            p @ Poll::Ready(s) => self.complete(s.frame, p)?,
            p @ Poll::Discarded { frame, .. } => self.complete(frame, p)?,
            Poll::Unavailable { hresult, abandoned } => {
                let expected = self
                    .rows
                    .values()
                    .filter(|r| matches!(r, Row::Pending))
                    .count();
                if expected != abandoned {
                    return Err("query quarantine abandoned frame count mismatch".into());
                }
                for row in self.rows.values_mut() {
                    if matches!(row, Row::Pending) {
                        *row = Row::Abandoned(hresult);
                    }
                }
                self.ring = None;
                self.unavailable = Some(Row::NativeUnavailable(hresult));
            }
        }
        Ok(())
    }
    fn pending(&self) -> bool {
        self.rows.values().any(|r| matches!(r, Row::Pending))
    }
    fn timed_out(&mut self) {
        for row in self.rows.values_mut() {
            if matches!(row, Row::Pending) {
                *row = Row::DrainTimeout;
            }
        }
    }
    fn csv(&self, label: &str, driver: &str, out: &mut String) -> Result<(), String> {
        for (&frame, row) in &self.rows {
            let (status, start, end, hz, ns) = match row {
                Row::Terminal(Poll::Ready(s)) => (
                    "valid".to_owned(),
                    s.start_tick.to_string(),
                    s.end_tick.to_string(),
                    s.frequency_hz.to_string(),
                    s.elapsed_ns()
                        .ok_or("invalid calibrated duration")?
                        .to_string(),
                ),
                Row::Terminal(Poll::Discarded { reason, .. }) => (
                    format!("discarded_{reason:?}"),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Row::Submission(s) => (
                    format!("submission_{s:?}"),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Row::NoDispatch => (
                    "no_dispatch".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Row::InitUnavailable(reason) => (
                    format!("queries_init_{reason:?}"),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Row::NativeUnavailable(_) => (
                    "native_queries_unavailable".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Row::Abandoned(_) => (
                    "abandoned_native_query_failure".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Row::DrainTimeout => (
                    "unresolved_teardown_timeout".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                _ => return Err("nonterminal cloud timing row".into()),
            };
            let hresult = match row {
                Row::InitUnavailable(InitError::Native(code))
                | Row::NativeUnavailable(code)
                | Row::Abandoned(code) => format!("{code:#010x}"),
                _ => String::new(),
            };
            writeln!(
                out,
                "{frame},{driver},{label},{status},{start},{end},{hz},{ns},{hresult}"
            )
            .map_err(|_| "format timing row")?;
        }
        Ok(())
    }
}
pub(super) struct Timings<'a> {
    ctx: &'a ID3D11DeviceContext,
    march: Pass<'a>,
    resolve: Pass<'a>,
    eager_teardown: bool,
}
impl<'a> Timings<'a> {
    pub(super) fn new(ctx: &'a ID3D11DeviceContext) -> Self {
        Self {
            ctx,
            march: Pass::new(ctx),
            resolve: Pass::new(ctx),
            eager_teardown: true,
        }
    }
    /// Only the explicit short coverage mode avoids allocating unused native
    /// timestamp rings. The original fixture/capture constructor stays eager.
    pub(super) fn deferred(ctx: &'a ID3D11DeviceContext) -> Self {
        Self {
            ctx,
            march: Pass::deferred(),
            resolve: Pass::deferred(),
            eager_teardown: false,
        }
    }
    pub(super) fn query_initialization_attempted(&self) -> bool {
        self.march.initialized() || self.resolve.initialized()
    }
    pub(super) fn admit_frame(&self, frame: u64) -> Result<(), String> {
        self.march.admit(frame)?;
        self.resolve.admit(frame)
    }
    pub(super) fn poll_frame(&mut self) -> Result<(), String> {
        self.march.poll()?;
        self.resolve.poll()
    }
    pub(super) fn march(
        &mut self,
        frame: u64,
        work: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.march.admit(frame)?;
        self.march.initialize(self.ctx);
        self.march.record(frame, work)
    }
    pub(super) fn resolve(
        &mut self,
        frame: u64,
        work: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.resolve.admit(frame)?;
        self.resolve.initialize(self.ctx);
        self.resolve.record(frame, work)
    }
    pub(super) fn off(&mut self, frame: u64) -> Result<(), String> {
        self.admit_frame(frame)?;
        self.march.off(frame)?;
        self.resolve.off(frame)
    }
    /// A finite explicit evidence-teardown drain; never invokes Flush/sleep to gain a slot on
    /// the render path. Staging-map capture is likewise outside the measured query intervals.
    pub(super) fn finish(
        mut self,
        driver: &str,
        expected_frames: impl Iterator<Item = u64>,
    ) -> Result<String, String> {
        // Preserve the original eager teardown. The explicit deferred coverage
        // mode only needs to submit outstanding measured intervals, not Flush
        // an all-Original run (or a fully drained/unavailable query set).
        if self.eager_teardown || self.march.pending() || self.resolve.pending() {
            // SAFETY: this is the owned serialized context and all cloud passes have ended.
            unsafe {
                self.ctx.Flush();
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while (self.march.pending() || self.resolve.pending()) && Instant::now() < deadline {
            self.poll_frame()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.march.rows.keys().ne(self.resolve.rows.keys())
            || self.march.rows.keys().copied().ne(expected_frames)
        {
            return Err("cloud pass receipt frames disagree with accepted sequence".into());
        }
        self.march.timed_out();
        self.resolve.timed_out();
        let mut csv =
            "frame,driver,pass,status,start_tick,end_tick,frequency_hz,elapsed_ns,native_hresult\n"
                .to_owned();
        self.march.csv("cloud_march", driver, &mut csv)?;
        self.resolve
            .csv("cloud_temporal_resolve", driver, &mut csv)?;
        Ok(csv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_or_older_cannot_execute_work_or_overwrite_terminal_row() {
        let mut p = Pass {
            ring: None,
            unavailable: Some(Row::InitUnavailable(InitError::MissingQuery)),
            rows: BTreeMap::new(),
        };
        p.record(2, || Ok(())).unwrap();
        let mut called = false;
        for frame in [2, 1, 0] {
            assert!(
                p.record(frame, || {
                    called = true;
                    Ok(())
                })
                .is_err()
            );
            assert!(p.off(frame).is_err());
        }
        assert!(!called);
        let s = gge_profiler::Sample {
            frame: 2,
            start_tick: 0,
            end_tick: 1,
            frequency_hz: 100,
        };
        assert!(p.complete(2, Poll::Ready(s)).is_err());
        assert!(p.complete(3, Poll::Ready(s)).is_err());
        p.rows.insert(4, Row::Pending);
        let s = gge_profiler::Sample { frame: 4, ..s };
        assert!(p.complete(4, Poll::Ready(s)).is_ok());
        assert!(p.complete(4, Poll::Ready(s)).is_err());
    }
    #[test]
    fn raw_query_rows_distinguish_calibration_no_work_failure_and_timeout() {
        let mut p = Pass {
            ring: None,
            unavailable: Some(Row::NativeUnavailable(-17)),
            rows: BTreeMap::new(),
        };
        p.rows.insert(
            1,
            Row::Terminal(Poll::Ready(gge_profiler::Sample {
                frame: 1,
                start_tick: 10,
                end_tick: 15,
                frequency_hz: 1000,
            })),
        );
        p.rows.insert(2, Row::NoDispatch);
        p.rows
            .insert(3, Row::InitUnavailable(InitError::Native(-42)));
        p.rows.insert(4, Row::Abandoned(-17));
        p.record(5, || Ok(())).unwrap();
        p.rows.insert(6, Row::Pending);
        p.timed_out();
        let mut csv = String::new();
        p.csv("march", "warp", &mut csv).unwrap();
        let rows: Vec<_> = csv.lines().collect();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0], "1,warp,march,valid,10,15,1000,5000000,");
        assert_eq!(rows[1], "2,warp,march,no_dispatch,,,,,");
        assert!(rows[2].contains("queries_init_Native(-42),,,,,0xffffffd6"));
        assert!(rows[3].contains("abandoned_native_query_failure,,,,,0xffffffef"));
        assert!(rows[4].contains("native_queries_unavailable,,,,,0xffffffef"));
        assert!(rows[5].contains("unresolved_teardown_timeout,,,,,"));
    }
}
