//! Explicit opt-in view-only owned coverage experiment. Never the original
//! 1800-frame capture; no ground-light/shadow inputs, game or hardware claim.
use super::{Image, Lab, Observed, Quality, Timings, cloud_scene, refused, validate};
use gge_shader_pack::{
    cloud::{
        temporal::{CoveredFrame, History},
        weather::CoverageScale,
    },
    sha256_hex,
};
use std::fmt::Write as _;
use windows::core::Interface;

fn hash(pixels: &Image) -> String {
    sha256_hex(
        &pixels
            .iter()
            .flatten()
            .flat_map(|x| x.to_bits().to_le_bytes())
            .collect::<Vec<_>>(),
    )
}

fn exact(a: &Image, b: &Image) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}

pub(super) fn run(
    lab: &mut Lab<'_>,
    timing: &mut Timings<'_>,
    quality: Quality,
    coverage: CoverageScale,
) -> Result<String, String> {
    let mut prior: Option<Observed> = None;
    let mut receipt = String::new();
    for (sequence, tick, x) in [(1, 0, 0.), (2, 1, 35.), (3, 1, 35.)] {
        let frame = cloud_scene::frame(
            sequence,
            1,
            tick,
            cloud_scene::FIXTURE_EXTENT,
            quality,
            Some(x),
        );
        let current = CoveredFrame { frame, coverage };
        let scene = cloud_scene::scene(frame)?;
        let before = lab.dispatches;
        let result = lab.render_covered(true, current, &scene, timing)?;
        let inputs = lab
            .inputs
            .as_ref()
            .ok_or("missing owned coverage producer")?;
        let source = lab.read(&inputs.background.tex)?;
        if !exact(&source, &scene.source) {
            return Err("coverage current native source mismatch".into());
        }
        let effective = frame
            .params
            .controls_with_coverage(coverage)
            .map_err(refused)?[0];
        let (history, march, resolve, reused, changed, output_hash) = if let Some(plan) =
            result.plan
        {
            if plan.current() != current
                || lab.previous != Some(current)
                || lab.dispatches - before != 2
                || plan.history()
                    != if prior.is_some() {
                        History::Reproject
                    } else {
                        History::NoPrevious
                    }
            {
                return Err("coverage actual native frame/dispatch/history mismatch".into());
            }
            let rays = lab.read(&inputs.rays()?.tex)?;
            if !exact(&rays, &scene.ray_pixels) {
                return Err("coverage current native rays mismatch".into());
            }
            let obs = lab.read_active(&result)?;
            let counts = validate(plan, &scene, &obs, plan.previous().and(prior.as_ref()))?;
            let changed = obs
                .composite
                .iter()
                .zip(&source)
                .filter(|(a, b)| a[..3] != b[..3])
                .count();
            let march = plan.march_constants().map_err(refused)?;
            let resolve = plan.constants().map_err(refused)?;
            let output_hash = hash(&obs.composite);
            prior = Some(obs);
            (
                format!("{:?}", plan.history()),
                sha256_hex(&march),
                sha256_hex(&resolve),
                counts.reused,
                changed,
                output_hash,
            )
        } else {
            let output = lab.read(&result.texture)?;
            if result.texture.as_raw() != inputs.background.tex.as_raw()
                || lab.resources.is_some()
                || inputs.rays.is_some()
                || lab.previous.is_some()
                || lab.dispatches != before
                || timing.query_initialization_attempted()
                || !exact(&source, &output)
            {
                return Err("coverage bypass changed original or allocated optional work".into());
            }
            prior = None;
            (
                "Original".into(),
                String::new(),
                String::new(),
                0,
                0,
                hash(&output),
            )
        };
        writeln!(
            &mut receipt,
            "GGE_CLOUD_COVERAGE,{sequence},{tick},{:08x},{:08x},{history},{},{reused},{changed},{},{},{march},{resolve}",
            coverage.value().to_bits(),effective.to_bits(),lab.dispatches-before,hash(&source),output_hash,
        ).map_err(|_| "coverage receipt encoding")?;
    }
    Ok(receipt)
}
