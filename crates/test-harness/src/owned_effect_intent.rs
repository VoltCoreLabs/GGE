//! Validated v2 requested intent -> existing finite reference shader controls.
//!
//! This owned-harness boundary never discovers geometry or infers environment,
//! strength or hardware budget. `Geometry` is an explicit caller-owned chart
//! description, not a native resource or submission proof. The actual owner
//! must independently admit current native inputs and consume a sealed graph
//! receipt before accepting a requested configuration. No GTA or IPC ACK.
use gge_presets::{EffectQuality, Preset, SCHEMA_VERSION};
use gge_shader_pack::{ao, diffuse, ssr};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prepared<T> {
    Original,
    Active(T),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    NotV2,
    MissingGeometry,
    InvalidControls,
    InvalidFrame(ao::Refusal),
}

/// The exact chart owner supplies these controls, not the global quality tier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReflectionControls {
    pub distance_m: f32,
    pub thickness_m: f32,
    pub strength: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffuseControls {
    pub radius_m: f32,
    pub thickness_m: f32,
    pub bounce_strength: f32,
    pub sky_strength: f32,
    /// Skylight has no v2 quality field. When bounce is not active, the owner
    /// explicitly chooses the shared gather kernel through this value.
    pub sky_only_quality: diffuse::Quality,
}

fn effects(p: &Preset) -> Result<&gge_presets::Effects, Refusal> {
    if p.schema_version() != SCHEMA_VERSION {
        return Err(Refusal::NotV2);
    }
    p.effects().ok_or(Refusal::NotV2)
}
fn strength(value: f32) -> Result<f32, Refusal> {
    let bits = value.to_bits();
    let magnitude = bits & 0x7fff_ffff;
    if (bits >> 31 != 0 && magnitude != 0) || !value.is_finite() || value > 1. {
        return Err(Refusal::InvalidControls);
    }
    // Use the effective SM5 controls. No dispatch for a nominal positive
    // subnormal that can flush to zero; negative raw nonzero is never valid.
    Ok(if magnitude < f32::MIN_POSITIVE.to_bits() {
        0.
    } else {
        value
    })
}
fn reflection_quality(q: EffectQuality) -> ssr::Quality {
    match q {
        EffectQuality::Low => ssr::Quality::Low,
        EffectQuality::Medium => ssr::Quality::Balanced,
        EffectQuality::High => ssr::Quality::High,
    }
}
fn diffuse_quality(q: EffectQuality) -> diffuse::Quality {
    match q {
        EffectQuality::Low => diffuse::Quality::Low,
        EffectQuality::Medium => diffuse::Quality::Balanced,
        EffectQuality::High => diffuse::Quality::High,
    }
}

/// Only a positive owner-qualified reflection strength needs current geometry.
/// The preset's reflections quality is the coarse trace budget, not an FPS or
/// automatic hardware-quality judgment.
pub fn reflections(
    preset: &Preset,
    geometry: Option<ao::Frame>,
    controls: ReflectionControls,
) -> Result<Prepared<ssr::Frame>, Refusal> {
    let intent = &effects(preset)?.reflections;
    if !preset.master_requested() || !intent.enabled {
        return Ok(Prepared::Original);
    }
    let strength = strength(controls.strength)?;
    if strength == 0. {
        return Ok(Prepared::Original);
    }
    let frame = ssr::Frame {
        geometry: geometry.ok_or(Refusal::MissingGeometry)?,
        settings: ssr::Settings {
            distance_m: controls.distance_m,
            thickness_m: controls.thickness_m,
            strength,
            quality: reflection_quality(intent.quality),
        },
    };
    frame.validate().map_err(Refusal::InvalidFrame)?;
    Ok(Prepared::Active(frame))
}

/// Independently gate the actual bounce and visible-sky terms. Both are part
/// of ONE gather/resolve/composite recipe; there is no split timing attribution.
/// Active bounce chooses the shared kernel through SSGI quality, otherwise use
/// the separately supplied sky-only kernel. No sky gain or data is inferred.
pub fn joint_diffuse(
    preset: &Preset,
    geometry: Option<ao::Frame>,
    controls: DiffuseControls,
) -> Result<Prepared<diffuse::Frame>, Refusal> {
    let intents = effects(preset)?;
    if !preset.master_requested() {
        return Ok(Prepared::Original);
    }
    let bounce = if intents.ssgi.enabled {
        strength(controls.bounce_strength)?
    } else {
        0.
    };
    let sky = if intents.skylight.enabled {
        strength(controls.sky_strength)?
    } else {
        0.
    };
    if bounce == 0. && sky == 0. {
        return Ok(Prepared::Original);
    }
    let frame = diffuse::Frame {
        geometry: geometry.ok_or(Refusal::MissingGeometry)?,
        settings: diffuse::Settings {
            radius_m: controls.radius_m,
            thickness_m: controls.thickness_m,
            bounce,
            sky,
            quality: if bounce > 0. {
                diffuse_quality(intents.ssgi.quality)
            } else {
                controls.sky_only_quality
            },
        },
    };
    frame.validate().map_err(Refusal::InvalidFrame)?;
    Ok(Prepared::Active(frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_presets::BuiltinProfile;
    use std::num::NonZeroU64;

    fn geometry() -> ao::Frame {
        let stamp = NonZeroU64::MIN;
        ao::Frame {
            stamp: ao::Stamp {
                generation: stamp,
                frame: stamp,
                submission: stamp,
            },
            extent: [33, 25],
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: 16_000_000,
            camera_cut: true,
            projection: ao::Projection {
                near: 0.1,
                far: 40.,
                tan_half_fov: [0.9, 0.7],
            },
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.04,
                strength: 1.,
                quality: ao::Quality::Balanced,
            },
        }
    }
    const REFLECTION: ReflectionControls = ReflectionControls {
        distance_m: 8.,
        thickness_m: 0.25,
        strength: 1.,
    };
    const DIFFUSE: DiffuseControls = DiffuseControls {
        radius_m: 3.75,
        thickness_m: 0.16,
        bounce_strength: 1.,
        sky_strength: 1.,
        sky_only_quality: diffuse::Quality::Balanced,
    };
    #[test]
    fn validated_quality_and_separate_effect_gates() {
        let original = Preset::builtin(BuiltinProfile::Natural)
            .unwrap()
            .migrate_v2();
        let mut json: serde_json::Value =
            serde_json::from_slice(&original.to_json().unwrap()).unwrap();
        let parse =
            |v: &serde_json::Value| Preset::from_json(&serde_json::to_vec(v).unwrap()).unwrap();
        json["master_enabled"] = serde_json::json!(true);
        for (quality, steps, kernel) in [
            ("low", 16, [4, 2]),
            ("medium", 32, [8, 2]),
            ("high", 64, [8, 4]),
        ] {
            for (bounce, sky, mask) in [
                (false, false, 0),
                (true, false, 1),
                (false, true, 2),
                (true, true, 3),
            ] {
                json["effects"]["reflections"] =
                    serde_json::json!({"enabled":true,"quality":quality});
                json["effects"]["ssgi"] = serde_json::json!({"enabled":bounce,"quality":quality});
                json["effects"]["skylight"] = serde_json::json!({"enabled":sky});
                let p = parse(&json);
                let Prepared::Active(ssr) = reflections(&p, Some(geometry()), REFLECTION).unwrap()
                else {
                    panic!()
                };
                assert_eq!(ssr.settings.quality.steps(), steps);
                match joint_diffuse(&p, Some(geometry()), DIFFUSE).unwrap() {
                    Prepared::Original => assert_eq!(mask, 0),
                    Prepared::Active(g) => {
                        assert_eq!(g.settings.lane_mask(), mask);
                        assert_eq!(
                            g.settings.quality.kernel(),
                            if bounce { kernel } else { [8, 2] }
                        );
                    }
                }
            }
        }
        let current = parse(&json);
        assert_eq!(
            reflections(&current, None, REFLECTION),
            Err(Refusal::MissingGeometry)
        );
        assert_eq!(
            joint_diffuse(&current, None, DIFFUSE),
            Err(Refusal::MissingGeometry)
        );
        for strength in [0., -0., f32::from_bits(1)] {
            assert_eq!(
                reflections(
                    &current,
                    None,
                    ReflectionControls {
                        strength,
                        ..REFLECTION
                    }
                ),
                Ok(Prepared::Original)
            );
        }
        assert_eq!(
            joint_diffuse(
                &current,
                None,
                DiffuseControls {
                    bounce_strength: 0.,
                    sky_strength: f32::from_bits(1),
                    ..DIFFUSE
                }
            ),
            Ok(Prepared::Original)
        );
        for strength in [-f32::from_bits(1), f32::NAN, 1.1] {
            assert_eq!(
                reflections(
                    &current,
                    None,
                    ReflectionControls {
                        strength,
                        ..REFLECTION
                    }
                ),
                Err(Refusal::InvalidControls)
            );
        }
        json["master_enabled"] = serde_json::json!(false);
        let off = parse(&json);
        assert_eq!(reflections(&off, None, REFLECTION), Ok(Prepared::Original));
        assert_eq!(joint_diffuse(&off, None, DIFFUSE), Ok(Prepared::Original));
        json["effects"]["reflections"]["quality"] = serde_json::json!("ultra");
        assert!(Preset::from_json(&serde_json::to_vec(&json).unwrap()).is_err());
        let legacy=Preset::from_json(b"{\"schema_version\":1,\"preset_name\":\"Legacy\",\"look\":\"natural\",\"master_enabled\":true,\"quality\":{\"tier\":\"balanced\",\"mode\":\"adaptive\",\"target_extra_gpu_ms\":1.5,\"max_vram_mib\":400}}").unwrap();
        assert_eq!(reflections(&legacy, None, REFLECTION), Err(Refusal::NotV2));
        assert_eq!(joint_diffuse(&legacy, None, DIFFUSE), Err(Refusal::NotV2));
    }
}
