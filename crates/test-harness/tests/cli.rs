use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_gge-test-harness");

#[cfg(all(windows, target_arch = "x86_64"))]
mod sdk_fxc;

#[test]
fn unknown_option_cannot_report_success() {
    let output = Command::new(EXE).arg("--invalid").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown or duplicate argument"));
    assert!(output.stdout.is_empty());
    // Refuse the new mode/mode combinations before any native work or bundle read.
    for args in [
        vec!["--owned-ldr-smoke"],
        vec!["--gain", "NaN"],
        vec!["--gain", "1"],
        vec!["--visible"],
        vec!["--owned-ldr-smoke", "--ldr-bundle", "unused", "--ipc-owned"],
    ] {
        let failure = Command::new(EXE).args(&args).output().unwrap();
        assert!(
            !failure.status.success(),
            "unexpected smoke option admission {args:?}"
        );
        assert!(failure.stdout.is_empty());
    }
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
    // Actual pinned SDK offline PS, verified fixed bundle, then the ordinary
    // built binary executes the same bounded hidden owned smoke used by a user.
    use gge_shader_pack::{Layout, offline_manifest, sha256_hex, verify_ldr_gain_owned_bundle};
    use std::{fs, path::Path};
    let scratch = tempfile::tempdir().unwrap();
    let [spec] = Layout::LdrGainOwnedLab.specs() else {
        panic!("one fixed gain PS")
    };
    let hlsl = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../shaders/post")
        .join(spec.source);
    let compile = Command::new(sdk_fxc::fxc())
        .args([
            "/nologo",
            "/Ges",
            "/WX",
            "/O3",
            "/T",
            spec.profile,
            "/E",
            spec.entry,
            "/Fo",
        ])
        .arg(scratch.path().join(spec.file))
        .arg(hlsl)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    fs::write(
        scratch.path().join("manifest.json"),
        offline_manifest(scratch.path(), Layout::LdrGainOwnedLab).unwrap(),
    )
    .unwrap();
    let program_sha = sha256_hex(
        verify_ldr_gain_owned_bundle(scratch.path())
            .unwrap()
            .pixel(),
    );
    let smoke = Command::new(EXE)
        .current_dir(std::env::temp_dir())
        .args([
            "--owned-ldr-smoke",
            "--warp",
            "--gain",
            "1.5",
            "--ldr-bundle",
        ])
        .arg(scratch.path())
        .output()
        .unwrap();
    assert!(
        smoke.status.success(),
        "{}",
        String::from_utf8_lossy(&smoke.stderr)
    );
    let out = String::from_utf8_lossy(&smoke.stdout);
    let rows: Vec<_> = out
        .lines()
        .filter(|l| l.starts_with("OWNED_LDR_SMOKE phase="))
        .collect();
    assert_eq!(rows.len(), 3);
    let token = |row: &str, key: &str| {
        row.split_ascii_whitespace()
            .find_map(|part| part.strip_prefix(key))
            .unwrap()
            .to_owned()
    };
    let source_sha = token(rows[0], "source_sha256=");
    assert_eq!(source_sha.len(), 64);
    for (i, (row, phase)) in rows
        .iter()
        .zip(["off_before", "gain", "off_after"])
        .enumerate()
    {
        assert_eq!(token(row, "phase="), phase);
        assert_eq!(token(row, "submission="), (i + 1).to_string());
        assert_eq!(token(row, "generation="), "1");
        assert_eq!(token(row, "source_sha256="), source_sha);
        assert_eq!(token(row, "shader_sha256="), program_sha);
        assert_eq!(
            token(row, "selected_sha256="),
            token(row, "backbuffer_sha256=")
        );
        assert!(
            row.contains("driver=warp")
                && row.contains("software_adapter=true")
                && row.contains("alpha_exact=true original_exact=true")
                && row.contains("dispatches=0 game=0")
        );
        if i == 1 {
            assert_ne!(token(row, "selected_sha256="), source_sha);
            assert!(token(row, "changed_pixels=").parse::<usize>().unwrap() > 0);
            assert_eq!(token(row, "draws="), "1");
        } else {
            assert_eq!(token(row, "selected_sha256="), source_sha);
            assert_eq!(token(row, "changed_pixels="), "0");
            assert_eq!(token(row, "draws="), "0");
        }
        assert!(matches!(
            token(row, "present_status=").as_str(),
            "accepted" | "occluded"
        ));
    }
    assert!(out.contains("OWNED_LDR_SMOKE_OK owner_receipts=3 native_present_calls=3 draws=1 dispatches=0 visible_requested=false source=owned_synthetic game=0 displayed_frames=unmeasured fps=unmeasured"));
    // Expose just three successful, bounded, closed-field native receipts to
    // ordinary CI (libtest captures println). Do not relay the child's raw
    // stdout/stderr, adapter description, bundle path or arbitrary strings.
    use std::io::Write as _;
    let mut audit = String::new();
    for (i, row) in rows.iter().enumerate() {
        assert!(row.len() <= 2048);
        let [source, selected, backbuffer, shader] = [
            "source_sha256=",
            "selected_sha256=",
            "backbuffer_sha256=",
            "shader_sha256=",
        ]
        .map(|key| token(row, key));
        assert!(
            [&source, &selected, &backbuffer, &shader]
                .iter()
                .all(|hash| hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        );
        let status = token(row, "present_status=");
        let hr = token(row, "present_hresult=");
        assert!(matches!(
            (status.as_str(), hr.as_str()),
            ("accepted", "0x00000000") | ("occluded", "0x087A0001")
        ));
        let requested = token(row, "requested_gain_bits=");
        let effective = token(row, "effective_gain_bits=");
        assert_eq!(requested, "3fc00000");
        assert_eq!(effective, if i == 1 { "3fc00000" } else { "3f800000" });
        let level = token(row, "feature_level=");
        assert!(matches!(level.as_str(), "0xb000" | "0xb100"));
        let size = token(row, "size=");
        let (width, height) = size.split_once('x').unwrap();
        let (width, height) = (
            width.parse::<usize>().unwrap(),
            height.parse::<usize>().unwrap(),
        );
        assert!((64..=1024).contains(&width) && (64..=1024).contains(&height));
        let pixels = token(row, "pixels=").parse::<usize>().unwrap();
        let changed = token(row, "changed_pixels=").parse::<usize>().unwrap();
        let draws = token(row, "draws=").parse::<usize>().unwrap();
        assert_eq!(pixels, width * height);
        assert!(changed <= pixels);
        let phase = token(row, "phase=");
        let generation = token(row, "generation=");
        let submission = token(row, "submission=");
        audit.push_str(&format!("OWNED_LDR_SMOKE phase={phase} generation={generation} submission={submission} requested_gain_bits={requested} effective_gain_bits={effective} size={width}x{height} driver=warp software_adapter=true feature_level={level} present_hresult={hr} present_status={status} source_sha256={source} selected_sha256={selected} backbuffer_sha256={backbuffer} shader_sha256={shader} pixels={pixels} changed_pixels={changed} alpha_exact=true original_exact=true draws={draws} dispatches=0 game=0 audit=validated_child\n"));
    }
    assert_eq!(audit.lines().count(), 3);
    assert!(audit.lines().all(|row| row.len() <= 2048));
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(audit.as_bytes()).unwrap();
    stdout.flush().unwrap();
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
