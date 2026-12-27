//! Conservative, explicit owned display-linear spatial edge smoothing.
//! No inferred game stage, temporal history, FXAA/TAA equivalence, transfer
//! or preset fields.
use crate::{
    color_grade::{self, Evidence, Stage},
    preview::{FrameKey, View, ViewFormat},
};
pub const CONSTANT_BYTES: usize = 32;
pub const MIN_CONTRAST: f32 = 1. / 256.;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    threshold: f32,
    strength: f32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Controls,
    MissingEvidence,
    StaleEvidence,
    WrongStage,
    Source,
    Extent,
}
impl Controls {
    /// Rec709-relative display-linear contrast threshold [1/256,.5],
    /// normalized symmetric smoothing strength [0,.5]. Raw checks precede
    /// arithmetic so DAZ cannot authorize a negative nonzero strength.
    pub fn new(threshold: f32, strength: f32) -> Result<Self, Refusal> {
        let t = threshold.to_bits();
        let s = strength.to_bits();
        let mag = s & 0x7fff_ffff;
        if !(MIN_CONTRAST.to_bits()..=0.5f32.to_bits()).contains(&t)
            || (s & 0x8000_0000 != 0 && mag != 0)
            || mag > 0.5f32.to_bits()
        {
            return Err(Refusal::Controls);
        }
        Ok(Self {
            threshold,
            strength: if mag < f32::MIN_POSITIVE.to_bits() {
                0.
            } else {
                strength
            },
        })
    }
    pub fn parameters(self) -> (f32, f32) {
        (self.threshold, self.strength)
    }
    pub fn is_zero(self) -> bool {
        self.strength.to_bits() == 0
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: FrameKey,
    source: View,
    controls: Controls,
}
impl Work {
    pub fn frame(self) -> FrameKey {
        self.frame
    }
    pub fn source(self) -> View {
        self.source
    }
    pub fn controls(self) -> Controls {
        self.controls
    }
    pub fn wire(self) -> [u8; CONSTANT_BYTES] {
        let (t, s) = self.controls.parameters();
        let [w, h] = self.source.extent;
        let words = [t.to_bits(), s.to_bits(), 0, 0, w, h, 0, 0];
        let mut bytes = [0; CONSTANT_BYTES];
        for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            out.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Original,
    Apply(Work),
}
/// OFF, effective zero or a source too small to contain any real 3×3
/// neighborhood returns the original, no optional output/resource/dispatch.
/// Active work requires exact current explicit known linear display source.
pub fn select(
    enabled: bool,
    controls: Option<Controls>,
    frame: FrameKey,
    source: View,
    evidence: Option<Evidence>,
) -> Result<Action, Refusal> {
    if !enabled {
        return Ok(Action::Original);
    }
    let controls = controls.ok_or(Refusal::Controls)?;
    if controls.is_zero() {
        return Ok(Action::Original);
    }
    let proof = evidence.ok_or(Refusal::MissingEvidence)?;
    if proof.frame != frame {
        return Err(Refusal::StaleEvidence);
    }
    if proof.stage != Stage::OwnedPostToneMapDisplayLinearRec709 {
        return Err(Refusal::WrongStage);
    }
    if proof.source != source
        || source.format != ViewFormat::Rgba32Float
        || source.samples != 1
        || source.mip_level != 0
        || source.array_slice != 0
    {
        return Err(Refusal::Source);
    }
    if !color_grade::extent_valid(source.extent) {
        return Err(Refusal::Extent);
    }
    if source.extent.into_iter().any(|d| d < 3) {
        return Ok(Action::Original);
    }
    Ok(Action::Apply(Work {
        frame,
        source,
        controls,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;
    #[test]
    fn exact_spatial_aa_controls_current_source_and_small_original() {
        let n = |v| NonZeroU64::new(v).unwrap();
        let frame = FrameKey {
            device_generation: n(1),
            frame_id: n(2),
        };
        let source = View {
            resource: n(7),
            format: ViewFormat::Rgba32Float,
            extent: [5, 3],
            samples: 1,
            mip_level: 0,
            array_slice: 0,
        };
        let evidence = Evidence {
            frame,
            source,
            stage: Stage::OwnedPostToneMapDisplayLinearRec709,
        };
        for t in [0., f32::from_bits(1), 0.51, f32::NAN, f32::INFINITY] {
            assert_eq!(Controls::new(t, 0.2), Err(Refusal::Controls));
        }
        for s in [0.51, -f32::from_bits(1), -1., f32::NAN, f32::INFINITY] {
            assert_eq!(Controls::new(0.125, s), Err(Refusal::Controls));
        }
        for z in [0., -0., f32::from_bits(1), f32::from_bits(0x007f_ffff)] {
            let p = Controls::new(0.125, z).unwrap();
            assert!(p.is_zero());
            assert_eq!(
                select(true, Some(p), frame, source, None),
                Ok(Action::Original)
            );
        }
        assert_eq!(
            select(false, None, frame, source, None),
            Ok(Action::Original)
        );
        let p = Controls::new(0.125, 0.5).unwrap();
        let Action::Apply(work) = select(true, Some(p), frame, source, Some(evidence)).unwrap()
        else {
            panic!()
        };
        assert_eq!((work.frame(), work.source()), (frame, source));
        let words: [u32; 8] = std::array::from_fn(|i| {
            u32::from_le_bytes(work.wire()[4 * i..(i + 1) * 4].try_into().unwrap())
        });
        assert_eq!(
            words,
            [0.125f32.to_bits(), 0.5f32.to_bits(), 0, 0, 5, 3, 0, 0]
        );
        for extent in [[1, 1], [5, 2], [2, 5]] {
            let small = View { extent, ..source };
            assert_eq!(
                select(
                    true,
                    Some(p),
                    frame,
                    small,
                    Some(Evidence {
                        source: small,
                        ..evidence
                    })
                ),
                Ok(Action::Original)
            );
        }
        assert_eq!(
            select(true, Some(p), frame, source, None),
            Err(Refusal::MissingEvidence)
        );
        assert_eq!(
            select(
                true,
                Some(p),
                FrameKey {
                    frame_id: n(3),
                    ..frame
                },
                source,
                Some(evidence)
            ),
            Err(Refusal::StaleEvidence)
        );
        assert_eq!(
            select(
                true,
                Some(p),
                frame,
                source,
                Some(Evidence {
                    stage: Stage::EncodedSceneLinearOrUnknown,
                    ..evidence
                })
            ),
            Err(Refusal::WrongStage)
        );
        assert_eq!(
            select(
                true,
                Some(p),
                frame,
                View {
                    resource: n(8),
                    ..source
                },
                Some(evidence)
            ),
            Err(Refusal::Source)
        );
        let huge = View {
            extent: [4096, 4096],
            ..source
        };
        assert_eq!(
            select(
                true,
                Some(p),
                frame,
                huge,
                Some(Evidence {
                    source: huge,
                    ..evidence
                })
            ),
            Err(Refusal::Extent)
        );
    }
}
