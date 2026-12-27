//! Explicit opt-in local preview of a completed verified owned capture.
//! No rendering, image generation, audio, game access or measured FPS.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_capture_preview_support/avi.rs"]
mod avi;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../src/cloud_scene.rs"]
#[allow(
    dead_code,
    reason = "exact original owned scene reused by the strict capture verifier"
)]
mod cloud_scene;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "evidence_input/mod.rs"]
mod evidence_input;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_capture_verify_support/native.rs"]
#[allow(
    dead_code,
    reason = "reuse the original standalone verifier without duplicating its entry point"
)]
mod native;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_capture_preview_support/output.rs"]
mod output;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_capture_verify_support/policy.rs"]
#[allow(
    dead_code,
    reason = "same complete report policy as the standalone read-only verifier"
)]
mod policy;

#[cfg(all(windows, target_arch = "x86_64"))]
fn run(
    capture: &std::path::Path,
    bundle: &std::path::Path,
    parent: &std::path::Path,
    name: &str,
) -> evidence_input::R<u64> {
    use evidence_input::Root;
    use gge_shader_pack::sha256_hex;
    use std::io::{Seek, SeekFrom};

    if !output::safe_name(name) {
        return Err("preview requires a fresh lowercase ASCII .avi leaf".into());
    }
    let capture = Root::open(capture)?;
    let bundle = Root::open(bundle)?;
    let output_parent = Root::open(parent)?;
    output::separate_parent(&capture, &bundle, &output_parent)?;
    let mut lengths = Vec::with_capacity(policy::FRAMES);
    // No output exists yet. The same read-only verifier checks every original
    // raw file, PNG decoded pixels, report, exact bundle and final inventory.
    let verified = native::verify_pinned(&capture, &bundle, |tick, png| {
        if tick != lengths.len() {
            return Err("verified capture callback tick mismatch".into());
        }
        lengths.push(png.len());
        Ok(())
    })?;
    if lengths.len() != 1800
        || verified.report.frames.len() != lengths.len()
        || cloud_scene::CAPTURE_FRAMES != 1800
        || cloud_scene::TIMEBASE != 30
        || cloud_scene::CAPTURE_EXTENT != [256, 144]
    {
        return Err("preview requires exact existing 1800 x 30 Hz capture schema".into());
    }
    let plan = avi::Plan::new(cloud_scene::CAPTURE_EXTENT, &lengths)?;

    // Atomically create only the explicit fresh leaf, after full verification.
    // On any I/O/validation failure no success is reported. Never delete or
    // replace an existing file; a newly created partial leaf may remain.
    let mut output =
        output::NewPreview::create(&capture, &bundle, &output_parent, name).map_err(|e| {
            format!("preview new-file creation refused (a fresh unaccepted leaf may remain): {e}")
        })?;
    let result = (|| -> evidence_input::R<()> {
        avi::write(output.file(), &plan, |tick| {
            let bytes = capture.read(&format!("frame-{tick:04}.png"), policy::PNG_LIMIT)?;
            if sha256_hex(&bytes) != verified.report.frames[tick].png_hash {
                return Err("verified source PNG changed before preview write".into());
            }
            Ok(bytes)
        })?;
        output.file().sync_all()?;
        let initial = output.seal(plan.file_bytes())?;
        output.file().seek(SeekFrom::Start(0))?;
        avi::readback(output.file(), &plan, |tick, packet| {
            // Real independent container scan and actual original PNG decoder.
            // Verify every packet against the exact previously checked hash,
            // source tick/metadata, raw bytes and prescribed per-pixel conversion.
            let decoded = native::decode_png(packet, tick as u64)?;
            let raw = capture.read(&format!("frame-{tick:04}.rgba32f"), policy::RAW_BYTES)?;
            policy::verify_pixels_for(
                verified.report.info.kind,
                &verified.report.frames[tick],
                &raw,
                packet,
                &decoded,
            )
            .map_err(|e| format!("AVI frame {tick}: {e}"))?;
            Ok(())
        })?;
        verified.recheck()?;
        let final_info = output.seal(plan.file_bytes())?;
        if final_info.ftLastWriteTime != initial.ftLastWriteTime {
            return Err("preview file changed during exact readback".into());
        }
        Ok(())
    })();
    result.map_err(|e| format!("preview refused; only a new unaccepted leaf may remain: {e}"))?;
    Ok(plan.file_bytes())
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 8
        || args[0] != "--capture"
        || args[2] != "--bundle"
        || args[4] != "--output-parent"
        || args[6] != "--name"
    {
        eprintln!(
            "Usage: cloud_capture_preview --capture <EXISTING_PRIVATE_ABSOLUTE_CAPTURE> --bundle <EXACT_TRUSTED_DEVELOPMENT_BUNDLE> --output-parent <EXISTING_PRIVATE_ABSOLUTE_DIRECTORY> --name <fresh-lowercase.avi>"
        );
        std::process::exit(2);
    }
    let Some(name) = args[7].to_str() else {
        eprintln!("Preview requires an explicit lowercase ASCII AVI leaf.");
        std::process::exit(2);
    };
    match run(
        std::path::Path::new(&args[1]),
        std::path::Path::new(&args[3]),
        std::path::Path::new(&args[5]),
        name,
    ) {
        Ok(bytes) => {
            println!(
                "PASS cloud preview AVI1/MPNG frames=1800 timebase=30/1 scripted_content_seconds=60 extent=256x144 bytes={bytes} exact_original_png_packets=1800 independently_decoded_raw_compared=1800 audio_streams=0"
            );
            println!(
                "Lossless preview of existing verified capture files only. No authenticated execution, physical GPU, measured FPS, game, visual quality or universal playback compatibility claim."
            );
        }
        Err(e) => {
            eprintln!("Cloud preview export refused: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("Cloud preview export requires Windows x64 native path validation.");
    std::process::exit(2);
}
