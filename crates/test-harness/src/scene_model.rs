//! Tier-1 synthetic scene only. No assumption here is a GTA capability.
//! CPU oracle uses ray/plane geometry, not a second software run of the GPU vertex shader.

use std::mem::{offset_of, size_of};

pub(crate) const SIZE: (u32, u32) = (64, 64);
pub(crate) const NEAR: f32 = 0.5;
pub(crate) const FAR: f32 = 10.0;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 4],
}
const _: () = {
    assert!(size_of::<Vertex>() == 40);
    assert!(offset_of!(Vertex, normal) == 12 && offset_of!(Vertex, color) == 24);
};

const fn vertex(x: f32, y: f32, z: f32, color: [f32; 4]) -> Vertex {
    Vertex {
        position: [x, y, z],
        normal: [0.0, 0.0, -1.0],
        color,
    }
}
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

// Render the near red triangle FIRST; if depth comparison is disabled the far quad covers it.
pub(crate) const MESH: [Vertex; 9] = [
    vertex(-1.0, -0.8, 2.0, RED),
    vertex(1.0, -0.8, 2.0, RED),
    vertex(0.0, 1.0, 2.0, RED),
    vertex(-3.0, -3.0, 4.0, GREEN),
    vertex(-3.0, 3.0, 4.0, GREEN),
    vertex(3.0, -3.0, 4.0, GREEN),
    vertex(3.0, -3.0, 4.0, GREEN),
    vertex(-3.0, 3.0, 4.0, GREEN),
    vertex(3.0, 3.0, 4.0, GREEN),
];

pub(crate) type Matrix = [[f32; 4]; 4];
#[repr(C, align(16))]
pub(crate) struct Uniform {
    current: Matrix,
    previous: Matrix,
    controls: [f32; 4],
}
const _: () = {
    assert!(size_of::<Uniform>() == 144);
    assert!(offset_of!(Uniform, previous) == 64 && offset_of!(Uniform, controls) == 128);
};

// Square aspect, 90-degree vertical FOV, +Z forward, row vector * row_major VP
// and regular (not reversed) Direct3D NDC depth 0..1. Texture UV +Y points down.
pub(crate) fn view_projection((eye_x, eye_y): (f32, f32)) -> Matrix {
    let a = FAR / (FAR - NEAR);
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, a, 1.0],
        [-eye_x, -eye_y, -NEAR * a, 0.0],
    ]
}

#[derive(Clone, Copy)]
pub(crate) struct Step {
    pub(crate) id: u64,
    pub(crate) generation: u64,
    pub(crate) eye_x: f32,
    pub(crate) previous: Option<(u64, f32)>,
}
pub(crate) const STEPS: [Step; 2] = [
    Step {
        id: 1,
        generation: 1,
        eye_x: 0.0,
        previous: None,
    },
    Step {
        id: 2,
        generation: 1,
        eye_x: 0.375,
        previous: Some((1, 0.0)),
    },
];

impl Step {
    pub(crate) fn uniform(self) -> Uniform {
        Uniform::camera_pair(
            (self.eye_x, 0.),
            self.previous.map(|(_, x)| (x, 0.)),
            [0.; 3],
        )
    }

    pub(crate) fn expected(self, x: u32, y: u32) -> Option<Layer> {
        if x >= SIZE.0 || y >= SIZE.1 {
            return None;
        }
        let ray_x = (x as f32 + 0.5) * 2.0 / SIZE.0 as f32 - 1.0;
        let ray_y = 1.0 - (y as f32 + 0.5) * 2.0 / SIZE.1 as f32;
        // Intersect the pixel-centre ray with both planes. Skip only a deterministic
        // narrow silhouette band to avoid raster top-left/edge-quantization ambiguity.
        let (nx, ny) = (self.eye_x + 2.0 * ray_x, 2.0 * ray_y);
        let near_margin = (ny + 0.8).min((1.0 - ny) / 1.8 - nx.abs());
        if near_margin > 0.07 {
            return Some(Layer::Near);
        }
        if near_margin >= -0.07 {
            return None;
        }
        let (fx, fy) = (self.eye_x + 4.0 * ray_x, 4.0 * ray_y);
        let far_margin = (3.0 - fx.abs()).min(3.0 - fy.abs());
        if far_margin > 0.13 {
            Some(Layer::Far)
        } else if far_margin < -0.13 {
            Some(Layer::Clear)
        } else {
            None
        }
    }
}

/// Serialize explicitly; never send Rust padding or host-dependent struct bytes to D3D.
pub(crate) fn mesh_bytes() -> Vec<u8> {
    vertices_bytes(&MESH)
}
impl Vertex {
    pub(crate) fn with_normal(position: [f32; 3], normal: [f32; 3], color: [f32; 4]) -> Self {
        Self {
            position,
            normal,
            color,
        }
    }
}
pub(crate) fn vertices_bytes(vertices: &[Vertex]) -> Vec<u8> {
    vertices
        .iter()
        .flat_map(|v| v.position.iter().chain(&v.normal).chain(&v.color))
        .flat_map(|f| f.to_le_bytes())
        .collect()
}
impl Uniform {
    pub(crate) fn camera_pair(
        current_eye: (f32, f32),
        previous_eye: Option<(f32, f32)>,
        extra: [f32; 3],
    ) -> Self {
        let current = view_projection(current_eye);
        // Missing history initializes storage only; valid=0 forbids using it as a previous frame.
        let (previous, valid) =
            previous_eye.map_or((current, 0.), |eye| (view_projection(eye), 1.));
        Self {
            current,
            previous,
            controls: [valid, extra[0], extra[1], extra[2]],
        }
    }

    pub(crate) fn bytes(&self) -> [u8; 144] {
        let mut out = [0u8; 144];
        let values = self
            .current
            .iter()
            .flatten()
            .chain(self.previous.iter().flatten())
            .chain(&self.controls);
        for (dst, value) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *dst = value.to_le_bytes();
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Layer {
    Clear,
    Near,
    Far,
}
impl Layer {
    pub(crate) fn rgba(self) -> [u8; 4] {
        match self {
            Self::Clear => [0, 0, 0, 255],
            Self::Near => [255, 0, 0, 255],
            Self::Far => [0, 255, 0, 255],
        }
    }
    pub(crate) fn d32(self) -> f32 {
        // Analytic independent constants for z=2 and z=4 with zn=.5,zf=10.
        match self {
            Self::Clear => 1.0,
            Self::Near => 15.0 / 19.0,
            Self::Far => 35.0 / 38.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_input_layout_camera_and_history_contract() {
        let a = STEPS[0];
        let b = STEPS[1];
        assert_eq!((a.id, b.id, a.generation, b.generation), (1, 2, 1, 1));
        assert_eq!(a.previous, None);
        assert_eq!(b.previous, Some((a.id, a.eye_x)));
        assert_eq!(a.uniform().controls[0], 0.0);
        assert_eq!(b.uniform().controls[0], 1.0);
        assert_eq!(a.uniform().current, b.uniform().previous);
        assert_eq!(b.uniform().current[3][0], -0.375);
        assert_eq!(mesh_bytes().len(), 9 * 40);
        assert_eq!(&b.uniform().bytes()[128..132], &1.0f32.to_le_bytes());
        let p = a.uniform().current;
        let d = |z| (z * p[2][2] + p[3][2]) / (z * p[2][3] + p[3][3]);
        assert!((d(NEAR) - 0.).abs() < 1e-6 && (d(FAR) - 1.).abs() < 1e-6);
        for (start, z, layer) in [(0, 2., Layer::Near), (3, 4., Layer::Far)] {
            assert_eq!(MESH[start].position[2], z);
            assert_eq!(MESH[start].normal, [0., 0., -1.]);
            assert_eq!(MESH[start].color.map(|c| (c * 255.) as u8), layer.rgba());
            assert!((d(z) - layer.d32()).abs() < 1e-6);
        }
    }

    #[test]
    fn translated_camera_moves_occlusion_and_unmasks_the_old_edge() {
        let [a, b] = STEPS;
        for (x, y, first, second) in [
            (30, 32, Layer::Near, Layer::Near),
            (38, 32, Layer::Near, Layer::Far),
            (20, 32, Layer::Far, Layer::Near),
            (6, 26, Layer::Clear, Layer::Far),
            (54, 26, Layer::Far, Layer::Clear),
            (2, 1, Layer::Clear, Layer::Clear),
        ] {
            assert_eq!(a.expected(x, y), Some(first), "frame A ({x},{y})");
            assert_eq!(b.expected(x, y), Some(second), "frame B ({x},{y})");
        }
        for step in STEPS {
            let checked = (0..SIZE.1)
                .flat_map(|y| (0..SIZE.0).map(move |x| (x, y)))
                .filter(|&(x, y)| step.expected(x, y).is_some())
                .count();
            assert!(
                checked > 3000,
                "oracle must cover most of the actual image: {checked}"
            );
            assert!(step.expected(SIZE.0, 0).is_none());
        }
    }
}
