//! Explicit owned terrain receiver and known attributed directional component.
//! The existing authored native D32 planes supply actual geometry.
use super::scene;
use gge_shader_pack::cloud_shadow::{Frame, Pixel};
pub(super) fn chart(f: Frame) -> Vec<Pixel> {
    let sun = f.volume.params.cloud.sun_direction;
    scene::pixels(f.geometry)
        .into_iter()
        .map(|p| {
            let ground = p.kind == scene::Kind::Floor;
            let mut direct = [0.; 4];
            if ground {
                // Exact known portion of the explicit fixture directional lane.
                // Other authored radiance, including prior ambient, remains unowned.
                for (k, v) in direct.iter_mut().enumerate().take(3) {
                    *v = (p.original[k] - p.ambient[k]) * 0.5 * sun[1].max(0.);
                }
            }
            Pixel {
                base: p.original,
                direct,
                depth: p.depth,
                normal: p.normal,
                mask: if ground { [1., 0., 1., 0.] } else { [0.; 4] },
            }
        })
        .collect()
}
