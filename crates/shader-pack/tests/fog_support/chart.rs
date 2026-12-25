//! Separate owned front-layer/depth chart; no inferred transparent game geometry.
use super::scene;
use gge_shader_pack::{ao::Frame, fog};
pub(super) type Image = Vec<[f32; 4]>;
pub(super) struct Chart {
    pub original: Image,
    pub front: Image,
    pub front_depth: Vec<f32>,
    pub mask: Image,
}
pub(super) fn chart(f: Frame) -> Chart {
    let mut out = Chart {
        original: Vec::new(),
        front: Vec::new(),
        front_depth: Vec::new(),
        mask: Vec::new(),
    };
    let n = f64::from(f.projection.near);
    let far = f64::from(f.projection.far);
    for (i, p) in scene::pixels(f).into_iter().enumerate() {
        let present = i % 7 == 0;
        let sky = p.kind == scene::Kind::Sky;
        let front = if present {
            [0.375, 0.5, 0.75, [0., 0.25, 0.5, 1.][i % 4]]
        } else {
            [0.; 4]
        };
        let depth = if present {
            let z = p
                .point
                .map_or(3., |point| (point[2] - f64::from(f.origin[2])) * 0.55);
            ((far / (far - n)) * (1. - n / z)) as f32
        } else {
            1.
        };
        out.original
            .push(fog::compose_original(p.original, front, present).unwrap());
        out.front.push(front);
        out.front_depth.push(depth);
        out.mask.push([
            if sky { 2. } else { 1. },
            if present { 1. } else { 0. },
            1.,
            0.,
        ]);
    }
    out
}
