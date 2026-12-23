//! Independent, labelled synthetic temporal fixtures. No inferred game buffers.
//! Input geometry and camera ground truth are in world space; the oracle never samples GPU outputs.
use crate::scene_model::{FAR, NEAR, SIZE, Uniform, Vertex, vertices_bytes};

pub(crate) const TOLERANCE: f32 = 0.0035;
const SLOPE_X: f32 = 0.25;
const SLOPE_Y: f32 = 0.125;

fn near_normal() -> [f32; 3] {
    let len = (SLOPE_X * SLOPE_X + SLOPE_Y * SLOPE_Y + 1.).sqrt();
    [SLOPE_X / len, SLOPE_Y / len, -1. / len]
}
pub(crate) fn mesh() -> Vec<u8> {
    // Build the uploaded normal from the actual winding/positions. The oracle instead
    // uses the analytic plane gradient; a mistaken input normal is not its own reference.
    let point = |x, y| [x, y, 2. + SLOPE_X * x + SLOPE_Y * y];
    let (a, b, c) = (point(-1., -0.8), point(1., -0.8), point(0., 1.));
    let sub = |p: [f32; 3], q: [f32; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    let (u, v) = (sub(c, a), sub(b, a));
    let cross = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let len = cross.iter().map(|x| x * x).sum::<f32>().sqrt();
    let n = cross.map(|x| x / len);
    let near =
        |x, y| Vertex::with_normal([x, y, 2. + SLOPE_X * x + SLOPE_Y * y], n, [1., 0., 0., 1.]);
    let far = |x, y| Vertex::with_normal([x, y, 4.], [0., 0., -1.], [0., 1., 0., 1.]);
    vertices_bytes(&[
        near(-1., -0.8),
        near(0., 1.),
        near(1., -0.8),
        far(-4.5, -3.),
        far(-4.5, 3.),
        far(4.5, -3.),
        far(4.5, -3.),
        far(-4.5, 3.),
        far(4.5, 3.),
    ])
}

#[derive(Clone, Copy)]
pub(crate) struct Pose {
    pub(crate) id: u64,
    pub(crate) eye: (f32, f32),
    pub(crate) previous: Option<(u64, (f32, f32))>,
}
pub(crate) const POSES: [Pose; 2] = [
    Pose {
        id: 1,
        eye: (0., 0.),
        previous: None,
    },
    Pose {
        id: 2,
        eye: (0.375, 0.25),
        previous: Some((1, (0., 0.))),
    },
];
impl Pose {
    pub(crate) fn uniform(self) -> Uniform {
        Uniform::camera_pair(
            self.eye,
            self.previous.map(|(_, p)| p),
            [SIZE.0 as f32, SIZE.1 as f32, TOLERANCE],
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    Sky,
    Facet,
    Panel,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Reason {
    Background = 0,
    NoHistory = 1,
    Outside = 2,
    Disoccluded = 3,
    Valid = 4,
}

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) surface: Surface,
    pub(crate) reason: Reason,
    pub(crate) vector: [f32; 2],
}
impl Sample {
    pub(crate) fn normal(self) -> [f32; 4] {
        match self.surface {
            Surface::Sky => [0.; 4],
            Surface::Panel => [0., 0., -1., 1.],
            Surface::Facet => {
                let [x, y, z] = near_normal();
                [x, y, z, 1.]
            }
        }
    }
    pub(crate) fn motion(self) -> [f32; 4] {
        [
            self.vector[0],
            self.vector[1],
            if self.reason == Reason::Valid { 1. } else { 0. },
            self.reason as u8 as f32,
        ]
    }
}

fn ray(x: u32, y: u32) -> (f32, f32) {
    (
        (x as f32 + 0.5) * 2. / SIZE.0 as f32 - 1.,
        1. - (y as f32 + 0.5) * 2. / SIZE.1 as f32,
    )
}
fn world_hit(eye: (f32, f32), x: u32, y: u32) -> Option<(Surface, f32)> {
    if x >= SIZE.0 || y >= SIZE.1 {
        return None;
    }
    let (rx, ry) = ray(x, y);
    // z = 2 + ax + by, x=eye.x+rx*z, y=eye.y+ry*z: perspective-correct plane intersection.
    let z = (2. + SLOPE_X * eye.0 + SLOPE_Y * eye.1) / (1. - SLOPE_X * rx - SLOPE_Y * ry);
    let (nx, ny) = (eye.0 + rx * z, eye.1 + ry * z);
    let near_margin = (ny + 0.8).min((1. - ny) / 1.8 - nx.abs());
    if near_margin > 0.075 {
        return Some((Surface::Facet, z));
    }
    if near_margin >= -0.075 {
        return None;
    }
    let (fx, fy) = (eye.0 + rx * 4., eye.1 + ry * 4.);
    let far_margin = (4.5 - fx.abs()).min(3. - fy.abs());
    if far_margin > 0.13 {
        Some((Surface::Panel, 4.))
    } else if far_margin < -0.13 {
        Some((Surface::Sky, f32::INFINITY))
    } else {
        None
    }
}
fn ndc_depth(z: f32) -> f32 {
    if z.is_infinite() {
        1.
    } else {
        FAR / (FAR - NEAR) * (1. - NEAR / z)
    }
}

pub(crate) fn expected(pose: Pose, x: u32, y: u32) -> Option<Sample> {
    let (surface, z) = world_hit(pose.eye, x, y)?;
    let reject = |reason| {
        Some(Sample {
            surface,
            reason,
            vector: [0., 0.],
        })
    };
    if surface == Surface::Sky {
        return reject(Reason::Background);
    }
    let Some((_, prev)) = pose.previous else {
        return reject(Reason::NoHistory);
    };
    let vector = [
        (pose.eye.0 - prev.0) / (2. * z),
        -(pose.eye.1 - prev.1) / (2. * z),
    ];
    let prev_px = [
        x as f32 + 0.5 + vector[0] * (SIZE.0 as f32),
        y as f32 + 0.5 + vector[1] * (SIZE.1 as f32),
    ];
    // Exclude positions on texel boundaries where fixed-point raster/interpolator precisions
    // may select either legitimate adjacent depth sample (also avoids ambiguity at screen edge).
    if prev_px.iter().any(|v| (v - v.round()).abs() < 0.015) {
        return None;
    }
    if prev_px[0] < 0.
        || prev_px[1] < 0.
        || prev_px[0] >= SIZE.0 as f32
        || prev_px[1] >= SIZE.1 as f32
    {
        return reject(Reason::Outside);
    }
    let (_, prev_depth_world) =
        world_hit(prev, prev_px[0].floor() as u32, prev_px[1].floor() as u32)?;
    if prev_depth_world.is_infinite() {
        return reject(Reason::Disoccluded);
    }
    let diff = (ndc_depth(z) - ndc_depth(prev_depth_world)).abs();
    if (diff - TOLERANCE).abs() < 2.0e-5 {
        return None;
    }
    if diff > TOLERANCE {
        return reject(Reason::Disoccluded);
    }
    Some(Sample {
        surface,
        reason: Reason::Valid,
        vector,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normals_come_from_geometry_and_camera_signs_are_not_ambiguous() {
        assert_eq!(mesh().len(), 9 * 40);
        let [nx, ny, nz] = near_normal();
        assert!((nx + SLOPE_X * nz).abs() < 1e-6 && (ny + SLOPE_Y * nz).abs() < 1e-6);
        assert!((nx * nx + ny * ny + nz * nz - 1.).abs() < 1e-6);
        let pose = POSES[1];
        assert_eq!(pose.previous, Some((POSES[0].id, POSES[0].eye)));
        assert_eq!(&pose.uniform().bytes()[128..132], &1f32.to_le_bytes());
        let far = expected(pose, 12, 30).unwrap();
        assert_eq!((far.surface, far.reason), (Surface::Panel, Reason::Valid));
        assert_eq!(far.normal(), [0., 0., -1., 1.]);
        assert_eq!(far.motion(), [0.046875, -0.03125, 1., 4.]);
    }
    #[test]
    fn interior_masks_include_real_disocclusion_and_offscreen_and_explicit_missing_history() {
        for pose in POSES {
            let mut buckets = [0u32; 5];
            let mut facets = 0;
            for y in 0..SIZE.1 {
                for x in 0..SIZE.0 {
                    if let Some(s) = expected(pose, x, y) {
                        buckets[s.reason as usize] += 1;
                        if s.surface == Surface::Facet {
                            facets += 1;
                        }
                        if s.reason != Reason::Valid {
                            assert_eq!(s.motion()[..3], [0.; 3]);
                        }
                        if s.reason == Reason::Valid {
                            assert!(s.vector[0] > 0. && s.vector[1] < 0.);
                        }
                    }
                }
            }
            assert!(buckets.iter().sum::<u32>() > 2800 && facets > 100);
            if pose.previous.is_none() {
                assert!(buckets[1] > 2000 && buckets[2..] == [0, 0, 0]);
            } else {
                assert!(
                    buckets[0] > 100
                        && buckets[1] == 0
                        && buckets[2] > 10
                        && buckets[3] > 10
                        && buckets[4] > 1000,
                    "{buckets:?}"
                );
            }
        }
    }
}
