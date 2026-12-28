//! Explicit evidence capture. Every frame is read from the actual owned D3D11 output;
//! no screen recording, game, fake video, claimed real-time FPS or generated benchmark.
use super::{Lab, Timings};
use crate::{
    cloud_scene,
    export_scene::{Destination, NewDirectory},
};
use cloud_scene::CaptureKind;
use gge_shader_pack::{
    CloudTemporalPack,
    cloud::temporal::{self, CoveredAction, CoveredFrame, History, Quality},
    sha256_hex,
};
use std::{fmt::Write, time::Instant};
use windows::{Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1, core::Interface};

pub(super) struct Adapter<'a> {
    pub(super) driver: &'a str,
    pub(super) name: &'a str,
    pub(super) info: &'a DXGI_ADAPTER_DESC1,
    pub(super) feature_level: i32,
}
pub(super) struct Complete {
    destination: NewDirectory,
    receipt: String,
}
impl Complete {
    /// Append the success receipt last, *after* the enclosing device/debug audit passes.
    pub(super) fn finish(self) -> Result<(), String> {
        self.destination
            .write_new("complete.txt", self.receipt.as_bytes())
    }
}
fn display(v: f32) -> u8 {
    // Explicit diagnostic display transform (not a G01 product claim): finite nonnegative
    // linear Rec.709, simple Reinhard compression, IEC sRGB once, rounded UNORM8.
    let t = v / (1. + v);
    let s = if t <= 0.0031308 {
        12.92 * t
    } else {
        1.055 * t.powf(1. / 2.4) - 0.055
    };
    (s.clamp(0., 1.) * 255.).round() as u8
}
fn encode(extent: [u32; 2], pixels: &[[f32; 4]], tick: u64) -> Result<(Vec<u8>, Vec<u8>), String> {
    if pixels.len() != (extent[0] * extent[1]) as usize {
        return Err("invalid captured pixel count".into());
    }
    let mut raw = Vec::with_capacity(pixels.len() * 16);
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        if p.iter().any(|v| !v.is_finite() || *v < 0.)
            || p[3] > 1.
            || p[..3].iter().any(|&v| v > 20_000.)
        {
            return Err("nonfinite or unbounded native cloud output".into());
        }
        for v in p {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        rgba.extend([
            display(p[0]),
            display(p[1]),
            display(p[2]),
            (p[3] * 255.).round() as u8,
        ]);
    }
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, extent[0], extent[1]);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
        enc.add_text_chunk("Source".into(),format!("GGE owned cloud; native linear RGBA32F readback; tick={tick}/{}; top-left; Reinhard then IEC sRGB; straight alpha",cloud_scene::TIMEBASE)).map_err(|e|format!("cloud PNG provenance: {e}"))?;
        let mut w = enc
            .write_header()
            .map_err(|e| format!("cloud PNG header: {e}"))?;
        w.write_image_data(&rgba)
            .map_err(|e| format!("cloud PNG: {e}"))?;
        w.finish().map_err(|e| format!("cloud PNG complete: {e}"))?;
    }
    Ok((raw, png_bytes))
}
fn csv_cell(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

pub(super) fn run(
    lab: &mut Lab<'_>,
    mut timing: Timings<'_>,
    destination: Destination,
    pack: &CloudTemporalPack,
    quality: Quality,
    adapter: Adapter<'_>,
    kind: CaptureKind,
) -> Result<Complete, String> {
    let dest = destination.begin()?;
    dest.write_new("manifest.json", &pack.manifest)?; // exact manifest bytes checked for both actual programs
    let extent = cloud_scene::CAPTURE_EXTENT;
    let frames = cloud_scene::CAPTURE_FRAMES;
    let mut frame_csv="tick,denominator,frame,generation,width,height,seed,weather_from,weather_to,weather_fraction,coverage,gain,feather,taper,wind_x_mps,wind_z_mps,cam_x,cam_y,cam_z,right_x,right_y,right_z,up_x,up_y,up_z,forward_x,forward_y,forward_z,tan_half_fov_x,tan_half_fov_y,steps,cut,history,reused_pixels,shifted_history_pixels,changed_cloud_pixels,opaque_pixels,dispatches,raw_sha256,png_sha256\n".to_owned();
    if kind == CaptureKind::LightCycle {
        frame_csv.pop();
        frame_csv.push_str(",solar_ns,sun_x,sun_y,sun_z,sun_radiance_r,sun_radiance_g,sun_radiance_b,ambient_r,ambient_g,ambient_b,sky_r,sky_g,sky_b\n");
    }
    let mut previous = None;
    let mut original_frames = 0_u64;
    let mut settings_rejected_frames = 0_u64;
    let mut total_reused = 0_u64;
    let mut total_changed = 0_u64;
    let mut total_opaque = 0_u64;
    let start = Instant::now();
    let mut first_hash = None;
    let mut last_hash = String::new();
    for tick in 0..frames {
        let cycle = match kind {
            CaptureKind::Original => None,
            CaptureKind::LightCycle => Some(cloud_scene::light_cycle_frame(
                tick + 1,
                1,
                tick,
                extent,
                quality,
            )?),
        };
        let (frame, scene) = if let Some(cycle) = cycle {
            (cycle.frame, cycle.scene()?)
        } else {
            let frame = cloud_scene::frame(tick + 1, 1, tick, extent, quality, None);
            (frame, cloud_scene::scene(frame)?)
        };
        let before = lab.dispatches;
        let receipt = lab.render(true, frame, &scene, &mut timing)?;
        let plan = receipt.plan;
        if kind == CaptureKind::Original {
            let current = plan.ok_or("capture weather unexpectedly empty")?;
            if current.current() != CoveredFrame::full(frame) {
                return Err("capture requires the exact original unscaled volume".into());
            }
        } else {
            // Compare actual admission against the independent current/previous
            // authored sequence, not a relabelled history or a forced bypass.
            let expected = temporal::select_covered(true, CoveredFrame::full(frame), previous)
                .map_err(super::refused)?;
            let expected = match expected {
                CoveredAction::Original => None,
                CoveredAction::Active(active) => Some(active),
            };
            if plan != expected {
                return Err("light-cycle actual admission disagrees with authored sequence".into());
            }
        }
        // Blocking image and diagnostic readback is opt-in evidence collection AFTER query scope.
        let pixels = lab.read(&receipt.texture)?;
        let diagnostics = if plan.is_some() {
            let res = lab.resources.as_ref().ok_or("capture scratch absent")?;
            Some(lab.read(&res.diagnostic.tex)?)
        } else {
            if receipt.texture.as_raw()
                != lab
                    .inputs
                    .as_ref()
                    .ok_or("missing original input")?
                    .background
                    .tex
                    .as_raw()
                || pixels
                    .iter()
                    .map(|p| p.map(f32::to_bits))
                    .ne(scene.source.iter().map(|p| p.map(f32::to_bits)))
            {
                return Err("light-cycle bypass did not return actual exact original".into());
            }
            // No optional allocation on the leading truly clear interval.
            if original_frames == tick
                && (lab.resources.is_some() || lab.inputs.as_ref().unwrap().rays.is_some())
            {
                return Err("clear noon allocated optional cloud work".into());
            }
            original_frames += 1;
            None
        };
        let mut reused = 0usize;
        let mut shifted = 0usize;
        let mut changed = 0usize;
        let mut opaque = 0usize;
        for (i, (&pixel, &source)) in pixels.iter().zip(&scene.source).enumerate() {
            if pixel[3].to_bits() != source[3].to_bits() {
                return Err(format!(
                    "capture alpha changed at frame {} pixel {i}",
                    frame.sequence
                ));
            }
            let is_opaque = scene.rays[i].opaque_distance != gge_shader_pack::cloud::MAX_DISTANCE;
            if is_opaque {
                opaque += 1;
            }
            if let (Some(plan), Some(diagnostics)) = (plan, diagnostics.as_ref()) {
                let dg = diagnostics[i];
                if dg.iter().any(|x| !x.is_finite()) {
                    return Err("nonfinite capture diagnostic".into());
                }
                if dg[0] > 0. {
                    if is_opaque
                        || plan.previous().is_none()
                        || dg[0] != gge_shader_pack::cloud::temporal::HISTORY_WEIGHT
                        || dg[3] != 4.
                        || dg[1] < 0.
                        || dg[2] < 0.
                        || dg[1] >= extent[0] as f32
                        || dg[2] >= extent[1] as f32
                    {
                        return Err("invalid captured history admission".into());
                    }
                    reused += 1;
                    let p = [i as u32 % extent[0], i as u32 / extent[0]];
                    shifted += usize::from([dg[1] as u32, dg[2] as u32] != p);
                }
            }
            changed += usize::from(pixel != source);
        }
        let dispatches = lab.dispatches - before;
        if dispatches != if plan.is_some() { 2 } else { 0 } {
            return Err("missing cloud pass dispatch or unexpected original work".into());
        }
        previous = plan.map(|p| p.current());
        settings_rejected_frames +=
            u64::from(plan.is_some_and(|p| p.history() == History::Settings));
        total_reused += reused as u64;
        total_changed += changed as u64;
        total_opaque += opaque as u64;
        let (raw, png) = encode(extent, &pixels, tick)?;
        let raw_hash = sha256_hex(&raw);
        let png_hash = sha256_hex(&png);
        if first_hash.is_none() {
            first_hash = Some(raw_hash.clone());
        }
        last_hash = raw_hash.clone();
        dest.write_new(&format!("frame-{tick:04}.rgba32f"), &raw)?;
        dest.write_new(&format!("frame-{tick:04}.png"), &png)?;
        let weather = frame.params.weather;
        let c = weather.controls().map_err(super::refused)?;
        let camera = frame.camera;
        let w = frame.params.cloud.wind;
        let history = plan.map_or_else(|| "Original".to_owned(), |p| format!("{:?}", p.history()));
        write!(frame_csv,"{tick},{},{},{},{},{},{},{:?},{:?},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{history},{reused},{shifted},{changed},{opaque},{},{raw_hash},{png_hash}",cloud_scene::TIMEBASE,frame.sequence,frame.generation,extent[0],extent[1],frame.params.cloud.seed,weather.from,weather.to,weather.fraction,c[0],c[1],c[2],c[3],w[0],w[1],camera.origin[0],camera.origin[1],camera.origin[2],camera.right[0],camera.right[1],camera.right[2],camera.up[0],camera.up[1],camera.up[2],camera.forward[0],camera.forward[1],camera.forward[2],camera.tan_half_fov[0],camera.tan_half_fov[1],quality.steps(),frame.cut,dispatches).map_err(|_|"capture CSV format")?;
        if let Some(cycle) = cycle {
            write!(frame_csv, ",{}", cycle.solar_ns).map_err(|_| "solar clock CSV")?;
            for value in cycle
                .frame
                .params
                .cloud
                .sun_direction
                .into_iter()
                .chain(cycle.frame.params.cloud.sun_radiance)
                .chain(cycle.frame.params.cloud.ambient)
                .chain(cycle.sky)
            {
                write!(frame_csv, ",{value}").map_err(|_| "solar light CSV")?;
            }
        }
        frame_csv.push('\n');
    }
    if total_reused == 0
        || total_changed == 0
        || total_opaque == 0
        || first_hash.as_ref() == Some(&last_hash)
    {
        return Err("capture did not show actual moving cloud/occlusion/history".into());
    }
    if kind == CaptureKind::LightCycle
        && (original_frames == 0 || original_frames >= frames || settings_rejected_frames == 0)
    {
        return Err(
            "light-cycle missing actual original/active or lighting-change rejection".into(),
        );
    }
    let query_csv = timing.finish(adapter.driver, 1..=frames)?;
    dest.write_new("frames.csv", frame_csv.as_bytes())?;
    dest.write_new("gpu-queries.csv", query_csv.as_bytes())?;
    let scope = match kind {
        CaptureKind::Original => "owned_synthetic_cloud_not_game",
        CaptureKind::LightCycle => cloud_scene::LIGHT_CYCLE_ID,
    };
    let mut metadata = format!(
        "scope,{scope}\ndriver,{}\nadapter,{}\nvendor_id,{}\ndevice_id,{}\nsubsys_id,{}\nrevision,{}\nsoftware_adapter,{}\nfeature_level,{:#x}\nframe_count,{}\ntimebase_hz,{}\nsequence_duration_seconds,60\nwidth,{}\nheight,{}\nraw_format,RGBA32F_little_endian_top_left\npng_format,RGBA8_sRGB_Reinhard_straight_alpha\nmanifest_sha256,{}\nmarch_sha256,{}\nresolve_sha256,{}\nquality_steps,{}\nwall_capture_ms,{}\nwall_time_is_not_gpu_FPS,true\n",
        adapter.driver,
        csv_cell(adapter.name),
        adapter.info.VendorId,
        adapter.info.DeviceId,
        adapter.info.SubSysId,
        adapter.info.Revision,
        adapter.driver == "warp",
        adapter.feature_level,
        frames,
        cloud_scene::TIMEBASE,
        extent[0],
        extent[1],
        sha256_hex(&pack.manifest),
        sha256_hex(&pack.march),
        sha256_hex(&pack.resolve),
        quality.steps(),
        start.elapsed().as_millis()
    );
    if kind == CaptureKind::Original {
        let fixed = cloud_scene::frame(1, 1, 0, extent, quality, None)
            .params
            .cloud;
        writeln!(metadata,"package_version,{}\nbox_min_m,{} {} {}\nbox_max_m,{} {} {}\nextinction_per_m,{}\nvariation,{}\nnoise_cells_per_m,{}\nsun_direction,{} {} {}\nsun_radiance_linear,{} {} {}\nambient_linear,{} {} {}\nanisotropy,{}\n",env!("CARGO_PKG_VERSION"),fixed.box_min[0],fixed.box_min[1],fixed.box_min[2],fixed.box_max[0],fixed.box_max[1],fixed.box_max[2],fixed.extinction_per_meter,fixed.variation,fixed.noise_scale,fixed.sun_direction[0],fixed.sun_direction[1],fixed.sun_direction[2],fixed.sun_radiance[0],fixed.sun_radiance[1],fixed.sun_radiance[2],fixed.ambient[0],fixed.ambient[1],fixed.ambient[2],fixed.anisotropy).map_err(|_|"fixed capture settings format")?;
    } else {
        let fixed = cloud_scene::light_cycle_frame(1, 1, 0, extent, quality)?
            .frame
            .params
            .cloud;
        writeln!(metadata,"package_version,{}\nbox_min_m,{} {} {}\nbox_max_m,{} {} {}\nextinction_per_m,{}\nvariation,{}\nnoise_cells_per_m,{}\ninitial_sun_direction,{} {} {}\ninitial_sun_radiance_linear,{} {} {}\ninitial_ambient_linear,{} {} {}\nanisotropy,{}\ntimeline,{}\n",env!("CARGO_PKG_VERSION"),fixed.box_min[0],fixed.box_min[1],fixed.box_min[2],fixed.box_max[0],fixed.box_max[1],fixed.box_max[2],fixed.extinction_per_meter,fixed.variation,fixed.noise_scale,fixed.sun_direction[0],fixed.sun_direction[1],fixed.sun_direction[2],fixed.sun_radiance[0],fixed.sun_radiance[1],fixed.sun_radiance[2],fixed.ambient[0],fixed.ambient[1],fixed.ambient[2],fixed.anisotropy,cloud_scene::LIGHT_CYCLE_ID).map_err(|_|"fixed capture settings format")?;
    }
    dest.write_new("capture.csv", metadata.as_bytes())?;
    let (header, extras) = match kind {
        CaptureKind::Original => ("owned cloud capture complete", String::new()),
        CaptureKind::LightCycle => (
            "owned cloud light-cycle capture-v2 complete",
            format!(
                "original_frames={original_frames}\nactive_frames={}\nsettings_rejected_frames={settings_rejected_frames}\n",
                frames - original_frames
            ),
        ),
    };
    let receipt = format!(
        "{header}\nframes={frames}\ntimebase={}/1 Hz\nsequence_duration_seconds=60\nreused_pixels={total_reused}\nchanged_pixels={total_changed}\nopaque_pixels={total_opaque}\n{extras}frames_csv_sha256={}\ngpu_queries_csv_sha256={}\ncapture_csv_sha256={}\nphysical_quality_and_game_acceptance=not_claimed\n",
        cloud_scene::TIMEBASE,
        sha256_hex(frame_csv.as_bytes()),
        sha256_hex(query_csv.as_bytes()),
        sha256_hex(metadata.as_bytes())
    );
    println!(
        "captured {frames} owned native frames at scripted {} Hz (not measured FPS); completion awaits final native audit",
        cloud_scene::TIMEBASE
    );
    Ok(Complete {
        destination: dest,
        receipt,
    })
}

/// Extend the same named native CLI witness, without files or a 60s fake.
/// Existing native fixture only: actual hidden backbuffer after the neutral
/// display draw, before Present. No such CPU readback exists in the visible loop.
pub(super) fn verify_preview_pixels(
    ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    staging: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    back: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    selected: &[[f32; 4]],
    original: &[[f32; 4]],
) -> Result<usize, String> {
    let e = cloud_scene::FIXTURE_EXTENT;
    let n = (e[0] * e[1]) as usize;
    if selected.len() != n || original.len() != n {
        return Err("hidden cloud preview evidence extent".into());
    }
    unsafe {
        ctx.CopyResource(staging, back);
    }
    let mut changed = 0usize;
    crate::native::ReadMap::new(ctx, staging)?.rows((e[0], e[1]), |y, row| {
        let (pixels, tail) = row.as_chunks::<4>();
        if !tail.is_empty() || pixels.len() != e[0] as usize {
            return Err("wrong actual preview row".into());
        }
        for (x, actual) in pixels.iter().enumerate() {
            let i = y as usize * e[0] as usize + x;
            let expected = crate::native::preview::reference_code(selected[i])?;
            let base = crate::native::preview::reference_code(original[i])?;
            if actual[3] != expected[3] || (0..3).any(|k| actual[k].abs_diff(expected[k]) > 1) {
                return Err(format!(
                    "actual cloud preview ({x},{y}) {actual:?} != f64 {expected:?}"
                ));
            }
            if (0..3).any(|k| actual[k].abs_diff(base[k]) > 1) {
                changed += 1;
            }
        }
        Ok(())
    })?;
    Ok(changed)
}

pub(super) fn exercise_light_cycle(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    pack: &CloudTemporalPack,
    quality: Quality,
    driver: &str,
) -> Result<(), String> {
    let mut lab = Lab::new(device, ctx, pack);
    let mut timing = Timings::deferred(ctx);
    use windows::Win32::Graphics::Direct3D11::*;
    let extent = cloud_scene::FIXTURE_EXTENT;
    let surface = crate::native::swapchain::CloudPreviewSurface::new(device, extent, false)?;
    let setup_rtv_creations = surface.rtv_creations();
    if setup_rtv_creations != 1 {
        return Err("hidden cloud preview must create exactly one setup RTV".into());
    }
    let mut display = super::visible::Display::new(&lab, extent, 1)?;
    let staging = crate::native::texture(
        device,
        &D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..crate::native::descriptor(extent[0], extent[1])
        },
    )?;
    let mut preview_changed = 0usize;
    let mut prior = None;
    let mut active_frames = 0;
    let mut warm_pixels = 0;
    let mut opaque_pixels = 0;
    for (i, (tick, expected)) in [
        (0, None),
        (898, Some(History::NoPrevious)),
        (899, Some(History::Reproject)),
        (900, Some(History::Cut)),
        (901, Some(History::Settings)),
        (1799, Some(History::Clock)),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = i as u64 + 1;
        let cycle =
            cloud_scene::light_cycle_frame(seq, 1, tick, cloud_scene::FIXTURE_EXTENT, quality)?;
        let source = cycle.scene()?;
        let before = lab.dispatches;
        let frame =
            lab.render_for_display(true, CoveredFrame::full(cycle.frame), &source, &mut timing)?;
        if frame.plan.map(|plan| plan.history()) != expected {
            return Err("light-cycle actual fixture admission".into());
        }
        if let Some(plan) = frame.plan {
            let obs = lab.read_active(&frame)?;
            let counts = super::validate(plan, &source, &obs, plan.previous().and(prior.as_ref()))?;
            if plan.history() == History::Reproject {
                warm_pixels = counts.reused;
            }
            opaque_pixels += counts.opaque;
            active_frames += 1;
            if i == 1 {
                display.submit(&lab, &frame, &surface, |back| {
                    preview_changed =
                        verify_preview_pixels(ctx, &staging, back, &obs.composite, &source.source)?;
                    Ok(())
                })?;
                if preview_changed == 0 {
                    return Err(
                        "active native cloud preview did not visibly differ from original".into(),
                    );
                }
            }
            prior = Some(obs);
            if lab.dispatches - before != 2 {
                return Err("light-cycle active fixture omitted actual dispatch".into());
            }
        } else {
            if lab.dispatches != before
                || lab.resources.is_some()
                || lab
                    .inputs
                    .as_ref()
                    .ok_or("missing actual clear producer")?
                    .rays
                    .is_some()
                || frame.texture.as_raw() != lab.inputs.as_ref().unwrap().background.tex.as_raw()
            {
                return Err(
                    "light-cycle clear fixture changed original or allocated optional work".into(),
                );
            }
            let actual = lab.read(&frame.texture)?;
            if actual
                .iter()
                .map(|p| p.map(f32::to_bits))
                .ne(source.source.iter().map(|p| p.map(f32::to_bits)))
            {
                return Err("light-cycle clear fixture changed raw original".into());
            }
            display.submit(&lab, &frame, &surface, |back| {
                if verify_preview_pixels(ctx, &staging, back, &actual, &source.source)? != 0 {
                    return Err("clear original preview differs from original".into());
                }
                Ok(())
            })?;
            let display_before = display.stats();
            if display
                .submit(&lab, &frame, &surface, |_| {
                    Err("replay callback must not execute".into())
                })
                .is_ok()
                || display.stats() != display_before
            {
                return Err("consumed cloud display receipt replayed".into());
            }
        }
    }
    let raw = timing.finish(driver, 1..=6)?;
    let clear = raw.lines().filter(|line| line.starts_with("1,")).count();
    if clear != 2
        || !raw
            .lines()
            .filter(|line| line.starts_with("1,"))
            .all(|line| {
                line.split(',')
                    .skip(3)
                    .eq(["no_dispatch", "", "", "", "", ""])
            })
        || active_frames != 5
        || opaque_pixels == 0
    {
        return Err("light-cycle actual clear/active/occlusion fixture counters".into());
    }
    let display_stats = display.stats();
    let submit_rtv_creations = surface
        .rtv_creations()
        .checked_sub(setup_rtv_creations)
        .ok_or("hidden cloud preview RTV creation counter regressed")?;
    if submit_rtv_creations != 0
        || display_stats.copies != 2
        || display_stats.draws != 2
        || display_stats.accepted + display_stats.occluded != 2
        || preview_changed == 0
    {
        return Err("actual hidden cloud preview copy/draw/Present counters".into());
    }
    println!(
        "PASS GGE_CLOUD_LIGHT_CYCLE clear_original=1 active_frames={active_frames} actual_dispatches={} warm_history_pixels={warm_pixels} opaque_pixels={opaque_pixels} lighting_change=Settings cut=Cut sunset=Clock",
        lab.dispatches
    );
    println!(
        "PASS GGE_CLOUD_PREVIEW_NATIVE clear_original=1 active=1 verified_pixels={} active_changed_pixels={preview_changed} display_copies={} display_draws={} present_accepted={} present_occluded={} scope=owned_hidden_WARP_no_game",
        2 * extent[0] * extent[1],
        display_stats.copies,
        display_stats.draws,
        display_stats.accepted,
        display_stats.occluded
    );
    println!(
        "PASS GGE_CLOUD_PREVIEW_RTV_CACHE setup_creations={setup_rtv_creations} submit_creations={submit_rtv_creations} current_buffer_identity=qualified scope=owned_fixed_D3D11"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_and_png_rows_preserve_exact_native_source_bits_and_straight_alpha() {
        let pixels = [
            [0., 1., 2., 0.25],
            [0.2, 0.3, 0.4, 1.],
            [0.8, 0.4, 0.2, 0.],
            [1., 0.1, 0.01, 0.75],
        ];
        let (raw, png) = encode([2, 2], &pixels, 7).unwrap();
        let reconstructed: Vec<_> = raw
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| {
                std::array::from_fn(|i| {
                    f32::from_le_bytes(b[i * 4..(i + 1) * 4].try_into().unwrap())
                })
            })
            .collect();
        assert_eq!(reconstructed, pixels);
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        assert_eq!(
            reader.info().srgb,
            Some(png::SrgbRenderingIntent::RelativeColorimetric)
        );
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type, info.bit_depth),
            (2, 2, png::ColorType::Rgba, png::BitDepth::Eight)
        );
        for (i, p) in pixels.iter().enumerate() {
            assert_eq!(
                &bytes[i * 4..i * 4 + 4],
                &[
                    display(p[0]),
                    display(p[1]),
                    display(p[2]),
                    (p[3] * 255.).round() as u8
                ]
            );
        }
        let mut malformed = pixels;
        malformed[0][0] = f32::NAN;
        assert!(encode([2, 2], &malformed, 0).is_err());
        assert!(encode([3, 3], &pixels, 0).is_err());
    }
}
