//! Explicit own post-UI chart + native event generation + RuntimeOwner.
//! The real local owner, not the bridge or IPC worker, invokes Present.
use super::{Phase, REQUESTED, Window, chain_for_extent, chart, identity, window_ready};
use crate::{
    Options,
    native::{checked, create_device, descriptor, texture, view},
};
use gge_gfx_d3d11::{
    host_events::Subject,
    owned_color_bridge::{
        LdrGain, LdrGainSetup, OwnedColorBridge,
        presentation::{
            HostOfferV1, PresentationChoice, PresentationFrame, PresentationRoute,
            PresentationSetup,
            events::{EventFrame, EventGeneration, EventSetup, OwnerReportedStatus},
        },
    },
};
use gge_ipc::{
    runtime::RuntimeOwner,
    transport::{ConsoleStop, OwnedServer},
};
use gge_shader_pack::verify_ldr_gain_owned_bundle;
use std::{
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::S_OK,
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{IUnknown, Interface, w},
};

const TIME_LIMIT: Duration = Duration::from_secs(60);

/// Authored world chart plus a separate synthetic UI panel composed in
/// display-encoded code space before the native full-source upload. This
/// is intentionally post-UI, not a protected HUD or a retagged pre-HUD image.
fn post_ui_chart(size: (u32, u32)) -> Result<Vec<u8>, String> {
    let mut image = chart(size)?;
    let (width, height) = size;
    for y in height / 12..height / 4 {
        for x in width / 8..3 * width / 8 {
            let at = ((y * width + x) * 4) as usize;
            let (rgb, alpha) = if y < height / 8 {
                ([160_u32, 80, 40], 255_u32)
            } else {
                ([36_u32, 180, 96], 128_u32)
            };
            for (c, channel) in rgb.into_iter().enumerate() {
                image[at + c] = ((channel * alpha + u32::from(image[at + c]) * (255 - alpha) + 127)
                    / 255) as u8;
            }
            image[at + 3] = (alpha + (u32::from(image[at + 3]) * (255 - alpha) + 127) / 255) as u8;
        }
    }
    Ok(image)
}

struct Peer {
    // Drop the exact owned views/resources and chain before the HWND, then
    // release the immediate context/device. Event generation ends earlier.
    rtv: ID3D11RenderTargetView,
    source: ID3D11Texture2D,
    swap: IDXGISwapChain1,
    window: Window,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    size: (u32, u32),
    visible: bool,
    image: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct Receipt {
    frame: u64,
    revision: u64,
    route: PresentationRoute,
    copies: u64,
    draws: u64,
}

impl Peer {
    /// Only our own posted messages; no input translation, timer callback,
    /// dispatch of arbitrary commands, external HWND discovery or caption drag.
    fn ready(&self) -> Result<bool, String> {
        let mut msg = MSG::default();
        for _ in 0..64 {
            if !unsafe { PeekMessageW(&mut msg, Some(self.window.handle), 0, 0, PM_REMOVE) }
                .as_bool()
            {
                window_ready(&self.window, self.size, self.visible)?;
                return Ok(true);
            }
            if msg.message == WM_CLOSE
                || msg.message == WM_QUIT
                || (msg.message == WM_SYSCOMMAND && (msg.wParam.0 & 0xFFF0) == SC_CLOSE as usize)
                || (msg.message == WM_NCLBUTTONDOWN && msg.wParam.0 == HTCLOSE as usize)
            {
                return Ok(false);
            }
            if msg.message == WM_PAINT {
                unsafe {
                    DispatchMessageW(&msg);
                }
            }
        }
        // A message backlog could hide a pending close. Refuse rather
        // than issue a new native Present on an unqualified boundary.
        Err("owned Present peer message batch exhausted".into())
    }

    fn health(&self) -> Result<(), String> {
        checked("owned LDR Present peer device health", unsafe {
            self.device.GetDeviceRemovedReason()
        })
    }

    /// Short getter only. The caller does not retain this COM reference
    /// across preparation or Present. The event adapter also independently
    /// qualifies the chain and all relevant actual bindings before the loan.
    fn current_back(&self) -> Result<(ID3D11Texture2D, usize), String> {
        let back: ID3D11Texture2D = checked("owned Present peer GetBuffer(0)", unsafe {
            self.swap.GetBuffer(0)
        })?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            back.GetDesc(&mut d);
        }
        let actual: ID3D11Device = checked("owned Present peer backbuffer GetDevice", unsafe {
            back.GetDevice()
        })?;
        let actual: IUnknown = checked("owned Present peer actual device identity", actual.cast())?;
        let expected: IUnknown = checked(
            "owned Present peer expected device identity",
            self.device.cast(),
        )?;
        let rtv = D3D11_BIND_RENDER_TARGET.0 as u32;
        let srv = D3D11_BIND_SHADER_RESOURCE.0 as u32;
        let id = identity(&back)?.as_raw() as usize;
        if actual != expected
            || (d.Width, d.Height) != self.size
            || d.Format != DXGI_FORMAT_R8G8B8A8_UNORM
            || d.MipLevels != 1
            || d.ArraySize != 1
            || d.SampleDesc.Count != 1
            || d.SampleDesc.Quality != 0
            || d.Usage != D3D11_USAGE_DEFAULT
            || d.BindFlags & rtv == 0
            || d.BindFlags & !(rtv | srv) != 0
            || d.CPUAccessFlags != 0
            || d.MiscFlags != 0
            || id == identity(&self.source)?.as_raw() as usize
        {
            return Err("unqualified owned Present peer current backbuffer".into());
        }
        Ok((back, id))
    }

    /// The entire actual native call and its exact notification are inside
    /// RuntimeOwner's success callback. Diagnostic inspection exists only
    /// in the serial test; the live caller does no staging/readback.
    fn step(
        &self,
        event: &mut EventGeneration<'_, '_, '_>,
        owner: &mut RuntimeOwner,
        stop: impl Fn() -> bool,
        inspect: impl FnOnce(&ID3D11Texture2D, &ID3D11Texture2D, Phase) -> Result<(), String>,
    ) -> Result<Receipt, String> {
        let frame = owner
            .submitted_frames()
            .checked_add(1)
            .ok_or("owned frame exhausted")?;
        let submission = NonZeroU64::new(frame).ok_or("invalid owned serial")?;
        let previous_revision = owner.revision();
        let session = owner.session();
        let token = event.token();
        let mut accepted = None;
        owner.submit_frame(|preset| -> Result<(), String> {
            if preset.schema_version() != 2 {
                return Err("owned Present peer requires a typed v2 preset".into());
            }
            if stop() || !self.ready()? {
                return Err("owned Present peer stopped before preparation (no Present/ACK)".into());
            }
            self.health()?;
            let active = preset.master_requested();
            let route = if active { PresentationRoute::Gain } else { PresentationRoute::Original };
            let phase = if active { Phase::Gain } else { Phase::Before };
            let choice = if active { PresentationChoice::Gain } else { PresentationChoice::Off };
            let (copies, draws) = (event.issued_copies(), event.issued_draws());
            // Actual current source fully produced each frame by this owner.
            // There are no concurrent users/binding changes on this context.
            unsafe { self.context.UpdateSubresource(&self.source, 0, None, self.image.as_ptr().cast(), self.size.0 * 4, 0); }
            let (_, current_id) = self.current_back()?;
            let (stamp, ()) = unsafe {
                event.before_present(EventFrame {
                    chain: &self.swap,
                    frame: PresentationFrame {
                        subject: Subject::OwnedSyntheticHost,
                        generation: token,
                        offer: HostOfferV1::owned_post_ui_srgb([self.size.0, self.size.1], token, submission),
                        original: &self.source,
                        rtv: &self.rtv,
                    },
                }, choice, |loan| -> Result<(), String> {
                    if loan.generation() != token || loan.submission() != submission || loan.route() != route
                        || (identity(loan.texture())? == identity(&self.source)?) == active
                    {
                        return Err("wrong current owned Present peer color loan".into());
                    }
                    // No native resize/Present/rebinding can intervene between
                    // the adapter's unbound scan and this exact same-buffer copy.
                    let (back, back_id) = self.current_back()?;
                    if back_id != current_id || back_id == identity(loan.texture())?.as_raw() as usize {
                        return Err("wrong actual current owned Present peer destination".into());
                    }
                    self.context.CopyResource(&back, loan.texture());
                    inspect(loan.texture(), &back, phase)?;
                    // Both temporary COM refs and test maps drop before Present;
                    // callback returns only scalar unit, never native authority.
                    Ok(())
                })
            }.map_err(|e| format!("owned Present preparation failed: {e:?}"))?;
            let delta = u64::from(active);
            let before_call = (|| -> Result<(), String> {
                if stamp.generation() != token || stamp.submission() != submission
                    || event.pending() != Some(stamp) || event.last_prepared() != Some(submission)
                    || event.issued_copies().checked_sub(copies) != Some(delta)
                    || event.issued_draws().checked_sub(draws) != Some(delta)
                {
                    return Err("wrong owned Present preparation receipt/count".into());
                }
                if stop() || !self.ready()? {
                    return Err("owned Present peer stopped after preparation (no Present/ACK)".into());
                }
                self.health()
            })();
            if let Err(reason) = before_call {
                event.cancel_before_present(&self.swap, stamp)
                    .map_err(|e| format!("{reason}; exact prepared cancellation failed: {e:?}"))?;
                return Err(reason);
            }
            // Actual cooperating local owner calls Present once. Always pass
            // the exact raw result to after_present FIRST, including failures,
            // occlusion and other positive codes. No retry or lossy HRESULT mapping.
            let hr = unsafe { self.swap.Present(0, DXGI_PRESENT(0)) };
            let post = unsafe { event.after_present(&self.swap, stamp, hr) }
                .map_err(|e| format!("actual Present invoked; notification failed: {e:?}"))?;
            if hr != S_OK || post.owner_reported_status != OwnerReportedStatus::Ok
                || post.owner_reported_hresult != hr.0 || post.stamp != stamp || post.device_error.is_some()
                || event.pending().is_some() || event.last_notified() != Some(submission)
                || event.issued_copies().checked_sub(copies) != Some(delta)
                || event.issued_draws().checked_sub(draws) != Some(delta)
            {
                return Err(format!("actual Present invoked but not accepted: {post:?}"));
            }
            self.health()?;
            accepted = Some(Receipt { frame, revision: previous_revision, route, copies: delta, draws: delta });
            Ok(())
        }).map_err(|e| format!("owned Present peer terminal owner failure (native call may already have occurred): {e:?}"))?;
        let mut receipt = accepted.ok_or("owner returned without an actual accepted Present")?;
        if owner.session() != session
            || owner.submitted_frames() != frame
            || !(owner.revision() == previous_revision
                || previous_revision.checked_add(1) == Some(owner.revision()))
        {
            return Err("owner state mismatch after actual Present; terminal".into());
        }
        receipt.revision = owner.revision();
        Ok(receipt)
    }
}

fn with_peer<T>(
    options: &Options,
    work: impl for<'loan, 'scope, 'native> FnOnce(
        &Peer,
        &mut EventGeneration<'loan, 'scope, 'native>,
        LdrGain,
    ) -> Result<T, String>,
) -> Result<T, String> {
    let gain = LdrGain::new(options.ldr_gain.unwrap_or(1.5))
        .map_err(|e| format!("invalid owned gain: {e:?}"))?;
    if gain.is_identity() {
        return Err("owned Present peer requires a nonidentity gain".into());
    }
    let program = verify_ldr_gain_owned_bundle(
        options
            .ldr_bundle
            .as_deref()
            .ok_or("missing owned LDR bundle")?,
    )
    .map_err(|_| "trusted owned LDR bundle verification failed".to_owned())?;
    let (device, context, _) = create_device(options)?;
    let dxgi: IDXGIDevice = checked("owned Present peer IDXGIDevice", device.cast())?;
    let adapter: IDXGIAdapter1 = checked("owned Present peer GetAdapter", unsafe {
        dxgi.GetAdapter()
    })?
    .cast()
    .map_err(|e| format!("owned Present peer IDXGIAdapter1: {e}"))?;
    let info = checked("owned Present peer adapter desc", unsafe {
        adapter.GetDesc1()
    })?;
    if (info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0) != options.warp {
        return Err("actual adapter differs from explicit hardware/WARP selection".into());
    }
    let factory: IDXGIFactory2 =
        checked("owned Present peer factory", unsafe { adapter.GetParent() })?;
    let window = Window::new_owned(REQUESTED, options.ldr_visible)?;
    let size = window.extent()?;
    let image = post_ui_chart(size)?;
    let swap = chain_for_extent(&factory, &device, &window, size)?;
    let source = texture(&device, &descriptor(size.0, size.1))?;
    let rtv = view(&device, &source)?;
    let peer = Peer {
        rtv,
        source,
        swap,
        window,
        context,
        device,
        size,
        visible: options.ldr_visible,
        image,
    };
    let mut bridge = OwnedColorBridge::new(Subject::OwnedSyntheticHost)
        .map_err(|e| format!("owned Present peer bridge setup: {e:?}"))?;
    let end = unsafe {
        bridge.with_post_ui_event_generation(
            Subject::OwnedSyntheticHost,
            &peer.device,
            &peer.context,
            EventSetup {
                chain: &peer.swap,
                presentation: PresentationSetup {
                    original: &peer.source,
                    rtv: &peer.rtv,
                    extent: [size.0, size.1],
                    gain: LdrGainSetup {
                        gain,
                        program: Some(&program),
                    },
                },
            },
            |event| {
                if peer.visible {
                    checked(
                        "owned Present peer title",
                        SetWindowTextW(peer.window.handle, w!("GGE owned post-UI Present peer")),
                    )?;
                    let _ = ShowWindow(peer.window.handle, SW_SHOWNOACTIVATE);
                }
                work(&peer, event, gain)
            },
        )
    }
    .map_err(|e| format!("owned Present peer generation: {e:?}"))?;
    // The endpoint is already stopped by work, before this scope ends.
    let result = end.value?;
    let retired = end
        .retired_arena
        .ok_or("missing owned Present peer retirement")?;
    if end.rejected_or_faulted
        || retired.allocations != 0
        || retired.native_refs != 0
        || retired.logical_bytes != 0
    {
        return Err("owned Present peer generation not cleanly retired".into());
    }
    bridge.shutdown();
    peer.health()?;
    Ok(result)
}

pub(super) fn run(options: &Options, max_frames: u32) -> Result<(), String> {
    if !(1..=1800).contains(&max_frames) {
        return Err("owned Present peer frame bound outside 1..1800".into());
    }
    let console = ConsoleStop::install().map_err(|e| format!("owned Present peer console: {e}"))?;
    let completed = with_peer(options, |peer, event, _| {
        let deadline = Instant::now() + TIME_LIMIT;
        let stop = || console.requested() || Instant::now() >= deadline;
        let (mut owner, handle) =
            RuntimeOwner::new().map_err(|e| format!("owned Present peer owner: {e}"))?;
        if stop() || !peer.ready()? {
            return Ok(None);
        }
        let mut last = peer.step(event, &mut owner, stop, |_, _, _| Ok(()))?;
        if last.frame != 1
            || last.revision != 0
            || last.route != PresentationRoute::Original
            || (last.copies, last.draws) != (0, 0)
        {
            return Err("first actual owned Present did not accept original-only baseline".into());
        }
        let server =
            OwnedServer::start(handle).map_err(|e| format!("owned Present peer server: {e}"))?;
        println!(
            "OWNED_LDR_PRESENT_PEER_READY driver={} frame=1 revision=0 scope=owned_post_ui effects_applied=false; Ctrl+C to stop",
            if options.warp { "warp" } else { "hardware" }
        );
        let result = (|| -> Result<(), String> {
            while owner.submitted_frames() < u64::from(max_frames) {
                if stop() || !peer.ready()? {
                    break;
                }
                if !server.is_running() {
                    return Err("owned Present peer worker stopped".into());
                }
                let next = peer.step(event, &mut owner, stop, |_, _, _| Ok(()))?;
                if next.revision != last.revision {
                    println!(
                        "OWNED_LDR_PRESENT_PEER_CONFIG frame={} revision={} local_route={:?} optional_copies={} optional_draws={} native_present=S_OK effects_applied=false",
                        next.frame, next.revision, next.route, next.copies, next.draws
                    );
                }
                last = next;
                // CPU pacing after real S_OK; not a measured display rate.
                std::thread::sleep(Duration::from_millis(16));
            }
            Ok(())
        })();
        let stopped = server
            .stop()
            .map_err(|e| format!("owned Present peer stop: {e}"));
        result?;
        stopped?;
        if event.pending().is_some()
            || event.last_notified().map(NonZeroU64::get) != Some(last.frame)
            || event.issued_copies() != event.issued_draws()
            || last.frame != owner.submitted_frames()
            || last.revision != owner.revision()
        {
            return Err("owned Present peer terminal receipt mismatch".into());
        }
        Ok(Some((last, event.issued_copies(), event.issued_draws())))
    })?;
    if let Some((last, copies, draws)) = completed {
        println!(
            "OWNED_LDR_PRESENT_PEER_OK accepted_present_s_ok={} revision={} owner_copies={} optional_copies={} optional_draws={} source=owned_post_ui game=0 displayed_frames=unmeasured fps=unmeasured",
            last.frame, last.revision, last.frame, copies, draws
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/ao_checked_graph/compiler.rs"]
mod compiler;

#[cfg(test)]
pub(super) fn exercise() {
    use gge_ipc::{
        protocol::{Availability, Command, ConfigDocument, Reply, Request},
        transport,
    };
    use gge_presets::{BuiltinProfile, Preset};
    use gge_shader_pack::Layout;
    use windows::core::s;

    let temp = tempfile::tempdir().unwrap();
    let source = include_str!("../../../../../../shaders/post/owned_ldr_gain_ps.hlsl");
    let program = compiler::compile_native(source, s!("PSOwnedLdrGain"), s!("ps_5_0"));
    std::fs::write(
        temp.path().join(Layout::LdrGainOwnedLab.specs()[0].file),
        program,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("manifest.json"),
        gge_shader_pack::offline_manifest(temp.path(), Layout::LdrGainOwnedLab).unwrap(),
    )
    .unwrap();
    let options = Options {
        warp: true,
        owned_ldr_present_peer: Some(1800),
        ldr_bundle: Some(temp.path().to_owned()),
        ..Default::default()
    };
    let (frames, gain_frames) = with_peer(&options, |peer, event, gain| {
        let staging = texture(&peer.device, &D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING, BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..descriptor(peer.size.0, peer.size.1)
        })?;
        let ui_offset = ((peer.size.1 / 12 * peer.size.0 + peer.size.0 / 8) * 4) as usize;
        assert_eq!(&peer.image[ui_offset..ui_offset+4], &[160, 80, 40, 255]);
        assert_ne!(&peer.image[ui_offset..ui_offset+4], &chart(peer.size)?[ui_offset..ui_offset+4]);
        let (mut owner, handle) = RuntimeOwner::new().unwrap();
        let inspect = |selected: &ID3D11Texture2D, back: &ID3D11Texture2D, phase: Phase| -> Result<(), String> {
            let actual_source = super::readback(&peer.context, &staging, &peer.source, peer.size)?;
            assert_eq!(actual_source, peer.image);
            let pixels = super::readback(&peer.context, &staging, selected, peer.size)?;
            let changed = super::validate_pixels(&actual_source, &pixels, phase, gain.value())?;
            assert_eq!(changed > 0, phase.active());
            assert_eq!(pixels[ui_offset..ui_offset+4] != peer.image[ui_offset..ui_offset+4], phase.active());
            assert_eq!(super::readback(&peer.context, &staging, back, peer.size)?, pixels);
            Ok(())
        };
        let first = peer.step(event, &mut owner, || false, inspect)?;
        assert_eq!((first.frame, first.revision, first.route, first.copies, first.draws),
            (1, 0, PresentationRoute::Original, 0, 0));
        let server = OwnedServer::start(handle).unwrap();
        let mut gain_frames = 0;
        for (index, enabled) in [true, false].into_iter().enumerate() {
            let rev = index as u64 + 1;
            let mut json: serde_json::Value = serde_json::from_slice(&Preset::builtin(BuiltinProfile::Natural).unwrap().to_json().unwrap()).unwrap();
            json["master_enabled"] = serde_json::json!(enabled);
            let config = ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap();
            let request = Request::new(rev, Some(owner.session()), Command::ApplyConfig { expected_revision: rev - 1, config: config.clone() }).unwrap();
            let mut first_adopted = None;
            let response = std::thread::scope(|scope| {
                let (send, receive) = std::sync::mpsc::sync_channel(1);
                scope.spawn(move || { let _ = send.send(transport::request(&request)); });
                let deadline = Instant::now() + Duration::from_secs(8);
                for _ in 0..128 {
                    let receipt = peer.step(event, &mut owner, || false, inspect).unwrap();
                    let active = receipt.revision == 1;
                    assert_eq!((receipt.route, receipt.copies, receipt.draws), (
                        if active { PresentationRoute::Gain } else { PresentationRoute::Original },
                        u64::from(active), u64::from(active)
                    ));
                    gain_frames += u64::from(active);
                    if receipt.revision == rev {
                        first_adopted.get_or_insert(receipt.frame);
                    }
                    if let Ok(result) = receive.recv_timeout(Duration::from_millis(5)) {
                        return result.unwrap();
                    }
                    assert!(Instant::now() < deadline, "bounded actual LDR Present owner pump");
                }
                panic!("bounded actual Present owner pump exhausted");
            });
            assert_eq!((response.request_id(), response.session(), response.runtime_revision()), (rev, owner.session(), rev));
            assert!(matches!(response.reply(), Reply::AppliedConfig { frame_id, config: accepted }
                if accepted == &config && Some(*frame_id) == first_adopted));
        }
        // Actual same endpoint capability response still has no applied game effects.
        let request = Request::new(3, Some(owner.session()), Command::GetCapabilities).unwrap();
        let response = std::thread::scope(|scope| {
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            scope.spawn(move || { let _ = send.send(transport::request(&request)); });
            let deadline = Instant::now() + Duration::from_secs(8);
            for _ in 0..128 {
                let receipt = peer.step(event, &mut owner, || false, inspect).unwrap();
                assert_eq!((receipt.revision, receipt.route, receipt.copies, receipt.draws), (2, PresentationRoute::Original, 0, 0));
                if let Ok(result) = receive.recv_timeout(Duration::from_millis(5)) {
                    return result.unwrap();
                }
                assert!(Instant::now() < deadline, "bounded actual capability pump");
            }
            panic!("bounded actual capability pump exhausted");
        });
        assert_eq!((response.request_id(), response.session(), response.runtime_revision()), (3, owner.session(), 2));
        assert!(matches!(response.reply(), Reply::Capabilities { effects } if effects.len() == 11 && effects.iter().all(|effect| effect.availability == Availability::Unavailable && !effect.applied)));
        server.stop().unwrap();
        assert!(gain_frames > 0);
        assert_eq!((event.issued_copies(), event.issued_draws()), (gain_frames, gain_frames));
        assert_eq!(event.last_notified().map(NonZeroU64::get), Some(owner.submitted_frames()));
        assert!(event.pending().is_none());
        Ok((owner.submitted_frames(), gain_frames))
    }).unwrap();
    use std::io::Write;
    writeln!(std::io::stdout().lock(), "OWNED_IPC_LDR_PRESENT_OK revision=2 accepted_present_s_ok={} optional_copies={} optional_draws={} selected_backbuffer_raw=true authored_ui_gain=true effects_applied=0 game=0", frames, gain_frames, gain_frames).unwrap();
}
