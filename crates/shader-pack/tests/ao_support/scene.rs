//! Independent static world planes for actual native D32/MRT geometry. No game inputs.
use gge_shader_pack::ao::{Frame, Projection, Quality, Settings, Space, Stamp};
use std::num::NonZeroU64;
pub(super) const EXTENT: [u32; 2] = [32, 24];
pub(super) const MOTION_DEPTH_TOLERANCE: f32 = 0.001;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Sky,
    Wall,
    Floor,
    Contact,
    FarOccluder,
}
#[derive(Clone, Copy)]
struct Plane {
    kind: Kind,
    axis: usize,
    value: f32,
    min: [f32; 2],
    max: [f32; 2],
    normal: [f32; 3],
    ambient: [f32; 3],
    direct: [f32; 3],
    alpha: f32,
}
const PLANES: [Plane; 4] = [
    Plane {
        kind: Kind::Wall,
        axis: 2,
        value: 6.,
        min: [-3.13, -1.42],
        max: [3.54, 2.22],
        normal: [0., 0., -1.],
        ambient: [0.25, 0.375, 0.5],
        direct: [0.75, 0.5, 0.25],
        alpha: 1.,
    },
    Plane {
        kind: Kind::Floor,
        axis: 1,
        value: -1.42,
        min: [-3.13, 3.45],
        max: [3.54, 6.07],
        normal: [0., 1., 0.],
        ambient: [0.125, 0.25, 0.125],
        direct: [0.375, 0.75, 0.5],
        alpha: 0.75,
    },
    Plane {
        kind: Kind::Contact,
        axis: 2,
        value: 5.48,
        min: [-0.91, -0.77],
        max: [0.37, 1.21],
        normal: [0., 0., -1.],
        ambient: [0.25, 0.125, 0.0625],
        direct: [0.5, 0.25, 0.125],
        alpha: 0.5,
    },
    Plane {
        kind: Kind::FarOccluder,
        axis: 2,
        value: 2.65,
        min: [0.69, -0.43],
        max: [1.19, 0.57],
        normal: [0., 0., -1.],
        ambient: [0.0625, 0.125, 0.25],
        direct: [1., 0.5, 0.25],
        alpha: 1.,
    },
];
fn id(v: u64) -> NonZeroU64 {
    NonZeroU64::new(v).unwrap()
}
pub(super) fn frame(
    submission: u64,
    generation: u64,
    extent: [u32; 2],
    camera: [f32; 3],
    clock_ns: u64,
    quality: Quality,
    cut: bool,
) -> Frame {
    Frame {
        stamp: Stamp {
            generation: id(generation),
            frame: id(submission),
            submission: id(submission),
        },
        extent,
        space: Space::OwnedForwardPerspectiveFixedAxes,
        origin: camera,
        clock_ns,
        camera_cut: cut,
        projection: Projection {
            near: 0.5,
            far: 20.,
            tan_half_fov: [0.72, 0.54],
        },
        settings: Settings {
            radius_m: 1.5,
            angular_bias: 0.04,
            strength: 1.,
            quality,
        },
    }
}
/// Native existing surface VS has 40-byte vertex stride; only world POSITION/NORMAL are consumed.
pub(super) fn vertices() -> Vec<[f32; 10]> {
    let mut out = Vec::new();
    for plane in PLANES {
        let axes = if plane.axis == 2 { [0, 1] } else { [0, 2] };
        let corners = [
            [plane.min[0], plane.min[1]],
            [plane.max[0], plane.min[1]],
            [plane.max[0], plane.max[1]],
            [plane.min[0], plane.max[1]],
        ];
        for i in [0, 1, 2, 0, 2, 3] {
            let mut v = [0.; 10];
            v[plane.axis] = plane.value;
            v[axes[0]] = corners[i][0];
            v[axes[1]] = corners[i][1];
            v[3..6].copy_from_slice(&plane.normal);
            out.push(v);
        }
    }
    out
}
/// CPU-independent frame math for actual surface VS row-major world->clip upload.
fn matrix(c: Frame) -> [[f32; 4]; 4] {
    let p = c.projection;
    let a = p.far / (p.far - p.near);
    let sx = 1. / p.tan_half_fov[0];
    let sy = 1. / p.tan_half_fov[1];
    [
        [sx, 0., 0., 0.],
        [0., sy, 0., 0.],
        [0., 0., a, 1.],
        [
            -c.origin[0] * sx,
            -c.origin[1] * sy,
            -(c.origin[2] + p.near) * a,
            -c.origin[2],
        ],
    ]
}
pub(super) fn uniform(c: Frame, prior: Option<Frame>) -> [u8; 144] {
    let mut bytes = [0; 144];
    let cur = matrix(c);
    let previous = prior.map(matrix).unwrap_or([[0.; 4]; 4]);
    let controls = [
        if prior.is_some() { 1. } else { 0. },
        c.extent[0] as f32,
        c.extent[1] as f32,
        MOTION_DEPTH_TOLERANCE,
    ];
    for (d, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(
        cur.as_flattened()
            .iter()
            .chain(previous.as_flattened())
            .chain(&controls),
    ) {
        *d = v.to_le_bytes();
    }
    bytes
}
fn depth_of(p: Projection, z: f64) -> f64 {
    let n = f64::from(p.near);
    let f = f64::from(p.far);
    (f / (f - n)) * (1. - n / z)
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Pixel {
    pub kind: Kind,
    pub depth: f32,
    pub point: Option<[f64; 3]>,
    pub normal: [f32; 4],
    pub original: [f32; 4],
    pub ambient: [f32; 4],
}
fn ray(f: Frame, x: u32, y: u32) -> [f64; 3] {
    [
        (2. * (f64::from(x) + 0.5) / f64::from(f.extent[0]) - 1.)
            * f64::from(f.projection.tan_half_fov[0]),
        (1. - 2. * (f64::from(y) + 0.5) / f64::from(f.extent[1]))
            * f64::from(f.projection.tan_half_fov[1]),
        1.,
    ]
}
pub(super) fn pixel(f: Frame, x: u32, y: u32) -> Pixel {
    let dir = ray(f, x, y);
    let origin = f.origin.map(f64::from);
    let mut nearest = f64::from(f.projection.far);
    let mut hit = None;
    for p in PLANES {
        if dir[p.axis].abs() < 1e-12 {
            continue;
        }
        let z = (f64::from(p.value) - origin[p.axis]) / dir[p.axis];
        if z < f64::from(f.projection.near) || z >= nearest {
            continue;
        }
        let world = std::array::from_fn::<_, 3, _>(|k| origin[k] + z * dir[k]);
        let axes = if p.axis == 2 { [0, 1] } else { [0, 2] };
        if !axes
            .into_iter()
            .enumerate()
            .all(|(i, k)| (f64::from(p.min[i])..=f64::from(p.max[i])).contains(&world[k]))
        {
            continue;
        }
        nearest = z;
        hit = Some((p, world));
    }
    if let Some((p, point)) = hit {
        Pixel {
            kind: p.kind,
            depth: depth_of(f.projection, nearest) as f32,
            point: Some(point),
            normal: [p.normal[0], p.normal[1], p.normal[2], 1.],
            original: [
                p.ambient[0] + p.direct[0],
                p.ambient[1] + p.direct[1],
                p.ambient[2] + p.direct[2],
                p.alpha,
            ],
            ambient: [p.ambient[0], p.ambient[1], p.ambient[2], 0.],
        }
    } else {
        Pixel {
            kind: Kind::Sky,
            depth: 1.,
            point: None,
            normal: [0.; 4],
            original: [0.25, 0.5, 1., 1.],
            ambient: [0.; 4],
        }
    }
}
pub(super) fn pixels(f: Frame) -> Vec<Pixel> {
    (0..f.extent[1])
        .flat_map(|y| (0..f.extent[0]).map(move |x| pixel(f, x, y)))
        .collect()
}
pub(super) fn motion(
    f: Frame,
    prior: Option<(Frame, &[f32])>,
    x: u32,
    y: u32,
    px: Pixel,
) -> [f32; 4] {
    let Some(w) = px.point else {
        return [0.; 4];
    };
    let Some((p, depth)) = prior else {
        return [0., 0., 0., 1.];
    };
    let old = std::array::from_fn::<_, 3, _>(|i| w[i] - f64::from(p.origin[i]));
    if old[2] <= 0. {
        return [0., 0., 0., 2.];
    }
    let uv = [
        0.5 + 0.5 * old[0] / (old[2] * f64::from(p.projection.tan_half_fov[0])),
        0.5 - 0.5 * old[1] / (old[2] * f64::from(p.projection.tan_half_fov[1])),
    ];
    let d = depth_of(p.projection, old[2]);
    if uv.into_iter().any(|v| !(0. ..1.).contains(&v)) || !(0. ..=1.).contains(&d) {
        return [0., 0., 0., 2.];
    }
    let target = [
        (uv[0] * f64::from(p.extent[0])).floor() as u32,
        (uv[1] * f64::from(p.extent[1])).floor() as u32,
    ];
    let z = depth[(target[1] * p.extent[0] + target[0]) as usize];
    if !(0. ..1.).contains(&z) || (d - f64::from(z)).abs() > f64::from(MOTION_DEPTH_TOLERANCE) {
        return [0., 0., 0., 3.];
    }
    let cu = [
        (f64::from(x) + 0.5) / f64::from(f.extent[0]),
        (f64::from(y) + 0.5) / f64::from(f.extent[1]),
    ];
    [(uv[0] - cu[0]) as f32, (uv[1] - cu[1]) as f32, 1., 4.]
}
/// Select actual back-wall pixels neighboring the far independent occluder. Crucially, local
/// 3x3 neighbors include no floor/contact receiver, so absence of far-occluder dark halo is testable.
pub(super) fn far_edge(pixels: &[Pixel], extent: [u32; 2], i: usize) -> bool {
    if pixels[i].kind != Kind::Wall {
        return false;
    }
    let x = i as u32 % extent[0];
    let y = i as u32 / extent[0];
    let mut far = false;
    for yy in y.saturating_sub(1)..=(y + 1).min(extent[1] - 1) {
        for xx in x.saturating_sub(1)..=(x + 1).min(extent[0] - 1) {
            match pixels[(yy * extent[0] + xx) as usize].kind {
                Kind::FarOccluder => far = true,
                Kind::Wall | Kind::Sky => {}
                _ => return false,
            }
        }
    }
    far
}
