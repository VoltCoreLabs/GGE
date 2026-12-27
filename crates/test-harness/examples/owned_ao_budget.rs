//! Explicit standalone native AO budget experiment, not a game or IPC peer.
fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("owned AO budget: {error}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("owned AO budget requires actual Windows x64; no native observations");
        std::process::ExitCode::FAILURE
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run() -> Result<(), String> {
    use gge_core::adaptive_budget::{Mode, Tier};
    use gge_gfx_d3d11::device_session::Driver;
    use gge_test_harness::owned_ao::adaptive::{self, Options, Workload};
    use std::{
        ffi::{OsStr, OsString},
        io::Write,
        num::NonZeroU64,
        path::PathBuf,
    };
    fn positive(
        args: &mut impl Iterator<Item = OsString>,
        name: &str,
    ) -> Result<NonZeroU64, String> {
        let value = args.next().ok_or_else(|| format!("missing {name}"))?;
        let digits = value
            .to_str()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| format!("invalid {name}"))?;
        digits
            .parse::<u64>()
            .ok()
            .and_then(NonZeroU64::new)
            .ok_or_else(|| format!("invalid {name}"))
    }
    let mut args = std::env::args_os().skip(1);
    let driver = match args.next().as_deref().and_then(OsStr::to_str) {
        Some("--warp") => Driver::Warp,
        Some("--hardware") => Driver::Hardware,
        _ => return Err("select exactly --warp or --hardware first".into()),
    };
    let mode = args.next();
    let workload = match mode.as_deref().and_then(OsStr::to_str) {
        Some("--off") => Workload::Off,
        Some("--manual" | "--adaptive") => {
            let mode = if mode.as_deref() == Some(OsStr::new("--manual")) {
                Mode::Manual
            } else {
                Mode::Adaptive
            };
            let requested = match args.next().as_deref().and_then(OsStr::to_str) {
                Some("low") => Tier::Performance,
                Some("balanced") => Tier::Balanced,
                Some("high") => Tier::Quality,
                _ => return Err("AO tier must be low, balanced or high".into()),
            };
            Workload::Active {
                mode,
                requested,
                target_ns: positive(&mut args, "target-ns")?,
            }
        }
        _ => return Err("select --off, --manual or --adaptive".into()),
    };
    let working_set_limit = positive(&mut args, "working-set-limit-bytes")?;
    let frames = positive(&mut args, "frames")?.get();
    let bundle = match workload {
        Workload::Off => None,
        Workload::Active { .. } => Some(PathBuf::from(
            args.next().ok_or("missing trusted AO development bundle")?,
        )),
    };
    if args.next().is_some() {
        return Err("unexpected extra AO budget argument".into());
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let result = adaptive::run(
        Options {
            driver,
            workload,
            working_set_limit,
            frames,
        },
        bundle.as_deref(),
        &mut out,
    );
    out.flush().map_err(|e| e.to_string())?;
    result.map(|_| ())
}
