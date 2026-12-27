//! Explicit owned standalone no-HUD G01 peer; not the existing baseline peer
//! and never a game/effect capability advertisement.
use crate::Options;
use gge_gfx_d3d11::device_session::{DeviceSession, Driver};
use gge_ipc::{
    runtime::RuntimeOwner,
    transport::{ConsoleStop, OwnedServer},
};
use gge_test_harness::owned_exposure::{Kind, Lab, LiveGpuMetrics, Setup};
use std::time::Duration;
use windows::{
    Win32::Graphics::Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    core::Interface,
};

fn with_lab<T>(
    options: &Options,
    work: impl for<'a> FnOnce(&mut Lab<'a>) -> Result<T, String>,
) -> Result<T, String> {
    let mut device =
        DeviceSession::<()>::new().map_err(|e| format!("owned exposure device: {e:?}"))?;
    let driver = if options.warp {
        Driver::Warp
    } else {
        Driver::Hardware
    };
    let ticket = device
        .start_with(driver, |_, _| Ok::<(), String>(()))
        .map_err(|e| format!("owned exposure start: {e:?}"))?;
    let result = device
        .with_current(ticket, |_, d, c| {
            // Actual native adapter qualification; no hardware fallback or synthetic label.
            let dxgi = d
                .cast::<IDXGIDevice>()
                .map_err(|e| format!("owned exposure device adapter: {e}"))?;
            let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter() }
                .map_err(|e| e.to_string())?
                .cast()
                .map_err(|e| e.to_string())?;
            let desc = unsafe { adapter.GetDesc1() }.map_err(|e| e.to_string())?;
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0) != options.warp {
                return Err("owned exposure selected adapter class mismatch".into());
            }
            let mut setup = unsafe { Setup::new(d, ticket.generation()) }
                .map_err(|e| format!("owned exposure setup: {e:?}"))?;
            let mut lab =
                unsafe { setup.attach(c) }.map_err(|e| format!("owned exposure graph: {e:?}"))?;
            work(&mut lab)
        })
        .map_err(|e| format!("owned exposure owner lease: {e:?}"))?;
    device.shutdown();
    result
}

pub(super) fn run(options: Options) -> Result<(), String> {
    let console = ConsoleStop::install().map_err(|e| format!("owned exposure console: {e}"))?;
    with_lab(&options, |lab| {
        if let Some(active) = options.profile_active {
            // SAFETY: this standalone DeviceSession owns its one immediate
            // context exclusively for the loop. No other disjoint ring or
            // external open interval exists for the entire capture/owner.
            unsafe {
                lab.enable_profile(
                    if options.warp {
                        gge_ipc::diagnostics::Backend::Warp
                    } else {
                        gge_ipc::diagnostics::Backend::Hardware
                    },
                    active,
                )
            }
            .map_err(|e| format!("owned exposure profile setup: {e:?}"))?;
        }
        let (mut owner, handle) =
            RuntimeOwner::new().map_err(|e| format!("owned exposure runtime: {e}"))?;
        // Actual original consumer submission precedes advertising the pipe.
        let first = lab
            .submit_frame(&mut owner)
            .map_err(|e| format!("owned exposure first frame: {e:?}"))?;
        if first.kind() != Kind::Original {
            return Err("owned exposure baseline was not original".into());
        }
        let server =
            OwnedServer::start(handle).map_err(|e| format!("owned exposure server: {e}"))?;
        println!(
            "GGE IPC owned exposure lab ready: driver={} scope=owned_harness hdr=synthetic hud=absent effects_applied=false; Ctrl+C to stop",
            if options.warp { "warp" } else { "hardware" }
        );
        // Only the already explicit finite capture opt-in enables the
        // live local view. It reads settled state outside the actual measured
        // callback and never consumes/drains the existing capture ring.
        let mut last_live = if options.profile_active.is_some() {
            let metrics = lab.gpu_metrics_snapshot();
            metrics
                .write_local(std::io::stdout().lock())
                .ok()
                .map(|()| metrics)
        } else {
            None
        };
        let result = loop {
            if console.requested() {
                break Ok(());
            }
            if !server.is_running() {
                break Err("owned exposure IPC worker stopped".into());
            }
            let submitted = lab.submit_frame(&mut owner);
            emit_live_metrics(lab, &mut last_live);
            match submitted {
                Ok(_) => {}
                Err(e) if e.is_request_refusal() => {} // actual Unavailable reply, no adoption; prior owner continues
                Err(e) => break Err(format!("owned exposure native frame: {e:?}")), // never retry uncertain native history
            }
            // Deliberate CPU pacing after actual work/refusal; not display/GPU FPS.
            std::thread::sleep(Duration::from_millis(16));
        };
        let stopped = server
            .stop()
            .map_err(|e| format!("owned exposure stop: {e}"));
        // Final finite diagnostic output is outside the actual render loop
        // and after transport teardown, even when native rendering failed.
        let report = lab
            .write_profile(std::io::stdout().lock())
            .map_err(|e| format!("owned exposure profile report: {e:?}"));
        result?;
        stopped?;
        report?;
        println!(
            "GGE IPC owned exposure lab stopped: submitted_frames={} dispatches={} draws={} effects_applied=false",
            owner.submitted_frames(),
            lab.counts().0,
            lab.counts().1
        );
        Ok(())
    })
}

// Suppress duplicate snapshots (especially idle frames after capture cap).
// If the optional console write fails, disable only this projection; actual
// owner processing and the pre-existing final finite report remain separate.
fn emit_live_metrics(lab: &Lab<'_>, previous: &mut Option<LiveGpuMetrics>) {
    if let Some(prior) = *previous {
        let next = lab.gpu_metrics_snapshot();
        if next != prior {
            *previous = next
                .write_local(std::io::stdout().lock())
                .ok()
                .map(|()| next);
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;
