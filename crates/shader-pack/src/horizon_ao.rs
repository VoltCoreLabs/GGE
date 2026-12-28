//! Explicit owned current-only horizon-inspired ambient occlusion.
//! The legitimate owner supplies the exact current original and a known
//! unoccluded additive diffuse ambient component (never inferred from RGB).
use crate::ao::{Format, Projection, Space, Stamp, View};
use std::num::NonZeroU64;
pub const CONSTANT_BYTES: usize = 48;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub stamp: Stamp,
    pub extent: [u32; 2],
    pub projection: Projection,
    pub space: Space,
    pub radius: f32,
    pub bias: f32,
    pub strength: f32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    InvalidControls,
    UnsupportedProjection,
    MissingInputs,
    StaleEvidence,
    InvalidViews,
    Aliased,
    Uncommitted,
}
fn extent(e: [u32; 2]) -> bool {
    e.into_iter().all(|v| (1..=4096).contains(&v))
        && e[0].checked_mul(e[1]).is_some_and(|v| v <= 262144)
}
fn raw_zero(v: f32) -> bool {
    v.to_bits() & 0x7fff_ffff == 0
}
fn bounded(v: f32, cap: f32) -> bool {
    let b = v.to_bits();
    let mag = b & 0x7fff_ffff;
    (b >> 31 == 0 || mag == 0) && (mag == 0 || mag >= 0x0080_0000) && mag <= cap.to_bits()
}
impl Frame {
    pub fn validate(self) -> Result<(), Error> {
        if self.space != Space::OwnedForwardPerspectiveFixedAxes
            || self.projection.validate().is_err()
        {
            return Err(Error::UnsupportedProjection);
        }
        if !extent(self.extent) {
            return Err(Error::InvalidViews);
        }
        if !(0.05..=5.).contains(&self.radius)
            || !bounded(self.bias, 0.25)
            || !bounded(self.strength, 1.)
        {
            return Err(Error::InvalidControls);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    OriginalWithKnownUnoccludedAmbient,
    NativeDepth,
    WorldNormal,
    KnownUnoccludedAmbientComponent,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proven {
    pub stamp: Stamp,
    pub role: Role,
    pub view: View,
}
/// Explicit pair from the same trusted owner: full linear source and its
/// separable diffuse ambient before any AO. Never infer from observed color,
/// a prior AO/G03/G04 result or already-occluded material lane.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KnownAmbientPair {
    pub original: Proven,
    pub component: Proven,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inputs {
    pub pair: KnownAmbientPair,
    pub depth: Proven,
    pub normal: Proven,
}
fn qualify(frame: Frame, input: Inputs) -> Result<[NonZeroU64; 4], Error> {
    use Format::{DepthR32Float as D, Float4 as F};
    let proofs = [
        (
            input.pair.original,
            Role::OriginalWithKnownUnoccludedAmbient,
            F,
        ),
        (input.depth, Role::NativeDepth, D),
        (input.normal, Role::WorldNormal, F),
        (
            input.pair.component,
            Role::KnownUnoccludedAmbientComponent,
            F,
        ),
    ];
    for (i, (proof, role, format)) in proofs.iter().copied().enumerate() {
        if proof.stamp != frame.stamp || proof.role != role {
            return Err(Error::StaleEvidence);
        }
        let v = proof.view;
        if v.format != format
            || v.extent != frame.extent
            || v.samples != 1
            || v.mip != 0
            || v.slice != 0
        {
            return Err(Error::InvalidViews);
        }
        if proofs[..i]
            .iter()
            .any(|(p, _, _)| p.view.resource == v.resource)
        {
            return Err(Error::Aliased);
        }
    }
    Ok(proofs.map(|(p, _, _)| p.view.resource))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    frame: Frame,
    resources: [NonZeroU64; 4],
}
impl Work {
    pub const fn frame(self) -> Frame {
        self.frame
    }
    pub const fn inputs(self) -> [NonZeroU64; 4] {
        self.resources
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let f = self.frame;
        let p = f.projection;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            f.radius.to_bits(),
            f.bias.to_bits(),
            f.strength.to_bits(),
            0,
            f.extent[0],
            f.extent[1],
            8,
            4,
        ];
        let mut bytes = [0; CONSTANT_BYTES];
        for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *out = word.to_le_bytes();
        }
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Original,
    Apply(Work),
}
/// Pure current explicit owned alternative; no temporal history or mixed
/// AO/G03/G04/material ambient acknowledgement.
#[derive(Default)]
pub struct Planner {
    last_attempt: Option<Stamp>,
    pending: Option<Work>,
    committed: Option<Work>,
}
impl Planner {
    pub const fn committed(&self) -> Option<Work> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        frame: Frame,
        inputs: Option<Inputs>,
    ) -> Result<Action, Error> {
        let stamp = frame.stamp;
        if self.last_attempt.is_some_and(|old| {
            stamp.submission <= old.submission
                || stamp.generation < old.generation
                || stamp.generation == old.generation && stamp.frame < old.frame
        }) {
            return Err(Error::Stale);
        }
        self.last_attempt = Some(stamp);
        self.pending = None;
        self.committed = None;
        if !enabled {
            return Ok(Action::Original);
        }
        frame.validate()?;
        if raw_zero(frame.strength) {
            return Ok(Action::Original);
        }
        let resources = qualify(frame, inputs.ok_or(Error::MissingInputs)?)?;
        let work = Work { frame, resources };
        self.pending = Some(work);
        Ok(Action::Apply(work))
    }
    pub fn commit(&mut self, work: Work) -> Result<(), Error> {
        if self.pending != Some(work) {
            return Err(Error::Uncommitted);
        }
        self.pending = None;
        self.committed = Some(work);
        Ok(())
    }
}
