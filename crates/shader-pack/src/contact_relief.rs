//! Explicit owned local material heightfield micro-shadow. No inferred
//! normal-map geometry, displaced D32 or off-chart/game occlusion.
use crate::ao::{self, Format, Stamp, View};
pub const CONSTANT_BYTES: usize = 80;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub light: [f32; 3],
    pub strength: f32,
    pub reach_m: f32,
    pub height_m: f32,
    pub cell_m: [f32; 2],
    pub bias_m: f32,
    pub atlas_extent: [u32; 2],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    /// Actual current pre-relief original, no duplicate contact/AO on this lane.
    Base,
    /// Explicit unshadowed direct component for this one light and local chart.
    Direct,
    /// Explicit owner-authored opaque piecewise-constant material height columns.
    Atlas,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proven {
    pub stamp: Stamp,
    pub role: Role,
    pub view: View,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs {
    pub base: Proven,
    pub direct: Proven,
    pub atlas: Proven,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidSettings,
    InvalidViews,
    StaleEvidence,
    Aliased,
    MissingInputs,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: ao::Frame,
    settings: Settings,
    inputs: [View; 3],
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "bounded owned material chart selection"
)]
pub enum Action {
    Original,
    Active(Work),
}
fn zero(x: f32) -> bool {
    x.to_bits() & 0x7fff_ffff == 0
}
fn normal_or_zero(x: f32) -> bool {
    zero(x) || x.is_normal()
}
fn raw_bound(x: f32, cap: f32) -> bool {
    let b = x.to_bits();
    let m = b & 0x7fff_ffff;
    (b & 0x8000_0000 == 0 || m == 0) && m <= cap.to_bits()
}
fn positive_bound(x: f32, cap: f32) -> bool {
    raw_bound(x, cap) && normal_or_zero(x)
}
fn unit(v: [f32; 3]) -> bool {
    v.into_iter()
        .all(|x| (-1. ..=1.).contains(&x) && normal_or_zero(x))
        && (((v[0] * v[0] + v[1] * v[1]) + v[2] * v[2]) - 1.).abs() <= 1e-4
}
fn view_ok(v: View, e: [u32; 2]) -> bool {
    v.format == Format::Float4 && v.extent == e && v.samples == 1 && v.mip == 0 && v.slice == 0
}
/// OFF and exact zero strength/height return actual Original before optional
/// chart evidence. The separately authored native geometry producer uses the
/// same current fixed-axis projection and true material tangent/chart mapping.
pub fn select(
    enabled: bool,
    frame: ao::Frame,
    settings: Settings,
    inputs: Option<Inputs>,
) -> Result<Action, Error> {
    if !enabled || zero(settings.strength) || zero(settings.height_m) {
        return Ok(Action::Original);
    }
    if !positive_bound(settings.strength, 1.) || !positive_bound(settings.height_m, 0.05) {
        return Err(Error::InvalidSettings);
    }
    if frame.validate().is_err()
        || !unit(settings.light)
        || !(0.005..=0.2).contains(&settings.reach_m)
        || !(0.001..=0.05).contains(&settings.height_m)
        || !settings
            .cell_m
            .into_iter()
            .all(|x| (0.001..=0.05).contains(&x))
        || !(0.0001..=0.005).contains(&settings.bias_m)
        || settings.bias_m >= settings.height_m
        || !settings
            .atlas_extent
            .into_iter()
            .all(|v| (2..=256).contains(&v))
    {
        return Err(Error::InvalidSettings);
    }
    let i = inputs.ok_or(Error::MissingInputs)?;
    let v = [
        (i.base, Role::Base, frame.extent),
        (i.direct, Role::Direct, frame.extent),
        (i.atlas, Role::Atlas, settings.atlas_extent),
    ];
    if v.iter()
        .any(|(i, r, _)| i.stamp != frame.stamp || i.role != *r)
    {
        return Err(Error::StaleEvidence);
    }
    if v.iter().any(|(i, _, e)| !view_ok(i.view, *e)) {
        return Err(Error::InvalidViews);
    }
    let inputs = v.map(|(i, _, _)| i.view);
    if inputs
        .iter()
        .enumerate()
        .any(|(i, v)| inputs[..i].iter().any(|q| q.resource == v.resource))
    {
        return Err(Error::Aliased);
    }
    Ok(Action::Active(Work {
        frame,
        settings,
        inputs,
    }))
}
impl Work {
    pub const fn frame(self) -> ao::Frame {
        self.frame
    }
    pub const fn settings(self) -> Settings {
        self.settings
    }
    pub const fn inputs(self) -> [View; 3] {
        self.inputs
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let p = self.frame.projection;
        let s = self.settings;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            s.light[0].to_bits(),
            s.light[1].to_bits(),
            s.light[2].to_bits(),
            s.strength.to_bits(),
            s.reach_m.to_bits(),
            s.height_m.to_bits(),
            s.cell_m[0].to_bits(),
            s.cell_m[1].to_bits(),
            s.bias_m.to_bits(),
            0,
            0,
            0,
            self.frame.extent[0],
            self.frame.extent[1],
            s.atlas_extent[0],
            s.atlas_extent[1],
        ];
        let mut bytes = [0; CONSTANT_BYTES];
        for (dst, w) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *dst = w.to_le_bytes();
        }
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub base: [f32; 4],
    pub direct: [f32; 4],
    pub depth: f32,
    pub normal: [f32; 4],
    pub mask: [f32; 4],
    pub tangent: [f32; 4],
    pub chart: [f32; 4],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Invalid,
    NoHit,
    UnknownCell,
    Region,
    OutOfChart,
    Hit,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub color: [f64; 4],
    /// Actual traversal cell count excludes the separate own-cell lookup.
    pub diagnostic: [f64; 4],
    pub stop: Stop,
}
fn region(r: f32) -> bool {
    positive_bound(r, 65535.) && r >= 1. && r.to_bits() == (r as u32 as f32).to_bits()
}
fn height_valid(v: [f32; 4]) -> bool {
    positive_bound(v[0], 1.) && region(v[1]) && v[2].to_bits() == 1f32.to_bits() && zero(v[3])
}
fn v3(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn normalize(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    a.map(|x| x / l)
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// Independent geometric slab interval oracle. Enumerate actual intersected
/// chart cells and sort positive-length intervals; do not reproduce the
/// shader's incremental float32 DDA crossing arithmetic.
fn interval(
    coord: [f64; 2],
    dir: [f64; 2],
    cell: [u32; 2],
    metres: [f32; 2],
    reach: f64,
) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (0f64, reach);
    for k in 0..2 {
        let c = f64::from(cell[k]);
        if dir[k].abs() < f64::from(f32::MIN_POSITIVE) {
            if !(c..c + 1.).contains(&coord[k]) {
                return None;
            }
        } else {
            let a = (c - coord[k]) * f64::from(metres[k]) / dir[k];
            let b = (c + 1. - coord[k]) * f64::from(metres[k]) / dir[k];
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        }
    }
    (hi > lo).then_some((lo, hi))
}
pub fn pixel(work: Work, at: [u32; 2], p: Pixel, atlas: &[[f32; 4]]) -> Result<Output, Error> {
    let s = work.settings;
    let e = work.frame.extent;
    if at[0] >= e[0]
        || at[1] >= e[1]
        || atlas.len() != (s.atlas_extent[0] * s.atlas_extent[1]) as usize
    {
        return Err(Error::InvalidViews);
    }
    let mut out = Output {
        color: p.base.map(f64::from),
        diagnostic: [0.; 4],
        stop: Stop::Invalid,
    };
    if !p.base[..3].iter().all(|&x| raw_bound(x, 64.)) || !raw_bound(p.base[3], 1.) {
        out.color = [0.; 4];
        return Ok(out);
    }
    if !p.direct[..3].iter().all(|&x| raw_bound(x, 64.))
        || !zero(p.direct[3])
        || (0..3)
            .any(|k| (p.direct[k].to_bits() & 0x7fff_ffff) > (p.base[k].to_bits() & 0x7fff_ffff))
        || !p.direct[..3].iter().any(|&v| v >= f32::MIN_POSITIVE)
        || !raw_bound(p.depth, 1.)
        || p.depth.to_bits() & 0x7fff_ffff >= 1f32.to_bits()
        || p.mask[0].to_bits() != 1f32.to_bits()
        || !zero(p.mask[1])
        || p.mask[2].to_bits() != 1f32.to_bits()
        || !zero(p.mask[3])
        || p.normal[3].to_bits() != 1f32.to_bits()
        || p.tangent[3].to_bits() != 1f32.to_bits()
        || !unit(v3(p.normal))
        || !unit(v3(p.tangent))
        || p.chart[3].to_bits() != 1f32.to_bits()
        || !region(p.chart[2])
        || (0..2).any(|k| {
            !positive_bound(p.chart[k], s.atlas_extent[k] as f32)
                || p.chart[k] >= s.atlas_extent[k] as f32
        })
    {
        return Ok(out);
    }
    let raw_n = v3(p.normal);
    let raw_t = v3(p.tangent);
    let ortho = (raw_n[0] * raw_t[0] + raw_n[1] * raw_t[1]) + raw_n[2] * raw_t[2];
    if ortho.abs() > 1e-4 {
        return Ok(out);
    }
    let n = normalize(raw_n.map(f64::from));
    let raw_t = raw_t.map(f64::from);
    let t = normalize(std::array::from_fn(|k| raw_t[k] - n[k] * dot(n, raw_t)));
    let b = normalize(cross(n, t));
    let l = normalize(s.light.map(f64::from));
    let Some(point) =
        ao::reconstruct(work.frame.projection, e, at, p.depth).map_err(|_| Error::InvalidViews)?
    else {
        return Ok(out);
    };
    let local = [dot(l, t), dot(l, b), dot(l, n)];
    if dot(n, point) >= -0.001 || local[2] <= 0.05 {
        return Ok(out);
    }
    let coord = [f64::from(p.chart[0]), f64::from(p.chart[1])];
    let own = coord.map(|v| v.floor() as u32);
    let atlas_at = |q: [u32; 2]| atlas[(q[1] * s.atlas_extent[0] + q[0]) as usize];
    let start = atlas_at(own);
    if !height_valid(start) || start[1].to_bits() != p.chart[2].to_bits() {
        return Ok(out);
    }
    let reach = f64::from(s.reach_m);
    let dir = [local[0], local[1]];
    let mut visits = Vec::new();
    let end: [f64; 2] = std::array::from_fn(|k| coord[k] + dir[k] * reach / f64::from(s.cell_m[k]));
    let bounds: [(u32, u32); 2] = std::array::from_fn(|k| {
        let cap = f64::from(s.atlas_extent[k] - 1);
        (
            coord[k].min(end[k]).floor().clamp(0., cap) as u32,
            coord[k].max(end[k]).floor().clamp(0., cap) as u32,
        )
    });
    for y in bounds[1].0..=bounds[1].1 {
        for x in bounds[0].0..=bounds[0].1 {
            let cell = [x, y];
            if cell == own {
                continue;
            }
            if let Some((lo, hi)) = interval(coord, dir, cell, s.cell_m, reach) {
                visits.push((lo, hi, cell));
            }
        }
    }
    visits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let truncated = visits.len() > 16;
    out.stop = Stop::NoHit;
    out.diagnostic[2] = 1.;
    let start_height = f64::from(start[0]) * f64::from(s.height_m);
    for (lo, hi, cell) in visits.into_iter().take(16) {
        out.diagnostic[0] += 1.;
        let row = atlas_at(cell);
        if !height_valid(row) {
            out.stop = Stop::UnknownCell;
            return Ok(out);
        }
        if row[1].to_bits() != p.chart[2].to_bits() {
            out.stop = Stop::Region;
            return Ok(out);
        }
        let width = hi - lo;
        if width < 0.00001 || lo < 0.0001 {
            continue;
        }
        let probe = lo + (width * 0.5).min(0.00001);
        if !(lo < probe && probe < hi && probe <= reach) {
            return Ok(out);
        }
        let top = f64::from(row[0]) * f64::from(s.height_m);
        if top <= start_height + f64::from(s.bias_m) + probe * local[2] + 0.00001 {
            continue;
        }
        let radial = (1. - probe / reach).clamp(0., 1.);
        let visibility = 1. - f64::from(s.strength) * radial * radial;
        if (visibility as f32) >= 1. {
            return Ok(out);
        }
        out.diagnostic[1] = probe;
        out.diagnostic[2] = visibility;
        out.diagnostic[3] = 1.;
        out.stop = Stop::Hit;
        for k in 0..3 {
            let direct = f64::from(p.direct[k]);
            let base = f64::from(p.base[k]);
            let residual = (base - direct).max(0.);
            let composed = (residual + direct * visibility).clamp(residual, base);
            if composed < base {
                out.color[k] = composed;
            }
        }
        return Ok(out);
    }
    if !truncated && (0..2).any(|k| end[k] < 0. || end[k] >= f64::from(s.atlas_extent[k])) {
        out.stop = Stop::OutOfChart;
    }
    Ok(out)
}
