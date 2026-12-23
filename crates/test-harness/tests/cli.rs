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

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn cli_scene_uses_embedded_shaders_and_two_real_d32_readbacks() {
    // An ordinary built executable must not rely on the current checkout or an installed shader SDK.
    let output = Command::new(EXE)
        .current_dir(std::env::temp_dir())
        .args(["--warp", "--offscreen-only"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = String::from_utf8_lossy(&output.stdout);
    let scene: Vec<_> = out
        .lines()
        .filter(|l| l.starts_with("PASS scene-depth "))
        .collect();
    assert_eq!(scene.len(), 2);
    assert!(scene[0].contains("frame=1 generation=1 size=64x64 camera_x=0 previous_frame=none"));
    assert!(scene[1].contains("frame=2 generation=1 size=64x64 camera_x=0.375 previous_frame=1"));
    assert!(scene[0].contains("pixel_38_32_rgba=[255, 0, 0, 255]"));
    assert!(scene[1].contains("pixel_38_32_rgba=[0, 255, 0, 255]"));
    for line in scene {
        assert!(line.contains("motion=unavailable normals=unavailable"));
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn cli_surface_uses_explicit_history_and_y_down_motion() {
    let out = Command::new(EXE)
        .current_dir(std::env::temp_dir())
        .args(["--warp", "--offscreen-only"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let raw = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<_> = raw
        .lines()
        .filter(|x| x.starts_with("PASS synthetic-surface "))
        .collect();
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].contains("frame=1 previous=none")
            && lines[0].contains("panel_valid=0 panel_reason=1")
    );
    assert!(
        lines[1].contains("frame=2 previous=1")
            && lines[1].contains("panel_du_dv=[0.046875,-0.031250] panel_valid=1 panel_reason=4")
    );
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn cli_wet_scene_qualifies_five_coherent_outputs_and_fixed_camera_relight() {
    let out = Command::new(EXE)
        .current_dir(std::env::temp_dir())
        .args(["--warp", "--offscreen-only"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<_> = s
        .lines()
        .filter(|l| l.starts_with("PASS lit-water "))
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[0].contains("frame=1 light=key") && lines[0].contains("mask_32_42=1 mask_32_37=0")
    );
    assert!(lines[1].contains("frame=2 light=key") && lines[2].contains("frame=2 light=raking"));
    assert!(lines[2].contains("fixed_camera_nonlight_bytes_equal=163840"));
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn cli_frame_inputs_expose_fixed_clock_and_never_advertise_game_buffers() {
    let out = Command::new(EXE)
        .current_dir(std::env::temp_dir())
        .args(["--warp", "--offscreen-only"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let raw = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<_> = raw
        .lines()
        .filter(|l| l.starts_with("PASS frame-inputs "))
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[0].contains("tick=0/60 delta_ticks=none previous_frame=none")
            && lines[0].contains("motion_vectors=unavailable")
    );
    for line in &lines[1..] {
        assert!(
            line.contains("tick=1/60 delta_ticks=1 previous_frame=1")
                && line.contains("motion_vectors=per-pixel-validity")
        );
    }
    assert!(lines[1].contains("submission=2") && lines[2].contains("submission=3"));
    for line in lines {
        assert!(line.contains(
            "game_pre_ui=unavailable general_materials=unavailable transparent=unavailable"
        ));
    }
}
