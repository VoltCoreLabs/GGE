#![cfg(windows)]

use gge_shader_pack::{SHADERS, verify_bundle};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs, process::Command};
use tempfile::tempdir;

// No PATH lookup. The environment override is for a trusted SDK in a nonstandard location.
fn sdk_fxc() -> PathBuf {
    if let Some(path) = env::var_os("GGE_FXC") {
        let path = PathBuf::from(path);
        assert!(path.is_absolute() && path.is_file(), "invalid GGE_FXC");
        return path;
    }
    let bin = PathBuf::from(env::var_os("ProgramFiles(x86)").expect("ProgramFiles(x86)"))
        .join("Windows Kits/10/bin");
    let mut kits: Vec<_> = fs::read_dir(bin)
        .expect("install the Windows SDK or set GGE_FXC")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let version: Vec<u32> = name
                .to_str()?
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let fxc = entry.path().join("x64/fxc.exe");
            (version.len() == 4 && fxc.is_file()).then_some((version, fxc))
        })
        .collect();
    kits.sort_unstable();
    kits.pop().expect("install x64 SDK FXC or set GGE_FXC").1
}

fn build(fxc: &Path, sources: &Path, out: &Path) -> std::process::Output {
    build_layout("build", fxc, sources, out)
}
fn build_layout(command: &str, fxc: &Path, sources: &Path, out: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gge-shader-pack"))
        .args([
            OsString::from(command),
            "--fxc".into(),
            fxc.into(),
            "--shaders".into(),
            sources.into(),
            "--out".into(),
            out.into(),
        ])
        .output()
        .unwrap()
}

#[test]
fn original_sources_compile_with_real_fxc_and_errors_do_not_publish() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/post");
    let fxc = sdk_fxc();
    let scratch = tempdir().unwrap();
    let dest = scratch.path().join("new reference output");
    let result = build(&fxc, &source, &dest);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let pack = verify_bundle(&dest).unwrap();
    for (spec, token) in SHADERS.iter().zip(["vertex_id", "dcl_resource_texture2d"]) {
        let dump = |file: PathBuf| {
            let output = Command::new(&fxc)
                .args(["/nologo", "/dumpbin"])
                .arg(file)
                .output()
                .unwrap();
            assert!(output.status.success());
            let text = String::from_utf8(output.stdout).unwrap();
            let instructions = text
                .lines()
                .map(str::trim)
                .skip_while(|line| *line != spec.profile)
                .filter(|line| !line.is_empty() && !line.starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(instructions.contains(token), "{text}");
            instructions
        };
        // Same instructions as the artifacts consumers receive, not merely two valid shaders.
        assert_eq!(
            dump(source.join("reference-sm5").join(spec.file)),
            dump(dest.join(spec.file))
        );
    }

    let second = scratch.path().join("separate output");
    assert!(build(&fxc, &source, &second).status.success());
    // Same compiler, switches and sources in different build directories.
    assert_eq!(
        fs::read(second.join("manifest.json")).unwrap(),
        fs::read(dest.join("manifest.json")).unwrap()
    );
    assert!(!build(&fxc, &source, &dest).status.success());
    assert_eq!(verify_bundle(&dest).unwrap().copy_ps, pack.copy_ps);

    let broken = scratch.path().join("broken");
    fs::create_dir(&broken).unwrap();
    fs::copy(
        source.join(SHADERS[0].source),
        broken.join(SHADERS[0].source),
    )
    .unwrap();
    fs::write(
        broken.join(SHADERS[1].source),
        "float4 PSMain( // deliberately incomplete\n",
    )
    .unwrap();
    let refused = scratch.path().join("must not publish");
    let err = build(&fxc, &broken, &refused);
    assert!(
        !err.status.success()
            && String::from_utf8_lossy(&err.stderr).contains("FXC failed for copy_ps")
    );
    assert!(!refused.exists());
}

#[test]
fn original_geometry_shader_abi_and_shipped_instructions_match() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/scene");
    let fxc = sdk_fxc();
    let scratch = tempdir().unwrap();
    let dest = scratch.path().join("scene output");
    let result = build_layout("build-scene-depth", &fxc, &source, &dest);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for (i, s) in gge_shader_pack::Layout::SceneDepth
        .specs()
        .iter()
        .enumerate()
    {
        let dump = |file: &Path| {
            let out = Command::new(&fxc)
                .args(["/nologo", "/dumpbin"])
                .arg(file)
                .output()
                .unwrap();
            assert!(out.status.success());
            let text = String::from_utf8(out.stdout).unwrap();
            text.lines()
                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect::<Vec<_>>()
        };
        let fresh = dump(&dest.join(s.file));
        let shipped = dump(&source.join("depth-sm5").join(s.file));
        let instructions = |lines: &[String]| {
            lines
                .iter()
                .skip_while(|l| l.as_str() != s.profile)
                .filter(|l| !l.is_empty() && !l.starts_with("//"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let got = instructions(&fresh);
        assert!(got.len() > 1);
        assert_eq!(got, instructions(&shipped), "source vs shipped {}", s.id);
        let abi_lines: &[&str] = if i == 0 {
            &[
                "// row_major float4x4 CurrentVP; // Offset: 0 Size: 64",
                "// row_major float4x4 PreviousVP; // Offset: 64 Size: 64 [unused]",
                "// float4 Controls; // Offset: 128 Size: 16 [unused]",
                "// SceneFrame cbuffer NA NA cb0 1",
                "// POSITION 0 xyz 0 NONE float xyz",
                "// NORMAL 0 xyz 1 NONE float xyz",
                "// COLOR 0 xyzw 2 NONE float xyzw",
            ]
        } else {
            &[
                "// COLOR 0 xyzw 2 NONE float xyzw",
                "// SV_Target 0 xyzw 0 TARGET float xyzw",
            ]
        };
        for l in abi_lines {
            assert!(
                fresh.iter().any(|actual| actual == l),
                "missing reflected {l}: {fresh:?}"
            );
        }
    }
}

#[test]
fn original_surface_variants_match_shipped_programs_and_reflected_resources() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/scene");
    let sdk = sdk_fxc();
    let scratch = tempdir().unwrap();
    let dest = scratch.path().join("verified surface programs");
    let result = build_layout("build-surface-motion", &sdk, &source, &dest);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for (i, s) in gge_shader_pack::Layout::SurfaceMotion
        .specs()
        .iter()
        .enumerate()
    {
        let dump = |file: PathBuf| {
            let o = Command::new(&sdk)
                .args(["/nologo", "/dumpbin"])
                .arg(file)
                .output()
                .unwrap();
            assert!(o.status.success());
            String::from_utf8(o.stdout)
                .unwrap()
                .lines()
                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect::<Vec<String>>()
        };
        let fresh = dump(dest.join(s.file));
        let shipped = dump(source.join("surface-sm5").join(s.file));
        let asm = |lines: &[String]| {
            lines
                .iter()
                .skip_while(|l| l.as_str() != s.profile)
                .filter(|l| !l.is_empty() && !l.starts_with("//"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let got = asm(&fresh);
        assert!(got.len() > 1);
        assert_eq!(got, asm(&shipped), "source vs shipped {}", s.id);
        let has = |line: &str| fresh.iter().any(|actual| actual == line);
        let has_prefix = |op: &str| got.iter().any(|line| line.starts_with(op));
        if i == 0 {
            for l in [
                "// POSITION 0 xyz 0 NONE float xyz",
                "// NORMAL 0 xyz 1 NONE float xyz",
                "// row_major float4x4 CurrentVP; // Offset: 0 Size: 64",
                "// row_major float4x4 PreviousVP; // Offset: 64 Size: 64",
                "// float4 Controls; // Offset: 128 Size: 16",
                "dcl_output_siv o0.xyzw, position",
            ] {
                assert!(has(l), "{l} missing in VS");
            }
            assert!(!fresh.iter().any(|l| l.starts_with("// COLOR ")));
        } else {
            for l in [
                "// SV_Target 0 xyzw 0 TARGET float xyzw",
                "// SV_Target 1 xyzw 1 TARGET float xyzw",
            ] {
                assert!(has(l), "{l} missing for {}", s.id);
            }
            assert!(!has_prefix("dcl_sampler"), "unexpected sampler");
            let history = i == 2;
            assert_eq!(has("// PreviousDepth texture float 2d t0 1"), history);
            assert_eq!(has("// SceneFrame cbuffer NA NA cb0 1"), history);
            assert_eq!(has_prefix("dcl_resource_texture2d "), history);
            assert_eq!(has_prefix("resinfo_indexable("), history);
            assert_eq!(has_prefix("ld_indexable("), history);
        }
    }
}
