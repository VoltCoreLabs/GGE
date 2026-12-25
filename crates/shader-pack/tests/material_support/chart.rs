//! Explicit authored material/skin surrogate classes on actual owned world
//! planes; no inferred RGB/material classification or actual character mesh.
use super::scene;
use gge_shader_pack::{ao::Frame, material::Pixel};
pub(super) fn chart(f: Frame) -> Vec<Pixel> {
    scene::pixels(f)
        .into_iter()
        .map(|p| {
            let (material, albedo, skin) = match p.kind {
                scene::Kind::Floor => ([1., 0.55, 0., 1.], [0.65, 0.45, 0.25, 0.], [0.; 4]),
                scene::Kind::Wall => ([2., 0.45, 1., 1.], [0.72, 0.82, 0.92, 0.], [0.; 4]),
                scene::Kind::Contact => (
                    [3., 0.65, 0., 1.],
                    [0.72, 0.48, 0.32, 0.],
                    [0.85, 0.5, 0.3, 0.35],
                ),
                _ => ([0.; 4], [0.; 4], [0.; 4]),
            };
            let mut old_direct = [0.; 4];
            let mut old_ambient = [0.; 4];
            if material[0] > 0. {
                // Exact known dyadic halves of the prior authored illumination;
                // other half remains unclassified/untouched by relighting.
                for k in 0..3 {
                    old_direct[k] = (p.original[k] - p.ambient[k]) * 0.5;
                    old_ambient[k] = p.ambient[k] * 0.5;
                }
            }
            Pixel {
                base: p.original,
                depth: p.depth,
                normal: p.normal,
                material,
                albedo,
                old_direct,
                old_ambient,
                skin,
            }
        })
        .collect()
}
