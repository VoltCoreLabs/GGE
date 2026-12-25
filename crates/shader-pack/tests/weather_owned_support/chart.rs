//! Explicit authored separate lighting components. No inference from observed game images.
use super::scene;
use gge_shader_pack::ao::Frame;
pub(super) type Image = Vec<[f32; 4]>;
pub(super) struct Chart {
    pub direct: Image,
    pub ambient: Image,
    pub sky: Image,
    pub mask: Image,
}
pub(super) fn chart(f: Frame) -> Chart {
    let mut out = Chart {
        direct: Vec::new(),
        ambient: Vec::new(),
        sky: Vec::new(),
        mask: Vec::new(),
    };
    for p in scene::pixels(f) {
        if p.kind == scene::Kind::Sky {
            out.direct.push([0.; 4]);
            out.ambient.push([0.; 4]);
            // Deliberately keep half the known synthetic source unclassified and unchanged.
            out.sky.push([
                p.original[0] * 0.5,
                p.original[1] * 0.5,
                p.original[2] * 0.5,
                0.,
            ]);
            out.mask.push([0., 1., 1., 0.]);
        } else {
            // Exact known dyadic direct/local-ambient authored source components;
            // this weather lab deliberately owns just half of each. The rest is not tinted.
            out.direct.push([
                (p.original[0] - p.ambient[0]) * 0.5,
                (p.original[1] - p.ambient[1]) * 0.5,
                (p.original[2] - p.ambient[2]) * 0.5,
                0.,
            ]);
            out.ambient.push([
                p.ambient[0] * 0.5,
                p.ambient[1] * 0.5,
                p.ambient[2] * 0.5,
                0.,
            ]);
            out.sky.push([0.; 4]);
            out.mask.push([1., 0., 1., 0.]);
        }
    }
    out
}
