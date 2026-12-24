#[cfg(all(windows, target_arch = "x86_64"))]
mod export_scene;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod fixture;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod frame_model;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod lit_model;
#[cfg(all(windows, target_arch = "x86_64"))]
mod native;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod owned_preview_plan;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod scene_model;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod surface_model;

use std::process::ExitCode;

const USAGE: &str = "gge-test-harness [--warp] [--debug-layer] [--offscreen-only] [--export-scene <NEW_ABSOLUTE_DIRECTORY>]\ngge-test-harness --ipc-owned [--warp]\n--ipc-owned: explicit standalone owned offscreen D3D11 submission peer, no GTA access; Ctrl+C stops.\nOpt-in: write three RGBA8/sRGB PNGs under a trusted local parent with no concurrent changes. Requires a new directory; existing files are not overwritten.\nDefault: Windows x64 hardware D3D11. --warp explicitly selects software. No silent fallback. Default also exercises a hidden owned HWND; --offscreen-only runs no window test.";

#[derive(Default)]
struct Options {
    warp: bool,
    ipc_owned: bool,
    debug: bool,
    offscreen_only: bool,
    export_scene: Option<std::path::PathBuf>,
}

fn entry() -> Result<(), String> {
    let mut options = Options::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--warp") if !options.warp => options.warp = true,
            Some("--ipc-owned") if !options.ipc_owned => options.ipc_owned = true,
            Some("--debug-layer") if !options.debug => options.debug = true,
            Some("--offscreen-only") if !options.offscreen_only => options.offscreen_only = true,
            Some("--export-scene") if options.export_scene.is_none() => {
                let p = args
                    .next()
                    .ok_or("--export-scene requires a new absolute directory")?;
                options.export_scene = Some(p.into());
            }
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("unknown or duplicate argument: {arg:?}\n{USAGE}")),
        }
    }
    if options.ipc_owned
        && (options.debug || options.offscreen_only || options.export_scene.is_some())
    {
        return Err("--ipc-owned may be combined only with --warp".into());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    return native::run(options);
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    Err("D3D11 fixture requires Windows x64; no GPU test ran".into())
}

fn main() -> ExitCode {
    match entry() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("FAIL: {message}");
            ExitCode::FAILURE
        }
    }
}
