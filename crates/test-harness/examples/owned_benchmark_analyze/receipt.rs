//! Independent v1 receipt contract. Imported source is always unverified;
//! valid arithmetic does not authenticate its claims or qualify performance.
use std::{fmt, io::Write, str::FromStr};

pub(super) const MAX_INPUT_BYTES: usize = 256 * 1024;
const MAX_LINE_BYTES: usize = 1024;
const MAX_FIELD_BYTES: usize = 128;
const MAX_ROWS: usize = 128;
pub(super) const HEADER: &str = "schema,workload,requested_driver,observed_software,feature_level,vendor_id,device_id,width,height,patch_width,patch_height,patch_rgba_hex,warmup_pairs,planned_pairs,requested_query_slots,poll_after_each_submission,post_pixels_verified,run_stop,paired_valid_gpu,pending_observations,frame,pair,order,mode,background_rgba_hex,patch_x,patch_y,submission,optional_draws,cpu_submit_ns,gpu_status,gpu_start_tick,gpu_end_tick,gpu_frequency_hz,gpu_ns,query_native_status";
const FIELDS: usize = 36;
const META_FIELDS: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Error {
    pub line: usize,
    pub reason: &'static str,
}
impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            out.write_str(self.reason)
        } else {
            write!(out, "line {}: {}", self.line, self.reason)
        }
    }
}
fn err(line: usize, reason: &'static str) -> Error {
    Error { line, reason }
}
fn number<T: FromStr + ToString>(raw: &str, line: usize, reason: &'static str) -> Result<T, Error> {
    let n = raw.parse::<T>().map_err(|_| err(line, reason))?;
    if raw != n.to_string() {
        return Err(err(line, reason));
    }
    Ok(n)
}
fn boolean(raw: &str, line: usize) -> Result<bool, Error> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(err(line, "noncanonical boolean")),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stop {
    Complete,
    Deadline,
    SubmissionFailure,
    DrainTimeout,
    PostflightFailure,
}
#[derive(Clone, Copy)]
struct Meta<'a> {
    fields: [&'a str; META_FIELDS],
    width: u32,
    height: u32,
    pairs: usize,
    slots: usize,
    poll_each: bool,
    software: bool,
    postflight: bool,
    stop: Stop,
    claimed_pairs: usize,
    pending_count: u32,
}
impl<'a> Meta<'a> {
    fn parse(f: &[&'a str; FIELDS], line: usize) -> Result<Self, Error> {
        if f[0] != "1" || f[1] != "owned_patch_reference_copy" {
            return Err(err(line, "unsupported schema/workload"));
        }
        let software = boolean(f[3], line)?;
        if !matches!((f[2], software), ("warp", true) | ("hardware", false))
            || !matches!(f[4], "11_0" | "11_1")
        {
            return Err(err(line, "inconsistent declared adapter/feature level"));
        }
        let _: u32 = number(f[5], line, "invalid vendor id")?;
        let _: u32 = number(f[6], line, "invalid device id")?;
        let width = number(f[7], line, "invalid width")?;
        let height = number(f[8], line, "invalid height")?;
        if !matches!((width, height), (320, 180) | (1920, 1080))
            || f[9] != "17"
            || f[10] != "13"
            || f[11] != "11c73d7b"
            || f[12] != "4"
        {
            return Err(err(line, "unexpected scene/warm-up contract"));
        }
        let pairs: usize = number(f[13], line, "invalid pair count")?;
        if !(4..=64).contains(&pairs) || !pairs.is_multiple_of(2) {
            return Err(err(line, "pair count outside bounded balanced schedule"));
        }
        let slots = number(f[14], line, "invalid query slots")?;
        let poll_each = boolean(f[15], line)?;
        if !matches!((slots, poll_each), (8, true) | (2, false)) || (!poll_each && !software) {
            return Err(err(line, "unknown v1 query schedule"));
        }
        let postflight = boolean(f[16], line)?;
        let stop = match f[17] {
            "complete" => Stop::Complete,
            "submission_deadline" => Stop::Deadline,
            "native_submission_failure" => Stop::SubmissionFailure,
            "query_drain_timeout" => Stop::DrainTimeout,
            "postflight_failure" => Stop::PostflightFailure,
            _ => return Err(err(line, "unknown run stop")),
        };
        if postflight != (stop == Stop::Complete) {
            return Err(err(line, "postflight/stop mismatch"));
        }
        let claimed_pairs = number(f[18], line, "invalid paired GPU count")?;
        if claimed_pairs > pairs {
            return Err(err(line, "paired GPU count exceeds plan"));
        }
        let pending_count = number(f[19], line, "invalid pending-observation count")?;
        Ok(Self {
            fields: f[..META_FIELDS].try_into().expect("fixed schema"),
            width,
            height,
            pairs,
            slots,
            poll_each,
            software,
            postflight,
            stop,
            claimed_pairs,
            pending_count,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Submission {
    Submitted,
    Unacknowledged,
    NotAttempted,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Timing {
    Valid(u128),
    Missing(Missing),
    NotSubmitted,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Missing {
    RingFull,
    Setup,
    Native(i32),
    Unexpected(i32),
    ClockDisjoint,
    ZeroFrequency,
    ReversedTicks,
    DrainTimeout,
    Interrupted,
}
struct Row<'a> {
    fields: [&'a str; FIELDS],
    submission: Submission,
    timing: Timing,
}
impl<'a> Row<'a> {
    fn parse(
        f: [&'a str; FIELDS],
        meta: &Meta<'a>,
        index: usize,
        line: usize,
    ) -> Result<Self, Error> {
        if f[..META_FIELDS] != meta.fields {
            return Err(err(line, "mixed run metadata"));
        }
        // Independent expected pair/frame/order arithmetic and actual source scene.
        let pair = index / 2;
        let order = index % 2;
        let is_off = order == pair % 2;
        let expected_mode = if is_off { "off" } else { "reference_copy" };
        if number::<usize>(f[20], line, "invalid frame")? != index + 1
            || number::<usize>(f[21], line, "invalid pair")? != pair
            || number::<usize>(f[22], line, "invalid pair order")? != order
            || f[23] != expected_mode
        {
            return Err(err(
                line,
                "missing, duplicate, reordered or mismatched frame",
            ));
        }
        let bg = match pair % 3 {
            0 => "c91b37ff",
            1 => "1dab535b",
            _ => "4963ddc1",
        };
        let p = pair as u32;
        let x = (p * 37 + 3) % (meta.width - 17 + 1);
        let y = (p * 23 + 5) % (meta.height - 13 + 1);
        if f[24] != bg
            || number::<u32>(f[25], line, "invalid patch x")? != x
            || number::<u32>(f[26], line, "invalid patch y")? != y
        {
            return Err(err(line, "not the exact matched scene"));
        }
        let submission = match f[27] {
            "submitted" => Submission::Submitted,
            "unacknowledged" => Submission::Unacknowledged,
            "not_attempted" => Submission::NotAttempted,
            _ => return Err(err(line, "unknown submission status")),
        };
        let timing = if submission != Submission::Submitted {
            if f[30] != "not_submitted"
                || !f[28..30].iter().chain(f[31..].iter()).all(|s| s.is_empty())
            {
                return Err(err(
                    line,
                    "unacknowledged or unattempted row contains observed numbers",
                ));
            }
            Timing::NotSubmitted
        } else {
            if f[28] != (if is_off { "0" } else { "1" }) {
                return Err(err(line, "wrong actual optional draw receipt"));
            }
            let _: u128 = number(f[29], line, "invalid CPU-submit ns")?;
            if f[30] == "valid" {
                let begin: u64 = number(f[31], line, "invalid GPU start tick")?;
                let end: u64 = number(f[32], line, "invalid GPU end tick")?;
                let freq: u64 = number(f[33], line, "invalid GPU frequency")?;
                let raw_ns: u128 = number(f[34], line, "invalid GPU nanoseconds")?;
                let delta = end
                    .checked_sub(begin)
                    .ok_or(err(line, "reversed valid timestamp"))?;
                let ns = (u128::from(delta) * 1_000_000_000)
                    .checked_div(u128::from(freq))
                    .ok_or(err(line, "zero valid timestamp frequency"))?;
                if raw_ns != ns || !f[35].is_empty() {
                    return Err(err(line, "invalid calibrated GPU receipt"));
                }
                Timing::Valid(ns)
            } else {
                if !f[31..35].iter().all(|s| s.is_empty()) {
                    return Err(err(line, "missing GPU interval contains timing numbers"));
                }
                let reason = match f[30] {
                    "ring_full" => Missing::RingFull,
                    "query_setup_unavailable" => Missing::Setup,
                    "native_query_failure" => {
                        let hr: i32 = number(f[35], line, "invalid native failure status")?;
                        if hr >= 0 {
                            return Err(err(line, "native failure must be negative"));
                        }
                        Missing::Native(hr)
                    }
                    "unexpected_query_status" => {
                        let hr: i32 = number(f[35], line, "invalid unexpected status")?;
                        if hr <= 1 {
                            return Err(err(line, "S_OK/S_FALSE cannot be unexpected/failure"));
                        }
                        Missing::Unexpected(hr)
                    }
                    "clock_disjoint" => Missing::ClockDisjoint,
                    "zero_frequency" => Missing::ZeroFrequency,
                    "reversed_ticks" => Missing::ReversedTicks,
                    "drain_timeout" => Missing::DrainTimeout,
                    "run_interrupted" => Missing::Interrupted,
                    // Acknowledged owner submission cannot have PassFailed/PassUnwound:
                    // the genuine producer stops before admitting such query rows.
                    _ => return Err(err(line, "unknown or impossible acknowledged query status")),
                };
                if !matches!(reason, Missing::Native(_) | Missing::Unexpected(_))
                    && !f[35].is_empty()
                {
                    return Err(err(line, "unexpected native status payload"));
                }
                Timing::Missing(reason)
            }
        };
        Ok(Self {
            fields: f,
            submission,
            timing,
        })
    }
    fn valid(&self) -> Option<u128> {
        if let Timing::Valid(ns) = self.timing {
            Some(ns)
        } else {
            None
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Summary {
    pub pairs: usize,
    pub submitted: usize,
    pub raw_valid_pairs: usize,
    pub delta_pairs: usize,
}
struct Receipt<'a> {
    meta: Meta<'a>,
    rows: Vec<Row<'a>>,
    summary: Summary,
}
impl<'a> Receipt<'a> {
    fn parse(input: &'a [u8]) -> Result<Self, Error> {
        if input.len() > MAX_INPUT_BYTES {
            return Err(err(0, "CSV exceeds byte limit"));
        }
        if !input.ends_with(b"\n")
            || !input
                .iter()
                .all(|b| matches!(*b, b' '..=b'~' | b'\n' | b'\r'))
        {
            return Err(err(0, "ASCII CSV with final newline required"));
        }
        let text = std::str::from_utf8(input).map_err(|_| err(0, "invalid encoding"))?;
        let crlf = text
            .split_once('\n')
            .is_some_and(|(header, _)| header.ends_with('\r'));
        let clean = |line: &'a str, num: usize| -> Result<&'a str, Error> {
            let line = if crlf {
                line.strip_suffix('\r')
                    .ok_or(err(num, "mixed line endings"))?
            } else {
                line
            };
            if line.contains('\r') || line.len() > MAX_LINE_BYTES {
                return Err(err(num, "invalid or overlong CSV line"));
            }
            Ok(line)
        };
        let mut lines = text.split_terminator('\n');
        if clean(lines.next().ok_or(err(1, "missing header"))?, 1)? != HEADER {
            return Err(err(1, "exact v1 header required"));
        }
        let mut rows = Vec::new();
        let mut meta = None;
        for (index, line) in lines.enumerate() {
            let line_no = index + 2;
            if index >= MAX_ROWS {
                return Err(err(line_no, "too many rows"));
            }
            let fields = clean(line, line_no)?.split(',').collect::<Vec<_>>();
            if fields.len() != FIELDS || fields.iter().any(|field| field.len() > MAX_FIELD_BYTES) {
                return Err(err(line_no, "wrong field count or field limit"));
            }
            let fields: [&str; FIELDS] = fields.try_into().expect("checked field count");
            let metadata = if let Some(meta) = meta.as_ref() {
                meta
            } else {
                meta = Some(Meta::parse(&fields, line_no)?);
                meta.as_ref().expect("parsed")
            };
            if index >= metadata.pairs * 2 {
                return Err(err(line_no, "extra rows beyond exact run"));
            }
            rows.push(Row::parse(fields, metadata, index, line_no)?);
        }
        let meta = meta.ok_or(err(0, "no measurement rows"))?;
        if rows.len() != meta.pairs * 2 {
            return Err(err(0, "truncated planned row set"));
        }
        let summary = Self::validate(&meta, &rows)?;
        Ok(Self {
            meta,
            rows,
            summary,
        })
    }
    fn validate(meta: &Meta<'_>, rows: &[Row<'_>]) -> Result<Summary, Error> {
        let mut submitted = 0;
        let mut unacked = 0;
        let mut prefix_ended = false;
        let mut has_timeout = false;
        let mut has_interrupted = false;
        let mut ring_full = false;
        let mut retired_pending_rows = 0u32;
        let mut native_failure = None;
        let mut retired = None;
        let mut has_setup = false;
        let mut setup_only = true;
        let mut possible_query = false;
        for (i, row) in rows.iter().enumerate() {
            let line = i + 2;
            match row.submission {
                Submission::Submitted if !prefix_ended => submitted += 1,
                Submission::Submitted => {
                    return Err(err(line, "submission after stopped owner boundary"));
                }
                Submission::Unacknowledged if !prefix_ended => {
                    unacked += 1;
                    prefix_ended = true;
                }
                Submission::Unacknowledged => {
                    return Err(err(line, "invalid extra/unordered unacknowledged boundary"));
                }
                Submission::NotAttempted => prefix_ended = true,
            }
            match row.timing {
                Timing::Missing(Missing::Setup) => has_setup = true,
                Timing::Missing(m @ (Missing::Native(_) | Missing::Unexpected(_))) => {
                    if retired.is_some_and(|old| old != m) {
                        return Err(err(line, "retired query suffix changed reason"));
                    }
                    retired = Some(m);
                    native_failure = Some(m);
                    setup_only = false;
                }
                Timing::Missing(Missing::RingFull) => {
                    if i < meta.slots {
                        return Err(err(
                            line,
                            "ring full before requested capacity could be occupied",
                        ));
                    }
                    ring_full = true;
                    setup_only = false;
                }
                Timing::Missing(
                    m @ (Missing::DrainTimeout
                    | Missing::Interrupted
                    | Missing::ClockDisjoint
                    | Missing::ZeroFrequency
                    | Missing::ReversedTicks),
                ) => {
                    if retired.is_some_and(|old| old != m) {
                        return Err(err(line, "query accepted after retired suffix"));
                    }
                    if matches!(m, Missing::DrainTimeout | Missing::Interrupted) {
                        retired = Some(m);
                        retired_pending_rows += 1;
                    }
                    has_timeout |= m == Missing::DrainTimeout;
                    has_interrupted |= m == Missing::Interrupted;
                    setup_only = false;
                    possible_query = true;
                }
                Timing::Valid(_) => {
                    if retired.is_some() {
                        return Err(err(line, "numeric receipt after retired query suffix"));
                    }
                    setup_only = false;
                    possible_query = true;
                }
                Timing::NotSubmitted => {}
            }
        }
        if has_setup && !setup_only {
            return Err(err(0, "query setup failure mixed with native ring rows"));
        }
        let all_native_failure = submitted > 0
            && native_failure.is_some()
            && rows[..submitted].iter().all(|r| {
                matches!(
                    r.timing,
                    Timing::Missing(Missing::Native(_) | Missing::Unexpected(_))
                )
            });
        if meta.pending_count != 0 && !possible_query && native_failure.is_none() {
            return Err(err(0, "pending count without a possible native query"));
        }
        // In the normal schedule every acknowledged recorded interval is
        // followed by exactly one oldest poll. A terminal poll frees a slot;
        // only an observed Pending can grow outstanding occupancy. A full ring
        // therefore requires at least its capacity in cumulative pending polls,
        // and a later retired outstanding suffix requires at least its row count.
        // This is a necessary lower bound, not a reconstruction of actual polls.
        // The deliberate drain-only fixture omits these between-frame polls.
        if meta.poll_each
            && ((ring_full && meta.pending_count < meta.slots as u32)
                || meta.pending_count < retired_pending_rows)
        {
            return Err(err(
                0,
                "pending observations contradict full/retired native ring rows",
            ));
        }
        if !meta.poll_each && !has_setup && !all_native_failure {
            // In the actual two-slot drain-only regression nothing is polled until
            // after submissions. First two can record; all later submissions skip.
            for (i, row) in rows[..submitted].iter().enumerate() {
                if (i >= meta.slots) != matches!(row.timing, Timing::Missing(Missing::RingFull)) {
                    return Err(err(i + 2, "wrong drain-only fixture admission order"));
                }
            }
        }
        let all = submitted == rows.len();
        let valid_stop = match meta.stop {
            Stop::Complete | Stop::PostflightFailure => all && !has_timeout && !has_interrupted,
            Stop::Deadline => !all && unacked == 0 && !has_timeout,
            Stop::SubmissionFailure => unacked == 1 && !has_timeout,
            Stop::DrainTimeout => all && has_timeout && !has_interrupted,
        };
        if !valid_stop {
            return Err(err(
                0,
                "stop reason contradicts ordered submission/query rows",
            ));
        }
        let raw_valid_pairs = rows
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|pair| pair.iter().all(|r| r.valid().is_some()))
            .count();
        if raw_valid_pairs != meta.claimed_pairs {
            return Err(err(0, "declared paired GPU count is incorrect"));
        }
        let delta_pairs = if meta.stop == Stop::Complete && meta.postflight && meta.poll_each {
            raw_valid_pairs
        } else {
            0
        };
        Ok(Summary {
            pairs: meta.pairs,
            submitted,
            raw_valid_pairs,
            delta_pairs,
        })
    }
    fn write(&self, out: &mut impl Write) -> Result<(), Error> {
        let mut header = vec![
            "schema",
            "source_trust",
            "declared_driver",
            "declared_software",
            "declared_feature_level",
            "declared_vendor_id",
            "declared_device_id",
            "width",
            "height",
            "patch_width",
            "patch_height",
            "patch_rgba_hex",
            "warmup_pairs",
            "planned_pairs",
            "requested_query_slots",
            "poll_after_each_submission",
            "declared_post_pixels_verified",
            "run_stop",
            "raw_valid_gpu_pairs",
            "pending_observations",
            "submitted_rows",
            "total_rows",
            "eligible_delta_pairs",
            "pair",
            "first_mode",
            "off_frame",
            "reference_copy_frame",
            "background_rgba_hex",
            "patch_x",
            "patch_y",
        ];
        const TAIL: [&str; 9] = [
            "submission",
            "optional_draws",
            "cpu_submit_ns",
            "gpu_status",
            "gpu_start_tick",
            "gpu_end_tick",
            "gpu_frequency_hz",
            "gpu_ns",
            "query_native_status",
        ];
        let columns = TAIL.map(|field| format!("off_{field}"));
        header.extend(columns.iter().map(String::as_str));
        let columns_on = TAIL.map(|field| format!("reference_copy_{field}"));
        header.extend(columns_on.iter().map(String::as_str));
        header.extend(["pair_qualification", "reference_minus_off_gpu_ns"]);
        writeln!(out, "{}", header.join(",")).map_err(|_| err(0, "output write failed"))?;
        for (pair, rows) in self.rows.as_chunks::<2>().0.iter().enumerate() {
            let (off, on) = if pair.is_multiple_of(2) {
                (&rows[0], &rows[1])
            } else {
                (&rows[1], &rows[0])
            };
            let mut fields = vec!["1".to_owned(), "imported_unverified".to_owned()];
            fields.extend(self.meta.fields[2..].iter().map(|s| (*s).to_string()));
            fields.extend([
                self.summary.submitted.to_string(),
                (self.summary.pairs * 2).to_string(),
                self.summary.delta_pairs.to_string(),
                pair.to_string(),
                rows[0].fields[23].to_string(),
                off.fields[20].to_string(),
                on.fields[20].to_string(),
            ]);
            fields.extend(off.fields[24..27].iter().map(|s| (*s).to_string()));
            fields.extend(
                off.fields[27..]
                    .iter()
                    .chain(on.fields[27..].iter())
                    .map(|s| (*s).to_string()),
            );
            let (qualifier, delta) = if self.meta.stop != Stop::Complete {
                ("run_incomplete", None)
            } else if !self.meta.poll_each {
                ("diagnostic_drain_only", None)
            } else if let (Some(a), Some(b)) = (off.valid(), on.valid()) {
                // Bounds follow u64 tick difference * 1e9; this is a signed
                // arithmetic difference of separately floor-calibrated intervals.
                let a = i128::try_from(a).map_err(|_| err(0, "signed calibration overflow"))?;
                let b = i128::try_from(b).map_err(|_| err(0, "signed calibration overflow"))?;
                (
                    if self.meta.software {
                        "software_lab_arithmetic"
                    } else {
                        "hardware_labelled_arithmetic"
                    },
                    Some(b - a),
                )
            } else {
                ("gpu_pair_unavailable", None)
            };
            fields.push(qualifier.to_string());
            fields.push(delta.map(|v| v.to_string()).unwrap_or_default());
            writeln!(out, "{}", fields.join(",")).map_err(|_| err(0, "output write failed"))?;
        }
        Ok(())
    }
}
pub(super) fn analyze(input: &[u8], out: &mut impl Write) -> Result<Summary, Error> {
    // Entire bounded receipt validated before writing a single output byte.
    let receipt = Receipt::parse(input)?;
    receipt.write(out)?;
    Ok(receipt.summary)
}
