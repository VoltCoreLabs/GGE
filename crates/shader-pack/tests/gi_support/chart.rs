//! Explicit authored fixture source families. Never derive them from observed game images.
use super::scene;
use gge_shader_pack::diffuse::Frame;
pub(super) type Image = Vec<[f32; 4]>;
pub(super) fn chart(f: Frame) -> (Image, Image, Image) {
    let scene = scene::pixels(f.geometry);
    let mut direct = Vec::new();
    let mut albedo = Vec::new();
    let mut sky = Vec::new();
    for p in scene {
        if p.kind == scene::Kind::Sky {
            direct.push([0.; 4]);
            albedo.push([0.; 4]);
            sky.push([p.original[0], p.original[1], p.original[2], 1.]);
        } else {
            // Original independent synthetic world-plane chart authored direct+local-ambient;
            // this extracts its known component, not an inverse lighting estimate.
            direct.push([
                p.original[0] - p.ambient[0],
                p.original[1] - p.ambient[1],
                p.original[2] - p.ambient[2],
                1.,
            ]);
            albedo.push(match p.kind {
                scene::Kind::Wall => [0.625, 0.5, 0.375, 1.],
                scene::Kind::Floor => [0.5, 0.625, 0.75, 1.],
                scene::Kind::Contact => [0.75, 0.375, 0.25, 1.],
                scene::Kind::FarOccluder => [0.25, 0.5, 0.625, 1.],
                scene::Kind::Sky => unreachable!(),
            });
            sky.push([0.; 4]);
        }
    }
    (direct, albedo, sky)
}
