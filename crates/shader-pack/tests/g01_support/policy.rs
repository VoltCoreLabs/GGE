//! Explicit owned-lab stage/identity contract. No public game adapter or arbitrary stage discovery.
use gge_shader_pack::preview::{self, FrameKey, ProducerStage, View, ViewFormat};
use std::num::NonZeroU64;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Stamp {
    pub frame: FrameKey,
    pub submission: NonZeroU64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SourceProof {
    pub stamp: Stamp,
    pub view: View,
    pub stage: ProducerStage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HudStage {
    OwnedEncodedDisplay,
    UnknownOrSceneLinear,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct HudProof {
    pub stamp: Stamp,
    pub view: View,
    pub stage: HudStage,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Targets {
    pub scene_sdr: View,
    pub display: View,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Action {
    Original,
    ExposureThenHud,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Refusal {
    Source(preview::Refusal),
    MissingSource,
    StaleSource,
    MissingHud,
    StaleHud,
    UnknownHud,
    MissingTargets,
    InvalidViews,
    AliasedViews,
    StaleAttempt,
}
fn ldr(v: View, extent: [u32; 2]) -> bool {
    v.format == ViewFormat::Rgba8Unorm
        && v.extent == extent
        && v.samples == 1
        && v.mip_level == 0
        && v.array_slice == 0
}
/// Qualify actual input evidence before allocating any optional post targets. Already encoded
/// display input has no G01 or HUD re-composition path; it is returned unchanged.
pub(super) fn admit_source(
    enabled: bool,
    stamp: Stamp,
    source: View,
    proof: Option<SourceProof>,
) -> Result<Action, Refusal> {
    if !enabled {
        return Ok(Action::Original);
    }
    let p = proof.ok_or(Refusal::MissingSource)?;
    if p.stamp != stamp {
        return Err(Refusal::StaleSource);
    }
    if p.view.resource != source.resource {
        return Err(Refusal::Source(preview::Refusal::WrongResource));
    }
    if p.view != source {
        return Err(Refusal::Source(preview::Refusal::WrongView));
    }
    if p.stage == ProducerStage::PostUiOrUnknown {
        return Err(Refusal::Source(preview::Refusal::UnknownOrPostUi));
    }
    if source.extent.contains(&0)
        || source.samples != 1
        || source.mip_level != 0
        || source.array_slice != 0
    {
        return Err(Refusal::Source(preview::Refusal::UnsupportedSource));
    }
    match (p.stage, source.format) {
        (ProducerStage::OwnedAlreadyEncodedSrgb, ViewFormat::Rgba8Unorm) => {
            return Ok(Action::Original);
        }
        (ProducerStage::OwnedPreUiSceneLinearRec709, ViewFormat::Rgba32Float) => {}
        _ => return Err(Refusal::Source(preview::Refusal::UnsupportedSource)),
    }
    Ok(Action::ExposureThenHud)
}
pub(super) fn admit_inputs(
    enabled: bool,
    stamp: Stamp,
    source: View,
    proof: Option<SourceProof>,
    hud: Option<(View, HudProof)>,
) -> Result<Action, Refusal> {
    let action = admit_source(enabled, stamp, source, proof)?;
    if action == Action::Original {
        return Ok(action);
    }
    let (hud_view, hud_proof) = hud.ok_or(Refusal::MissingHud)?;
    if hud_proof.stamp != stamp || hud_proof.view != hud_view {
        return Err(Refusal::StaleHud);
    }
    if hud_proof.stage != HudStage::OwnedEncodedDisplay {
        return Err(Refusal::UnknownHud);
    }
    if source.extent.iter().any(|&v| v > 4096) || !ldr(hud_view, source.extent) {
        return Err(Refusal::InvalidViews);
    }
    if source.resource == hud_view.resource {
        return Err(Refusal::AliasedViews);
    }
    Ok(Action::ExposureThenHud)
}
/// A source proof can name only the actual producer's same frame/submission resource. Separate
/// HUD proof never upgrades a post-UI or unknown HDR source. The off path needs neither optional
/// proof nor output and does not request exposure, decoding or composition.
pub(super) fn select(
    enabled: bool,
    stamp: Stamp,
    source: View,
    proof: Option<SourceProof>,
    hud: Option<(View, HudProof)>,
    targets: Option<Targets>,
) -> Result<Action, Refusal> {
    let action = admit_inputs(enabled, stamp, source, proof, hud)?;
    if action == Action::Original {
        return Ok(action);
    }
    let targets = targets.ok_or(Refusal::MissingTargets)?;
    let p = proof.ok_or(Refusal::MissingSource)?;
    let chosen = preview::select(
        true,
        stamp.frame,
        Some(preview::Evidence {
            frame: stamp.frame,
            proven_view: p.view,
            stage: p.stage,
        }),
        source,
        targets.scene_sdr,
    )
    .map_err(Refusal::Source)?;
    if chosen != preview::Action::DrawNeutralSdr {
        return Err(Refusal::InvalidViews);
    }
    let (hud_view, _) = hud.ok_or(Refusal::MissingHud)?;
    if !ldr(targets.scene_sdr, source.extent) || !ldr(targets.display, source.extent) {
        return Err(Refusal::InvalidViews);
    }
    let all = [source, hud_view, targets.scene_sdr, targets.display];
    for (i, a) in all.iter().enumerate() {
        if all[..i].iter().any(|b| a.resource == b.resource) {
            return Err(Refusal::AliasedViews);
        }
    }
    Ok(action)
}
/// Strictly increases across this private producer's session. Reserve newer attempts before any
/// GPU work; stale/duplicate callbacks leave accepted history and outputs unchanged.
#[derive(Default)]
pub(super) struct Attempt {
    last: Option<Stamp>,
}
impl Attempt {
    pub(super) fn admit(&mut self, stamp: Stamp) -> Result<(), Refusal> {
        if self.last.is_some_and(|p| {
            stamp.submission <= p.submission
                || stamp.frame.device_generation < p.frame.device_generation
                || stamp.frame.device_generation == p.frame.device_generation
                    && stamp.frame.frame_id < p.frame.frame_id
        }) {
            return Err(Refusal::StaleAttempt);
        }
        self.last = Some(stamp);
        Ok(())
    }
}

/// Independent f64 sRGB source-over. The HUD is a distinct already encoded display layer;
/// both endpoints retain exact code values and alpha is linear straight coverage.
pub(super) fn blend_reference(scene: [u8; 4], hud: [u8; 4]) -> [u8; 4] {
    if hud[3] == 0 {
        return scene;
    }
    if hud[3] == 255 || scene[3] == 0 {
        return hud;
    }
    let decode = |x: u8| {
        let v = f64::from(x) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let encode = |v: f64| {
        let v = v.clamp(0., 1.);
        let y = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        };
        (y * 255.).round_ties_even() as u8
    };
    let a = f64::from(hud[3]) / 255.;
    let keep = f64::from(scene[3]) / 255. * (1. - a);
    let alpha = a + keep;
    std::array::from_fn(|i| {
        if i == 3 {
            (alpha * 255.).round_ties_even() as u8
        } else {
            encode((decode(hud[i]) * a + decode(scene[i]) * keep) / alpha)
        }
    })
}

pub(super) const EXTENT: [u32; 2] = [8, 3];
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SceneParams {
    pub shift: u32,
    pub intensity: f32,
}
impl SceneParams {
    pub(super) fn wire(self) -> Result<[u8; 32], Refusal> {
        if self.shift >= 8 || !(0.015625..=64.).contains(&self.intensity) {
            return Err(Refusal::InvalidViews);
        }
        let mut raw = [0; 32];
        for (dst, value) in raw.as_chunks_mut::<4>().0.iter_mut().zip([
            EXTENT[0],
            EXTENT[1],
            self.shift,
            0,
            self.intensity.to_bits(),
            0,
            0,
            0,
        ]) {
            *dst = value.to_le_bytes();
        }
        Ok(raw)
    }
    pub(super) fn reference(self) -> Result<Vec<[f32; 4]>, Refusal> {
        self.wire()?;
        let colors = [
            [0.015625, 0.03125, 0.0625],
            [0.03125, 0.015625, 0.0078125],
            [0.125, 0.25, 0.5],
            [1.5, 0.5, 0.25],
            [8., 4., 2.],
            [0.; 3],
            [0.5, 0.75, 0.25],
            [16., 8., 4.],
        ];
        let mut image = Vec::new();
        for y in 0..EXTENT[1] {
            for x in 0..EXTENT[0] {
                let rgb = colors[((x + self.shift) % 8) as usize]
                    .map(|v| v * self.intensity / 2f32.powi(y as i32));
                let a = match (x + 2 * y) % 5 {
                    0 => 0.,
                    1 => 0.5,
                    _ => 1.,
                };
                image.push([rgb[0], rgb[1], rgb[2], a]);
            }
        }
        Ok(image)
    }
}
pub(super) fn hud_chart(variant: bool) -> Vec<[u8; 4]> {
    // Independent synthetic display producer: exact target UI code colors, partial strokes and
    // invisible pixels carrying unrelated RGB to catch accidental tone/metering/double transfer.
    let a = [
        [240, 32, 12, 255],
        [3, 200, 255, 128],
        [255, 240, 128, 64],
        [7, 19, 233, 0],
        [32, 120, 210, 255],
        [230, 10, 190, 192],
        [250, 2, 80, 0],
        [9, 9, 9, 128],
    ];
    let b = [
        [10, 234, 80, 0],
        [255, 224, 1, 255],
        [1, 1, 1, 192],
        [12, 180, 200, 255],
        [255, 255, 255, 128],
        [8, 220, 9, 0],
        [128, 12, 215, 64],
        [235, 15, 20, 255],
    ];
    let palette = if variant { b } else { a };
    (0..EXTENT[1])
        .flat_map(|y| (0..EXTENT[0]).map(move |x| palette[((x + y) % 8) as usize]))
        .collect()
}
