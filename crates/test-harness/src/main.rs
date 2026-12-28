#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod cloud_scene;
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

const USAGE: &str = "gge-test-harness [--warp] [--debug-layer] [--offscreen-only] [--export-scene <NEW_ABSOLUTE_DIRECTORY>]\ngge-test-harness --owned-ldr-smoke --ldr-bundle <TRUSTED_DEVELOPMENT_BUNDLE> [--gain 0.5..2 (nonidentity)] [--warp] [--visible]\nLDR smoke: own synthetic color chart, OFF/gain/OFF, default gain 1.5, optional bounded visible window; no game or screenshots.\ngge-test-harness --owned-ldr-present-peer <1..1800> --ldr-bundle <TRUSTED_DEVELOPMENT_BUNDLE> [--gain 0.5..2 (nonidentity)] [--warp] [--visible]\nLDR Present peer: bounded own post-UI synthetic chart, Master selects local gain, actual Present S_OK before owned config ACK; no game, capture or display FPS.\ngge-test-harness --ipc-owned [--warp]\ngge-test-harness --ipc-owned-exposure [--warp] [--profile-active 1..32]\ngge-test-harness --ipc-owned-ao --ao-bundle <TRUSTED_DEVELOPMENT_BUNDLE> [--warp] [--with-auto-exposure]\n--ipc-owned-ao: standalone owned analytic D32/MRT AO, current cold frames only; no game/display; Ctrl+C stops.\n--ipc-owned-exposure: standalone owned synthetic HDR Auto exposure, no HUD/game/display; Ctrl+C stops.\n--ipc-owned: explicit standalone owned offscreen D3D11 submission peer, no GTA access; Ctrl+C stops.\nOpt-in: write three RGBA8/sRGB PNGs under a trusted local parent with no concurrent changes. Requires a new directory; existing files are not overwritten.\ngge-test-harness --cloud-lab --cloud-bundle <TRUSTED_DEVELOPMENT_BUNDLE> [--warp] [--debug-layer] [--cloud-quality low|balanced|high] [--cloud-coverage <0..1> | --export-cloud <NEW_ABSOLUTE_DIRECTORY> | --export-cloud-light-cycle <NEW_ABSOLUTE_DIRECTORY> | --cloud-adaptive <adaptive|manual|off> <target-ns> <owned-limit-MiB> <frames> | --preview-cloud-light-cycle | --preview-cloud-manager | --check-cloud-manager]\nCloud lab: explicit synthetic sky/opaque rays. --cloud-adaptive is a bounded standalone aggregate budget experiment (1..512 frames, no game or FPS). --cloud-coverage scales the known weather mask in a separate short non-export run; export writes 1800 captured 256x144 raw linear frames + PNG at scripted 30 Hz (about 1.1 GB raw); light-cycle is the separately tagged authored solar/weather tour with true clear-weather bypass; no GTA. --preview-cloud-light-cycle opens only the owned visible tour (left click ON, right click OFF, close to stop; no files or FPS measurement). --preview-cloud-manager opens the separate owned tour controlled by the local Manager cloud request (close or Ctrl+C to stop; fixed CLI quality). --check-cloud-manager is the explicit balanced WARP native engineering fixture, not the visible tour.\nDefault: Windows x64 hardware D3D11. --warp explicitly selects software. No silent fallback. Default also exercises a hidden owned HWND; --offscreen-only runs no window test.";

#[derive(Default)]
struct Options {
    warp: bool,
    owned_ldr_smoke: bool,
    owned_ldr_present_peer: Option<u32>,
    ldr_bundle: Option<std::path::PathBuf>,
    ldr_gain: Option<f32>,
    ldr_visible: bool,
    ipc_owned: bool,
    ipc_owned_exposure: bool,
    ipc_owned_ao: bool,
    with_auto_exposure: bool,
    ao_bundle: Option<std::path::PathBuf>,
    profile_active: Option<u8>,
    cloud_lab: bool,
    cloud_bundle: Option<std::path::PathBuf>,
    export_cloud: Option<std::path::PathBuf>,
    export_cloud_light_cycle: Option<std::path::PathBuf>,
    preview_cloud_light_cycle: bool,
    preview_cloud_manager: bool,
    check_cloud_manager: bool,
    cloud_quality: Option<String>,
    cloud_coverage: Option<f64>,
    cloud_adaptive: Option<CloudBudgetOptions>,
    debug: bool,
    offscreen_only: bool,
    export_scene: Option<std::path::PathBuf>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CloudBudgetMode {
    Adaptive,
    Manual,
    Off,
}

#[derive(Clone, Copy, Debug)]
struct CloudBudgetOptions {
    mode: CloudBudgetMode,
    target_ns: std::num::NonZeroU64,
    owned_limit: std::num::NonZeroU64,
    frames: u64,
}

impl CloudBudgetOptions {
    fn parse(args: &mut impl Iterator<Item = std::ffi::OsString>) -> Result<Self, String> {
        let mode = match args.next().as_deref().and_then(std::ffi::OsStr::to_str) {
            Some("adaptive") => CloudBudgetMode::Adaptive,
            Some("manual") => CloudBudgetMode::Manual,
            Some("off") => CloudBudgetMode::Off,
            _ => return Err("--cloud-adaptive requires adaptive, manual or off".into()),
        };
        // Closed integral engineering units, no floating-point budget rounding.
        fn positive(
            args: &mut impl Iterator<Item = std::ffi::OsString>,
            max: u64,
            label: &str,
        ) -> Result<std::num::NonZeroU64, String> {
            let raw = args.next().ok_or_else(|| format!("missing {label}"))?;
            let token = raw.to_str().ok_or_else(|| format!("invalid {label}"))?;
            let n = token
                .parse::<std::num::NonZeroU64>()
                .map_err(|_| format!("invalid {label}"))?;
            if n.get() > max || n.to_string() != token {
                return Err(format!("invalid {label}"));
            }
            Ok(n)
        }
        let target_ns = positive(
            args,
            gge_core::adaptive_budget::MAX_TARGET_NS,
            "cloud aggregate budget ns",
        )?;
        let mib = positive(args, u32::MAX as u64, "cloud logical MiB limit")?;
        let owned_limit = std::num::NonZeroU64::new(mib.get() << 20).expect("bounded positive MiB");
        let frames = positive(args, 512, "cloud frame count")?.get();
        Ok(Self {
            mode,
            target_ns,
            owned_limit,
            frames,
        })
    }
}

fn entry() -> Result<(), String> {
    let mut options = Options::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--warp") if !options.warp => options.warp = true,
            Some("--owned-ldr-smoke") if !options.owned_ldr_smoke => options.owned_ldr_smoke = true,
            Some("--owned-ldr-present-peer") if options.owned_ldr_present_peer.is_none() => {
                let raw = args
                    .next()
                    .ok_or("--owned-ldr-present-peer requires 1..1800")?;
                let token = raw
                    .to_str()
                    .ok_or("--owned-ldr-present-peer requires 1..1800")?;
                let frames = token
                    .parse::<u32>()
                    .map_err(|_| "--owned-ldr-present-peer requires 1..1800")?;
                if !(1..=1800).contains(&frames) || frames.to_string() != token {
                    return Err("--owned-ldr-present-peer requires 1..1800".into());
                }
                options.owned_ldr_present_peer = Some(frames);
            }
            Some("--ldr-bundle") if options.ldr_bundle.is_none() => {
                options.ldr_bundle = Some(
                    args.next()
                        .ok_or("--ldr-bundle requires a trusted development directory")?
                        .into(),
                );
            }
            Some("--gain") if options.ldr_gain.is_none() => {
                let raw = args
                    .next()
                    .ok_or("--gain requires a finite nonidentity value in [0.5,2]")?;
                let gain = raw
                    .to_str()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| v.is_finite() && (0.5..=2.0).contains(v) && *v != 1.0)
                    .ok_or("invalid gain; expected finite nonidentity value in [0.5,2]")?;
                options.ldr_gain = Some(gain);
            }
            Some("--visible") if !options.ldr_visible => options.ldr_visible = true,
            Some("--ipc-owned") if !options.ipc_owned => options.ipc_owned = true,
            Some("--ipc-owned-exposure") if !options.ipc_owned_exposure => {
                options.ipc_owned_exposure = true
            }
            Some("--ipc-owned-ao") if !options.ipc_owned_ao => options.ipc_owned_ao = true,
            Some("--with-auto-exposure") if !options.with_auto_exposure => {
                options.with_auto_exposure = true
            }
            Some("--ao-bundle") if options.ao_bundle.is_none() => {
                options.ao_bundle = Some(
                    args.next()
                        .ok_or("--ao-bundle requires a trusted development directory")?
                        .into(),
                );
            }
            Some("--profile-active") if options.profile_active.is_none() => {
                let raw = args.next().ok_or("--profile-active requires 1..32")?;
                let token = raw.to_str().ok_or("--profile-active requires 1..32")?;
                let n = token
                    .parse::<u8>()
                    .map_err(|_| "--profile-active requires 1..32")?;
                if !(1..=32).contains(&n) || n.to_string() != token {
                    return Err("--profile-active requires 1..32".into());
                }
                options.profile_active = Some(n);
            }
            Some("--cloud-lab") if !options.cloud_lab => options.cloud_lab = true,
            Some("--cloud-bundle") if options.cloud_bundle.is_none() => {
                options.cloud_bundle = Some(
                    args.next()
                        .ok_or("--cloud-bundle requires a trusted development directory")?
                        .into(),
                );
            }
            Some("--export-cloud") if options.export_cloud.is_none() => {
                options.export_cloud = Some(
                    args.next()
                        .ok_or("--export-cloud requires a new absolute directory")?
                        .into(),
                );
            }
            Some("--export-cloud-light-cycle") if options.export_cloud_light_cycle.is_none() => {
                options.export_cloud_light_cycle = Some(
                    args.next()
                        .ok_or("--export-cloud-light-cycle requires a new absolute directory")?
                        .into(),
                );
            }
            Some("--preview-cloud-light-cycle") if !options.preview_cloud_light_cycle => {
                options.preview_cloud_light_cycle = true
            }
            Some("--preview-cloud-manager") if !options.preview_cloud_manager => {
                options.preview_cloud_manager = true
            }
            Some("--check-cloud-manager") if !options.check_cloud_manager => {
                options.check_cloud_manager = true
            }
            Some("--cloud-quality") if options.cloud_quality.is_none() => {
                let quality = args
                    .next()
                    .ok_or("--cloud-quality requires low, balanced or high")?;
                let quality = quality
                    .to_str()
                    .filter(|s| matches!(*s, "low" | "balanced" | "high"))
                    .ok_or("invalid cloud quality")?;
                options.cloud_quality = Some(quality.into());
            }
            Some("--cloud-coverage") if options.cloud_coverage.is_none() => {
                let value = args
                    .next()
                    .ok_or("--cloud-coverage requires a finite value in [0,1]")?;
                let coverage = value
                    .to_str()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| (0. ..=1.).contains(v))
                    .ok_or("invalid cloud coverage; expected finite value in [0,1]")?;
                options.cloud_coverage = Some(coverage);
            }
            Some("--cloud-adaptive") if options.cloud_adaptive.is_none() => {
                options.cloud_adaptive = Some(CloudBudgetOptions::parse(&mut args)?);
            }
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
    if options.owned_ldr_present_peer.is_some() {
        if options.owned_ldr_smoke
            || options.ldr_bundle.is_none()
            || options.ipc_owned
            || options.ipc_owned_exposure
            || options.ipc_owned_ao
            || options.with_auto_exposure
            || options.ao_bundle.is_some()
            || options.profile_active.is_some()
            || options.cloud_lab
            || options.cloud_bundle.is_some()
            || options.export_cloud.is_some()
            || options.export_cloud_light_cycle.is_some()
            || options.preview_cloud_light_cycle
            || options.preview_cloud_manager
            || options.check_cloud_manager
            || options.cloud_quality.is_some()
            || options.cloud_coverage.is_some()
            || options.cloud_adaptive.is_some()
            || options.debug
            || options.offscreen_only
            || options.export_scene.is_some()
        {
            return Err("--owned-ldr-present-peer requires --ldr-bundle and may be combined only with --gain, --warp and --visible".into());
        }
    } else if options.owned_ldr_smoke {
        if options.ldr_bundle.is_none()
            || options.ipc_owned
            || options.ipc_owned_exposure
            || options.ipc_owned_ao
            || options.with_auto_exposure
            || options.ao_bundle.is_some()
            || options.profile_active.is_some()
            || options.cloud_lab
            || options.cloud_bundle.is_some()
            || options.export_cloud.is_some()
            || options.preview_cloud_light_cycle
            || options.preview_cloud_manager
            || options.check_cloud_manager
            || options.cloud_quality.is_some()
            || options.cloud_coverage.is_some()
            || options.debug
            || options.offscreen_only
            || options.export_scene.is_some()
        {
            return Err("--owned-ldr-smoke requires --ldr-bundle and may be combined only with --gain, --warp and --visible".into());
        }
    } else if options.ldr_bundle.is_some() || options.ldr_gain.is_some() || options.ldr_visible {
        return Err("LDR smoke options require --owned-ldr-smoke".into());
    }
    if options.cloud_lab {
        if options.check_cloud_manager
            && (!options.warp
                || options.cloud_quality.as_deref() != Some("balanced")
                || options.preview_cloud_light_cycle
                || options.preview_cloud_manager
                || options.export_cloud.is_some()
                || options.export_cloud_light_cycle.is_some()
                || options.cloud_coverage.is_some()
                || options.cloud_adaptive.is_some())
        {
            return Err("--check-cloud-manager requires explicit --warp --cloud-quality balanced and is separate from all other cloud modes".into());
        }
        if options.preview_cloud_manager
            && (options.preview_cloud_light_cycle
                || options.export_cloud.is_some()
                || options.export_cloud_light_cycle.is_some()
                || options.cloud_coverage.is_some()
                || options.cloud_adaptive.is_some())
        {
            return Err("--preview-cloud-manager is separate from all other cloud modes".into());
        }
        if options.preview_cloud_light_cycle
            && (options.export_cloud.is_some()
                || options.export_cloud_light_cycle.is_some()
                || options.cloud_coverage.is_some()
                || options.cloud_adaptive.is_some())
        {
            return Err("--preview-cloud-light-cycle is separate from all export, coverage and adaptive cloud modes".into());
        }
        if options.export_cloud_light_cycle.is_some()
            && (options.export_cloud.is_some()
                || options.cloud_coverage.is_some()
                || options.cloud_adaptive.is_some())
        {
            return Err(
                "--export-cloud-light-cycle is separate from original capture, coverage and adaptive cloud mode".into(),
            );
        }
        if options.cloud_adaptive.is_some()
            && (options.cloud_coverage.is_some() || options.export_cloud.is_some())
        {
            return Err("--cloud-adaptive is separate from coverage and capture".into());
        }
        if options.cloud_coverage.is_some() && options.export_cloud.is_some() {
            return Err("--cloud-coverage cannot be combined with --export-cloud".into());
        }
        if options.cloud_bundle.is_none()
            || options.ipc_owned
            || options.ipc_owned_exposure
            || options.ipc_owned_ao
            || options.offscreen_only
            || options.export_scene.is_some()
        {
            return Err(
                "--cloud-lab requires --cloud-bundle and is a separate owned fixture".into(),
            );
        }
    } else if options.cloud_bundle.is_some()
        || options.export_cloud.is_some()
        || options.export_cloud_light_cycle.is_some()
        || options.preview_cloud_light_cycle
        || options.preview_cloud_manager
        || options.check_cloud_manager
        || options.cloud_quality.is_some()
        || options.cloud_coverage.is_some()
        || options.cloud_adaptive.is_some()
    {
        return Err("cloud options require --cloud-lab".into());
    }
    if options.ipc_owned_ao {
        if options.ao_bundle.is_none()
            || options.ipc_owned
            || options.ipc_owned_exposure
            || options.profile_active.is_some()
            || options.debug
            || options.offscreen_only
            || options.export_scene.is_some()
        {
            return Err(
                "--ipc-owned-ao requires --ao-bundle and may be combined only with --warp and --with-auto-exposure".into(),
            );
        }
    } else if options.ao_bundle.is_some() {
        return Err("--ao-bundle requires --ipc-owned-ao".into());
    } else if options.with_auto_exposure {
        return Err("--with-auto-exposure requires --ipc-owned-ao".into());
    }
    if options.profile_active.is_some() && !options.ipc_owned_exposure {
        return Err("--profile-active requires --ipc-owned-exposure".into());
    }
    if options.ipc_owned_exposure
        && (options.ipc_owned
            || options.debug
            || options.offscreen_only
            || options.export_scene.is_some())
    {
        return Err(
            "--ipc-owned-exposure may be combined only with --warp and --profile-active".into(),
        );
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
