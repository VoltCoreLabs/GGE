//! Bounded exact matched schedule and receipt collector. Timings are never synthesized.
use gge_profiler::{Discard, Poll, Sample, Submission};
use std::{
    collections::VecDeque,
    io::{self, Write},
};

pub(super) const WARMUP_PAIRS: u16 = 4;
pub(super) const MAX_PAIRS: u16 = 64;
pub(super) const PATCH: [u32; 2] = [17, 13];
pub(super) const PATCH_COLOR: [u8; 4] = [17, 199, 61, 123];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Driver {
    Warp,
    Hardware,
}
impl Driver {
    pub(super) fn token(self) -> &'static str {
        match self {
            Self::Warp => "warp",
            Self::Hardware => "hardware",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Config {
    pub driver: Driver,
    pub pairs: u16,
    pub extent: [u32; 2],
}
impl Config {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, &'static str> {
        let mut args = args.into_iter();
        let (mut driver, mut pairs, mut extent) = (None, None, None);
        const USAGE: &str = "expected exactly --warp or --hardware [--pairs even 4..64] [--extent 320x180|1920x1080]";
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--warp" | "--hardware" if driver.is_none() => {
                    driver = Some(if arg == "--warp" {
                        Driver::Warp
                    } else {
                        Driver::Hardware
                    });
                }
                "--pairs" if pairs.is_none() => {
                    let raw = args.next().ok_or(USAGE)?;
                    let n: u16 = raw.parse().map_err(|_| USAGE)?;
                    if !(4..=MAX_PAIRS).contains(&n) || !n.is_multiple_of(2) || raw != n.to_string()
                    {
                        return Err(USAGE);
                    }
                    pairs = Some(n);
                }
                "--extent" if extent.is_none() => {
                    extent = Some(match args.next().ok_or(USAGE)?.as_str() {
                        "320x180" => [320, 180],
                        "1920x1080" => [1920, 1080],
                        _ => return Err(USAGE),
                    });
                }
                _ => return Err(USAGE),
            }
        }
        Ok(Self {
            driver: driver.ok_or(USAGE)?,
            pairs: pairs.unwrap_or(16),
            extent: extent.unwrap_or([320, 180]),
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Off,
    ReferenceCopy,
}
impl Mode {
    pub fn token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ReferenceCopy => "reference_copy",
        }
    }
    pub fn draws(self) -> u8 {
        u8::from(self == Self::ReferenceCopy)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Case {
    pub frame: u64,
    pub pair: u16,
    pub order: u8,
    pub mode: Mode,
}
impl Case {
    fn at(index: usize) -> Self {
        let pair = (index / 2) as u16;
        let order = (index % 2) as u8;
        let mode = if u16::from(order) == pair % 2 {
            Mode::Off
        } else {
            Mode::ReferenceCopy
        };
        Self {
            frame: index as u64 + 1,
            pair,
            order,
            mode,
        }
    }
}
/// Exact same scene for both members of a pair, with a different moving patch/input
/// for adjacent pairs. The scene uses ordinary encoded UNORM bytes, not HDR/GTA.
pub(super) fn scene(pair: u16, extent: [u32; 2]) -> ([u8; 4], [u32; 2]) {
    let p = u32::from(pair);
    let color = match p % 3 {
        0 => [201, 27, 55, 255],
        1 => [29, 171, 83, 91],
        _ => [73, 99, 221, 193],
    };
    (
        color,
        [
            ((p * 37 + 3) % (extent[0] - PATCH[0] + 1)),
            ((p * 23 + 5) % (extent[1] - PATCH[1] + 1)),
        ],
    )
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Metadata {
    pub software: bool,
    pub feature_level: &'static str,
    pub vendor: u32,
    pub device: u32,
    pub requested_query_slots: usize,
    pub poll_after_each_submission: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Missing {
    RingFull,
    QuerySetup,
    NativeFailure(i32),
    UnexpectedStatus(i32),
    ClockDisjoint,
    ZeroFrequency,
    ReversedTicks,
    PassFailed,
    PassUnwound,
    DrainTimeout,
    Interrupted,
}
impl Missing {
    fn token(self) -> &'static str {
        match self {
            Self::RingFull => "ring_full",
            Self::QuerySetup => "query_setup_unavailable",
            Self::NativeFailure(_) => "native_query_failure",
            Self::UnexpectedStatus(_) => "unexpected_query_status",
            Self::ClockDisjoint => "clock_disjoint",
            Self::ZeroFrequency => "zero_frequency",
            Self::ReversedTicks => "reversed_ticks",
            Self::PassFailed => "pass_failed",
            Self::PassUnwound => "pass_unwound",
            Self::DrainTimeout => "drain_timeout",
            Self::Interrupted => "run_interrupted",
        }
    }
    fn native_status(self) -> Option<i32> {
        match self {
            Self::NativeFailure(hr) | Self::UnexpectedStatus(hr) => Some(hr),
            _ => None,
        }
    }
    pub fn native(hr: i32) -> Self {
        if hr < 0 {
            Self::NativeFailure(hr)
        } else {
            Self::UnexpectedStatus(hr)
        }
    }
}
impl From<Discard> for Missing {
    fn from(value: Discard) -> Self {
        match value {
            Discard::ClockDisjoint => Self::ClockDisjoint,
            Discard::ZeroFrequency => Self::ZeroFrequency,
            Discard::ReversedTicks => Self::ReversedTicks,
            Discard::PassFailed => Self::PassFailed,
            Discard::PassUnwound => Self::PassUnwound,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Timing {
    Pending,
    Valid(Sample),
    Missing(Missing),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    NotAttempted,
    Unacknowledged,
    Submitted {
        cpu_ns: u128,
        draws: u8,
        timing: Timing,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Row {
    case: Case,
    state: State,
}
pub(super) struct Ledger {
    config: Config,
    rows: Vec<Row>,
    next: usize,
    pending: VecDeque<usize>,
    query_failure: Option<Missing>,
    pending_observations: u32,
}
impl Ledger {
    pub fn new(config: Config, query_failure: Option<Missing>) -> Self {
        let rows = (0..usize::from(config.pairs) * 2)
            .map(|i| Row {
                case: Case::at(i),
                state: State::NotAttempted,
            })
            .collect();
        Self {
            config,
            rows,
            next: 0,
            pending: VecDeque::with_capacity(32),
            query_failure,
            pending_observations: 0,
        }
    }
    pub fn next_case(&self) -> Option<Case> {
        self.rows.get(self.next).map(|row| row.case)
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn submitted(
        &mut self,
        case: Case,
        cpu_ns: u128,
        draws: u8,
        sample: Submission,
    ) -> Result<(), &'static str> {
        if self.next_case() != Some(case) || draws != case.mode.draws() {
            return Err("invalid owner submission provenance");
        }
        let timing = match sample {
            Submission::Recorded if self.query_failure.is_none() && self.pending.len() < 32 => {
                self.pending.push_back(self.next);
                Timing::Pending
            }
            Submission::SkippedFull if self.query_failure.is_none() => {
                Timing::Missing(Missing::RingFull)
            }
            Submission::Unavailable if self.query_failure.is_some() => {
                Timing::Missing(self.query_failure.expect("checked"))
            }
            _ => return Err("invalid query admission provenance"),
        };
        self.rows[self.next].state = State::Submitted {
            cpu_ns,
            draws,
            timing,
        };
        self.next += 1;
        Ok(())
    }
    pub fn unacknowledged(&mut self, case: Case) -> Result<(), &'static str> {
        if self.next_case() != Some(case) {
            return Err("invalid failed submission provenance");
        }
        self.rows[self.next].state = State::Unacknowledged;
        // Stop the run on a failed owner boundary; remaining rows stay planned,
        // not retried or silently promoted to a new measurement.
        self.next = self.rows.len();
        Ok(())
    }
    fn settle(&mut self, frame: u64, timing: Timing) -> Result<(), &'static str> {
        let i = *self.pending.front().ok_or("unexpected terminal query")?;
        let Row {
            case,
            state:
                State::Submitted {
                    cpu_ns,
                    draws,
                    timing: Timing::Pending,
                },
        } = self.rows[i]
        else {
            return Err("query for unacknowledged row");
        };
        if case.frame != frame {
            return Err("out-of-order query receipt");
        }
        self.rows[i].state = State::Submitted {
            cpu_ns,
            draws,
            timing,
        };
        self.pending.pop_front();
        Ok(())
    }
    /// A native poll must correlate to the exact outstanding oldest acknowledged
    /// frame; unknown/replayed or malformed numeric receipts never enter the report.
    pub fn poll(&mut self, observation: Poll) -> Result<(), &'static str> {
        match observation {
            Poll::Empty if self.pending.is_empty() => Ok(()),
            Poll::Pending { frame }
                if self
                    .pending
                    .front()
                    .is_some_and(|&i| self.rows[i].case.frame == frame) =>
            {
                self.pending_observations = self
                    .pending_observations
                    .checked_add(1)
                    .ok_or("poll counter exhausted")?;
                Ok(())
            }
            Poll::Ready(sample) if sample.elapsed_ns().is_some() => {
                self.settle(sample.frame, Timing::Valid(sample))
            }
            Poll::Discarded { frame, reason } => self.settle(frame, Timing::Missing(reason.into())),
            Poll::Unavailable { hresult, abandoned }
                if abandoned == self.pending.len() && self.query_failure.is_none() =>
            {
                let missing = Missing::native(hresult);
                self.query_failure = Some(missing);
                self.retire_pending(missing)
            }
            _ => Err("unmatched or invalid native poll"),
        }
    }
    pub fn retire_pending(&mut self, missing: Missing) -> Result<(), &'static str> {
        while let Some(&i) = self.pending.front() {
            self.settle(self.rows[i].case.frame, Timing::Missing(missing))?;
        }
        Ok(())
    }
    pub fn submissions_complete(&self) -> bool {
        self.rows
            .iter()
            .all(|row| matches!(row.state, State::Submitted { .. }))
    }
    pub fn matched_pairs(&self) -> usize {
        self.rows
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|pair| {
                pair.iter().all(|r| {
                    matches!(
                        r.state,
                        State::Submitted {
                            timing: Timing::Valid(_),
                            ..
                        }
                    )
                })
            })
            .count()
    }
    pub fn write_csv(
        &self,
        out: &mut impl Write,
        meta: Metadata,
        post_pixels_verified: bool,
        stop: &'static str,
    ) -> io::Result<()> {
        if !self.pending.is_empty()
            || meta.software != (self.config.driver == Driver::Warp)
            || !matches!(meta.feature_level, "11_0" | "11_1")
            || !(1..=32).contains(&meta.requested_query_slots)
        {
            return Err(io::Error::other(
                "unsettled report or inconsistent actual adapter",
            ));
        }
        writeln!(
            out,
            "schema,workload,requested_driver,observed_software,feature_level,vendor_id,device_id,width,height,patch_width,patch_height,patch_rgba_hex,warmup_pairs,planned_pairs,requested_query_slots,poll_after_each_submission,post_pixels_verified,run_stop,paired_valid_gpu,pending_observations,frame,pair,order,mode,background_rgba_hex,patch_x,patch_y,submission,optional_draws,cpu_submit_ns,gpu_status,gpu_start_tick,gpu_end_tick,gpu_frequency_hz,gpu_ns,query_native_status"
        )?;
        for row in &self.rows {
            let (bg, [x, y]) = scene(row.case.pair, self.config.extent);
            let (submission, draws, cpu, status, start, end, hz, ns, native) = match row.state {
                State::NotAttempted => (
                    "not_attempted",
                    String::new(),
                    String::new(),
                    "not_submitted",
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                State::Unacknowledged => (
                    "unacknowledged",
                    String::new(),
                    String::new(),
                    "not_submitted",
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                State::Submitted {
                    cpu_ns,
                    draws,
                    timing: Timing::Valid(s),
                } => (
                    "submitted",
                    draws.to_string(),
                    cpu_ns.to_string(),
                    "valid",
                    s.start_tick.to_string(),
                    s.end_tick.to_string(),
                    s.frequency_hz.to_string(),
                    s.elapsed_ns().expect("validated receipt").to_string(),
                    String::new(),
                ),
                State::Submitted {
                    cpu_ns,
                    draws,
                    timing: Timing::Missing(m),
                } => (
                    "submitted",
                    draws.to_string(),
                    cpu_ns.to_string(),
                    m.token(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    m.native_status().map(|n| n.to_string()).unwrap_or_default(),
                ),
                State::Submitted {
                    timing: Timing::Pending,
                    ..
                } => return Err(io::Error::other("unsettled query in report")),
            };
            writeln!(
                out,
                "1,owned_patch_reference_copy,{},{},{},{},{},{},{},{},{},{:02x}{:02x}{:02x}{:02x},{},{},{},{},{},{},{},{},{},{},{},{},{:02x}{:02x}{:02x}{:02x},{x},{y},{submission},{draws},{cpu},{status},{start},{end},{hz},{ns},{native}",
                self.config.driver.token(),
                meta.software,
                meta.feature_level,
                meta.vendor,
                meta.device,
                self.config.extent[0],
                self.config.extent[1],
                PATCH[0],
                PATCH[1],
                PATCH_COLOR[0],
                PATCH_COLOR[1],
                PATCH_COLOR[2],
                PATCH_COLOR[3],
                WARMUP_PAIRS,
                self.config.pairs,
                meta.requested_query_slots,
                meta.poll_after_each_submission,
                post_pixels_verified,
                stop,
                self.matched_pairs(),
                self.pending_observations,
                row.case.frame,
                row.case.pair,
                row.case.order,
                row.case.mode.token(),
                bg[0],
                bg[1],
                bg[2],
                bg[3]
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &[&str]) -> Result<Config, &'static str> {
        Config::parse(args.iter().map(|x| x.to_string()))
    }
    fn config() -> Config {
        parse(&["--warp", "--pairs", "4"]).unwrap()
    }
    fn meta() -> Metadata {
        Metadata {
            software: true,
            feature_level: "11_0",
            vendor: 0x1414,
            device: 0x8c,
            requested_query_slots: 8,
            poll_after_each_submission: true,
        }
    }
    fn sample(frame: u64) -> Sample {
        Sample {
            frame,
            start_tick: u64::MAX - 9,
            end_tick: u64::MAX,
            frequency_hz: 3_000_000,
        }
    }
    fn admit(ledger: &mut Ledger, admission: Submission) -> Case {
        let case = ledger.next_case().unwrap();
        ledger
            .submitted(case, 123, case.mode.draws(), admission)
            .unwrap();
        case
    }
    #[test]
    fn cli_exact_and_balanced_matched_scene() {
        assert_eq!(
            parse(&["--hardware", "--extent", "1920x1080"])
                .unwrap()
                .extent,
            [1920, 1080]
        );
        for args in [
            vec![],
            vec!["--warp", "--hardware"],
            vec!["--warp", "--pairs", "3"],
            vec!["--warp", "--pairs", "65"],
            vec!["--warp", "--pairs", "04"],
            vec!["--warp", "--pairs", "4", "--pairs", "6"],
            vec!["--warp", "--extent", "1x1"],
            vec!["--warp", "--anything"],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
        let c = config();
        assert_ne!(scene(0, c.extent).0, PATCH_COLOR);
        let ledger = Ledger::new(c, None);
        for (pair, rows) in ledger.rows.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(rows[0].case.pair, rows[1].case.pair);
            assert_ne!(rows[0].case.mode, rows[1].case.mode);
            assert_eq!(
                rows[0].case.mode,
                if pair % 2 == 0 {
                    Mode::Off
                } else {
                    Mode::ReferenceCopy
                }
            );
            assert_eq!(
                scene(rows[0].case.pair, c.extent),
                scene(rows[1].case.pair, c.extent)
            );
            assert_ne!(
                scene(rows[0].case.pair, c.extent),
                scene(rows[0].case.pair + 1, c.extent)
            );
            assert_eq!(rows[0].case.frame, 2 * pair as u64 + 1);
            assert_eq!(rows[1].case.frame, 2 * pair as u64 + 2);
        }
        for extent in [[320, 180], [1920, 1080]] {
            for pair in 0..MAX_PAIRS + WARMUP_PAIRS + 4 {
                let (_, p) = scene(pair, extent);
                assert!(p[0] + PATCH[0] <= extent[0] && p[1] + PATCH[1] <= extent[1]);
            }
        }
    }
    #[test]
    fn exact_oldest_receipts_invalid_reordered_and_unacknowledged_never_numeric() {
        let mut ledger = Ledger::new(config(), None);
        let first = admit(&mut ledger, Submission::Recorded);
        let second = admit(&mut ledger, Submission::Recorded);
        assert!(ledger.poll(Poll::Ready(sample(second.frame))).is_err());
        assert!(
            ledger
                .poll(Poll::Ready(Sample {
                    frequency_hz: 0,
                    ..sample(first.frame)
                }))
                .is_err()
        );
        assert!(
            ledger
                .poll(Poll::Pending {
                    frame: second.frame
                })
                .is_err()
        );
        assert!(ledger.poll(Poll::Empty).is_err());
        assert!(
            ledger
                .poll(Poll::Unavailable {
                    hresult: -1,
                    abandoned: 1
                })
                .is_err()
        );
        ledger.poll(Poll::Pending { frame: first.frame }).unwrap();
        ledger.poll(Poll::Ready(sample(first.frame))).unwrap();
        assert!(ledger.poll(Poll::Ready(sample(first.frame))).is_err());
        ledger
            .poll(Poll::Discarded {
                frame: second.frame,
                reason: Discard::ClockDisjoint,
            })
            .unwrap();
        let third = admit(&mut ledger, Submission::Recorded);
        assert_eq!(ledger.pending_count(), 1);
        let fourth = ledger.next_case().unwrap();
        assert!(
            ledger
                .submitted(fourth, 0, 1 - fourth.mode.draws(), Submission::Recorded)
                .is_err()
        );
        ledger.unacknowledged(fourth).unwrap();
        assert_eq!(ledger.next_case(), None);
        assert!(ledger.poll(Poll::Ready(sample(fourth.frame))).is_err());
        ledger.retire_pending(Missing::Interrupted).unwrap();
        assert!(matches!(
            ledger.rows[(third.frame - 1) as usize].state,
            State::Submitted {
                timing: Timing::Missing(Missing::Interrupted),
                ..
            }
        ));
        assert_eq!(ledger.matched_pairs(), 0);
        let mut csv = Vec::new();
        ledger
            .write_csv(&mut csv, meta(), false, "native_submission_failure")
            .unwrap();
        let text = String::from_utf8(csv).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 9);
        let fields = lines[0].split(',').collect::<Vec<_>>();
        assert_eq!(fields.len(), 36);
        let get = |line: usize, key: &str| {
            let row = lines[line].split(',').collect::<Vec<_>>();
            assert_eq!(row.len(), fields.len());
            row[fields.iter().position(|&x| x == key).unwrap()]
        };
        assert_eq!(get(1, "gpu_ns"), "3000");
        assert_eq!(get(1, "cpu_submit_ns"), "123");
        assert_eq!(get(1, "requested_driver"), "warp");
        assert_eq!(get(1, "observed_software"), "true");
        assert_eq!(get(1, "feature_level"), "11_0");
        assert_eq!(get(2, "gpu_status"), "clock_disjoint");
        assert_eq!(get(3, "gpu_status"), "run_interrupted");
        for line in 2..lines.len() {
            for field in [
                "gpu_ns",
                "gpu_start_tick",
                "gpu_end_tick",
                "gpu_frequency_hz",
            ] {
                assert_eq!(get(line, field), "");
            }
        }
        assert_eq!(get(4, "submission"), "unacknowledged");
        assert_eq!(get(4, "cpu_submit_ns"), "");
        assert_eq!(get(5, "submission"), "not_attempted");
    }
    #[test]
    fn full_ring_and_quarantine_preserve_cpu_and_all_rows() {
        let mut ledger = Ledger::new(config(), None);
        let first = admit(&mut ledger, Submission::Recorded);
        let second = admit(&mut ledger, Submission::Recorded);
        ledger.poll(Poll::Ready(sample(first.frame))).unwrap();
        ledger.poll(Poll::Ready(sample(second.frame))).unwrap();
        admit(&mut ledger, Submission::SkippedFull);
        admit(&mut ledger, Submission::Recorded);
        ledger
            .poll(Poll::Unavailable {
                hresult: -42,
                abandoned: 1,
            })
            .unwrap();
        for _ in 4..8 {
            admit(&mut ledger, Submission::Unavailable);
        }
        assert!(ledger.submissions_complete());
        assert_eq!(ledger.matched_pairs(), 1);
        let mut csv = Vec::new();
        ledger
            .write_csv(&mut csv, meta(), true, "complete")
            .unwrap();
        let text = String::from_utf8(csv).unwrap();
        assert_eq!(text.matches(",native_query_failure,,,,,-42").count(), 5);
        assert_eq!(text.matches(",ring_full,,,,,").count(), 1);
        assert!(
            ledger
                .write_csv(
                    &mut Vec::new(),
                    Metadata {
                        software: false,
                        ..meta()
                    },
                    true,
                    "complete"
                )
                .is_err()
        );
        let mut pending = Ledger::new(config(), None);
        admit(&mut pending, Submission::Recorded);
        assert!(
            pending
                .write_csv(&mut Vec::new(), meta(), false, "complete")
                .is_err()
        );
        pending.retire_pending(Missing::DrainTimeout).unwrap();
        assert!(matches!(
            pending.rows[0].state,
            State::Submitted {
                timing: Timing::Missing(Missing::DrainTimeout),
                ..
            }
        ));
        let mut unsupported = Ledger::new(config(), Some(Missing::QuerySetup));
        admit(&mut unsupported, Submission::Unavailable);
        assert!(matches!(
            unsupported.rows[0].state,
            State::Submitted {
                timing: Timing::Missing(Missing::QuerySetup),
                ..
            }
        ));
        assert_eq!(Missing::native(7), Missing::UnexpectedStatus(7));
    }
}
