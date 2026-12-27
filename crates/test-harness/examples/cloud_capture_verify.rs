//! Explicit user-owned offline capture verifier; no D3D11 device, file writes,
//! video generation, physical timing, or game acceptance.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../src/cloud_scene.rs"]
#[allow(
    dead_code,
    reason = "exact original owned scene generation reused read-only"
)]
mod cloud_scene;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "evidence_input/mod.rs"]
mod evidence_input;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_capture_verify_support/native.rs"]
mod native;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "cloud_capture_verify_support/policy.rs"]
#[allow(
    dead_code,
    reason = "separate portable adversarial codec uses additional fields"
)]
mod policy;
#[cfg(all(windows, target_arch = "x86_64"))]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 4 || args[0] != "--capture" || args[2] != "--bundle" {
        eprintln!(
            "Usage: cloud_capture_verify --capture <EXISTING_PRIVATE_ABSOLUTE_DIRECTORY> --bundle <EXACT_TRUSTED_DEVELOPMENT_BUNDLE>"
        );
        std::process::exit(2);
    }
    match native::run(
        std::path::Path::new(&args[1]),
        std::path::Path::new(&args[3]),
    ) {
        Ok(report) => {
            let i = report.info;
            println!(
                "PASS cloud capture internal consistency only; frames={} scripted_timebase=30Hz scripted_content=60s raw_and_png_verified={} adapter_claim={:?} driver_claim={} vendor={} device={} subsys={} revision={} feature_level={:#x} quality_steps={}",
                report.frames.len(),
                report.frames.len(),
                i.adapter,
                i.driver,
                i.vendor,
                i.device,
                i.subsys,
                i.revision,
                i.feature,
                i.quality.steps()
            );
            println!(
                "Recorded query rows: march valid={} unavailable={} resolve valid={} unavailable={}; geometry opaque_pixels={} changed_pixels={} declared_bounded_reused_pixels={}",
                report.queries.valid[0],
                report.queries.unavailable[0],
                report.queries.valid[1],
                report.queries.unavailable[1],
                report.total_opaque,
                report.total_changed,
                report.total_reused
            );
            if i.kind == cloud_scene::CaptureKind::LightCycle {
                println!(
                    "Verified exact authored light-cycle schema; true original no-dispatch rows march={} resolve={}",
                    report.queries.no_dispatch[0], report.queries.no_dispatch[1]
                );
            }
            println!(
                "No authenticated execution, physical GPU, FPS, video, game, or visual quality acceptance claim."
            );
        }
        Err(e) => {
            eprintln!("Cloud capture verification refused: {e}");
            std::process::exit(1);
        }
    }
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("Cloud capture verification requires Windows x64 native read-only path validation.");
    std::process::exit(2);
}
