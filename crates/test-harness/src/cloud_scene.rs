//! Original owned sky/opaque producer. Analytic world planes, no game or screen acquisition.
use gge_shader_pack::cloud::{
    MAX_DISTANCE, Ray, Settings,
    temporal::{Camera, Frame, Quality},
    weather::{Blend, Parameters, Profile},
};

pub(crate) const CAPTURE_EXTENT: [u32; 2] = [256, 144];
pub(crate) const FIXTURE_EXTENT: [u32; 2] = [24, 16];
pub(crate) const CAPTURE_FRAMES: u64 = 1800;
pub(crate) const TIMEBASE: u32 = 30;
pub(crate) const SEED: u32 = 0x13ba_7c4d;
pub(crate) const WIND: [f32; 2] = [9., -3.];

pub(crate) fn weather_at(tick: u64) -> Blend {
    let (from, to, offset) = match tick {
        0..=599 => (Profile::Cumulus, Profile::Overcast, 0),
        600..=1199 => (Profile::Overcast, Profile::Storm, 600),
        _ => (Profile::Storm, Profile::Cumulus, 1200),
    };
    Blend {
        from,
        to,
        fraction: ((tick - offset) as f32 / 599.).min(1.),
    }
}
fn camera(origin: [f32; 3], yaw: f32, extent: [u32; 2]) -> Camera {
    let pitch = 0.18_f32;
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    Camera {
        origin,
        right: [cy, 0., -sy],
        up: [-sp * sy, cp, -sp * cy],
        forward: [cp * sy, sp, cp * cy],
        tan_half_fov: [0.73, 0.73 * extent[1] as f32 / extent[0] as f32],
    }
}
pub(crate) fn frame(
    sequence: u64,
    generation: u64,
    tick: u64,
    extent: [u32; 2],
    quality: Quality,
    fixture_x: Option<f32>,
) -> Frame {
    let time = tick as f32 / TIMEBASE as f32;
    let x = fixture_x.unwrap_or_else(|| {
        time * 2.5 + 25. * (time * 0.09).sin() + if tick >= 900 { 40. } else { 0. }
    });
    let yaw = if fixture_x.is_some() {
        0.
    } else {
        0.12 * (time * 0.11).sin()
    };
    let camera = camera([x, 0., 0.], yaw, extent);
    Frame {
        generation,
        sequence,
        extent,
        camera,
        params: Parameters {
            cloud: Settings {
                origin: camera.origin,
                time_seconds: time,
                box_min: [-1600., 30., 150.],
                box_max: [1600., 430., 1300.],
                extinction_per_meter: 0.012,
                variation: 0.9,
                wind: WIND,
                noise_scale: 0.0075,
                sun_direction: [0., 0.6, 0.8],
                anisotropy: 0.5,
                sun_radiance: [3.1, 2.7, 2.2],
                ambient: [0.37, 0.48, 0.66],
                steps: quality.steps(),
                seed: SEED,
            },
            weather: if fixture_x.is_some() {
                Blend::endpoint(Profile::Overcast)
            } else {
                weather_at(tick)
            },
        },
        quality,
        cut: fixture_x.is_none() && tick == 900,
    }
}

pub(crate) struct Scene {
    pub(crate) source: Vec<[f32; 4]>,
    pub(crate) rays: Vec<Ray>,
    pub(crate) ray_pixels: Vec<[f32; 4]>,
}
/// A foreground plate and a more distant opaque ridge intercept unit world rays at
/// exact metric distances. Their coverage changes under camera translation. Cloud
/// rays terminate at the first positive visible hit; sky is the explicit sentinel.
pub(crate) fn scene(f: Frame) -> Result<Scene, String> {
    let mut source = Vec::new();
    let mut rays = Vec::new();
    let mut ray_pixels = Vec::new();
    for y in 0..f.extent[1] {
        for x in 0..f.extent[0] {
            let d = f
                .camera
                .ray(f.extent, [x, y])
                .map_err(|e| format!("owned camera: {e:?}"))?;
            let mut nearest = MAX_DISTANCE;
            let sky = (d[1].max(0.) * 1.6).min(1.);
            let mut rgba = [0.35 - 0.18 * sky, 0.55 - 0.16 * sky, 0.9 - 0.04 * sky, 1.];
            if d[2] > 0. {
                for (plane, min_x, max_x, max_y, color) in [
                    (130., -85., 0., 49., [0.10, 0.13, 0.16, 0.75]),
                    (650., 110., 450., 110., [0.16, 0.22, 0.24, 0.50]),
                ] {
                    let t = (plane - f.camera.origin[2]) / d[2];
                    let px = f.camera.origin[0] + t * d[0];
                    let py = f.camera.origin[1] + t * d[1];
                    if t > 0.
                        && t < nearest
                        && px >= min_x
                        && px <= max_x
                        && py >= -200.
                        && py <= max_y
                    {
                        nearest = t;
                        rgba = color;
                    }
                }
            }
            source.push(rgba);
            rays.push(Ray {
                direction: d,
                opaque_distance: nearest,
            });
            ray_pixels.push([d[0], d[1], d[2], nearest]);
        }
    }
    Ok(Scene {
        source,
        rays,
        ray_pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_shader_pack::cloud::temporal::{self, Action, Layers};
    #[test]
    fn original_motion_fixture_has_nonidentity_reprojection_and_occlusion() {
        for (quality, factor) in [
            (Quality::Low, 1.),
            (Quality::Balanced, 1.),
            (Quality::High, 1.),
            (Quality::Balanced, 0.625),
        ] {
            let mut a = frame(1, 1, 0, FIXTURE_EXTENT, quality, Some(0.));
            let mut b = frame(2, 1, 1, FIXTURE_EXTENT, quality, Some(35.));
            a.params.cloud.extinction_per_meter *= factor;
            b.params.cloud.extinction_per_meter *= factor;
            let sa = scene(a).unwrap();
            let sb = scene(b).unwrap();
            let build = |f: Frame, s: &Scene| {
                let mut scatter = Vec::new();
                let mut geom = Vec::new();
                for (&r, &c) in s.rays.iter().zip(&s.source) {
                    let (sample, g) = temporal::march_reference(f.params, r, c).unwrap();
                    scatter.push([
                        sample.scatter[0] as f32,
                        sample.scatter[1] as f32,
                        sample.scatter[2] as f32,
                        sample.transmittance as f32,
                    ]);
                    geom.push(g.map(|v| v as f32));
                }
                (scatter, geom)
            };
            let (old, old_g) = build(a, &sa);
            let (fresh, fresh_g) = build(b, &sb);
            let Action::Active(plan) = temporal::select(true, b, Some(a)).unwrap() else {
                panic!("fixture not active")
            };
            let mut moved = 0;
            let mut blocked = 0;
            let mut sky_reveal = 0;
            let mut changed = 0;
            let mut rejected = 0;
            for (i, &source) in sb.source.iter().enumerate() {
                let px = [i as u32 % FIXTURE_EXTENT[0], i as u32 / FIXTURE_EXTENT[0]];
                let r = temporal::resolve_reference(
                    plan,
                    px,
                    source,
                    &sb.rays,
                    Layers {
                        scatter: &fresh,
                        geometry: &fresh_g,
                    },
                    Some(Layers {
                        scatter: &old,
                        geometry: &old_g,
                    }),
                )
                .unwrap();
                rejected += usize::from(r.reason == 3);
                changed += usize::from(
                    r.previous_pixel.is_some() && r.scatter_t.map(|v| v as f32) != fresh[i],
                );
                if r.previous_pixel.is_some_and(|p| p != px) {
                    moved += 1;
                }
                if sb.rays[i].opaque_distance != MAX_DISTANCE {
                    assert_eq!(r.previous_pixel, None);
                    blocked += 1;
                }
                if sa.rays[i].opaque_distance != MAX_DISTANCE
                    && sb.rays[i].opaque_distance == MAX_DISTANCE
                {
                    sky_reveal += 1;
                }
            }
            assert!(
                moved > 0 && blocked > 0 && sky_reveal > 0 && changed > 0 && rejected > 0,
                "{quality:?} moved={moved} blocked={blocked} reveal={sky_reveal} changed={changed} rejected={rejected}"
            );
        }
    }
    #[test]
    fn fixed_capture_timeline_has_exact_continuous_weather_boundaries_and_cut() {
        assert_eq!(weather_at(599).controls(), weather_at(600).controls());
        assert_eq!(weather_at(1199).controls(), weather_at(1200).controls());
        assert!(frame(901, 1, 900, CAPTURE_EXTENT, Quality::Balanced, None).cut);
        assert_eq!(CAPTURE_FRAMES, 60 * u64::from(TIMEBASE));
        assert_eq!(
            frame(1800, 1, 1799, CAPTURE_EXTENT, Quality::High, None)
                .params
                .cloud
                .seed,
            SEED
        );
    }
}
