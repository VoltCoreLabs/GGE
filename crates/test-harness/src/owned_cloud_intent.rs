//! Typed v2 cloud intent for the explicitly owned D3D11 reference lab.
//! A requested normalized coverage multiplier can only reduce the separately
//! qualified owner's actual current weather mask. No game weather discovery,
//! exposure, extinction, quality or effect acknowledgement is inferred.
use gge_presets::{Preset, owned_intent};
use gge_shader_pack::cloud::{self, temporal, weather::CoverageScale};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    NotV2,
    InvalidCoverage,
    MissingVolume,
    InvalidFrame(cloud::Refusal),
}
/// Prepare the checked current native owner volume, using only the preceding
/// successfully submitted covered frame (if any). On Original/off/failure,
/// the native owner must clear retained history. A returned active plan is
/// NOT evidence of a GPU dispatch or a runtime capability. For the separate
/// ground-shadow planner pass plan.current() to plan_covered, along with
/// independently qualified receiver/light inputs, for the exact same wire.
pub fn clouds(
    preset: &Preset,
    owner: Option<temporal::Frame>,
    preceding: Option<temporal::CoveredFrame>,
) -> Result<temporal::CoveredAction, Refusal> {
    let route = owned_intent::clouds(preset).map_err(|e| match e {
        owned_intent::CloudsRefusal::Schema => Refusal::NotV2,
        owned_intent::CloudsRefusal::InvalidCoverage => Refusal::InvalidCoverage,
    })?;
    let owned_intent::CloudsRoute::Active { coverage } = route else {
        return Ok(temporal::CoveredAction::Original);
    };
    let coverage = CoverageScale::new(coverage).map_err(|_| Refusal::InvalidCoverage)?;
    if coverage.is_empty() {
        return Ok(temporal::CoveredAction::Original);
    }
    temporal::select_covered(
        true,
        temporal::CoveredFrame {
            frame: owner.ok_or(Refusal::MissingVolume)?,
            coverage,
        },
        preceding,
    )
    .map_err(Refusal::InvalidFrame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gge_presets::BuiltinProfile;
    use gge_shader_pack::cloud::{
        Settings,
        temporal::{Camera, Frame, History, Quality},
        weather::{Blend, Parameters, Profile},
    };

    #[test]
    fn exact_v2_request_only_scales_known_weather_and_retires_large_history_changes() {
        let v2 = Preset::builtin(BuiltinProfile::Natural).unwrap();
        let mut legacy: serde_json::Value = serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
        legacy["schema_version"] = serde_json::json!(1);
        legacy.as_object_mut().unwrap().remove("effects");
        let v1 = Preset::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(clouds(&v1, None, None), Err(Refusal::NotV2));
        let requested = |master, enabled, amount| {
            let mut json: serde_json::Value =
                serde_json::from_slice(&v2.to_json().unwrap()).unwrap();
            json["master_enabled"] = serde_json::json!(master);
            json["effects"]["clouds"] = serde_json::json!({"enabled":enabled,"coverage":amount});
            Preset::from_json(&serde_json::to_vec(&json).unwrap()).unwrap()
        };
        for (master, enabled, amount) in [
            (false, true, 1.),
            (true, false, 1.),
            (true, true, 0.),
            (true, true, f64::from(2.0_f32.powi(-25))),
        ] {
            assert_eq!(
                clouds(&requested(master, enabled, amount), None, None),
                Ok(temporal::CoveredAction::Original),
            );
        }
        for invalid in [f64::NAN, f64::INFINITY, -0.01, 1.01] {
            assert!(CoverageScale::new(invalid).is_err());
        }
        let scaled = requested(true, true, 0.45);
        assert_eq!(clouds(&scaled, None, None), Err(Refusal::MissingVolume));
        let camera = Camera {
            origin: [0., 0., 0.],
            right: [1., 0., 0.],
            up: [0., 1., 0.],
            forward: [0., 0., 1.],
            tan_half_fov: [0.5, 0.3],
        };
        let mut frame = Frame {
            generation: 1,
            sequence: 1,
            extent: [8, 3],
            camera,
            params: Parameters {
                cloud: Settings {
                    origin: camera.origin,
                    time_seconds: 0.,
                    box_min: [-250., -100., 50.],
                    extinction_per_meter: 0.03,
                    box_max: [250., 100., 250.],
                    variation: 0.8,
                    wind: [2., 1.],
                    noise_scale: 0.02,
                    sun_direction: [0., 0., 1.],
                    anisotropy: 0.4,
                    sun_radiance: [1.5, 1.3, 1.],
                    ambient: [0.3, 0.4, 0.6],
                    steps: 32,
                    seed: 431,
                },
                weather: Blend::endpoint(Profile::Clear),
            },
            quality: Quality::Balanced,
            cut: false,
        };
        assert_eq!(
            clouds(&scaled, Some(frame), None),
            Ok(temporal::CoveredAction::Original)
        );
        frame.params.weather = Blend::endpoint(Profile::Storm);
        let mut malformed = frame;
        malformed.camera.origin[0] = f32::NAN;
        assert_eq!(
            clouds(&scaled, Some(malformed), None),
            Err(Refusal::InvalidFrame(cloud::Refusal::InvalidSettings))
        );
        let active = |preset: &Preset, current, previous| {
            let temporal::CoveredAction::Active(plan) =
                clouds(preset, Some(current), previous).unwrap()
            else {
                panic!("known weather and positive requested coverage")
            };
            plan
        };
        let full = active(&requested(true, true, 1.), frame, None);
        let temporal::Action::Active(legacy) = temporal::select(true, frame, None).unwrap() else {
            panic!("existing full weather must remain active")
        };
        let full_wire = frame.params.constants(frame.extent).unwrap();
        assert_eq!(full.march_constants().unwrap(), full_wire);
        assert_eq!(full.constants().unwrap(), legacy.constants().unwrap());

        frame.sequence = 2;
        frame.params.cloud.time_seconds = 0.125;
        let reduced = active(&scaled, frame, Some(full.current()));
        assert_eq!(
            (reduced.history(), reduced.previous()),
            (History::Weather, None)
        );
        let mut expected = frame.params.constants(frame.extent).unwrap();
        let effective = frame.params.weather.controls().unwrap()[0] * 0.45f32;
        expected[128..132].copy_from_slice(&effective.to_le_bytes());
        assert_eq!(reduced.march_constants().unwrap(), expected);

        frame.sequence = 3;
        frame.params.cloud.time_seconds = 0.25;
        let warm = active(&scaled, frame, Some(reduced.current()));
        assert_eq!(warm.history(), History::Reproject);
        assert_eq!(warm.previous(), Some(reduced.current()));
        frame.sequence = 4;
        frame.params.cloud.time_seconds = 0.375;
        let nearby = active(&requested(true, true, 0.451), frame, Some(warm.current()));
        assert_eq!(nearby.history(), History::Reproject);
        assert_eq!(nearby.previous(), Some(warm.current()));
    }
}
