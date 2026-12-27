//! Strict v2 G06/G09/G10 requests for the existing owned native planners.
//! Toggles select only consideration of explicit current owner controls;
//! they never discover weather, lights, material/skin classes or strength.
//! No native allocation/submission or capability acknowledgement here.
use gge_presets::{Preset, owned_intent};
use gge_shader_pack::{ao, contact, material, water};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal<E> {
    NotV2,
    Owner(E),
}

/// Use the existing owner timeline, including the dry wetness-only transition
/// without GPU work. Every call carries the actual owner's current stamp;
/// off ignores optional inputs while retiring the old committed work.
/// Only commit Apply after the native checked graph actually succeeded.
pub fn water_wetness(
    planner: &mut water::Planner,
    preset: &Preset,
    frame: water::Frame,
    inputs: Option<water::Inputs>,
) -> Result<water::Action, Refusal<water::Error>> {
    let enabled = match owned_intent::water_wetness_requested(preset) {
        Ok(enabled) => enabled,
        Err(_) => {
            // Retire a newer incompatible request, never a stale one.
            planner.plan(false, frame, None).map_err(Refusal::Owner)?;
            return Err(Refusal::NotV2);
        }
    };
    planner.plan(enabled, frame, inputs).map_err(Refusal::Owner)
}

/// Distinct explicit owned wave/detail and foam source. The preset cannot
/// mint its mask, normal, shoreline, native geometry or weather authority.
pub fn water_detail_foam(
    planner: &mut water::WavePlanner,
    preset: &Preset,
    frame: water::Frame,
    inputs: Option<water::WaveInputs>,
) -> Result<water::WaveAction, Refusal<water::Error>> {
    let enabled = match owned_intent::water_wetness_requested(preset) {
        Ok(enabled) => enabled,
        Err(_) => {
            planner.plan(false, frame, None).map_err(Refusal::Owner)?;
            return Err(Refusal::NotV2);
        }
    };
    planner.plan(enabled, frame, inputs).map_err(Refusal::Owner)
}

/// The owner supplies actual geometry, direct/ambient source and explicitly
/// classified material/skin input views. No missing classification is
/// invented. Only commit Apply after actual checked native completion.
pub fn materials(
    planner: &mut material::Planner,
    preset: &Preset,
    frame: material::Frame,
    inputs: Option<material::Inputs>,
) -> Result<material::Action, Refusal<material::Error>> {
    let enabled = match owned_intent::materials_requested(preset) {
        Ok(enabled) => enabled,
        Err(_) => {
            planner.plan(false, frame, None).map_err(Refusal::Owner)?;
            return Err(Refusal::NotV2);
        }
    };
    planner.plan(enabled, frame, inputs).map_err(Refusal::Owner)
}

/// Explicit v2 lacquer source still requires the same validated material
/// toggle plus actual current owner proof; no preset-synthesized mask.
pub fn material_clear_coat(
    planner: &mut material::CoatPlanner,
    preset: &Preset,
    frame: material::Frame,
    inputs: Option<material::CoatInputs>,
) -> Result<material::CoatAction, Refusal<material::Error>> {
    let enabled = match owned_intent::materials_requested(preset) {
        Ok(enabled) => enabled,
        Err(_) => {
            planner.plan(false, frame, None).map_err(Refusal::Owner)?;
            return Err(Refusal::NotV2);
        }
    };
    planner.plan(enabled, frame, inputs).map_err(Refusal::Owner)
}

/// Only request the existing directional contact-shadow trace/resolve path.
/// The actual owner supplies current geometry/light/mask proof and only its
/// preceding successfully submitted frame. On Original or refusal the owner
/// must invalidate retained history; no temporal authority is minted here.
pub fn contact_shadows(
    preset: &Preset,
    frame: contact::Frame,
    inputs: Option<contact::Inputs>,
    preceding: Option<contact::Frame>,
) -> Result<contact::Action, Refusal<ao::Refusal>> {
    let enabled = owned_intent::contact_shadows_requested(preset).map_err(|_| Refusal::NotV2)?;
    contact::select(enabled, frame, inputs, preceding).map_err(Refusal::Owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_presets::BuiltinProfile;
    use gge_shader_pack::weather_light as wl;
    use std::num::NonZeroU64;

    #[test]
    fn separate_surface_toggles_and_owner_noop_or_refusal() {
        let v2 = Preset::builtin(BuiltinProfile::Natural).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
        let mut legacy = json.clone();
        legacy["schema_version"] = serde_json::json!(1);
        legacy.as_object_mut().unwrap().remove("effects");
        let v1 = Preset::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        let n = NonZeroU64::MIN;
        let g = ao::Frame {
            stamp: ao::Stamp {
                generation: n,
                frame: n,
                submission: n,
            },
            extent: [8, 3],
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            origin: [0.; 3],
            clock_ns: 20_000_000,
            camera_cut: true,
            projection: ao::Projection {
                near: 0.5,
                far: 20.,
                tan_half_fov: [0.72, 0.54],
            },
            settings: ao::Settings {
                radius_m: 1.,
                angular_bias: 0.04,
                strength: 1.,
                quality: ao::Quality::Low,
            },
        };
        let w = water::Frame {
            weather: wl::Frame {
                geometry: g,
                solar_ns: 12 * 3600 * wl::SECOND_NS,
                target: Some(wl::Weather::Rain),
                duration_ns: wl::SECOND_NS,
            },
            settings: water::Settings {
                water_strength: 1.,
                wetness_strength: 1.,
                max_distance: 10.,
                thickness: 0.35,
                absorption: [0.18, 0.08, 0.035],
                quality: water::Quality::Low,
            },
            light: water::Light {
                to_sun: [0., 0.8, -0.6],
                radiance: [1.; 3],
            },
        };
        let m = material::Frame {
            geometry: g,
            strength: 0.8,
            light: material::Light {
                to_light: [0., 0., -1.],
                direct: [1.; 3],
                ambient: [0.2; 3],
            },
        };
        let cs = contact::Frame {
            geometry: g,
            settings: contact::Settings {
                to_light: [0., 0.6, 0.8],
                distance_m: 3.,
                thickness_m: 0.16,
                strength: 0.9,
                quality: contact::Quality::Balanced,
            },
        };
        for (master, water_enabled, material_enabled, contact_enabled) in [
            (false, true, true, true),
            (true, false, false, false),
            (true, true, false, false),
            (true, false, true, false),
            (true, false, false, true),
            (true, true, true, true),
        ] {
            json["master_enabled"] = serde_json::json!(master);
            json["effects"]["water_wetness"]["enabled"] = serde_json::json!(water_enabled);
            json["effects"]["materials"]["enabled"] = serde_json::json!(material_enabled);
            json["effects"]["contact_shadows"]["enabled"] = serde_json::json!(contact_enabled);
            let preset = Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap();
            let mut wp = water::Planner::default();
            let mut mp = material::Planner::default();
            assert_eq!(
                water_wetness(&mut wp, &preset, w, None),
                if master && water_enabled {
                    Err(Refusal::Owner(water::Error::MissingInputs))
                } else {
                    Ok(water::Action::Original)
                }
            );
            assert_eq!(
                materials(&mut mp, &preset, m, None),
                if master && material_enabled {
                    Err(Refusal::Owner(material::Error::MissingInputs))
                } else {
                    Ok(material::Action::Original)
                }
            );
            assert_eq!(
                contact_shadows(&preset, cs, None, None),
                if master && contact_enabled {
                    Err(Refusal::Owner(ao::Refusal::MissingInputs))
                } else {
                    Ok(contact::Action::Original)
                }
            );
            let mut zero_cs = cs;
            zero_cs.settings.strength = f32::from_bits(1);
            assert_eq!(
                contact_shadows(&preset, zero_cs, None, Some(cs)),
                Ok(contact::Action::Original)
            );
            assert_eq!(contact_shadows(&v1, cs, None, None), Err(Refusal::NotV2));
            let mut zero_w = w;
            let mut zero_m = m;
            let next = NonZeroU64::new(2).unwrap();
            zero_w.weather.geometry.stamp.submission = next;
            zero_m.geometry.stamp.submission = next;
            zero_w.settings.water_strength = f32::from_bits(1);
            zero_w.settings.wetness_strength = 0.;
            zero_m.strength = 0.;
            assert_eq!(
                water_wetness(&mut wp, &preset, zero_w, None),
                Ok(water::Action::Original)
            );
            assert_eq!(
                materials(&mut mp, &preset, zero_m, None),
                Ok(material::Action::Original)
            );
            assert_eq!(
                water_wetness(&mut wp, &v1, w, None),
                Err(Refusal::Owner(water::Error::Stale))
            );
            assert_eq!(
                materials(&mut mp, &v1, m, None),
                Err(Refusal::Owner(material::Error::Stale))
            );
            zero_w.weather.geometry.stamp.submission = NonZeroU64::new(3).unwrap();
            zero_m.geometry.stamp.submission = NonZeroU64::new(3).unwrap();
            assert_eq!(
                water_wetness(&mut wp, &v1, zero_w, None),
                Err(Refusal::NotV2)
            );
            assert_eq!(materials(&mut mp, &v1, zero_m, None), Err(Refusal::NotV2));
        }
    }
}
