//! Opt-in owned diagnostics example. No game, runtime peer, filesystem or
//! network access. The only output is the bounded report on explicit stdout.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_diagnostics/adapter.rs"]
mod adapter;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_diagnostics/common.rs"]
mod common;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[path = "owned_diagnostics/common_projection.rs"]
mod common_projection;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_diagnostics/g01.rs"]
mod g01;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "owned_diagnostics/native.rs"]
mod native;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[path = "owned_diagnostics/recorder.rs"]
mod recorder;

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let warp = match args.next().as_deref().and_then(|v| v.to_str()) {
        Some("--warp") => true,
        Some("--hardware") => false,
        _ => return Err("usage: owned_diagnostics --warp | --hardware".into()),
    };
    let common_bracket = match args.next() {
        None => false,
        Some(v) if v == "--common-bracket" => true,
        _ => return Err("only optional --common-bracket accepted; no output path".into()),
    };
    if args.next().is_some() {
        return Err("no additional arguments or output paths accepted".into());
    }
    use std::io::Write;
    let bytes = if common_bracket {
        common::run(warp)?
    } else {
        native::run(warp)?
    };
    std::io::stdout().lock().write_all(&bytes)?;
    std::io::stdout().lock().write_all(b"\n")?;
    Ok(())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    Err("owned diagnostics requires Windows x64; no GPU measurement ran".into())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAIL: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
