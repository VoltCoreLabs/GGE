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
