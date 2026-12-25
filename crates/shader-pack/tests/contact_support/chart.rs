//! Explicit owned scene receiver/caster and exact direct-light chart.
use super::scene;
use gge_shader_pack::contact::Frame;
pub(super) type Image = Vec<[f32; 4]>;
pub(super) fn chart(f: Frame) -> (Image, Image) {
    let scene = scene::pixels(f.geometry);
    let mut mask = Vec::new();
    let mut direct = Vec::new();
    for p in scene {
        match p.kind {
            scene::Kind::Wall | scene::Kind::Floor => mask.push([1., 0., 1., 0.]),
            scene::Kind::Contact | scene::Kind::FarOccluder => mask.push([0., 1., 1., 0.]),
            scene::Kind::Sky => mask.push([0.; 4]),
        }
        if p.kind == scene::Kind::Sky {
            direct.push([0.; 4]);
        } else {
            direct.push([
                p.original[0] - p.ambient[0],
                p.original[1] - p.ambient[1],
                p.original[2] - p.ambient[2],
                0.,
            ]);
        }
    }
    (mask, direct)
}
