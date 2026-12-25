//! Existing owned visual pair verifier, explicit read-only Windows input only.
//! No generated capture, authentication, physical GPU, FPS or game claim.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../tests/visual_evidence_support/codec.rs"]
#[allow(
    dead_code,
    reason = "exact original visual pair encoding contract reused read-only"
)]
mod codec;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../../test-harness/examples/evidence_input/mod.rs"]
#[allow(
    dead_code,
    reason = "shared cloud verifier also uses bounded single-file read"
)]
mod evidence_input;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "matched_visual_verify_support/native.rs"]
mod matched_native;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "matched_visual_verify_support/verify.rs"]
mod matched_verify;
#[cfg(all(windows, target_arch = "x86_64"))]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 4 || args[0] != "--case" || args[2] != "--bundle" {
        eprintln!(
            "Usage: matched_visual_verify --case <EXISTING_PRIVATE_ABSOLUTE_CASE_DIRECTORY> --bundle <EXACT_TRUSTED_DEVELOPMENT_BUNDLE>"
        );
        std::process::exit(2);
    }
    match matched_native::run(
        std::path::Path::new(&args[1]),
        std::path::Path::new(&args[3]),
    ) {
        Ok(r) => {
            println!(
                "PASS matched visual receipt internal consistency only: case={} extent={}x{} changed_rgb_pixels={} raw+BMP+manifest+wire+selected_stamp verified",
                r.case, r.extent[0], r.extent[1], r.changed_pixels
            );
            println!(
                "Declared software WARP/test executable hash={}, not independently authenticated execution. No physical GPU, FPS, game or release acceptance.",
                r.declared_test_exe_sha
            );
        }
        Err(e) => {
            eprintln!("Matched visual verification refused: {e}");
            std::process::exit(1);
        }
    }
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("Matched visual verification requires Windows x64 native read-only path validation.");
    std::process::exit(2);
}
