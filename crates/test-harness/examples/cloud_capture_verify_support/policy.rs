//! Strict consistency verifier for the exact existing owned P06.1 capture schema.
//! Imported reports are not authenticated GPU execution or physical acceptance.
use crate::cloud_scene::{self, CaptureKind};
use gge_shader_pack::{
    cloud::{
        MAX_DISTANCE,
        temporal::{self, Action, Frame, Quality},
    },
    sha256_hex,
};
use std::collections::BTreeMap;

pub(crate) const FRAMES: usize = cloud_scene::CAPTURE_FRAMES as usize;
pub(crate) const PIXELS: usize =
    (cloud_scene::CAPTURE_EXTENT[0] * cloud_scene::CAPTURE_EXTENT[1]) as usize;
pub(crate) const RAW_BYTES: usize = PIXELS * 16;
pub(crate) const PNG_LIMIT: usize = 512 * 1024;
pub(crate) const REPORT_LIMIT: usize = 2 * 1024 * 1024;
pub(crate) const FRAME_HEADER: &str = "tick,denominator,frame,generation,width,height,seed,weather_from,weather_to,weather_fraction,coverage,gain,feather,taper,wind_x_mps,wind_z_mps,cam_x,cam_y,cam_z,right_x,right_y,right_z,up_x,up_y,up_z,forward_x,forward_y,forward_z,tan_half_fov_x,tan_half_fov_y,steps,cut,history,reused_pixels,shifted_history_pixels,changed_cloud_pixels,opaque_pixels,dispatches,raw_sha256,png_sha256";
pub(crate) const QUERY_HEADER: &str =
    "frame,driver,pass,status,start_tick,end_tick,frequency_hz,elapsed_ns,native_hresult";
type R<T> = Result<T, String>;
#[derive(Clone, Debug)]
pub(crate) struct Bundle<'a> {
    pub manifest: &'a [u8],
    pub march: &'a [u8],
    pub resolve: &'a [u8],
}
#[derive(Clone, Debug)]
pub(crate) struct Info {
    pub driver: String,
    pub adapter: String,
    pub vendor: u32,
    pub device: u32,
    pub subsys: u32,
    pub revision: u32,
    pub feature: u32,
    pub quality: Quality,
    pub kind: CaptureKind,
}
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub frame: Frame,
    pub reused: u64,
    pub shifted: u64,
    pub changed: u64,
    pub opaque: u64,
    pub raw_hash: String,
    pub png_hash: String,
}
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Queries {
    pub valid: [usize; 2],
    pub unavailable: [usize; 2],
    pub no_dispatch: [usize; 2],
}
#[derive(Debug)]
pub(crate) struct Report {
    pub info: Info,
    pub frames: Vec<Row>,
    pub queries: Queries,
    pub total_reused: u64,
    pub total_changed: u64,
    pub total_opaque: u64,
}
fn err(s: &str) -> String {
    s.to_owned()
}
fn ascii_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|v| v.is_ascii_digit() || matches!(v, b'a'..=b'f'))
}
fn number<T: std::str::FromStr + ToString>(v: &str) -> R<T> {
    let n = v
        .parse::<T>()
        .map_err(|_| err("invalid canonical number"))?;
    if n.to_string() != v {
        return Err(err("noncanonical number"));
    }
    Ok(n)
}
fn text(bytes: &[u8]) -> R<&str> {
    if bytes.is_empty() || bytes.len() > REPORT_LIMIT {
        return Err(err("report byte bound"));
    }
    let s = std::str::from_utf8(bytes).map_err(|_| err("invalid report UTF-8"))?;
    if !s.ends_with('\n') || s.contains('\r') || s.contains('\0') {
        return Err(err("noncanonical line endings"));
    }
    Ok(s)
}
fn ordered_fields<'a>(s: &'a str, keys: &[&str], sep: char) -> R<BTreeMap<&'a str, &'a str>> {
    let mut m = BTreeMap::new();
    let mut lines = s.lines();
    for &key in keys {
        let line = lines
            .next()
            .ok_or_else(|| err("missing fixed report field"))?;
        let (k, v) = line
            .split_once(sep)
            .ok_or_else(|| err("invalid report field"))?;
        if k != key || v.is_empty() || m.insert(k, v).is_some() {
            return Err(err("unknown/reordered/duplicate report field"));
        }
    }
    if lines.next().is_some() {
        return Err(err("unexpected trailing report fields"));
    }
    Ok(m)
}
fn quoted_adapter(s: &str) -> R<String> {
    let s = s
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .ok_or_else(|| err("adapter must be quoted CSV field"))?;
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '"' && chars.next() != Some('"') {
            return Err(err("malformed adapter CSV quoting"));
        }
        if c.is_control() {
            return Err(err("invalid adapter text"));
        }
        out.push(c);
    }
    if out.is_empty() || out.len() > 512 {
        return Err(err("invalid adapter length"));
    }
    Ok(out)
}
pub(crate) fn parse_info(meta: &[u8], bundle: &Bundle<'_>) -> R<Info> {
    const KEYS: [&str; 32] = [
        "scope",
        "driver",
        "adapter",
        "vendor_id",
        "device_id",
        "subsys_id",
        "revision",
        "software_adapter",
        "feature_level",
        "frame_count",
        "timebase_hz",
        "sequence_duration_seconds",
        "width",
        "height",
        "raw_format",
        "png_format",
        "manifest_sha256",
        "march_sha256",
        "resolve_sha256",
        "quality_steps",
        "wall_capture_ms",
        "wall_time_is_not_gpu_FPS",
        "package_version",
        "box_min_m",
        "box_max_m",
        "extinction_per_m",
        "variation",
        "noise_cells_per_m",
        "sun_direction",
        "sun_radiance_linear",
        "ambient_linear",
        "anisotropy",
    ];
    let t = text(meta)?
        .strip_suffix('\n')
        .ok_or_else(|| err("capture metadata terminal blank line absent"))?;
    // The existing writer has exactly one final blank line.
    if !t.ends_with('\n') {
        return Err(err("capture metadata terminal blank line absent"));
    }
    let kind = match t.lines().next() {
        Some("scope,owned_synthetic_cloud_not_game") => CaptureKind::Original,
        Some(line) if line.strip_prefix("scope,") == Some(cloud_scene::LIGHT_CYCLE_ID) => {
            CaptureKind::LightCycle
        }
        _ => return Err(err("unknown exact cloud capture schema")),
    };
    let mut keys = KEYS.to_vec();
    let (sun_key, radiance_key, ambient_key) = match kind {
        CaptureKind::Original => ("sun_direction", "sun_radiance_linear", "ambient_linear"),
        CaptureKind::LightCycle => {
            keys[28..31].copy_from_slice(&[
                "initial_sun_direction",
                "initial_sun_radiance_linear",
                "initial_ambient_linear",
            ]);
            keys.push("timeline");
            (
                "initial_sun_direction",
                "initial_sun_radiance_linear",
                "initial_ambient_linear",
            )
        }
    };
    let v = ordered_fields(t, &keys, ',')?;
    if kind == CaptureKind::LightCycle && v["timeline"] != cloud_scene::LIGHT_CYCLE_ID {
        return Err(err("unknown exact authored light-cycle timeline"));
    }
    let driver = v["driver"];
    let quality = match v["quality_steps"] {
        "16" => Quality::Low,
        "32" => Quality::Balanced,
        "64" => Quality::High,
        _ => return Err(err("unknown captured quality")),
    };
    let feature = match v["feature_level"] {
        "0xb000" => 0xb000,
        "0xb100" => 0xb100,
        _ => return Err(err("unsupported declared adapter feature level")),
    };
    let c = match kind {
        CaptureKind::Original => {
            cloud_scene::frame(1, 1, 0, cloud_scene::CAPTURE_EXTENT, quality, None)
        }
        CaptureKind::LightCycle => {
            cloud_scene::light_cycle_frame(1, 1, 0, cloud_scene::CAPTURE_EXTENT, quality)?.frame
        }
    }
    .params
    .cloud;
    let v3 = |a: [f32; 3]| format!("{} {} {}", a[0], a[1], a[2]);
    for (key, want) in [
        (
            "scope",
            match kind {
                CaptureKind::Original => "owned_synthetic_cloud_not_game",
                CaptureKind::LightCycle => cloud_scene::LIGHT_CYCLE_ID,
            }
            .into(),
        ),
        ("software_adapter", (driver == "warp").to_string()),
        ("frame_count", FRAMES.to_string()),
        ("timebase_hz", cloud_scene::TIMEBASE.to_string()),
        ("sequence_duration_seconds", "60".into()),
        ("width", cloud_scene::CAPTURE_EXTENT[0].to_string()),
        ("height", cloud_scene::CAPTURE_EXTENT[1].to_string()),
        ("raw_format", "RGBA32F_little_endian_top_left".into()),
        ("png_format", "RGBA8_sRGB_Reinhard_straight_alpha".into()),
        ("manifest_sha256", sha256_hex(bundle.manifest)),
        ("march_sha256", sha256_hex(bundle.march)),
        ("resolve_sha256", sha256_hex(bundle.resolve)),
        ("wall_time_is_not_gpu_FPS", "true".into()),
        ("package_version", env!("CARGO_PKG_VERSION").into()),
        ("box_min_m", v3(c.box_min)),
        ("box_max_m", v3(c.box_max)),
        ("extinction_per_m", c.extinction_per_meter.to_string()),
        ("variation", c.variation.to_string()),
        ("noise_cells_per_m", c.noise_scale.to_string()),
        (sun_key, v3(c.sun_direction)),
        (radiance_key, v3(c.sun_radiance)),
        (ambient_key, v3(c.ambient)),
        ("anisotropy", c.anisotropy.to_string()),
    ] {
        if v[key] != want {
            return Err(format!("capture metadata mismatch: {key}"));
        }
    }
    if !matches!(driver, "warp" | "hardware") || number::<u128>(v["wall_capture_ms"])? == 0 {
        return Err(err("invalid declared capture driver/wall duration"));
    }
    Ok(Info {
        driver: driver.into(),
        adapter: quoted_adapter(v["adapter"])?,
        vendor: number(v["vendor_id"])?,
        device: number(v["device_id"])?,
        subsys: number(v["subsys_id"])?,
        revision: number(v["revision"])?,
        feature,
        quality,
        kind,
    })
}
pub(crate) fn expected_prefix(
    tick: u64,
    quality: Quality,
    prior: Option<Frame>,
) -> R<(Frame, Vec<String>, bool)> {
    let expected = expected_frame(tick, quality, prior, CaptureKind::Original)?;
    Ok((expected.frame, expected.fields, expected.history))
}
pub(crate) struct ExpectedFrame {
    pub(crate) frame: Frame,
    pub(crate) fields: Vec<String>,
    pub(crate) extra: Vec<String>,
    pub(crate) history: bool,
    pub(crate) active: bool,
    pub(crate) settings_rejected: bool,
}
pub(crate) fn expected_frame(
    tick: u64,
    quality: Quality,
    prior: Option<Frame>,
    kind: CaptureKind,
) -> R<ExpectedFrame> {
    let cycle = match kind {
        CaptureKind::Original => None,
        CaptureKind::LightCycle => Some(cloud_scene::light_cycle_frame(
            tick + 1,
            1,
            tick,
            cloud_scene::CAPTURE_EXTENT,
            quality,
        )?),
    };
    let f = cycle.map_or_else(
        || {
            cloud_scene::frame(
                tick + 1,
                1,
                tick,
                cloud_scene::CAPTURE_EXTENT,
                quality,
                None,
            )
        },
        |cycle| cycle.frame,
    );
    let (history_name, history, active, settings_rejected) =
        match temporal::select(true, f, prior).map_err(|_| err("fixed capture admission"))? {
            Action::Active(plan) => (
                format!("{:?}", plan.history),
                plan.previous.is_some(),
                true,
                plan.history == temporal::History::Settings,
            ),
            Action::Original if kind == CaptureKind::LightCycle => {
                ("Original".into(), false, false, false)
            }
            Action::Original => return Err(err("capture scene unexpectedly inactive")),
        };
    let c = f.camera;
    let w = f.params.cloud.wind;
    let b = f.params.weather;
    let ctl = b.controls().map_err(|_| err("fixed weather controls"))?;
    let mut p = vec![
        tick.to_string(),
        cloud_scene::TIMEBASE.to_string(),
        f.sequence.to_string(),
        f.generation.to_string(),
        f.extent[0].to_string(),
        f.extent[1].to_string(),
        f.params.cloud.seed.to_string(),
        format!("{:?}", b.from),
        format!("{:?}", b.to),
        b.fraction.to_string(),
    ];
    p.extend(
        ctl.into_iter()
            .chain(w)
            .chain(c.origin)
            .chain(c.right)
            .chain(c.up)
            .chain(c.forward)
            .chain(c.tan_half_fov)
            .map(|v| v.to_string()),
    );
    p.extend([quality.steps().to_string(), f.cut.to_string(), history_name]);
    let mut extra = Vec::new();
    if let Some(cycle) = cycle {
        extra.push(cycle.solar_ns.to_string());
        extra.extend(
            cycle
                .frame
                .params
                .cloud
                .sun_direction
                .into_iter()
                .chain(cycle.frame.params.cloud.sun_radiance)
                .chain(cycle.frame.params.cloud.ambient)
                .chain(cycle.sky)
                .map(|v| v.to_string()),
        );
    }
    Ok(ExpectedFrame {
        frame: f,
        fields: p,
        extra,
        history,
        active,
        settings_rejected,
    })
}
struct ParsedFrames {
    rows: Vec<Row>,
    active: Vec<bool>,
    settings_rejected: u64,
}
fn parse_frames(bytes: &[u8], quality: Quality, kind: CaptureKind) -> R<ParsedFrames> {
    let mut lines = text(bytes)?.lines();
    let header = match kind {
        CaptureKind::Original => FRAME_HEADER.to_owned(),
        CaptureKind::LightCycle => format!(
            "{FRAME_HEADER},solar_ns,sun_x,sun_y,sun_z,sun_radiance_r,sun_radiance_g,sun_radiance_b,ambient_r,ambient_g,ambient_b,sky_r,sky_g,sky_b"
        ),
    };
    if lines.next() != Some(header.as_str()) {
        return Err(err("invalid exact frame header"));
    }
    let mut rows = Vec::with_capacity(FRAMES);
    let mut active = Vec::with_capacity(FRAMES);
    let mut settings_rejected = 0;
    let mut prior = None;
    for tick in 0..FRAMES as u64 {
        let c = lines
            .next()
            .ok_or_else(|| err("missing fixed frame row"))?
            .split(',')
            .collect::<Vec<_>>();
        let expected = expected_frame(tick, quality, prior, kind)?;
        let n = expected.fields.len();
        if c.len() != n + 7 + expected.extra.len()
            || c[..n].iter().zip(&expected.fields).any(|(a, b)| *a != b)
            || c[n + 7..].iter().zip(&expected.extra).any(|(a, b)| *a != b)
        {
            return Err(format!(
                "exact frame scene/clock/quality/history mismatch at tick {tick}"
            ));
        }
        let reused = number::<u64>(c[n])?;
        let shifted = number::<u64>(c[n + 1])?;
        let changed = number::<u64>(c[n + 2])?;
        let opaque = number::<u64>(c[n + 3])?;
        if opaque > PIXELS as u64
            || changed > PIXELS as u64
            || reused > PIXELS as u64 - opaque
            || shifted > reused
            || !expected.history && (reused != 0 || shifted != 0)
            || !expected.active && changed != 0
            || c[n + 4] != if expected.active { "2" } else { "0" }
            || !ascii_hash(c[n + 5])
            || !ascii_hash(c[n + 6])
        {
            return Err(format!(
                "bounded frame diagnostic/hash mismatch at tick {tick}"
            ));
        }
        rows.push(Row {
            frame: expected.frame,
            reused,
            shifted,
            changed,
            opaque,
            raw_hash: c[n + 5].into(),
            png_hash: c[n + 6].into(),
        });
        prior = expected.active.then_some(expected.frame);
        active.push(expected.active);
        settings_rejected += u64::from(expected.settings_rejected);
    }
    if lines.next().is_some() {
        return Err(err("unexpected extra frame row"));
    }
    Ok(ParsedFrames {
        rows,
        active,
        settings_rejected,
    })
}
fn negative_hresult(hex: &str) -> R<i32> {
    let digits = hex
        .strip_prefix("0x")
        .ok_or_else(|| err("HRESULT prefix"))?;
    if digits.len() != 8
        || !digits
            .bytes()
            .all(|v| v.is_ascii_digit() || matches!(v, b'a'..=b'f'))
    {
        return Err(err("HRESULT wire format"));
    }
    let h = u32::from_str_radix(digits, 16).map_err(|_| err("HRESULT value"))? as i32;
    if h >= 0 {
        return Err(err("HRESULT must name a native failure"));
    }
    Ok(h)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum QueryState<'a> {
    Live,
    Init(&'a str, &'a str),
    Abandoned(i32),
    Unavailable(i32),
    Timeout,
}
impl<'a> QueryState<'a> {
    fn admit(&mut self, frame: usize, status: &'a str, hresult: &'a str) -> R<()> {
        match status {
            s if s.starts_with("queries_init_") => {
                if *self == Self::Live && frame == 1 {
                    *self = Self::Init(s, hresult);
                } else if *self != Self::Init(s, hresult) {
                    return Err(err("query initialization cannot resume or change reason"));
                }
            }
            "abandoned_native_query_failure" => {
                let code = negative_hresult(hresult)?;
                if *self == Self::Live {
                    *self = Self::Abandoned(code);
                } else if *self != Self::Abandoned(code) {
                    return Err(err("query abandoned status/identity inconsistency"));
                }
            }
            "native_queries_unavailable" => {
                let code = negative_hresult(hresult)?;
                if *self == Self::Abandoned(code) || *self == Self::Unavailable(code) {
                    *self = Self::Unavailable(code);
                } else {
                    return Err(err("native query quarantine reason mismatch"));
                }
            }
            "unresolved_teardown_timeout" => {
                if matches!(*self, Self::Live | Self::Timeout) {
                    *self = Self::Timeout;
                } else {
                    return Err(err("query timeout after terminal native failure"));
                }
            }
            // Pending intervals can straddle rows for skipped slots.
            "submission_SkippedFull" => {
                if !matches!(*self, Self::Live | Self::Abandoned(_) | Self::Timeout) {
                    return Err(err("query slot status after permanent failure"));
                }
            }
            _ => {
                if *self != Self::Live {
                    return Err(err("valid/discarded row after terminal query state"));
                }
            }
        }
        Ok(())
    }
}
pub(crate) fn parse_queries(bytes: &[u8], driver: &str) -> R<Queries> {
    parse_queries_for(bytes, driver, None)
}
fn parse_queries_for(bytes: &[u8], driver: &str, active: Option<&[bool]>) -> R<Queries> {
    if active.is_some_and(|rows| rows.len() != FRAMES) {
        return Err(err("wrong exact active-frame inventory"));
    }
    if !matches!(driver, "warp" | "hardware") {
        return Err(err("query driver"));
    }
    let mut lines = text(bytes)?.lines();
    if lines.next() != Some(QUERY_HEADER) {
        return Err(err("query header"));
    }
    let mut report = Queries::default();
    for (pass, label) in ["cloud_march", "cloud_temporal_resolve"].iter().enumerate() {
        let mut state = QueryState::Live;
        let (mut recorded, mut abandoned, mut timed_out, mut active_ordinal) =
            (0usize, 0usize, 0usize, 0usize);
        for frame in 1..=FRAMES {
            let row = lines
                .next()
                .ok_or_else(|| err("missing query row"))?
                .split(',')
                .collect::<Vec<_>>();
            if row.len() != 9 || row[0] != frame.to_string() || row[1] != driver || row[2] != *label
            {
                return Err(err("exact query inventory/order/driver"));
            }
            let dispatches = active.is_none_or(|rows| rows[frame - 1]);
            if !dispatches {
                if row[3] != "no_dispatch" || row[4..].iter().any(|v| !v.is_empty()) {
                    return Err(err("original frame contains query or dispatch metadata"));
                }
                report.no_dispatch[pass] += 1;
                continue;
            }
            active_ordinal += 1;
            // The producer uses exactly eight slots and polls one oldest
            // pending interval. An ordered raw row cannot prove retirement
            // timing, but these are necessary admission/pending-count bounds.
            match row[3] {
                "submission_SkippedFull" if recorded < 8 => {
                    return Err(err("skipped-full before eight earlier recorded intervals"));
                }
                "abandoned_native_query_failure" => {
                    abandoned += 1;
                    if abandoned > 8 {
                        return Err(err("query abandonment exceeds actual ring capacity"));
                    }
                }
                "unresolved_teardown_timeout" => {
                    timed_out += 1;
                    if timed_out > 8 {
                        return Err(err("query drain timeout exceeds actual ring capacity"));
                    }
                }
                "submission_Unavailable" => {
                    return Err(err(
                        "current capture Pass removes failed ring; submission_Unavailable impossible",
                    ));
                }
                _ => {}
            }
            if matches!(
                row[3],
                "valid"
                    | "discarded_ClockDisjoint"
                    | "discarded_ZeroFrequency"
                    | "discarded_ReversedTicks"
                    | "abandoned_native_query_failure"
                    | "unresolved_teardown_timeout"
            ) {
                recorded += 1;
            }
            state.admit(active_ordinal, row[3], row[8])?;
            if row[3] == "valid" {
                let [a, b, hz] = [row[4], row[5], row[6]].map(number::<u64>);
                let (a, b, hz) = (a?, b?, hz?);
                if a > b
                    || hz == 0
                    || !row[8].is_empty()
                    || number::<u128>(row[7])? != u128::from(b - a) * 1_000_000_000 / u128::from(hz)
                {
                    return Err(err("calibrated query mismatch"));
                }
                report.valid[pass] += 1;
            } else {
                if row[4..8].iter().any(|v| !v.is_empty()) {
                    return Err(err("unavailable query contains numeric interval"));
                }
                if let Some(code) = row[3]
                    .strip_prefix("queries_init_Native(")
                    .and_then(|s| s.strip_suffix(')'))
                {
                    if number::<i32>(code)? != negative_hresult(row[8])? {
                        return Err(err("query init HRESULT mismatch"));
                    }
                } else if matches!(
                    row[3],
                    "abandoned_native_query_failure" | "native_queries_unavailable"
                ) {
                    negative_hresult(row[8])?;
                } else if !matches!(
                    row[3],
                    "discarded_ClockDisjoint"
                        | "discarded_ZeroFrequency"
                        | "discarded_ReversedTicks"
                        | "submission_SkippedFull"
                        | "queries_init_MissingQuery"
                        | "unresolved_teardown_timeout"
                ) || !row[8].is_empty()
                {
                    // Every frame in the existing capture is two actual dispatches:
                    // no_dispatch/duplicate/older/unknown statuses are refusal.
                    return Err(err("unqualified query status/HRESULT"));
                }
                report.unavailable[pass] += 1;
            }
        }
    }
    if lines.next().is_some() {
        return Err(err("extra query row"));
    }
    Ok(report)
}
pub(crate) fn parse_reports(
    meta: &[u8],
    frames: &[u8],
    queries: &[u8],
    complete: &[u8],
    bundle: &Bundle<'_>,
) -> R<Report> {
    let info = parse_info(meta, bundle)?;
    let parsed = parse_frames(frames, info.quality, info.kind)?;
    let q = parse_queries_for(queries, &info.driver, Some(&parsed.active))?;
    let original_frames = parsed.active.iter().filter(|v| !**v).count();
    let settings_rejected = parsed.settings_rejected;
    let rows = parsed.rows;
    if info.kind == CaptureKind::LightCycle
        && (original_frames == 0 || original_frames >= FRAMES || settings_rejected == 0)
    {
        return Err(err(
            "missing light-cycle original/active or settings-rejection evidence",
        ));
    }
    let total_reused = rows.iter().map(|r| r.reused).sum::<u64>();
    let total_changed = rows.iter().map(|r| r.changed).sum::<u64>();
    let total_opaque = rows.iter().map(|r| r.opaque).sum::<u64>();
    if total_reused == 0
        || total_changed == 0
        || total_opaque == 0
        || rows.first().unwrap().raw_hash == rows.last().unwrap().raw_hash
    {
        return Err(err("missing moving/occlusion/history evidence counters"));
    }
    let receipt_header = match info.kind {
        CaptureKind::Original => "owned cloud capture complete\n",
        CaptureKind::LightCycle => "owned cloud light-cycle capture-v2 complete\n",
    };
    let c = text(complete)?
        .strip_prefix(receipt_header)
        .ok_or_else(|| err("missing completion header"))?;
    let mut keys = vec![
        "frames",
        "timebase",
        "sequence_duration_seconds",
        "reused_pixels",
        "changed_pixels",
        "opaque_pixels",
        "frames_csv_sha256",
        "gpu_queries_csv_sha256",
        "capture_csv_sha256",
        "physical_quality_and_game_acceptance",
    ];
    if info.kind == CaptureKind::LightCycle {
        keys.splice(
            6..6,
            [
                "original_frames",
                "active_frames",
                "settings_rejected_frames",
            ],
        );
    }
    let values = ordered_fields(c, &keys, '=')?;
    if info.kind == CaptureKind::LightCycle {
        for (k, value) in [
            ("original_frames", original_frames.to_string()),
            ("active_frames", (FRAMES - original_frames).to_string()),
            ("settings_rejected_frames", settings_rejected.to_string()),
        ] {
            if values[k] != value {
                return Err(format!("light-cycle completion receipt mismatch: {k}"));
            }
        }
    }
    for (k, v) in [
        ("frames", FRAMES.to_string()),
        ("timebase", "30/1 Hz".into()),
        ("sequence_duration_seconds", "60".into()),
        ("reused_pixels", total_reused.to_string()),
        ("changed_pixels", total_changed.to_string()),
        ("opaque_pixels", total_opaque.to_string()),
        ("frames_csv_sha256", sha256_hex(frames)),
        ("gpu_queries_csv_sha256", sha256_hex(queries)),
        ("capture_csv_sha256", sha256_hex(meta)),
        ("physical_quality_and_game_acceptance", "not_claimed".into()),
    ] {
        if values[k] != v {
            return Err(format!("completion receipt mismatch: {k}"));
        }
    }
    Ok(Report {
        info,
        frames: rows,
        queries: q,
        total_reused,
        total_changed,
        total_opaque,
    })
}
fn display(v: f32) -> u8 {
    let t = v / (1. + v);
    let s = if t <= 0.0031308 {
        12.92 * t
    } else {
        1.055 * t.powf(1. / 2.4) - 0.055
    };
    (s.clamp(0., 1.) * 255.).round() as u8
}
/// Compare decoded PNG RGBA bytes with the actual captured raw bytes. The known
/// owned scene independently qualifies original alpha/opaque/changed counts.
/// No attempt to reconstruct omitted native per-pixel history diagnostics.
pub(crate) fn verify_pixels(row: &Row, raw: &[u8], png_bytes: &[u8], decoded: &[u8]) -> R<()> {
    verify_pixels_for(CaptureKind::Original, row, raw, png_bytes, decoded)
}
pub(crate) fn verify_pixels_for(
    kind: CaptureKind,
    row: &Row,
    raw: &[u8],
    png_bytes: &[u8],
    decoded: &[u8],
) -> R<()> {
    if raw.len() != RAW_BYTES
        || png_bytes.is_empty()
        || png_bytes.len() > PNG_LIMIT
        || decoded.len() != PIXELS * 4
        || sha256_hex(raw) != row.raw_hash
        || sha256_hex(png_bytes) != row.png_hash
    {
        return Err(err("actual frame length/SHA256 mismatch"));
    }
    let scene = match kind {
        CaptureKind::Original => {
            cloud_scene::scene(row.frame).map_err(|_| err("owned original scene reconstruction"))?
        }
        CaptureKind::LightCycle => {
            let frame = row.frame;
            let tick = frame
                .sequence
                .checked_sub(1)
                .ok_or_else(|| err("bad light-cycle sequence"))?;
            let cycle = cloud_scene::light_cycle_frame(
                frame.sequence,
                frame.generation,
                tick,
                frame.extent,
                frame.quality,
            )?;
            if cycle.frame != frame {
                return Err(err("retagged light-cycle source frame"));
            }
            cycle.scene()?
        }
    };
    let original = kind == CaptureKind::LightCycle
        && matches!(
            temporal::select(true, row.frame, None)
                .map_err(|_| err("light-cycle pixel admission"))?,
            Action::Original
        );
    let mut changed = 0u64;
    let mut opaque = 0u64;
    for (i, b) in raw.as_chunks::<16>().0.iter().enumerate() {
        let p: [f32; 4] =
            std::array::from_fn(|k| f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap()));
        if p.iter().any(|v| !v.is_finite() || *v < 0.)
            || p[3] > 1.
            || p[..3].iter().any(|&v| v > 20_000.)
            || p[3].to_bits() != scene.source[i][3].to_bits()
        {
            return Err(err("invalid actual raw pixels/alpha"));
        }
        if original && p.map(f32::to_bits) != scene.source[i].map(f32::to_bits) {
            return Err(err("light-cycle original raw pixels changed"));
        }
        if decoded[i * 4..i * 4 + 4]
            != [
                display(p[0]),
                display(p[1]),
                display(p[2]),
                (p[3] * 255.).round() as u8,
            ]
        {
            return Err(err("diagnostic PNG does not match exact raw conversion"));
        }
        changed += u64::from(p != scene.source[i]);
        opaque += u64::from(scene.rays[i].opaque_distance != MAX_DISTANCE);
    }
    if changed != row.changed || opaque != row.opaque {
        return Err(err("raw changed/opaque diagnostic count mismatch"));
    }
    Ok(())
}
pub(crate) fn names() -> Vec<String> {
    let mut out = vec![
        "complete.txt".into(),
        "capture.csv".into(),
        "frames.csv".into(),
        "gpu-queries.csv".into(),
        "manifest.json".into(),
    ];
    for tick in 0..FRAMES {
        out.push(format!("frame-{tick:04}.rgba32f"));
        out.push(format!("frame-{tick:04}.png"));
    }
    out
}
