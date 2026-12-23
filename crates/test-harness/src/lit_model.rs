//! Original, finite diagnostic lighting/material inputs. This is not a game lighting or water effect.
use crate::surface_model::{Sample, Surface};

pub(crate) const CLEAR_SKY: [f32; 4] = [0.03125, 0.0625, 0.125, 0.];
#[derive(Clone, Copy)]
pub(crate) struct Light {
    to_light: [f32; 3],
    intensity: f32,
    ambient: [f32; 3],
}
impl Light {
    pub(crate) const KEY: Self = Self {
        to_light: [0., 0.6, -0.8],
        intensity: 3.,
        ambient: [0.12, 0.13, 0.16],
    };
    pub(crate) const RAKING: Self = Self {
        to_light: [0.96, 0.28, 0.],
        ..Self::KEY
    };
    fn validate(self) -> Result<(), String> {
        let len_sq = self.to_light.iter().map(|v| v * v).sum::<f32>();
        if !len_sq.is_finite()
            || (len_sq - 1.).abs() > 0.001
            || !self.intensity.is_finite()
            || self.intensity < 0.
            || self.ambient.iter().any(|&a| {
                !a.is_finite()
                    || a < 0.
                    || (f64::from(a) + 1.001 * f64::from(self.intensity)) > f64::from(f32::MAX)
            })
        {
            return Err("invalid world-space directional fixture light".into());
        }
        Ok(())
    }
    /// At b1 of the two lit-water PS: three packed float4 values; absent/sky isn't a draw material.
    pub(crate) fn constants(self, surface: Surface) -> Result<[u8; 48], String> {
        self.validate()?;
        let (albedo, water) = albedo(surface).ok_or("sky has no draw material")?;
        let floats = [
            self.to_light[0],
            self.to_light[1],
            self.to_light[2],
            self.intensity,
            albedo[0],
            albedo[1],
            albedo[2],
            water as f32,
            self.ambient[0],
            self.ambient[1],
            self.ambient[2],
            0.,
        ];
        let mut bytes = [0; 48];
        for (f, out) in floats.into_iter().zip(bytes.as_chunks_mut::<4>().0) {
            *out = f.to_le_bytes()
        }
        Ok(bytes)
    }
    /// CPU reference evaluated in f64 from an independent analytic surface normal and fixed
    /// lighting inputs, never from GPU MRTs. No unorm packing, tone map, or gamma is involved.
    pub(crate) fn hdr(self, s: Sample) -> [f32; 4] {
        let Some((albedo, _)) = albedo(s.surface) else {
            return CLEAR_SKY;
        };
        let n = s.normal();
        let dot = (0..3)
            .map(|k| f64::from(n[k]) * f64::from(self.to_light[k]))
            .sum::<f64>()
            .max(0.);
        let rgb: [f32; 3] = std::array::from_fn(|k| {
            (f64::from(albedo[k]) * (f64::from(self.ambient[k]) + f64::from(self.intensity) * dot))
                as f32
        });
        [rgb[0], rgb[1], rgb[2], 1.]
    }
}

fn albedo(s: Surface) -> Option<([f32; 3], u32)> {
    match s {
        Surface::Sky => None,
        Surface::Facet => Some(([0.85, 0.29, 0.11], 0)),
        Surface::Panel => Some(([0.29, 0.52, 0.18], 0)),
        Surface::Water => Some(([0.08, 0.42, 0.64], 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        scene_model::SIZE,
        surface_model::{POSES, SceneSet, expected_for, mesh_for},
    };
    #[test]
    fn one_visibility_oracle_keeps_front_water_and_occluded_water_distinct() {
        let v = |p: (u32, u32)| expected_for(SceneSet::WithWater, POSES[0], p.0, p.1).unwrap();
        assert_eq!(mesh_for(SceneSet::WithWater).len(), 15 * 40);
        let water = v((32, 42));
        assert_eq!(water.surface, Surface::Water);
        assert!(water.d32() < expected_for(SceneSet::Dry, POSES[0], 32, 42).unwrap().d32());
        let solid = v((32, 37));
        assert_eq!(solid.surface, Surface::Facet);
        assert_eq!(
            solid.d32(),
            expected_for(SceneSet::Dry, POSES[0], 32, 37).unwrap().d32()
        );
        assert_eq!(v((6, 34)).surface, Surface::Panel);
        assert_eq!(v((3, 1)).surface, Surface::Sky);
        let rgb = Light::KEY.hdr(water);
        let rgb2 = Light::RAKING.hdr(water);
        for (a, b) in rgb.into_iter().zip([0.1536, 0.8106, 1.2544, 1.]) {
            assert!((a - b).abs() < 2e-6)
        }
        for (a, b) in rgb2.into_iter().zip([0.0768, 0.4074, 0.64, 1.]) {
            assert!((a - b).abs() < 2e-6)
        }
        for pose in POSES {
            let mut buckets = [0u32; 4];
            for y in 0..SIZE.1 {
                for x in 0..SIZE.0 {
                    if let Some(s) = expected_for(SceneSet::WithWater, pose, x, y) {
                        buckets[match s.surface {
                            Surface::Sky => 0,
                            Surface::Facet => 1,
                            Surface::Panel => 2,
                            Surface::Water => 3,
                        }] += 1;
                    }
                }
            }
            assert!(
                buckets.iter().sum::<u32>() > 2500 && buckets.iter().all(|v| *v > 100),
                "{buckets:?}"
            );
        }
    }
    #[test]
    fn draw_constants_have_exact_layout_and_reject_invalid_lights_before_submission() {
        let bytes = Light::KEY.constants(Surface::Water).unwrap();
        let words: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| f32::from_le_bytes(*w))
            .collect();
        assert_eq!(
            words,
            vec![
                0., 0.6, -0.8, 3., 0.08, 0.42, 0.64, 1., 0.12, 0.13, 0.16, 0.
            ]
        );
        assert!(Light::KEY.constants(Surface::Sky).is_err());
        for light in [
            Light {
                to_light: [0.; 3],
                ..Light::KEY
            },
            Light {
                intensity: -1.,
                ..Light::KEY
            },
            Light {
                ambient: [f32::NAN, 0., 0.],
                ..Light::KEY
            },
            Light {
                intensity: f32::MAX,
                ..Light::KEY
            },
        ] {
            assert!(light.constants(Surface::Water).is_err());
        }
    }
}
