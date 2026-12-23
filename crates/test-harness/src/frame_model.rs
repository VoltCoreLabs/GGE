//! Metadata for the owned, fixed-rate synthetic camera. Nothing here inspects a game clock.
use crate::{
    scene_model::{FAR, Matrix, NEAR, SIZE, view_projection},
    surface_model::{POSES, Pose},
};
use std::num::NonZeroU64;
const RATE_HZ: u32 = 60;
pub(crate) const fn synthetic_rate_hz() -> u32 {
    RATE_HZ
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) generation: NonZeroU64,
    pub(crate) frame: u64,
}
#[derive(Clone, Copy)]
pub(crate) struct Request {
    pub(crate) key: Key,
    pub(crate) extent: (u32, u32),
}
#[derive(Clone, Copy)]
pub(crate) struct Clock {
    pub(crate) tick: u64,
    pub(crate) delta_ticks: Option<u64>,
}

#[derive(Clone, Copy)]
pub(crate) struct Camera {
    pub(crate) position: [f32; 3],
    pub(crate) view: Matrix,
    pub(crate) projection: Matrix,
    pub(crate) view_projection: Matrix,
    pub(crate) inverse_view_projection: Matrix,
}
fn mul(a: Matrix, b: Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}
fn transform(v: [f32; 4], matrix: Matrix) -> [f32; 4] {
    std::array::from_fn(|c| (0..4).map(|k| v[k] * matrix[k][c]).sum())
}
impl Camera {
    fn at((x, y): (f32, f32)) -> Self {
        let translate = |x, y| {
            [
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.],
                [x, y, 0., 1.],
            ]
        };
        let a = FAR / (FAR - NEAR);
        let inverse_projection = [
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 0., -1. / (NEAR * a)],
            [0., 0., 1., 1. / NEAR],
        ];
        Self {
            position: [x, y, 0.],
            view: translate(-x, -y),
            projection: view_projection((0., 0.)),
            view_projection: view_projection((x, y)),
            inverse_view_projection: mul(inverse_projection, translate(x, y)),
        }
    }
    fn matches_upload(self, bytes: &[u8]) -> bool {
        if bytes.len() != 64 {
            return false;
        }
        let stored = self
            .view_projection
            .into_iter()
            .flatten()
            .flat_map(|x| x.to_le_bytes());
        stored.eq(bytes.iter().copied())
            && mul(self.view, self.projection) == self.view_projection
            && self.position.iter().all(|v| v.is_finite())
    }
}
/// Regular (non-reversed) D3D depth, +Z forward, row vectors, world-space camera position,
/// texture coordinates +Y down. A first frame deliberately has no previous camera or delta.
#[derive(Copy, Clone)]
pub(crate) enum FrameSpace {
    OwnedSyntheticPreOverlayLinearRec709,
}
#[derive(Copy, Clone)]
pub(crate) enum DeviceDepth {
    ForwardLessZeroToOne,
}
#[derive(Copy, Clone)]
pub(crate) enum MotionConvention {
    PreviousMinusCurrentUvYDown,
}
impl FrameSpace {
    pub(crate) fn encoding(self) -> &'static str {
        match self {
            Self::OwnedSyntheticPreOverlayLinearRec709 => "scene-linear-rec709-rgba32f",
        }
    }
}
impl DeviceDepth {
    pub(crate) fn encoding(self) -> &'static str {
        match self {
            Self::ForwardLessZeroToOne => "d32-less-0..1",
        }
    }
}
impl MotionConvention {
    pub(crate) fn encoding(self) -> &'static str {
        match self {
            Self::PreviousMinusCurrentUvYDown => "previous-minus-current-y-down",
        }
    }
}
pub(crate) struct Metadata {
    pub(crate) space: FrameSpace,
    pub(crate) depth: DeviceDepth,
    pub(crate) motion: MotionConvention,
    pub(crate) key: Key,
    pub(crate) extent: (u32, u32),
    pub(crate) current: Camera,
    pub(crate) previous: Option<(Key, Camera)>,
    pub(crate) clock: Clock,
    pub(crate) near: f32,
    pub(crate) far: f32,
}
impl Metadata {
    pub(crate) fn from_pose(request: Request, pose: Pose) -> Result<Self, String> {
        if request.extent.0 == 0 || request.extent.1 == 0 {
            return Err("frame output is suspended".into());
        }
        // This scenario owns only this actual size; don't sell an old frame resized by its label.
        if request.extent != SIZE {
            return Err("frame extent differs from rendered scene".into());
        }
        if request.key.frame != pose.id || pose.id == 0 {
            return Err("frame ID differs from camera receipt".into());
        }
        let current = Camera::at(pose.eye);
        let bytes = pose.uniform().bytes();
        if !current.matches_upload(&bytes[..64]) {
            return Err("current camera does not match the shader upload".into());
        }
        let (previous, delta_ticks) = match pose.previous {
            None => (None, None),
            Some((id, eye)) => {
                let prev = POSES
                    .iter()
                    .find(|p| p.id == id && p.eye == eye && p.tick < pose.tick)
                    .ok_or("previous camera has no earlier scheduled sample")?;
                let cam = Camera::at(eye);
                if !cam.matches_upload(&bytes[64..128]) {
                    return Err("previous camera does not match the shader upload".into());
                }
                (
                    Some((
                        Key {
                            generation: request.key.generation,
                            frame: id,
                        },
                        cam,
                    )),
                    Some(pose.tick - prev.tick),
                )
            }
        };
        Ok(Self {
            space: FrameSpace::OwnedSyntheticPreOverlayLinearRec709,
            depth: DeviceDepth::ForwardLessZeroToOne,
            motion: MotionConvention::PreviousMinusCurrentUvYDown,
            key: request.key,
            extent: request.extent,
            current,
            previous,
            clock: Clock {
                tick: pose.tick,
                delta_ticks,
            },
            near: NEAR,
            far: FAR,
        })
    }
    /// Reconstruct the pixel centre from the *sampled* native depth. Under this qualified
    /// LESS/clear-one convention a clear sample is not a world-space surface.
    pub(crate) fn world_position(&self, x: u32, y: u32, depth: f32) -> Option<[f32; 3]> {
        let (w, h) = self.extent;
        if x >= w || y >= h || !(0.0..1.0).contains(&depth) {
            return None;
        }
        let p = transform(
            [
                (x as f32 + 0.5) * 2. / w as f32 - 1.,
                1. - (y as f32 + 0.5) * 2. / h as f32,
                depth,
                1.,
            ],
            self.current.inverse_view_projection,
        );
        if !p.iter().all(|v| v.is_finite()) || p[3] <= 0. {
            return None;
        }
        let q = [p[0] / p[3], p[1] / p[3], p[2] / p[3]];
        (q[2] >= self.near - 1e-5 && q[2] <= self.far + 1e-4).then_some(q)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampled_camera_inverse_and_fixed_scenario_clock_are_not_wall_time() {
        for pose in POSES {
            let key = Key {
                generation: NonZeroU64::MIN,
                frame: pose.id,
            };
            let m = Metadata::from_pose(Request { key, extent: SIZE }, pose).unwrap();
            assert_eq!(m.key, key);
            assert_eq!(m.clock.tick, pose.tick);
            assert_eq!(synthetic_rate_hz(), 60);
            assert_eq!(m.clock.delta_ticks, pose.previous.map(|_| 1));
            assert_eq!(m.previous.map(|p| p.0.frame), pose.previous.map(|p| p.0));
            let (x, y, z) = (14, 32, 3.2f32);
            let world = [
                pose.eye.0 + ((x as f32 + 0.5) * 2. / 64. - 1.) * z,
                pose.eye.1 + (1. - (y as f32 + 0.5) * 2. / 64.) * z,
                z,
                1.,
            ];
            let clip = transform(world, m.current.view_projection);
            let actual = m.world_position(x, y, clip[2] / clip[3]).unwrap();
            for (i, v) in actual.into_iter().enumerate() {
                assert!((v - world[i]).abs() < 8e-6)
            }
            assert!(
                m.world_position(x, y, 1.).is_none() && m.world_position(x, y, f32::NAN).is_none()
            );
        }
    }
}
