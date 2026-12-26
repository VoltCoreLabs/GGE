//! Explicit owned scene-linear HDR bloom intent and exact native control wire.
//! No game source, inferred UI stage, preset fields, transfer or tone mapping.
use crate::preview::{self, Evidence, FrameKey, ProducerStage, View};

pub const CONSTANT_BYTES: usize = 32;
pub const MAX_PIXELS: u32 = 262_144;
pub const MAX_DIMENSION: u32 = 4096;
pub const MAX_HDR: f32 = 64.;
pub const MIN_KNEE: f32 = 1. / 256.;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Radius {
    Small = 1,
    Medium = 2,
    Large = 3,
}
impl Radius {
    pub fn half_pixel_radius(self) -> u32 {
        self as u32
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    threshold: f32,
    knee: f32,
    strength: f32,
    radius: Radius,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Controls,
    Source(preview::Refusal),
    WrongStage,
    Extent,
}
fn nonnegative_magnitude(value: f32, max: f32) -> Option<u32> {
    let bits = value.to_bits();
    let magnitude = bits & 0x7fff_ffff;
    if (bits & 0x8000_0000 != 0 && magnitude != 0) || magnitude > max.to_bits() {
        None
    } else {
        Some(magnitude)
    }
}
impl Controls {
    /// Threshold is Rec709-relative HDR luminance [.25,16], knee is exactly
    /// zero or [1/256,threshold], strength [0,.5]. Raw sign and magnitude checks
    /// precede arithmetic: DAZ cannot authorize negative nonzero controls.
    /// Positive subnormal strength is canonical zero/no optional bloom.
    pub fn new(threshold: f32, knee: f32, strength: f32, radius: Radius) -> Result<Self, Refusal> {
        let t = nonnegative_magnitude(threshold, 16.).ok_or(Refusal::Controls)?;
        let k = nonnegative_magnitude(knee, threshold).ok_or(Refusal::Controls)?;
        let s = nonnegative_magnitude(strength, 0.5).ok_or(Refusal::Controls)?;
        if t < 0.25f32.to_bits() || (k != 0 && k < MIN_KNEE.to_bits()) {
            return Err(Refusal::Controls);
        }
        Ok(Self {
            threshold,
            knee: f32::from_bits(k),
            strength: if s < f32::MIN_POSITIVE.to_bits() {
                0.
            } else {
                strength
            },
            radius,
        })
    }
    pub fn parameters(self) -> (f32, f32, f32, Radius) {
        (self.threshold, self.knee, self.strength, self.radius)
    }
    pub fn is_zero(self) -> bool {
        self.strength.to_bits() == 0
    }
}
pub fn half_extent([w, h]: [u32; 2]) -> Result<[u32; 2], Refusal> {
    if !(1..=MAX_DIMENSION).contains(&w)
        || !(1..=MAX_DIMENSION).contains(&h)
        || w.checked_mul(h).is_none_or(|n| n > MAX_PIXELS)
    {
        return Err(Refusal::Extent);
    }
    Ok([w.div_ceil(2), h.div_ceil(2)])
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: FrameKey,
    source: View,
    half: [u32; 2],
    controls: Controls,
}
impl Work {
    pub fn frame(self) -> FrameKey {
        self.frame
    }
    pub fn source(self) -> View {
        self.source
    }
    pub fn half_extent(self) -> [u32; 2] {
        self.half
    }
    pub fn controls(self) -> Controls {
        self.controls
    }
    /// Same 32B on all four actual passes.
    pub fn wire(self) -> [u8; CONSTANT_BYTES] {
        let (threshold, knee, strength, radius) = self.controls.parameters();
        let [w, h] = self.source.extent;
        let words = [
            threshold.to_bits(),
            knee.to_bits(),
            strength.to_bits(),
            0,
            w,
            h,
            radius.half_pixel_radius(),
            0,
        ];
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
/// An actual owned original bypass, not a draw or an exposure change. Active
/// bloom requires explicit exact current pre-UI HDR owner attestation, never
/// a descriptor-based inference or old encoded/display-linear output.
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
    match preview::verified_stage(frame, evidence, source).map_err(Refusal::Source)? {
        ProducerStage::OwnedPreUiSceneLinearRec709 => {}
        _ => return Err(Refusal::WrongStage),
    }
    Ok(Action::Apply(Work {
        frame,
        source,
        half: half_extent(source.extent)?,
        controls,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::ViewFormat;
    use std::num::NonZeroU64;
    #[test]
    fn bounded_bloom_odd_extent_raw_controls_and_owner_stage() {
        let nz = |n| NonZeroU64::new(n).unwrap();
        let frame = FrameKey {
            device_generation: nz(1),
            frame_id: nz(2),
        };
        let source = View {
            resource: nz(7),
            format: ViewFormat::Rgba32Float,
            extent: [5, 3],
            samples: 1,
            mip_level: 0,
            array_slice: 0,
        };
        let evidence = Evidence {
            frame,
            proven_view: source,
            stage: ProducerStage::OwnedPreUiSceneLinearRec709,
        };
        for (t, k, s) in [
            (0.24, 0., 0.2),
            (16.01, 0.5, 0.2),
            (f32::NAN, 0., 0.2),
            (1., -f32::from_bits(1), 0.2),
            (1., f32::from_bits(1), 0.2),
            (1., 1.01, 0.2),
            (1., f32::INFINITY, 0.2),
            (1., 0.1, -f32::from_bits(1)),
            (1., 0.1, 0.51),
            (1., 0.1, f32::NAN),
        ] {
            assert_eq!(
                Controls::new(t, k, s, Radius::Small),
                Err(Refusal::Controls)
            );
        }
        for z in [0., -0., f32::from_bits(1), f32::from_bits(0x007f_ffff)] {
            let p = Controls::new(1., -0., z, Radius::Small).unwrap();
            assert!(p.is_zero());
            assert_eq!(p.parameters().1.to_bits(), 0);
            assert_eq!(
                select(true, Some(p), frame, source, None),
                Ok(Action::Original)
            );
        }
        assert_eq!(
            select(false, None, frame, source, None),
            Ok(Action::Original)
        );
        let p = Controls::new(1., 0.5, 0.25, Radius::Large).unwrap();
        let Action::Apply(work) = select(true, Some(p), frame, source, Some(evidence)).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (work.source(), work.frame(), work.half_extent()),
            (source, frame, [3, 2])
        );
        let words: [u32; 8] = std::array::from_fn(|i| {
            u32::from_le_bytes(work.wire()[4 * i..4 * i + 4].try_into().unwrap())
        });
        assert_eq!(
            words,
            [
                1f32.to_bits(),
                0.5f32.to_bits(),
                0.25f32.to_bits(),
                0,
                5,
                3,
                3,
                0
            ]
        );
        for (full, half) in [
            ([1, 1], [1, 1]),
            ([2, 4], [1, 2]),
            ([85, 3083], [43, 1542]),
            ([4096, 64], [2048, 32]),
        ] {
            assert_eq!(half_extent(full), Ok(half));
        }
        for full in [[0, 1], [4097, 1], [4096, 65], [u32::MAX, u32::MAX]] {
            assert_eq!(half_extent(full), Err(Refusal::Extent));
        }
        assert!(select(true, Some(p), frame, source, None).is_err());
        assert!(
            select(
                true,
                Some(p),
                FrameKey {
                    frame_id: nz(3),
                    ..frame
                },
                source,
                Some(evidence)
            )
            .is_err()
        );
        assert!(
            select(
                true,
                Some(p),
                frame,
                View {
                    resource: nz(8),
                    ..source
                },
                Some(evidence)
            )
            .is_err()
        );
        assert!(
            select(
                true,
                Some(p),
                frame,
                source,
                Some(Evidence {
                    stage: ProducerStage::PostUiOrUnknown,
                    ..evidence
                })
            )
            .is_err()
        );
        let encoded = View {
            format: ViewFormat::Rgba8Unorm,
            ..source
        };
        assert_eq!(
            select(
                true,
                Some(p),
                frame,
                encoded,
                Some(Evidence {
                    proven_view: encoded,
                    stage: ProducerStage::OwnedAlreadyEncodedSrgb,
                    ..evidence
                })
            ),
            Err(Refusal::WrongStage)
        );
    }
}
