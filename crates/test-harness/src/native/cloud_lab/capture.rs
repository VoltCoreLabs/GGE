//! Explicit evidence capture. Every frame is read from the actual owned D3D11 output;
//! no screen recording, game, fake video, claimed real-time FPS or generated benchmark.
use super::{Lab, Timings};
use crate::{
    cloud_scene,
    export_scene::{Destination, NewDirectory},
};
use gge_shader_pack::{CloudTemporalPack, cloud::temporal::Quality, sha256_hex};
use std::{fmt::Write, time::Instant};
use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1;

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
) -> Result<Complete, String> {
    let dest = destination.begin()?;
    dest.write_new("manifest.json", &pack.manifest)?; // exact manifest bytes checked for both actual programs
    let extent = cloud_scene::CAPTURE_EXTENT;
    let frames = cloud_scene::CAPTURE_FRAMES;
    let mut frame_csv="tick,denominator,frame,generation,width,height,seed,weather_from,weather_to,weather_fraction,coverage,gain,feather,taper,wind_x_mps,wind_z_mps,cam_x,cam_y,cam_z,right_x,right_y,right_z,up_x,up_y,up_z,forward_x,forward_y,forward_z,tan_half_fov_x,tan_half_fov_y,steps,cut,history,reused_pixels,shifted_history_pixels,changed_cloud_pixels,opaque_pixels,dispatches,raw_sha256,png_sha256\n".to_owned();
    let mut total_reused = 0_u64;
    let mut total_changed = 0_u64;
    let mut total_opaque = 0_u64;
    let start = Instant::now();
    let mut first_hash = None;
    let mut last_hash = String::new();
    for tick in 0..frames {
        let frame = cloud_scene::frame(tick + 1, 1, tick, extent, quality, None);
        let scene = cloud_scene::scene(frame)?;
        let before = lab.dispatches;
        let receipt = lab.render(true, frame, &scene, &mut timing)?;
        let plan = receipt.plan.ok_or("capture weather unexpectedly empty")?;
        if plan.current() != gge_shader_pack::cloud::temporal::CoveredFrame::full(frame) {
            return Err("capture requires the exact original unscaled volume".into());
        }
        // Blocking image and diagnostic readback is opt-in evidence collection AFTER query scope.
        let pixels = lab.read(&receipt.texture)?;
        let res = lab.resources.as_ref().ok_or("capture scratch absent")?;
        let diagnostics = lab.read(&res.diagnostic.tex)?;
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
            let dg = diagnostics[i];
            if dg.iter().any(|x| !x.is_finite()) {
                return Err("nonfinite capture diagnostic".into());
            }
            let is_opaque = scene.rays[i].opaque_distance != gge_shader_pack::cloud::MAX_DISTANCE;
            if is_opaque {
                opaque += 1;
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
            changed += usize::from(pixel != source);
        }
        if lab.dispatches - before != 2 {
            return Err("missing cloud pass dispatch".into());
        }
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
        writeln!(frame_csv,"{tick},{},{},{},{},{},{},{:?},{:?},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:?},{reused},{shifted},{changed},{opaque},{},{raw_hash},{png_hash}",cloud_scene::TIMEBASE,frame.sequence,frame.generation,extent[0],extent[1],frame.params.cloud.seed,weather.from,weather.to,weather.fraction,c[0],c[1],c[2],c[3],w[0],w[1],camera.origin[0],camera.origin[1],camera.origin[2],camera.right[0],camera.right[1],camera.right[2],camera.up[0],camera.up[1],camera.up[2],camera.forward[0],camera.forward[1],camera.forward[2],camera.tan_half_fov[0],camera.tan_half_fov[1],quality.steps(),frame.cut,plan.history(),lab.dispatches-before).map_err(|_|"capture CSV format")?;
    }
    if total_reused == 0
        || total_changed == 0
        || total_opaque == 0
        || first_hash.as_ref() == Some(&last_hash)
    {
        return Err("capture did not show actual moving cloud/occlusion/history".into());
    }
    let query_csv = timing.finish(adapter.driver, 1..=frames)?;
    dest.write_new("frames.csv", frame_csv.as_bytes())?;
    dest.write_new("gpu-queries.csv", query_csv.as_bytes())?;
    let mut metadata = format!(
        "scope,owned_synthetic_cloud_not_game\ndriver,{}\nadapter,{}\nvendor_id,{}\ndevice_id,{}\nsubsys_id,{}\nrevision,{}\nsoftware_adapter,{}\nfeature_level,{:#x}\nframe_count,{}\ntimebase_hz,{}\nsequence_duration_seconds,60\nwidth,{}\nheight,{}\nraw_format,RGBA32F_little_endian_top_left\npng_format,RGBA8_sRGB_Reinhard_straight_alpha\nmanifest_sha256,{}\nmarch_sha256,{}\nresolve_sha256,{}\nquality_steps,{}\nwall_capture_ms,{}\nwall_time_is_not_gpu_FPS,true\n",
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
    let fixed = cloud_scene::frame(1, 1, 0, extent, quality, None)
        .params
        .cloud;
    writeln!(metadata,"package_version,{}\nbox_min_m,{} {} {}\nbox_max_m,{} {} {}\nextinction_per_m,{}\nvariation,{}\nnoise_cells_per_m,{}\nsun_direction,{} {} {}\nsun_radiance_linear,{} {} {}\nambient_linear,{} {} {}\nanisotropy,{}\n",env!("CARGO_PKG_VERSION"),fixed.box_min[0],fixed.box_min[1],fixed.box_min[2],fixed.box_max[0],fixed.box_max[1],fixed.box_max[2],fixed.extinction_per_meter,fixed.variation,fixed.noise_scale,fixed.sun_direction[0],fixed.sun_direction[1],fixed.sun_direction[2],fixed.sun_radiance[0],fixed.sun_radiance[1],fixed.sun_radiance[2],fixed.ambient[0],fixed.ambient[1],fixed.ambient[2],fixed.anisotropy).map_err(|_|"fixed capture settings format")?;
    dest.write_new("capture.csv", metadata.as_bytes())?;
    let receipt = format!(
        "owned cloud capture complete\nframes={frames}\ntimebase={}/1 Hz\nsequence_duration_seconds=60\nreused_pixels={total_reused}\nchanged_pixels={total_changed}\nopaque_pixels={total_opaque}\nframes_csv_sha256={}\ngpu_queries_csv_sha256={}\ncapture_csv_sha256={}\nphysical_quality_and_game_acceptance=not_claimed\n",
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
