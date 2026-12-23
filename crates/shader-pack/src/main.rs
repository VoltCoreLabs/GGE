//! Developer-only offline compiler entry point; verify never invokes a process.
#![forbid(unsafe_code)]
use gge_shader_pack::{Layout, offline_manifest, verify_bundle, verify_scene_depth_bundle};
use std::error::Error;
use std::ffi::OsString;
use std::fs::{File, create_dir};
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode};
use tempfile::Builder;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "usage: gge-shader-pack <build|build-scene-depth> --fxc <absolute SDK fxc.exe> --shaders <source dir> --out <NEW directory> | <verify|verify-scene-depth> --bundle <directory>";

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    File::create_new(path)?.write_all(bytes)?;
    Ok(())
}

fn build(fxc: &Path, shaders: &Path, out: &Path, layout: Layout) -> Result<()> {
    if !cfg!(windows) {
        return Err("the offline FXC build requires Windows; use verify on other platforms".into());
    }
    if !fxc.is_absolute() || !fxc.is_file() {
        return Err("pass the absolute path to the trusted Windows SDK x64 fxc.exe".into());
    }
    if out.try_exists()? {
        return Err("output already exists; choose a NEW directory".into());
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stage = Builder::new().prefix("gge-shaders-").tempdir_in(parent)?;
    let specs = layout.specs();
    for s in specs {
        let result = Command::new(fxc)
            .args([
                "/nologo", "/Ges", "/WX", "/O3", "/T", s.profile, "/E", s.entry, "/Fo",
            ])
            .arg(stage.path().join(s.file))
            .arg(shaders.join(s.source))
            .output()?;
        if !result.status.success() {
            return Err(format!(
                "FXC failed for {} ({}): {}{}",
                s.id,
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            )
            .into());
        }
    }
    let manifest = offline_manifest(stage.path(), layout)?;
    write_new(&stage.path().join("manifest.json"), &manifest)?;
    let [vs, ps] = verified(layout, stage.path())?;
    // Only claim a fresh path after both compiler runs and verification. Never overwrite a release.
    // A publish I/O failure may leave an incomplete directory. The manifest is always written last.
    create_dir(out)?;
    write_new(&out.join(specs[0].file), &vs)?;
    write_new(&out.join(specs[1].file), &ps)?;
    write_new(&out.join("manifest.json"), &manifest)?;
    println!(
        "Built {} verified shaders in {}",
        specs.len(),
        out.display()
    );
    Ok(())
}

fn verified(layout: Layout, dir: &Path) -> Result<[Box<[u8]>; 2]> {
    Ok(match layout {
        Layout::Copy => {
            let b = verify_bundle(dir)?;
            [b.fullscreen_vs, b.copy_ps]
        }
        Layout::SceneDepth => {
            let b = verify_scene_depth_bundle(dir)?;
            [b.scene_vs, b.scene_color_ps]
        }
    })
}

fn run(args: &[OsString]) -> Result<()> {
    match args {
        [cmd, a, dir] if (cmd == "verify" || cmd == "verify-scene-depth") && a == "--bundle" => {
            let layout = if cmd == "verify" {
                Layout::Copy
            } else {
                Layout::SceneDepth
            };
            let [vs, ps] = verified(layout, Path::new(dir))?;
            println!(
                "Verified {}: VS {} bytes; PS {} bytes",
                layout.abi(),
                vs.len(),
                ps.len()
            );
            Ok(())
        }
        [cmd, a, compiler, b, src, c, out]
            if (cmd == "build" || cmd == "build-scene-depth")
                && a == "--fxc"
                && b == "--shaders"
                && c == "--out" =>
        {
            let layout = if cmd == "build" {
                Layout::Copy
            } else {
                Layout::SceneDepth
            };
            build(Path::new(compiler), Path::new(src), Path::new(out), layout)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
