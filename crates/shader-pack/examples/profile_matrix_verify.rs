//! Read-only Windows consistency verifier for an existing profile matrix.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../tests/profile_lab_support/capture_codec.rs"]
mod capture_codec;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../tests/visual_evidence_support/codec.rs"]
#[allow(
    dead_code,
    reason = "exact original visual pair codec also serves individual captures"
)]
mod codec;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../../test-harness/examples/evidence_input/mod.rs"]
#[allow(
    dead_code,
    reason = "shared pinned evidence reader also exposes bounded single-file read"
)]
mod evidence_input;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "matched_visual_verify_support/verify.rs"]
#[allow(
    dead_code,
    reason = "shared strict recursive JSON parser also verifies original visual pairs"
)]
mod matched_verify;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "profile_matrix_verify_support/native.rs"]
mod native;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../tests/profile_lab_support/policy.rs"]
mod policy;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "profile_matrix_verify_support/verify.rs"]
mod verify;
#[cfg(all(windows, target_arch = "x86_64"))]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 4 || args[0] != "--matrix" || args[2] != "--bundle" {
        eprintln!(
            "Usage: profile_matrix_verify --matrix <EXISTING_PRIVATE_ABSOLUTE_MATRIX_DIRECTORY> --bundle <EXACT_TRUSTED_DEVELOPMENT_BUNDLE>"
        );
        std::process::exit(2);
    }
    match native::run(
        std::path::Path::new(&args[1]),
        std::path::Path::new(&args[3]),
    ) {
        Ok(r) => {
            println!(
                "PASS profile group internal consistency only: {} final_changed_rgb_pixels={:?}; exact matched source, raw+BMP, frame/wire metadata and trusted shader bundle",
                r.name, r.changed_pixels
            );
            println!(
                "Declared software WARP/test executable hash={}, not independently authenticated execution. Earlier images are hashes only. No physical GPU, FPS, game or release acceptance.",
                r.declared_test_exe_sha
            );
        }
        Err(e) => {
            eprintln!("Profile group verification refused: {e}");
            std::process::exit(1);
        }
    }
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("Profile group verification requires Windows x64 native read-only path validation.");
    std::process::exit(2);
}
