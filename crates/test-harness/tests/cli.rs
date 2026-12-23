use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_gge-test-harness");

#[test]
fn unknown_option_cannot_report_success() {
    let output = Command::new(EXE).arg("--invalid").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown or duplicate argument"));
    assert!(output.stdout.is_empty());
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn cli_warp_checks_the_real_readback() {
    let output = Command::new(EXE).arg("--warp").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let line = String::from_utf8_lossy(&output.stdout);
    assert!(line.starts_with("PASS offscreen-rgba8 driver=warp "));
    assert!(line.contains("size=37x19 frames=2 verified_pixels=1406"));
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
#[test]
fn unsupported_platform_does_not_fake_a_d3d11_result() {
    let output = Command::new(EXE).arg("--warp").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no GPU test ran"));
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn cli_warp_resize_checks_new_buffers_after_a_zero_client_extent() {
    let output = Command::new(EXE).arg("--warp").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.contains("PASS hidden-swapchain driver=warp initial=37x19 suspended_at=0x0 resumed=83x41 frames=2 verified_pixels=4106"));
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn offscreen_only_does_not_claim_a_swapchain_result() {
    let output = Command::new(EXE)
        .args(["--warp", "--offscreen-only"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.contains("PASS offscreen-rgba8"));
    assert!(!out.contains("hidden-swapchain"));
    assert!(out.contains("d3d11_debug_queue=not_requested"));
}
