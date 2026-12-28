//! Exclusive opt-in same-user peer for the trusted offline owned AO lab.
use crate::Options;
use gge_gfx_d3d11::device_session::{DeviceSession, Driver};
use gge_ipc::{
    runtime::RuntimeOwner,
    transport::{ConsoleStop, OwnedServer},
};
use gge_presets::owned_intent::AoRoute;
use gge_test_harness::owned_ao::{Error, Lab, Setup, combined};
use std::time::Duration;
use windows::{
    Win32::Graphics::{
        Direct3D11::{ID3D11Device, ID3D11DeviceContext},
        Dxgi::{DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice},
    },
    core::Interface,
};

fn with_device<T>(
    options: &Options,
    work: impl FnOnce(&ID3D11Device, &ID3D11DeviceContext, u64, &std::path::Path) -> Result<T, String>,
) -> Result<T, String> {
    let bundle = options
        .ao_bundle
        .as_deref()
        .ok_or("owned AO needs an explicit trusted development bundle")?;
    let mut device = DeviceSession::<()>::new().map_err(|e| format!("owned AO device: {e:?}"))?;
    let driver = if options.warp {
        Driver::Warp
    } else {
        Driver::Hardware
    };
    let ticket = device
        .start_with(driver, |_, _| Ok::<(), String>(()))
        .map_err(|e| format!("owned AO start: {e:?}"))?;
    let result = device
        .with_current(ticket, |_, d, c| {
            let dxgi = d.cast::<IDXGIDevice>().map_err(|e| e.to_string())?;
            let adapter: IDXGIAdapter1 = unsafe { dxgi.GetAdapter() }
                .map_err(|e| e.to_string())?
                .cast()
                .map_err(|e| e.to_string())?;
            let desc = unsafe { adapter.GetDesc1() }.map_err(|e| e.to_string())?;
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0) != options.warp {
                return Err("owned AO selected adapter class mismatch".into());
            }
            work(d, c, ticket.generation(), bundle)
        })
        .map_err(|e| format!("owned AO owner lease: {e:?}"))?;
    device.shutdown();
    result
}
fn with_lab<T>(
    options: &Options,
    work: impl for<'a> FnOnce(&mut Lab<'a>) -> Result<T, String>,
) -> Result<T, String> {
    with_device(options, |d, c, generation, bundle| {
        // SAFETY: one actual current DeviceSession owner device/context,
        // explicit trusted development bundle, no other private resource user.
        let mut setup = unsafe { Setup::new(d, generation, bundle) }
            .map_err(|e| format!("owned AO setup: {e:?}"))?;
        let mut lab = unsafe { setup.attach(c) }.map_err(|e| format!("owned AO graph: {e:?}"))?;
        work(&mut lab)
    })
}
fn with_combined<T>(
    options: &Options,
    work: impl for<'a> FnOnce(&mut combined::Lab<'a>) -> Result<T, String>,
) -> Result<T, String> {
    with_device(options, |d, c, generation, bundle| {
        // SAFETY: same exclusive actual current owner and trusted bundle,
        // no other graph/consumer/context alias for the combined graph.
        let mut setup = unsafe { combined::Setup::new(d, generation, bundle) }
            .map_err(|e| format!("owned AO+Auto setup: {e:?}"))?;
        let result = {
            let mut lab =
                unsafe { setup.attach(c) }.map_err(|e| format!("owned AO+Auto graph: {e:?}"))?;
            work(&mut lab)
        };
        // Only a successful owner return (including its IPC stop) can claim
        // clean retirement. The graph lease is already gone, and the same
        // actual canonical context must have no binding of this arena.
        let value = result?;
        let retired = unsafe { setup.retire_storage_checked(c) }
            .map_err(|e| format!("owned AO+Auto storage retirement: {e:?}"))?;
        println!(
            "OWNED_AO_AUTO_STORAGE_RETIRED generation={} allocations={} native_refs={} logical_bytes={} stale_history_ticket=true scope=owned_harness",
            retired.generation, retired.allocations, retired.native_refs, retired.logical_bytes
        );
        Ok(value)
    })
}
// Both explicit AO modes use the same single exclusive IPC owner loop. The
// native callbacks return only whether the first actual export was original.
trait Peer {
    fn submit(&mut self, owner: &mut RuntimeOwner) -> Result<bool, Error>;
    fn counts(&self) -> (u64, u64);
    fn manifest(&self) -> &str;
}
impl Peer for Lab<'_> {
    fn submit(&mut self, owner: &mut RuntimeOwner) -> Result<bool, Error> {
        Ok(self.submit_frame(owner)?.route() == AoRoute::Original)
    }
    fn counts(&self) -> (u64, u64) {
        Lab::counts(self)
    }
    fn manifest(&self) -> &str {
        self.bundle_manifest_sha256()
    }
}
impl Peer for combined::Lab<'_> {
    fn submit(&mut self, owner: &mut RuntimeOwner) -> Result<bool, Error> {
        Ok(self.submit_frame(owner)?.route() == combined::Route::Original)
    }
    fn counts(&self) -> (u64, u64) {
        combined::Lab::counts(self)
    }
    fn manifest(&self) -> &str {
        self.bundle_manifest_sha256()
    }
}
fn serve(
    lab: &mut impl Peer,
    options: &Options,
    console: &ConsoleStop,
    label: &str,
    history: &str,
) -> Result<(), String> {
    let (mut owner, handle) =
        RuntimeOwner::new().map_err(|e| format!("owned {label} runtime: {e}"))?;
    if !lab
        .submit(&mut owner)
        .map_err(|e| format!("owned {label} first frame: {e:?}"))?
    {
        return Err(format!("owned {label} baseline was not original"));
    }
    let server = OwnedServer::start(handle).map_err(|e| format!("owned {label} server: {e}"))?;
    println!(
        "GGE IPC owned {label} lab ready: driver={} scope=owned_harness geometry=analytic history={history} bundle_manifest_sha256={} effects_applied=false; Ctrl+C to stop",
        if options.warp { "warp" } else { "hardware" },
        lab.manifest()
    );
    let result = loop {
        if console.requested() {
            break Ok(());
        }
        if !server.is_running() {
            break Err(format!("owned {label} IPC worker stopped"));
        }
        match lab.submit(&mut owner) {
            Ok(_) => {}
            Err(e) if e.is_request_refusal() => {}
            Err(e) => break Err(format!("owned {label} native frame: {e:?}")),
        }
        // CPU pacing, not GPU/display FPS.
        std::thread::sleep(Duration::from_millis(16));
    };
    let stopped = server
        .stop()
        .map_err(|e| format!("owned {label} stop: {e}"));
    result?;
    stopped?;
    println!(
        "GGE IPC owned {label} lab stopped: submitted_frames={} dispatches={} draws={} effects_applied=false",
        owner.submitted_frames(),
        lab.counts().0,
        lab.counts().1
    );
    Ok(())
}
pub(super) fn run(options: Options) -> Result<(), String> {
    let console = ConsoleStop::install().map_err(|e| format!("owned AO console: {e}"))?;
    if options.with_auto_exposure {
        with_combined(&options, |lab| {
            serve(
                lab,
                &options,
                &console,
                "AO+Auto",
                "ao-cold_meter-same-stream-warm",
            )
        })
    } else {
        with_lab(&options, |lab| serve(lab, &options, &console, "AO", "cold"))
    }
}
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;
