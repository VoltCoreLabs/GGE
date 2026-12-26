//! Explicit owner-supplied display-linear grading. No color-space inference,
//! preset migration, scene-light adjustment, transfer function or game hook.
use crate::preview::{FrameKey, View, ViewFormat};

pub const CONSTANT_BYTES: usize = 48;
pub const MAX_PIXELS: u32 = 262_144;
pub const MAX_DIMENSION: u32 = 4096;

/// Distinct from scene-linear HDR and from display-encoded sRGB/UNORM.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    OwnedPostToneMapDisplayLinearRec709,
    EncodedSceneLinearOrUnknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub frame: FrameKey,
    pub source: View,
    pub stage: Stage,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    gains: [f32; 3],
    saturation: f32,
    contrast: f32,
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
    pub const NEUTRAL: Self = Self {
        gains: [1.; 3],
        saturation: 1.,
        contrast: 1.,
    };

    /// Explicit RGB gains, not a guessed temperature from source pixels.
    /// Positive subnormal saturation is canonical zero (SM5 FTZ); negative
    /// subnormals, infinities and NaNs are not valid controls.
    pub fn new(gains: [f32; 3], saturation: f32, contrast: f32) -> Result<Self, Refusal> {
        // Raw classification precedes arithmetic: a caller's DAZ mode
        // must never turn a negative nonzero subnormal into permitted -0.
        let bits = saturation.to_bits();
        let magnitude = bits & 0x7fff_ffff;
        if gains.iter().any(|g| !(0.5..=2.).contains(g))
            || (bits & 0x8000_0000 != 0 && magnitude != 0)
            || magnitude > 2f32.to_bits()
            || !(0.5..=1.5).contains(&contrast)
        {
            return Err(Refusal::Controls);
        }
        Ok(Self {
            gains,
            saturation: if magnitude < f32::MIN_POSITIVE.to_bits() {
                0.
            } else {
                saturation
            },
            contrast,
        })
    }

    pub fn is_neutral(self) -> bool {
        self == Self::NEUTRAL
    }

    pub fn parameters(self) -> ([f32; 3], f32, f32) {
        (self.gains, self.saturation, self.contrast)
    }
    /// Encode controls for a planned closed graph whose actual current
    /// ToneLinear writer will be checked natively. This is bytes ONLY, not
    /// Evidence of a produced source or an accepted frame. Neutral is Original.
    pub fn planned_wire(self, extent: [u32; 2]) -> Result<Option<[u8; CONSTANT_BYTES]>, Refusal> {
        if self.is_neutral() {
            return Ok(None);
        }
        if !extent_valid(extent) {
            return Err(Refusal::Extent);
        }
        Ok(Some(encode_wire(self, extent)))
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
        encode_wire(self.controls, self.source.extent)
    }
}
fn encode_wire(controls: Controls, [w, h]: [u32; 2]) -> [u8; CONSTANT_BYTES] {
    let ([r, g, b], s, c) = controls.parameters();
    let words = [
        r.to_bits(),
        g.to_bits(),
        b.to_bits(),
        s.to_bits(),
        c.to_bits(),
        0,
        0,
        0,
        w,
        h,
        0,
        0,
    ];
    let mut bytes = [0; CONSTANT_BYTES];
    for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        out.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Original,
    Grade(Work),
}
pub fn extent_valid([w, h]: [u32; 2]) -> bool {
    (1..=MAX_DIMENSION).contains(&w)
        && (1..=MAX_DIMENSION).contains(&h)
        && w.checked_mul(h).is_some_and(|n| n <= MAX_PIXELS)
}
/// Original returns the actual upstream texture: no optional output allocation,
/// shader or dispatch. On a nonneutral enabled grade, explicit exact current
/// source authority is required before optional work. The native graph still
/// validates the actual device/view, separate output backing and current CB.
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
    if controls.is_neutral() {
        return Ok(Action::Original);
    }
    let proof = evidence.ok_or(Refusal::MissingEvidence)?;
    if proof.frame != frame {
        return Err(Refusal::StaleEvidence);
    }
    if proof.source != source
        || source.format != ViewFormat::Rgba32Float
        || source.samples != 1
        || source.mip_level != 0
        || source.array_slice != 0
    {
        return Err(Refusal::Source);
    }
    if proof.stage != Stage::OwnedPostToneMapDisplayLinearRec709 {
        return Err(Refusal::WrongStage);
    }
    if !extent_valid(source.extent) {
        return Err(Refusal::Extent);
    }
    Ok(Action::Grade(Work {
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
    fn exact_grade_controls_and_current_owner_source() {
        let n = |v| NonZeroU64::new(v).unwrap();
        let frame = FrameKey {
            device_generation: n(1),
            frame_id: n(2),
        };
        let source = View {
            resource: n(7),
            format: ViewFormat::Rgba32Float,
            extent: [16, 9],
            samples: 1,
            mip_level: 0,
            array_slice: 0,
        };
        let evidence = Evidence {
            frame,
            source,
            stage: Stage::OwnedPostToneMapDisplayLinearRec709,
        };
        assert_eq!(
            select(false, None, frame, source, None),
            Ok(Action::Original)
        );
        assert_eq!(
            select(true, Some(Controls::NEUTRAL), frame, source, None),
            Ok(Action::Original)
        );
        for v in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -f32::from_bits(1),
            -1.,
            2.01,
        ] {
            assert_eq!(Controls::new([1.; 3], v, 1.), Err(Refusal::Controls));
        }
        for v in [f32::NAN, f32::INFINITY, 0.49, 2.01] {
            assert_eq!(Controls::new([1., v, 1.], 1., 1.), Err(Refusal::Controls));
        }
        for v in [f32::NAN, 0.49, 1.51] {
            assert_eq!(Controls::new([1.; 3], 1., v), Err(Refusal::Controls));
        }
        for bits in [0x8000_0001, 0x807f_ffff] {
            assert_eq!(
                Controls::new([1.; 3], f32::from_bits(bits), 1.),
                Err(Refusal::Controls)
            );
        }
        for (bits, expected) in [
            (0x8000_0000, 0),
            (1, 0),
            (0x007f_ffff, 0),
            (0x0080_0000, 0x0080_0000),
        ] {
            assert_eq!(
                Controls::new([1.; 3], f32::from_bits(bits), 1.)
                    .unwrap()
                    .parameters()
                    .1
                    .to_bits(),
                expected
            );
        }
        let p = Controls::new([0.5, 2., 1.], f32::from_bits(1), 1.5).unwrap();
        assert_eq!(p.parameters().1.to_bits(), 0);
        let Action::Grade(work) = select(true, Some(p), frame, source, Some(evidence)).unwrap()
        else {
            panic!()
        };
        assert_eq!(p.planned_wire(source.extent).unwrap(), Some(work.wire()));
        assert_eq!(Controls::NEUTRAL.planned_wire(source.extent).unwrap(), None);
        assert_eq!(p.planned_wire([0, 9]), Err(Refusal::Extent));
        let words: [u32; 12] = std::array::from_fn(|i| {
            u32::from_le_bytes(work.wire()[4 * i..4 * i + 4].try_into().unwrap())
        });
        assert_eq!(
            words,
            [
                0.5f32.to_bits(),
                2f32.to_bits(),
                1f32.to_bits(),
                0,
                1.5f32.to_bits(),
                0,
                0,
                0,
                16,
                9,
                0,
                0
            ]
        );
        for (f, v, e, why) in [
            (
                FrameKey {
                    frame_id: n(3),
                    ..frame
                },
                source,
                evidence,
                Refusal::StaleEvidence,
            ),
            (
                frame,
                View {
                    resource: n(8),
                    ..source
                },
                evidence,
                Refusal::Source,
            ),
            (
                frame,
                source,
                Evidence {
                    stage: Stage::EncodedSceneLinearOrUnknown,
                    ..evidence
                },
                Refusal::WrongStage,
            ),
        ] {
            assert_eq!(select(true, Some(p), f, v, Some(e)), Err(why));
        }
        for v in [
            View {
                format: ViewFormat::Rgba8Unorm,
                ..source
            },
            View {
                samples: 4,
                ..source
            },
            View {
                mip_level: 1,
                ..source
            },
            View {
                array_slice: 1,
                ..source
            },
            View {
                extent: [4096, 4096],
                ..source
            },
        ] {
            assert!(
                select(
                    true,
                    Some(p),
                    frame,
                    v,
                    Some(Evidence {
                        source: v,
                        ..evidence
                    })
                )
                .is_err()
            );
        }
    }
}
