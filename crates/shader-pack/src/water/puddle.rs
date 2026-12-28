//! Explicit owned wet-land puddle SSR. The trusted owner attests that the
//! original, known diffuse component and opaque hit source do not already
//! contain this puddle/SSR contribution. No scene/material inference.
use super::*;
use std::num::NonZeroU64;
pub const TRACE_BYTES: usize = 48;
pub const CONSTANT_BYTES: usize = super::CONSTANT_BYTES + TRACE_BYTES;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub max_distance: f32,
    pub thickness: f32,
    /// Existing SSR confidence includes this strength exactly once.
    pub strength: f32,
}
impl Settings {
    fn valid(self) -> bool {
        (1. ..=12.).contains(&self.max_distance)
            && (0.025..=0.5).contains(&self.thickness)
            && (self.strength.to_bits() >> 31 == 0 || raw_zero(self.strength))
            && raw_normal_or_zero(self.strength)
            && (0. ..=1.).contains(&self.strength)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    CurrentPuddleReflectionMaterial,
    CurrentPuddleFilm,
    OriginalWithoutPuddleSsr,
    KnownDiffuseWithoutPuddleSsr,
    OpaqueHitSourceWithoutPuddleSsr,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Proven {
    pub stamp: Stamp,
    pub role: Role,
    pub view: View,
}
/// These loans are explicit current wet surface optical authority, not a
/// derived material label. Film coverage/roughness and the existing SSR
/// material must agree where the puddle is admitted; the SSR material has
/// the sole independent authored blend cap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilmInputs {
    pub reflection_material: Proven,
    pub film: Proven,
    /// Explicit semantic owner evidence of the *same* three current views
    /// already supplied in the old native tuple. No new resource or RGB test
    /// may substitute for this source exclusion.
    pub original_without_puddle: Proven,
    pub diffuse_without_puddle: Proven,
    pub opaque_without_puddle: Proven,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    wave: WaveWork,
    settings: Settings,
    resources: [NonZeroU64; 11],
}
impl Work {
    pub const fn wave(self) -> WaveWork {
        self.wave
    }
    pub const fn inputs(self) -> [NonZeroU64; 11] {
        self.resources
    }
    pub const fn settings(self) -> Settings {
        self.settings
    }
    pub fn trace_constants(self) -> [u8; TRACE_BYTES] {
        let f = self.wave.frame();
        let g = f.weather.geometry;
        let p = g.projection;
        let words = [
            p.near.to_bits(),
            p.far.to_bits(),
            p.tan_half_fov[0].to_bits(),
            p.tan_half_fov[1].to_bits(),
            self.settings.max_distance.to_bits(),
            self.settings.thickness.to_bits(),
            self.settings.strength.to_bits(),
            0,
            g.extent[0],
            g.extent[1],
            f.settings.quality.steps(),
            5,
        ];
        let mut bytes = [0; TRACE_BYTES];
        for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *out = word.to_le_bytes();
        }
        bytes
    }
    pub fn constants(self) -> [u8; CONSTANT_BYTES] {
        let mut bytes = [0; CONSTANT_BYTES];
        bytes[..super::CONSTANT_BYTES].copy_from_slice(&self.wave.constants());
        bytes[super::CONSTANT_BYTES..].copy_from_slice(&self.trace_constants());
        bytes
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Original,
    /// Old v2, no SSR trace/composition or additional private allocation.
    Base(WaveWork),
    Apply(Work),
}
/// Explicit owner timeline; retain the old weather transition and retire
/// authority on invalid newer attempts. No optional film loans for OFF/zero.
#[derive(Default)]
pub struct Planner {
    base: WavePlanner,
    pending: Option<Action>,
    committed: Option<Action>,
}
impl Planner {
    pub fn committed(&self) -> Option<Action> {
        self.committed
    }
    pub fn plan(
        &mut self,
        enabled: bool,
        frame: Frame,
        inputs: Option<WaveInputs>,
        film: Option<FilmInputs>,
        settings: Settings,
    ) -> Result<Action, Error> {
        let action = self.base.plan(enabled, frame, inputs);
        if action == Err(Error::Stale) {
            return Err(Error::Stale);
        }
        self.pending = None;
        self.committed = None;
        let WaveAction::Apply(wave) = action? else {
            return Ok(Action::Original);
        };
        let result = (|| {
            if !settings.valid() {
                return Err(Error::InvalidSettings);
            }
            if raw_zero(settings.strength) || raw_zero(wave.wetness()) {
                return Ok(Action::Base(wave));
            }
            let film = film.ok_or(Error::MissingInputs)?;
            let g = frame.weather.geometry;
            let proofs = [
                (
                    film.reflection_material,
                    Role::CurrentPuddleReflectionMaterial,
                ),
                (film.film, Role::CurrentPuddleFilm),
            ];
            for (p, r) in proofs {
                if p.stamp != g.stamp || p.role != r {
                    return Err(Error::StaleEvidence);
                }
                if !view_ok(p.view, Format::Float4, g.extent) {
                    return Err(Error::InvalidViews);
                }
            }
            let input = inputs.expect("active wave owns qualified input views");
            for (p, role, actual) in [
                (
                    film.original_without_puddle,
                    Role::OriginalWithoutPuddleSsr,
                    input.base.original,
                ),
                (
                    film.diffuse_without_puddle,
                    Role::KnownDiffuseWithoutPuddleSsr,
                    input.base.diffuse,
                ),
                (
                    film.opaque_without_puddle,
                    Role::OpaqueHitSourceWithoutPuddleSsr,
                    input.base.background_color,
                ),
            ] {
                if p.stamp != g.stamp || p.role != role || p.view != actual.view {
                    return Err(Error::StaleEvidence);
                }
            }
            let old = [
                input.base.original,
                input.base.surface_depth,
                input.base.surface_normal,
                input.base.material,
                input.base.diffuse,
                input.base.background_depth,
                input.base.background_normal,
                input.base.background_color,
                input.detail.expect("active wave detail"),
            ]
            .map(|p| p.view.resource);
            let extra = proofs.map(|(p, _)| p.view.resource);
            if extra[0] == extra[1] || extra.iter().any(|r| old.contains(r)) {
                return Err(Error::Aliased);
            }
            let mut resources = [old[0]; 11];
            resources[..9].copy_from_slice(&old);
            resources[9..].copy_from_slice(&extra);
            Ok(Action::Apply(Work {
                wave,
                settings,
                resources,
            }))
        })();
        if result.is_err() {
            self.base.pending = None;
            self.base.base.pending = None;
        }
        let action = result?;
        self.pending = Some(action);
        Ok(action)
    }
    pub fn commit(&mut self, action: Action) -> Result<(), Error> {
        if self.pending != Some(action) {
            return Err(Error::Uncommitted);
        }
        let wave = match action {
            Action::Original => return Err(Error::Uncommitted),
            Action::Base(w) => w,
            Action::Apply(w) => w.wave,
        };
        self.base.commit(wave)?;
        self.pending = None;
        self.committed = Some(action);
        Ok(())
    }
}
