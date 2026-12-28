//! Explicit owned post-tone-map display-linear lens finish.
//! No transfer, camera inference, scene lighting, HUD or game authority.
use crate::{
    ao::{Format, Refusal, Stamp, View},
    color_grade::Stage,
};
pub const CONSTANT_BYTES: usize = 32;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Blend of a bounded cos-fourth-shaped sensor falloff, not calibrated vignetting.
    pub vignette: f32,
    /// Maximum lateral red/blue separation from the center sample (pixels at diagonal).
    pub dispersion_px: f32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub stamp: Stamp,
    pub source: View,
    pub stage: Stage,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    settings: Settings,
    evidence: Evidence,
}
impl Work {
    pub const fn stamp(self) -> Stamp {
        self.evidence.stamp
    }
    pub const fn source(self) -> View {
        self.evidence.source
    }
    pub const fn extent(self) -> [u32; 2] {
        self.evidence.source.extent
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let e = self.extent();
        let words = [
            self.settings.vignette.to_bits(),
            self.settings.dispersion_px.to_bits(),
            0,
            0,
            e[0],
            e[1],
            0,
            0,
        ];
        let mut bytes = [0; CONSTANT_BYTES];
        for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = word.to_le_bytes();
        }
        bytes
    }
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|x| x <= 262144)
}
fn raw_range(v: f32, cap: f32) -> bool {
    let b = v.to_bits();
    let m = b & 0x7fff_ffff;
    (b >> 31 == 0 || m == 0) && m <= cap.to_bits()
}
fn control(v: f32, cap: f32) -> bool {
    let b = v.to_bits();
    b & 0x7fff_ffff == 0 || (f32::MIN_POSITIVE.to_bits()..=cap.to_bits()).contains(&b)
}
fn color_valid(c: [f32; 4]) -> bool {
    c.into_iter().all(|v| raw_range(v, 1.))
}
/// Cold OFF and both exact signed-zero coefficients take the actual original
/// before any optional native shader, CB, allocation or source evidence.
pub fn select(
    enabled: bool,
    settings: Settings,
    stamp: Stamp,
    evidence: Option<Evidence>,
) -> Result<Option<Work>, Refusal> {
    if !enabled {
        return Ok(None);
    }
    if !control(settings.vignette, 0.4) || !control(settings.dispersion_px, 2.) {
        return Err(Refusal::InvalidSettings);
    }
    if [settings.vignette, settings.dispersion_px]
        .into_iter()
        .all(|v| v.to_bits() & 0x7fff_ffff == 0)
    {
        return Ok(None);
    }
    let evidence = evidence.ok_or(Refusal::MissingInputs)?;
    if evidence.stamp != stamp {
        return Err(Refusal::StaleEvidence);
    }
    let v = evidence.source;
    if evidence.stage != Stage::OwnedPostToneMapDisplayLinearRec709
        || !extent_valid(v.extent)
        || v.format != Format::Float4
        || v.samples != 1
        || v.mip != 0
        || v.slice != 0
    {
        return Err(Refusal::InvalidViews);
    }
    Ok(Some(Work { settings, evidence }))
}
fn filter(
    source: &[[f32; 4]],
    e: [u32; 2],
    p: [f64; 2],
    center: [f32; 4],
    channel: usize,
) -> Option<f64> {
    if p.into_iter()
        .zip(e)
        .any(|(x, n)| !x.is_finite() || x < 0. || x > f64::from(n - 1))
    {
        return None;
    }
    let floor = p.map(f64::floor);
    let xy = floor.map(|x| x as u32);
    let f = [p[0] - floor[0], p[1] - floor[1]];
    let mut total = 0.;
    let mut sum = 0.;
    let mut first = None;
    let mut same = true;
    let mut low = 1f64;
    let mut high = 0f64;
    for (dy, wy) in [(0, 1. - f[1]), (1, f[1])] {
        for (dx, wx) in [(0, 1. - f[0]), (1, f[0])] {
            let weight = wx * wy;
            if weight == 0. {
                continue;
            }
            let [x, y] = [xy[0] + dx, xy[1] + dy];
            if x >= e[0] || y >= e[1] {
                return None;
            }
            let tap = source[(y * e[0] + x) as usize];
            if !color_valid(tap) || tap[3].to_bits() != center[3].to_bits() {
                return None;
            }
            let raw = tap[channel].to_bits();
            let value = f64::from(tap[channel]);
            if let Some(first) = first {
                same &= first == raw;
            } else {
                first = Some(raw);
            }
            sum += weight * value;
            total += weight;
            low = low.min(value);
            high = high.max(value);
        }
    }
    let center = f64::from(center[channel]);
    if same {
        return first.map(|b| {
            if b & 0x7fff_ffff < f32::MIN_POSITIVE.to_bits()
                && center.abs() < f64::from(f32::MIN_POSITIVE)
            {
                center
            } else {
                f64::from(f32::from_bits(b))
            }
        });
    }
    if total <= 0. {
        return None;
    }
    let value = (sum / total).clamp(low, high);
    if (value - center).abs() < f64::from(f32::MIN_POSITIVE) {
        Some(center)
    } else {
        Some(value)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub color: [f64; 4],
    /// Required exact original lanes; malformed source is copied raw, not accepted as valid display.
    pub raw_center: [bool; 4],
    pub paired_footprint: bool,
    pub gain: f64,
}
/// Independent f64 sensor geometry and bilinear weights, not a copied
/// native delta/float-rounding calculation.
pub fn pixel(work: Work, px: [u32; 2], source: &[[f32; 4]]) -> Result<Sample, Refusal> {
    let e = work.extent();
    if px[0] >= e[0] || px[1] >= e[1] || source.len() != (e[0] * e[1]) as usize {
        return Err(Refusal::InvalidViews);
    }
    let center = source[(px[1] * e[0] + px[0]) as usize];
    let mut out = Sample {
        color: center.map(f64::from),
        raw_center: [true; 4],
        paired_footprint: false,
        gain: 1.,
    };
    if !color_valid(center) {
        return Ok(out);
    }
    let half = e.map(|n| f64::from(n) * 0.5);
    let d = half[0].hypot(half[1]);
    let q = [
        (f64::from(px[0]) + 0.5 - half[0]) / d,
        (f64::from(px[1]) + 0.5 - half[1]) / d,
    ];
    let r2 = (q[0] * q[0] + q[1] * q[1]).clamp(0., 1.);
    if r2 == 0. {
        return Ok(out);
    }
    if work.settings.dispersion_px > 0. {
        let o = q.map(|v| v * r2 * f64::from(work.settings.dispersion_px));
        let p = px.map(f64::from);
        if let (Some(red), Some(blue)) = (
            filter(source, e, [p[0] + o[0], p[1] + o[1]], center, 0),
            filter(source, e, [p[0] - o[0], p[1] - o[1]], center, 2),
        ) {
            out.paired_footprint = true;
            out.color[0] = red;
            out.color[2] = blue;
        }
    }
    let gain =
        (1. - f64::from(work.settings.vignette) * (1. - 1. / (1. + r2).powi(2))).clamp(0.7, 1.);
    out.gain = gain;
    for (i, c) in out.color[..3].iter_mut().enumerate() {
        let target = *c * gain;
        if *c >= f64::from(f32::MIN_POSITIVE)
            && target >= f64::from(f32::MIN_POSITIVE)
            && target < *c
        {
            *c = target;
        }
        out.raw_center[i] = *c == f64::from(center[i]);
    }
    Ok(out)
}
