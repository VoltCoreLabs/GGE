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

/// Strict authored capture schema discriminator; v1 remains the original
/// fixed-light timeline and v2 never pretends that a clear frame dispatched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CaptureKind {
    Original,
    LightCycle,
}

pub(crate) const LIGHT_CYCLE_ID: &str = "owned_solar_weather_cycle_v2_not_game";

#[derive(Clone, Copy)]
pub(crate) struct LightCycleFrame {
    pub(crate) frame: Frame,
    pub(crate) solar_ns: u64,
    pub(crate) sky: [f32; 3],
}

fn light_cycle_weather(tick: u64) -> (Blend, u64) {
    // All endpoints are exact. Plateaus retain history eligibility; actual
    // lighting changes later reject old settings via the existing admission.
    // The solar clock is authored simulation time, never the system clock.
    use gge_shader_pack::weather_light::SECOND_NS;
    let (a, b, start, end, hour0, hour1) = match tick {
        0..=179 => (Profile::Clear, Profile::Clear, 0, 179, 12, 12),
        180..=359 => (Profile::Clear, Profile::Cumulus, 180, 359, 12, 12),
        360..=539 => (Profile::Cumulus, Profile::Cumulus, 360, 539, 12, 12),
        540..=719 => (Profile::Cumulus, Profile::Overcast, 540, 719, 12, 14),
        720..=899 => (Profile::Overcast, Profile::Overcast, 720, 899, 14, 14),
        900..=1079 => (Profile::Overcast, Profile::Storm, 900, 1079, 14, 16),
        1080..=1319 => (Profile::Storm, Profile::Storm, 1080, 1319, 16, 16),
        1320..=1559 => (Profile::Storm, Profile::Cumulus, 1320, 1559, 16, 18),
        _ => (Profile::Cumulus, Profile::Cumulus, 1560, 1799, 18, 18),
    };
    let offset = (tick - start).min(end - start);
    let span = end - start;
    let ns = hour0 * 3600 * SECOND_NS + (hour1 - hour0) * 3600 * SECOND_NS * offset / span;
    (
        if a == b {
            Blend::endpoint(a)
        } else {
            Blend {
                from: a,
                to: b,
                fraction: offset as f32 / span as f32,
            }
        },
        ns,
    )
}

fn light_cycle_coefficients(
    weather: Blend,
    solar_ns: u64,
) -> Result<gge_shader_pack::weather_light::Lighting, String> {
    use gge_shader_pack::weather_light::{Lighting, Weather, solar_profile};
    let solar = solar_profile(solar_ns).map_err(|e| format!("owned solar profile: {e:?}"))?;
    let profile = |p| match p {
        Profile::Clear | Profile::Cumulus => Weather::Clear.profile(),
        Profile::Overcast => Weather::Overcast.profile(),
        Profile::Storm => Weather::Storm.profile(),
    };
    weather
        .controls()
        .map_err(|e| format!("owned weather: {e:?}"))?;
    let a = profile(weather.from);
    let b = profile(weather.to);
    let t = f64::from(weather.fraction);
    let scaled = |x: [f32; 3], y: [f32; 3], z: [f32; 3]| {
        std::array::from_fn(|i| {
            let weather = f64::from(x[i]) + (f64::from(y[i]) - f64::from(x[i])) * t;
            (f64::from(z[i]) * weather) as f32
        })
    };
    let light = Lighting::new(
        scaled(a.direct, b.direct, solar.direct),
        scaled(a.ambient, b.ambient, solar.ambient),
        scaled(a.sky, b.sky, solar.sky),
    );
    if !light.valid() {
        return Err("invalid owned solar/weather coefficients".into());
    }
    Ok(light)
}

pub(crate) fn light_cycle_frame(
    sequence: u64,
    generation: u64,
    tick: u64,
    extent: [u32; 2],
    quality: Quality,
) -> Result<LightCycleFrame, String> {
    use gge_shader_pack::weather_light::SECOND_NS;
    if tick >= CAPTURE_FRAMES {
        return Err("light-cycle tick outside authored content".into());
    }
    let (weather, solar_ns) = light_cycle_weather(tick);
    let light = light_cycle_coefficients(weather, solar_ns)?;
    let mut f = frame(sequence, generation, tick, extent, quality, None);
    let t = f.params.cloud.time_seconds;
    // Authored world-space dolly/elevation, gradual yaw/pitch and the explicit
    // original cut. No scene/game camera extraction.
    let origin = [
        f.camera.origin[0],
        8. + 4. * (t * 0.1).sin(),
        18. * (t * 0.07).sin(),
    ];
    let yaw = 0.30 * (t * 0.12).sin();
    let pitch = 0.11 + 0.12 * (t * 0.08).sin();
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    f.camera = Camera {
        origin,
        right: [cy, 0., -sy],
        up: [-sp * sy, cp, -sp * cy],
        forward: [cp * sy, sp, cp * cy],
        tan_half_fov: f.camera.tan_half_fov,
    };
    let clock = (solar_ns - 12 * 3600 * SECOND_NS) as f64 / (6 * 3600 * SECOND_NS) as f64;
    let sun = [0.8 * clock, 0.8 - 0.72 * clock, -0.6 + 1.2 * clock];
    let norm = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
    f.params.cloud.origin = origin;
    f.params.cloud.sun_direction = sun.map(|v| (v / norm) as f32);
    let direct = [3.1, 2.7, 2.2];
    let ambient = [0.37, 0.48, 0.66];
    f.params.cloud.sun_radiance = std::array::from_fn(|i| direct[i] * light.direct[i]);
    f.params.cloud.ambient = std::array::from_fn(|i| ambient[i] * light.ambient[i]);
    f.params.weather = weather;
    f.params
        .cloud
        .validate()
        .map_err(|e| format!("owned light-cycle settings: {e:?}"))?;
    f.camera
        .validate()
        .map_err(|e| format!("owned light-cycle camera: {e:?}"))?;
    Ok(LightCycleFrame {
        frame: f,
        solar_ns,
        sky: light.sky,
    })
}

impl LightCycleFrame {
    /// Actual current scene planes and finite metric depth for the owned
    /// shader producer. All direct/cloud/ambient and sky coefficients derive
    /// from the same authored clock/weather, no unrelated screen-space tint.
    pub(crate) fn scene(self) -> Result<Scene, String> {
        let f = self.frame;
        let mut source = Vec::new();
        let mut rays = Vec::new();
        let mut ray_pixels = Vec::new();
        let sun = f.params.cloud.sun_direction;
        let direct = f.params.cloud.sun_radiance;
        let ambient = f.params.cloud.ambient;
        for y in 0..f.extent[1] {
            for x in 0..f.extent[0] {
                let d = f
                    .camera
                    .ray(f.extent, [x, y])
                    .map_err(|e| format!("owned solar ray: {e:?}"))?;
                let mut nearest = MAX_DISTANCE;
                let height = (d[1].max(0.) * 1.6).min(1.);
                let toward = ((d[0] * sun[0] + d[1] * sun[1]) + d[2] * sun[2]).clamp(0., 1.);
                // Ray-defined analytic sky, not a second cloud image or an
                // inferred atmosphere. The original source includes no cloud.
                let horizon = (1. - height).powi(2);
                let lobe = toward.powi(16);
                let base = [
                    0.35 - 0.18 * height,
                    0.55 - 0.16 * height,
                    0.9 - 0.04 * height,
                ];
                let rgb: [f32; 3] = std::array::from_fn(|i| {
                    base[i] * self.sky[i] + direct[i] * (0.025 * horizon + 0.22 * lobe)
                });
                let mut rgba = [rgb[0], rgb[1], rgb[2], 1.];
                if d[2] > 0. {
                    for (plane, min_x, max_x, base_height, albedo, alpha, ridge) in [
                        (130., -85., 0., 62., [0.18, 0.21, 0.24], 0.75, false),
                        (650., 65., 650., 46., [0.20, 0.25, 0.22], 0.50, true),
                    ] {
                        let distance = (plane - f.camera.origin[2]) / d[2];
                        let px = f.camera.origin[0] + distance * d[0];
                        let py = f.camera.origin[1] + distance * d[1];
                        // True analytic plane silhouette including a ridge
                        // profile, not a mask guessed from opaque RGB.
                        let ridge_height = if ridge {
                            let a = (1_f32 - ((px - 195.) / 155.).abs()).max(0.);
                            let b = (1_f32 - ((px - 440.) / 210.).abs()).max(0.);
                            110. * a + 96. * b
                        } else {
                            0.
                        };
                        if distance > 0.
                            && distance < nearest
                            && px >= min_x
                            && px <= max_x
                            && py >= -200.
                            && py <= base_height + ridge_height
                        {
                            nearest = distance;
                            // Both planes face the camera's side of world Z;
                            // explicit Lambert incidence from this real sun.
                            let incidence = (-sun[2]).max(0.);
                            let lit: [f32; 3] = std::array::from_fn(|i| {
                                albedo[i] * (ambient[i] + direct[i] * incidence * 0.35)
                            });
                            rgba = [lit[0], lit[1], lit[2], alpha];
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
