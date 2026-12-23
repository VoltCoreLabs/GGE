//! Developer-only offline compiler entry point; verify never invokes a process.
#![forbid(unsafe_code)]
use gge_shader_pack::{SHADERS, reference_manifest, verify_bundle};
use std::error::Error;
use std::ffi::OsString;
use std::fs::{File, create_dir};
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode};
use tempfile::Builder;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "usage: gge-shader-pack build --fxc <absolute SDK fxc.exe> --shaders <source dir> --out <NEW directory> | verify --bundle <directory>";

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    File::create_new(path)?.write_all(bytes)?;
    Ok(())
}

fn build(fxc: &Path, shaders: &Path, out: &Path) -> Result<()> {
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
    for s in SHADERS {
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
    let manifest = reference_manifest(stage.path())?;
    write_new(&stage.path().join("manifest.json"), &manifest)?;
    let pack = verify_bundle(stage.path())?;
    // Only claim a fresh path after both compiler runs and verification. Never overwrite a release.
    // A publish I/O failure may leave an incomplete directory. The manifest is always written last.
    create_dir(out)?;
    write_new(&out.join(SHADERS[0].file), &pack.fullscreen_vs)?;
    write_new(&out.join(SHADERS[1].file), &pack.copy_ps)?;
    write_new(&out.join("manifest.json"), &manifest)?;
    println!(
        "Built {} verified shaders in {}",
        SHADERS.len(),
        out.display()
    );
    Ok(())
}

fn run(args: &[OsString]) -> Result<()> {
    match args {
        [cmd, a, dir] if cmd == "verify" && a == "--bundle" => {
            let b = verify_bundle(Path::new(dir))?;
            println!(
                "Verified gge.d3d11.copy.v1: VS {} bytes; PS {} bytes",
                b.fullscreen_vs.len(),
                b.copy_ps.len()
            );
            Ok(())
        }
        [cmd, a, compiler, b, src, c, out]
            if cmd == "build" && a == "--fxc" && b == "--shaders" && c == "--out" =>
        {
            build(Path::new(compiler), Path::new(src), Path::new(out))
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
