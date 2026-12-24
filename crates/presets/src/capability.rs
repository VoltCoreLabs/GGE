//! Offline, fail-closed effect eligibility for local preset intent.
//!
//! The input families name the architectural contracts, not frame textures or a game
//! detection mechanism. No Legacy build/effect/input has verified production evidence yet.
//! Only a future runtime with established provenance can extend that catalog. In particular,
//! a shader lab pack, user request, profile or preset file is never capability evidence.
use crate::{EffectId, Preset};

/// Input family that would have to be established for the actual Legacy frame/build.
/// Environment includes the verified weather/time contract, not the requested preset weather.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputFamily {
    ColorHdr,
    Depth,
    Normals,
    Materials,
    Motion,
    Camera,
    Environment,
    PreUi,
    TransparentComposition,
    LightingIntegration,
}
impl InputFamily {
    const COUNT: usize = 10;

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ColorHdr => "color_hdr",
            Self::Depth => "depth",
            Self::Normals => "normals",
            Self::Materials => "materials",
            Self::Motion => "motion",
            Self::Camera => "camera",
            Self::Environment => "environment",
            Self::PreUi => "pre_ui",
            Self::TransparentComposition => "transparent_composition",
            Self::LightingIntegration => "lighting_integration",
        }
    }
}

/// Capability provenance is separate from the requested toggles and effect disposition.
/// The verified variant is eligibility only, never a runtime ACK or application report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceStatus {
    NoVerifiedBuild,
    NoEffectContract,
    MissingInput(InputFamily),
    VerifiedContractInputs,
}
impl EvidenceStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoVerifiedBuild => "no_verified_build",
            Self::NoEffectContract => "no_effect_contract",
            Self::MissingInput(_) => "missing_input",
            Self::VerifiedContractInputs => "verified_contract_inputs",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Unavailable,
    Verified,
}
impl Availability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Verified => "verified",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    Off,
    Unavailable,
    ReadyUnconfirmed,
}
impl Disposition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Unavailable => "unavailable",
            Self::ReadyUnconfirmed => "ready_unconfirmed",
        }
    }
}

/// A local UI/policy observation only. The pure gate has no live runtime, command channel,
/// hardware claims, revision acknowledgement or ability to mark an effect applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EffectDecision {
    pub effect: EffectId,
    /// Raw per-effect request, even with master off or missing capability.
    pub requested: bool,
    /// Raw request AND master request, before capability eligibility.
    pub effective: bool,
    pub availability: Availability,
    pub evidence: EvidenceStatus,
    pub disposition: Disposition,
    /// Always false in this offline gate. An engine ACK belongs to a different contract.
    pub applied: bool,
}

// Deliberately private: callers cannot feed a claimed/fabricated Legacy capability into the
// production API. It is an empty evidence catalog until the runtime proves a real build,
// effect contract and required current-frame inputs. Tests vary the predicate, not a game.
// The arrays use the closed internal EffectId/InputFamily discriminants, not persisted IDs.
#[derive(Default)]
struct EvidenceCatalog {
    verified_legacy_build: bool,
    effect_contracts: [bool; EffectId::ALL.len()],
    inputs: [bool; InputFamily::COUNT],
}

// Conservative required family gates for the planned Legacy paths. A family means a verified
// source/identity/generation contract, not merely "some buffer". These prerequisites are
// necessary, not sufficient to certify actual effect quality, performance or shipping support.
fn required(effect: EffectId) -> &'static [InputFamily] {
    use InputFamily::*;
    match effect {
        EffectId::G01 => &[ColorHdr, PreUi],
        EffectId::G02 => &[ColorHdr, Depth, Normals, Camera, PreUi],
        EffectId::G03 => &[
            ColorHdr,
            Depth,
            Normals,
            Motion,
            Camera,
            PreUi,
            LightingIntegration,
        ],
        EffectId::G04 => &[
            ColorHdr,
            Depth,
            Normals,
            Camera,
            Environment,
            PreUi,
            LightingIntegration,
        ],
        EffectId::G05 => &[
            ColorHdr,
            Depth,
            Normals,
            Materials,
            Motion,
            Camera,
            PreUi,
            TransparentComposition,
        ],
        EffectId::G06 => &[
            ColorHdr,
            Depth,
            Normals,
            Materials,
            Camera,
            PreUi,
            LightingIntegration,
        ],
        EffectId::G07 => &[
            ColorHdr,
            Depth,
            Camera,
            Environment,
            PreUi,
            TransparentComposition,
        ],
        EffectId::G08 => &[
            ColorHdr,
            Depth,
            Motion,
            Camera,
            Environment,
            PreUi,
            TransparentComposition,
        ],
        EffectId::G09 => &[
            ColorHdr,
            Depth,
            Normals,
            Materials,
            Motion,
            Camera,
            Environment,
            PreUi,
            TransparentComposition,
            LightingIntegration,
        ],
        EffectId::G10 => &[
            ColorHdr,
            Depth,
            Normals,
            Materials,
            Camera,
            PreUi,
            LightingIntegration,
        ],
        EffectId::G11 => &[ColorHdr, Environment, PreUi],
    }
}

fn evaluate(preset: &Preset, catalog: &EvidenceCatalog) -> [EffectDecision; EffectId::ALL.len()] {
    EffectId::ALL.map(|effect| {
        let requested = preset.effect_intent(effect);
        let effective = requested && preset.master_requested();
        let evidence = if !catalog.verified_legacy_build {
            EvidenceStatus::NoVerifiedBuild
        } else if !catalog.effect_contracts[effect as usize] {
            EvidenceStatus::NoEffectContract
        } else if let Some(input) = required(effect)
            .iter()
            .copied()
            .find(|input| !catalog.inputs[*input as usize])
        {
            EvidenceStatus::MissingInput(input)
        } else {
            EvidenceStatus::VerifiedContractInputs
        };
        let availability = if evidence == EvidenceStatus::VerifiedContractInputs {
            Availability::Verified
        } else {
            Availability::Unavailable
        };
        let disposition = match (effective, availability) {
            (false, _) => Disposition::Off,
            (true, Availability::Unavailable) => Disposition::Unavailable,
            (true, Availability::Verified) => Disposition::ReadyUnconfirmed,
        };
        EffectDecision {
            effect,
            requested,
            effective,
            availability,
            evidence,
            disposition,
            applied: false,
        }
    })
}

/// Evaluate all G01–G11 in stable effect ID order using the currently empty production
/// evidence catalog. Master-off preserves individual raw requests but makes them ineffective.
/// This returns eligibility, never an applied state; no runtime connection is opened.
pub fn production_gate(preset: &Preset) -> [EffectDecision; EffectId::ALL.len()] {
    evaluate(preset, &EvidenceCatalog::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BuiltinProfile;
    use serde_json::{Value, json};

    fn intent(master: bool, effects: bool) -> Preset {
        let p = Preset::builtin(BuiltinProfile::Natural).unwrap();
        let mut v: Value = serde_json::from_slice(&p.to_json().unwrap()).unwrap();
        v["master_enabled"] = json!(master);
        for effect in v["effects"].as_object_mut().unwrap().values_mut() {
            effect["enabled"] = json!(effects);
        }
        Preset::from_json(&serde_json::to_vec(&v).unwrap()).unwrap()
    }

    fn complete_fixture() -> EvidenceCatalog {
        // Predicate fixture only. No public catalog entry or actual Legacy evidence.
        EvidenceCatalog {
            verified_legacy_build: true,
            effect_contracts: [true; EffectId::ALL.len()],
            inputs: [true; InputFamily::COUNT],
        }
    }

    #[test]
    fn production_never_derives_capability_from_master_profile_or_intent() {
        for master in [false, true] {
            for wanted in [false, true] {
                let p = intent(master, wanted);
                for (id, d) in EffectId::ALL.into_iter().zip(production_gate(&p)) {
                    assert_eq!(d.effect, id);
                    assert_eq!(d.requested, wanted);
                    assert_eq!(d.effective, master && wanted);
                    assert_eq!(d.availability, Availability::Unavailable);
                    assert_eq!(d.evidence, EvidenceStatus::NoVerifiedBuild);
                    assert_eq!(
                        d.disposition,
                        if master && wanted {
                            Disposition::Unavailable
                        } else {
                            Disposition::Off
                        }
                    );
                    assert!(!d.applied);
                }
            }
        }
        let v1 = Preset::from_json(br#"{"schema_version":1,"preset_name":"Natural","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}"#).unwrap();
        for p in [v1.clone(), v1.migrate_v2()] {
            assert!(production_gate(&p).iter().all(|d| !d.requested
                && !d.effective
                && !d.applied
                && d.disposition == Disposition::Off));
        }
    }

    #[test]
    fn build_and_each_effect_contract_must_be_verified_independently() {
        let p = intent(true, true);
        let mut catalog = complete_fixture();
        catalog.verified_legacy_build = false;
        assert!(
            evaluate(&p, &catalog)
                .iter()
                .all(|d| d.evidence == EvidenceStatus::NoVerifiedBuild
                    && d.disposition == Disposition::Unavailable
                    && !d.applied)
        );
        catalog.verified_legacy_build = true;
        for id in EffectId::ALL {
            catalog.effect_contracts[id as usize] = false;
            let decisions = evaluate(&p, &catalog);
            for d in decisions {
                if d.effect == id {
                    assert_eq!(d.evidence, EvidenceStatus::NoEffectContract);
                    assert_eq!(d.availability, Availability::Unavailable);
                    assert_eq!(d.disposition, Disposition::Unavailable);
                } else {
                    assert_eq!(d.evidence, EvidenceStatus::VerifiedContractInputs);
                    assert_eq!(d.disposition, Disposition::ReadyUnconfirmed);
                }
                assert!(!d.applied);
            }
            catalog.effect_contracts[id as usize] = true;
        }
    }

    #[test]
    fn missing_required_families_fail_closed_without_claiming_unrelated_failures() {
        use InputFamily::*;
        let p = intent(true, true);
        for input in [
            ColorHdr,
            Depth,
            Normals,
            Materials,
            Motion,
            Camera,
            Environment,
            PreUi,
            TransparentComposition,
            LightingIntegration,
        ] {
            let mut catalog = complete_fixture();
            catalog.inputs[input as usize] = false;
            for d in evaluate(&p, &catalog) {
                if required(d.effect).contains(&input) {
                    assert_eq!(
                        d.evidence,
                        EvidenceStatus::MissingInput(input),
                        "{} needs {}",
                        d.effect.as_str(),
                        input.as_str()
                    );
                    assert_eq!(d.availability, Availability::Unavailable);
                    assert_eq!(d.disposition, Disposition::Unavailable);
                } else {
                    assert_eq!(d.evidence, EvidenceStatus::VerifiedContractInputs);
                    assert_eq!(d.disposition, Disposition::ReadyUnconfirmed);
                }
                assert!(!d.applied);
            }
        }
        // Independent expected requirements for the central known dependency families;
        // the private requirement table itself cannot serve as its sole witness.
        for (input, effects) in [
            (
                Depth,
                &[
                    EffectId::G02,
                    EffectId::G03,
                    EffectId::G05,
                    EffectId::G06,
                    EffectId::G07,
                    EffectId::G08,
                    EffectId::G09,
                    EffectId::G10,
                ][..],
            ),
            (
                Motion,
                &[EffectId::G03, EffectId::G05, EffectId::G08, EffectId::G09][..],
            ),
            (
                Environment,
                &[
                    EffectId::G04,
                    EffectId::G07,
                    EffectId::G08,
                    EffectId::G09,
                    EffectId::G11,
                ][..],
            ),
            (
                Materials,
                &[EffectId::G05, EffectId::G06, EffectId::G09, EffectId::G10][..],
            ),
            (
                LightingIntegration,
                &[
                    EffectId::G03,
                    EffectId::G04,
                    EffectId::G06,
                    EffectId::G09,
                    EffectId::G10,
                ][..],
            ),
        ] {
            let mut catalog = complete_fixture();
            catalog.inputs[input as usize] = false;
            let decisions = evaluate(&p, &catalog);
            for id in effects {
                assert_eq!(
                    decisions[*id as usize].evidence,
                    EvidenceStatus::MissingInput(input)
                );
            }
        }
    }

    #[test]
    fn even_complete_fixture_is_only_ready_unconfirmed_and_off_stays_off() {
        let catalog = complete_fixture();
        for master in [false, true] {
            for wanted in [false, true] {
                for d in evaluate(&intent(master, wanted), &catalog) {
                    assert_eq!(d.requested, wanted);
                    assert_eq!(d.effective, master && wanted);
                    assert_eq!(d.availability, Availability::Verified);
                    assert_eq!(d.evidence, EvidenceStatus::VerifiedContractInputs);
                    assert_eq!(
                        d.disposition,
                        if master && wanted {
                            Disposition::ReadyUnconfirmed
                        } else {
                            Disposition::Off
                        }
                    );
                    assert!(!d.applied);
                }
            }
        }
        assert_eq!(Availability::Unavailable.as_str(), "unavailable");
        assert_eq!(Availability::Verified.as_str(), "verified");
        assert_eq!(Disposition::Off.as_str(), "off");
        assert_eq!(Disposition::Unavailable.as_str(), "unavailable");
        assert_eq!(Disposition::ReadyUnconfirmed.as_str(), "ready_unconfirmed");
        assert_eq!(
            EvidenceStatus::NoVerifiedBuild.as_str(),
            "no_verified_build"
        );
        assert_eq!(
            EvidenceStatus::NoEffectContract.as_str(),
            "no_effect_contract"
        );
        assert_eq!(
            EvidenceStatus::MissingInput(InputFamily::Depth).as_str(),
            "missing_input"
        );
        assert_eq!(
            EvidenceStatus::VerifiedContractInputs.as_str(),
            "verified_contract_inputs"
        );
    }
}
