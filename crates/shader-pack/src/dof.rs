//! Explicit current owned post-tone-map display-linear defocus proxy.
//! No HDR bokeh, temporal accumulation, inferred game stage or preset wiring.
use crate::{
    ao::{Format, Projection, Refusal, Stamp, View},
    color_grade::Stage,
};
pub const CONSTANT_BYTES: usize = 48;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub focus_m: f32,
    pub scale_px_m: f32,
    pub max_radius_px: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub stamp: Stamp,
    pub display: View,
    pub depth: View,
    pub stage: Stage,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    projection: Projection,
    settings: Settings,
    evidence: Evidence,
}
impl Work {
    pub const fn stamp(self) -> Stamp {
        self.evidence.stamp
    }
    pub const fn source(self) -> View {
        self.evidence.display
    }
    pub const fn depth(self) -> View {
        self.evidence.depth
    }
    pub const fn extent(self) -> [u32; 2] {
        self.evidence.display.extent
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let p = self.projection;
        let s = self.settings;
        let e = self.extent();
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            s.focus_m.to_bits(),
            s.scale_px_m.to_bits(),
            (s.max_radius_px as f32).to_bits(),
            0,
            e[0],
            e[1],
            0,
            0,
        ];
        let mut bytes = [0; CONSTANT_BYTES];
        for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *out = word.to_le_bytes();
        }
        bytes
    }
}
fn extent_valid(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
/// OFF and exact signed zero scale ignore all optional depth/stage evidence.
/// Positive nonzero subnormals and malformed raw coefficients are refused.
pub fn select(
    enabled: bool,
    projection: Projection,
    settings: Settings,
    stamp: Stamp,
    evidence: Option<Evidence>,
) -> Result<Option<Work>, Refusal> {
    if !enabled {
        return Ok(None);
    }
    let bits = settings.scale_px_m.to_bits();
    if bits & 0x7fff_ffff == 0 {
        return Ok(None);
    }
    if !(f32::MIN_POSITIVE.to_bits()..=128f32.to_bits()).contains(&bits) {
        return Err(Refusal::InvalidSettings);
    }
    projection.validate()?;
    if !(projection.near..=projection.far).contains(&settings.focus_m)
        || !(1..=6).contains(&settings.max_radius_px)
    {
        return Err(Refusal::InvalidSettings);
    }
    let proof = evidence.ok_or(Refusal::MissingInputs)?;
    if proof.stamp != stamp {
        return Err(Refusal::StaleEvidence);
    }
    if proof.stage != Stage::OwnedPostToneMapDisplayLinearRec709 {
        return Err(Refusal::InvalidViews);
    }
    let e = proof.display.extent;
    if !extent_valid(e)
        || [
            (proof.display, Format::Float4),
            (proof.depth, Format::DepthR32Float),
        ]
        .into_iter()
        .any(|(v, f)| {
            v.format != f || v.extent != e || v.samples != 1 || v.mip != 0 || v.slice != 0
        })
    {
        return Err(Refusal::InvalidViews);
    }
    if proof.display.resource == proof.depth.resource {
        return Err(Refusal::AliasedViews);
    }
    Ok(Some(Work {
        projection,
        settings,
        evidence: proof,
    }))
}
fn raw_bound(v: f32, upper: f32) -> bool {
    let b = v.to_bits();
    let m = b & 0x7fff_ffff;
    (b & 0x8000_0000 == 0 || m == 0) && m <= upper.to_bits()
}
fn color_valid(c: [f32; 4]) -> bool {
    c.into_iter().all(|x| raw_bound(x, 1.))
}
fn depth_valid(d: f32) -> bool {
    raw_bound(d, 1.) && (d.to_bits() & 0x7fff_ffff) < 1f32.to_bits()
}
fn metric(work: Work, d: f32) -> Option<(f64, f64)> {
    if !depth_valid(d) {
        return None;
    }
    let p = work.projection;
    let s = work.settings;
    let z = f64::from(p.near) / (1. - f64::from(d) * (1. - f64::from(p.near) / f64::from(p.far)));
    let cap = f64::from(s.max_radius_px);
    let coc = (f64::from(s.scale_px_m) * (1. / z - 1. / f64::from(s.focus_m))).clamp(-cap, cap);
    (z.is_finite() && z >= f64::from(p.near) && z <= f64::from(p.far)).then_some((z, coc))
}
fn coherent(center: (f64, f64), other: (f64, f64)) -> bool {
    let (a, c) = center;
    let (b, d) = other;
    c * d > 0.
        && (a - b).abs() <= 0.04f64.max(0.08 * a.min(b))
        && (c - d).abs() <= 0.5f64.max(0.2 * c.abs().min(d.abs()))
}
fn idx(e: [u32; 2], p: [i32; 2]) -> usize {
    (p[1] as u32 * e[0] + p[0] as u32) as usize
}
const DIRECTIONS: [[i32; 2]; 8] = [
    [1, 0],
    [-1, 0],
    [0, 1],
    [0, -1],
    [1, 1],
    [-1, 1],
    [1, -1],
    [-1, -1],
];
fn radial(r: u32, diagonal: bool) -> u32 {
    if diagonal {
        (f64::from(r) * std::f64::consts::FRAC_1_SQRT_2).floor() as u32
    } else {
        r
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    pub signed_coc: f64,
    pub accepted: u32,
}
/// Independent f64 current-only color/metric-depth oracle with exact same
/// discrete axial/diagonal supercover and bounded unique-tap footprint.
pub fn pixel(
    work: Work,
    pixel: [u32; 2],
    source: &[[f32; 4]],
    depth: &[f32],
) -> Result<Output, Refusal> {
    let e = work.extent();
    let n = (e[0] * e[1]) as usize;
    if pixel[0] >= e[0] || pixel[1] >= e[1] || source.len() != n || depth.len() != n {
        return Err(Refusal::InvalidViews);
    }
    let p = pixel.map(|x| x as i32);
    let i = idx(e, p);
    let c = source[i];
    let mut out = Output {
        color: c.map(f64::from),
        signed_coc: 0.,
        accepted: 0,
    };
    if !color_valid(c) {
        out.color = [0.; 4];
        return Ok(out);
    }
    if (c[3].to_bits() & 0x7fff_ffff) < f32::MIN_POSITIVE.to_bits() {
        return Ok(out);
    }
    let Some(center) = metric(work, depth[i]) else {
        return Ok(out);
    };
    let radius = center.1.abs();
    out.signed_coc = center.1;
    if radius < 1. {
        return Ok(out);
    }
    let outer = radius.floor() as u32;
    let mut total = 1.;
    let mut differences = [0.; 3];
    let mut low = c.map(f64::from);
    let mut high = low;
    let at = |q: [i32; 2]| metric(work, depth[idx(e, q)]).filter(|&v| coherent(center, v));
    for (ring_index, ring) in [outer, outer / 2].into_iter().enumerate() {
        if ring == 0 {
            continue;
        }
        for (k, dir) in DIRECTIONS.into_iter().enumerate() {
            let diagonal = k >= 4;
            let steps = radial(ring, diagonal);
            if steps == 0 || (ring_index != 0 && steps == radial(outer, diagonal)) {
                continue;
            }
            let offset = dir.map(|v| v * steps as i32);
            let q = [p[0] + offset[0], p[1] + offset[1]];
            if (0..2).any(|k| q[k] < 0 || q[k] >= e[k] as i32) {
                continue;
            }
            let distance = f64::from(offset[0] * offset[0] + offset[1] * offset[1]).sqrt();
            if distance > radius {
                continue;
            }
            let Some(other) = at(q) else {
                continue;
            };
            if distance > other.1.abs() {
                continue;
            }
            let mut clear = true;
            for step in 1..=steps {
                let b = [p[0] + dir[0] * step as i32, p[1] + dir[1] * step as i32];
                if (step < steps && at(b).is_none())
                    || (diagonal
                        && (at([b[0] - dir[0], b[1]]).is_none()
                            || at([b[0], b[1] - dir[1]]).is_none()))
                {
                    clear = false;
                    break;
                }
            }
            if !clear {
                continue;
            }
            let color = source[idx(e, q)];
            if !color_valid(color) || color[3].to_bits() != c[3].to_bits() {
                continue;
            }
            let w = (1. - distance / (radius + 1.)) * (1. - distance / (other.1.abs() + 1.));
            if w <= 0. {
                continue;
            }
            for k in 0..3 {
                let v = f64::from(color[k]);
                differences[k] += (v - f64::from(c[k])) * w;
                low[k] = low[k].min(v);
                high[k] = high[k].max(v);
            }
            total += w;
            out.accepted += 1;
        }
    }
    if out.accepted != 0 {
        for (k, v) in out.color.iter_mut().enumerate().take(3) {
            let next = (*v + differences[k] / total).clamp(low[k], high[k]);
            if next != *v {
                *v = next;
            }
        }
    }
    Ok(out)
}
