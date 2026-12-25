//! Explicit analytic water patch above actual background geometry; separate
//! native-authored depth and owner material. No inferred class from RGB.
use super::scene;
use gge_shader_pack::{ao::Frame, water::Pixel};
pub(super) fn chart(f: Frame) -> Vec<Pixel> {
    let p = f.projection;
    let near = f64::from(p.near);
    let far = f64::from(p.far);
    scene::pixels(f)
        .into_iter()
        .enumerate()
        .map(|(i, b)| {
            let px = i as u32 % f.extent[0];
            let py = i as u32 / f.extent[0];
            let x = (2. * (f64::from(px) + 0.5) / f64::from(f.extent[0]) - 1.)
                * f64::from(p.tan_half_fov[0]);
            let y = (1. - 2. * (f64::from(py) + 0.5) / f64::from(f.extent[1]))
                * f64::from(p.tan_half_fov[1]);
            let mut v = Pixel {
                original: b.original,
                depth: b.depth,
                normal: b.normal,
                material: [if b.kind == scene::Kind::Sky { 0. } else { 1. }, 0., 0., 1.],
                diffuse: [0.; 4],
                back_depth: b.depth,
                back_normal: b.normal,
                back_color: b.original,
            };
            if b.kind == scene::Kind::Floor || b.kind == scene::Kind::Contact {
                v.material = [
                    2.,
                    if b.kind == scene::Kind::Floor {
                        1.
                    } else {
                        0.5
                    },
                    0.55,
                    1.,
                ];
                v.diffuse = b.ambient;
            }
            // World y=-0.75 plane; strict explicit rectangle and known nearer
            // actual opaque background. Other surfaces remain exactly their class.
            if y < 0.
                && let Some(back) = b.point
            {
                let z = (-0.75 - f64::from(f.origin[1])) / y;
                let wx = f64::from(f.origin[0]) + z * x;
                let wz = f64::from(f.origin[2]) + z;
                if z >= near
                    && z + 0.2 < back[2] - f64::from(f.origin[2])
                    && (-1.6..=1.6).contains(&wx)
                    && (1.8..=5.5).contains(&wz)
                {
                    v.depth = (far / (far - near) * (1. - near / z)) as f32;
                    v.normal = [0., 1., 0., 1.];
                    v.material = [3., 0., 0., 1.];
                    v.diffuse = [0.; 4];
                    // Explicit owned untreated water base, not inferred/reflected RGB.
                    v.original = [0.375, 0.5, 0.625, b.original[3]];
                }
            }
            v
        })
        .collect()
}
