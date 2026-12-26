//! Owned short matched P06.1 profile experiment. Separate from 1800-frame capture,
//! no production preset, GPU timing, FPS, game or physical adapter claim.
use super::{
    CloudTemporalPack, History, Lab, MAX_DISTANCE, Observed, Quality, Timings, checked,
    cloud_scene, refused, validate,
};
use gge_shader_pack::sha256_hex;
use std::fmt::Write;
use windows::Win32::Graphics::{
    Direct3D11::{ID3D11Device, ID3D11DeviceContext},
    Dxgi::DXGI_ADAPTER_DESC1,
};

fn raw(p: &[[f32; 4]]) -> Vec<u8> {
    p.iter()
        .flatten()
        .flat_map(|x| x.to_bits().to_le_bytes())
        .collect()
}
fn hex(b: &[u8]) -> String {
    let mut out = String::new();
    for v in b {
        write!(&mut out, "{v:02x}").expect("memory hex");
    }
    out
}
fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().expect("fixed wire"))
}
struct Row {
    source: Vec<u8>,
    rays: Vec<u8>,
    output: Vec<u8>,
    march: [u8; 144],
    resolve: [u8; 112],
    reused: usize,
    shifted: usize,
    changed: usize,
    opaque: usize,
    rejected: usize,
    revealed: usize,
    dispatches: u64,
}
fn invariant_march(mut b: [u8; 144]) -> [u8; 144] {
    // Only explicit extinction coefficient and quality steps are profile knobs.
    b[28..32].fill(0);
    b[120..124].fill(0);
    b
}
fn match_same_source(a: &Row, b: &Row) -> bool {
    a.source == b.source
        && a.rays == b.rays
        && invariant_march(a.march) == invariant_march(b.march)
        && a.resolve == b.resolve
}
pub(super) fn run(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    pack: &CloudTemporalPack,
    adapter: &DXGI_ADAPTER_DESC1,
    level: i32,
) -> Result<String, String> {
    let mut matched: Vec<Vec<Row>> = Vec::new();
    let mut receipt = String::new();
    // Caller has independently verified actual WARP adapter identity. This is
    // fixed same-device sampling, not an automatically selected product tier.
    for (name, quality, factor) in [
        ("natural", Quality::Balanced, 0.625f32),
        ("performance", Quality::Low, 1.),
        ("balanced", Quality::Balanced, 1.),
        ("quality", Quality::High, 1.),
    ] {
        let mut lab = Lab::new(device, ctx, pack);
        let mut timing = Timings::new(ctx);
        let extent = cloud_scene::FIXTURE_EXTENT;
        let mut base = cloud_scene::frame(1, 1, 0, extent, quality, Some(0.));
        base.params.cloud.extinction_per_meter *= factor;
        let scene = cloud_scene::scene(base)?;
        let off = lab.render(false, base, &scene, &mut timing)?;
        if off.plan.is_some()
            || lab.resources.is_some()
            || lab.dispatches != 0
            || raw(&lab.read(&off.texture)?) != raw(&scene.source)
        {
            return Err("matched profile off did not preserve actual original".into());
        }
        let mut previous: Option<Observed> = None;
        let mut previous_rays: Option<Vec<[f32; 4]>> = None;
        let mut rows = Vec::new();
        for (seq, tick, x) in [(2, 0, 0.), (3, 0, 0.), (4, 1, 35.)] {
            let mut f = cloud_scene::frame(seq, 1, tick, extent, quality, Some(x));
            // No weather reseed, coverage manipulation, lighting/preset or
            // spatial change. Natural only attenuates explicitly owned density.
            f.params.cloud.extinction_per_meter *= factor;
            let source = cloud_scene::scene(f)?;
            let before = lab.dispatches;
            let current = lab.render(true, f, &source, &mut timing)?;
            let plan = current.plan.ok_or("active cloud profile bypassed")?;
            if plan.current() != gge_shader_pack::cloud::temporal::CoveredFrame::full(f)
                || plan.history()
                    != if seq == 2 {
                        History::NoPrevious
                    } else {
                        History::Reproject
                    }
                || lab.previous != Some(plan.current())
                || lab.dispatches - before != 2
            {
                return Err("actual cloud profile submission/provenance mismatch".into());
            }
            let inputs = lab
                .inputs
                .as_ref()
                .ok_or("missing actual cloud profile inputs")?;
            let actual_source = lab.read(&inputs.background.tex)?;
            let actual_rays = lab.read(&inputs.rays()?.tex)?;
            let source_bytes = raw(&actual_source);
            let ray_bytes = raw(&actual_rays);
            if source_bytes != raw(&source.source) || ray_bytes != raw(&source.ray_pixels) {
                return Err("profile actual native source/rays do not match owner scene".into());
            }
            let observed = lab.read_active(&current)?;
            let counts = validate(
                plan,
                &source,
                &observed,
                plan.previous().and(previous.as_ref()),
            )?;
            if seq == 3 {
                let p = previous
                    .as_ref()
                    .ok_or("missing actual stationary predecessor")?;
                if observed.fresh != p.fresh
                    || observed.geometry != p.geometry
                    || observed.resolved != p.resolved
                {
                    return Err("matched profile stationary replay unstable".into());
                }
            }
            let revealed = previous_rays.as_ref().map_or(0, |p| {
                p.iter()
                    .zip(&actual_rays)
                    .filter(|(a, b)| a[3] != MAX_DISTANCE && b[3] == MAX_DISTANCE)
                    .count()
            });
            if seq == 4
                && (counts.shifted == 0
                    || counts.changed == 0
                    || counts.reused == 0
                    || counts.opaque == 0
                    || counts.previous_rejected == 0
                    || revealed == 0)
            {
                return Err(format!(
                    "actual cloud profile moving/revealed history witness absent {name}"
                ));
            }
            let march = plan.march_constants().map_err(refused)?;
            let resolve = plan.constants().map_err(refused)?;
            if word(&march, 7) != (0.012f32 * factor).to_bits()
                || word(&march, 30) != quality.steps()
                || word(&march, 31) != cloud_scene::SEED
                || word(&resolve, 26) != u32::from(seq > 2)
            {
                return Err(
                    "actual cloud profile constants contradict requested bounds/seed/history"
                        .into(),
                );
            }
            let changed = observed
                .composite
                .iter()
                .zip(&actual_source)
                .filter(|(a, b)| a[..3] != b[..3])
                .count();
            if changed == 0 {
                return Err("actual cloud profile has no changed pixels".into());
            }
            rows.push(Row {
                source: source_bytes,
                rays: ray_bytes,
                output: raw(&observed.composite),
                march,
                resolve,
                reused: counts.reused,
                shifted: counts.shifted,
                changed,
                opaque: counts.opaque,
                rejected: counts.previous_rejected,
                revealed,
                dispatches: lab.dispatches - before,
            });
            previous = Some(observed);
            previous_rays = Some(actual_rays);
        }
        // Drain exact bounded original query ring to complete actual submissions.
        // Query timing numbers intentionally not used by this profile matrix.
        let _ = timing.finish("warp", 1..=4)?;
        checked("cloud matched profile device health", unsafe {
            device.GetDeviceRemovedReason()
        })?;
        if let Some(first) = matched.first()
            && first
                .iter()
                .zip(&rows)
                .any(|(a, b)| !match_same_source(a, b))
        {
            return Err("profile changed actual input/weather/camera/seed/wind".into());
        }
        if name == "balanced" && matched[0].last().unwrap().output == rows.last().unwrap().output {
            return Err(
                "Natural extinction modifier did not change actual owned cloud output".into(),
            );
        }
        for (i, row) in rows.iter().enumerate() {
            writeln!(
                &mut receipt,
                "GGE_CLOUD_PROFILE,{name},{frame},{steps},{factor_bits:08x},{vendor},{device_id},{subsys},{revision},{flags},{level},{dispatches},{reused},{shifted},{changed},{opaque},{rejected},{revealed},{source_hash}",
                frame=i+2, steps=quality.steps(), factor_bits=factor.to_bits(),
                vendor=adapter.VendorId,device_id=adapter.DeviceId,subsys=adapter.SubSysId,revision=adapter.Revision,flags=adapter.Flags,
                dispatches=row.dispatches,reused=row.reused,shifted=row.shifted,changed=row.changed,opaque=row.opaque,rejected=row.rejected,revealed=row.revealed,source_hash=sha256_hex(&row.source)
            ).map_err(|e|e.to_string())?;
            // Append exact wire and raw native evidence separately to preserve a
            // simple bounded independent CLI receipt grammar (same frame ID).
            writeln!(
                &mut receipt,
                "GGE_CLOUD_PROFILE_WIRE,{name},{},{},{},{},{},{},{}",
                i + 2,
                sha256_hex(&row.rays),
                sha256_hex(&row.output),
                sha256_hex(&pack.manifest),
                hex(&row.march),
                hex(&row.resolve),
                sha256_hex(&invariant_march(row.march))
            )
            .map_err(|e| e.to_string())?;
        }
        matched.push(rows);
    }
    if matched.len() != 4 {
        return Err("incomplete matched cloud profile matrix".into());
    }
    Ok(receipt)
}
