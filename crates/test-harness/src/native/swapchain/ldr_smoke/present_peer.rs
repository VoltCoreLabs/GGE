//! Explicit own post-UI current backbuffer + checked gain + RuntimeOwner.
//! The real local owner, not the bridge or IPC worker, invokes Present.
use super::{Phase, REQUESTED, Window, chain_for_extent, chart, identity, window_ready};
use crate::{
    Options,
    native::{checked, create_device},
};
use gge_gfx_d3d11::{
    host_events::Subject,
    owned_color_bridge::{
        LdrGain, LdrGainSetup, OwnedColorBridge,
        presentation::{
            HostOfferV1, PresentationChoice,
            backbuffer::{BackbufferFrame, BackbufferGeneration, BackbufferRoute, BackbufferSetup},
        },
    },
};
use gge_ipc::{
    runtime::RuntimeOwner,
    transport::{ConsoleStop, OwnedServer},
};
use gge_shader_pack::{VerifiedLdrGainProgram, verify_ldr_gain_owned_bundle};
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
    // Drop the exact owned chain before the HWND, then the immediate
    // context/device. All scoped backbuffer preparation ends earlier.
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
    route: BackbufferRoute,
    snapshot_copies: u64,
    draws: u64,
    copybacks: u64,
    present_hresult: i32,
}
impl Receipt {
    fn optional_counts(self) -> (u64, u64, u64) {
        (self.snapshot_copies, self.draws, self.copybacks)
    }
}

#[derive(Clone, Copy)]
enum Inspection {
    Original,
    Prepared,
}

fn generation_counts(generation: &BackbufferGeneration<'_, '_>) -> (u64, u64, u64) {
    (
        generation.issued_snapshot_copies(),
        generation.issued_draws(),
        generation.issued_copybacks(),
    )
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

    /// Short getter only. The caller retains no actual buffer reference
    /// across preparation or Present. The direct backend independently
    /// qualifies the exact chain, buffer and actual native bindings.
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
        {
            return Err("unqualified owned Present peer current backbuffer".into());
        }
        Ok((back, id))
    }

    /// The existing peer owns the actual chain and full current producer.
    /// No separate source texture or owner copy is needed in OFF. The
    /// RuntimeOwner callback includes the actual native Present and health
    /// boundary; preparation alone is never an ACK.
    fn step(
        &self,
        generation: &mut BackbufferGeneration<'_, '_>,
        owner: &mut RuntimeOwner,
        stop: impl Fn() -> bool,
        mut inspect: impl FnMut(&ID3D11Texture2D, Phase, Inspection) -> Result<(), String>,
    ) -> Result<Receipt, String> {
        let frame = owner
            .submitted_frames()
            .checked_add(1)
            .ok_or("owned frame exhausted")?;
        let submission = NonZeroU64::new(frame).ok_or("invalid owned serial")?;
        let previous_revision = owner.revision();
        let session = owner.session();
        let token = generation.token();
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
            let route = if active { BackbufferRoute::GainCopybackIssued } else { BackbufferRoute::OriginalUntouched };
            let phase = if active { Phase::Gain } else { Phase::Before };
            let choice = if active { PresentationChoice::Gain } else { PresentationChoice::Off };
            let (snapshots, draws, copybacks) = generation_counts(generation);
            // The legitimate local owner fully produces its actual CURRENT
            // backbuffer directly, with no overlapping native use or
            // intermediate source/RTV. Short references end before prepare.
            let producer_id = {
                let (back, id) = self.current_back()?;
                unsafe { self.context.UpdateSubresource(&back, 0, None, self.image.as_ptr().cast(), self.size.0 * 4, 0); }
                self.health()?;
                inspect(&back, phase, Inspection::Original)?;
                id
            };
            let prepared = unsafe {
                generation.prepare(
                    BackbufferFrame {
                        chain: &self.swap,
                        subject: Subject::OwnedSyntheticHost,
                        generation: token,
                        offer: HostOfferV1::owned_post_ui_srgb(
                            [self.size.0, self.size.1], token, submission,
                        ),
                    },
                    choice,
                )
            }.map_err(|e| format!("owned current backbuffer preparation failed (no Present/ACK): {e:?}"))?;
            let delta = u64::from(active);
            if prepared.generation() != token
                || prepared.submission() != submission
                || prepared.route() != route
                || generation.last_prepared() != Some(submission)
                || (prepared.snapshot_copies(), prepared.draws(), prepared.copybacks()) != (delta, delta, delta)
                || generation.issued_snapshot_copies().checked_sub(snapshots) != Some(delta)
                || generation.issued_draws().checked_sub(draws) != Some(delta)
                || generation.issued_copybacks().checked_sub(copybacks) != Some(delta)
            {
                return Err("wrong current backbuffer preparation receipt/count (no Present/ACK; possible copyback)".into());
            }
            {
                let (back, id) = self.current_back()?;
                if id != producer_id {
                    return Err("wrong current owner backbuffer after preparation (no Present/ACK; possible copyback)".into());
                }
                // The live inspector does no staging/readback. The existing
                // native IPC fixture inspects only this exact short current
                // buffer, before and after the actual preparation.
                inspect(&back, phase, Inspection::Prepared)?;
            }
            if stop() || !self.ready()? {
                return Err("owned Present peer stopped after preparation (no Present/ACK; possible copyback)".into());
            }
            self.health()?;
            // Every temporary native backbuffer reference has ended.
            // The actual owner invokes native Present once, and observes
            // actual post-call device health even for a non-S_OK result.
            let hr = unsafe { self.swap.Present(0, DXGI_PRESENT(0)) };
            let post_health = self.health();
            if hr != S_OK {
                return Err(format!("actual Present invoked but not accepted: raw={hr:?}, post_health={post_health:?}"));
            }
            post_health.map_err(|e| format!("actual S_OK Present invoked but post-call health failed: {e}"))?;
            accepted = Some(Receipt {
                frame, revision: previous_revision, route,
                snapshot_copies: delta, draws: delta, copybacks: delta,
                present_hresult: hr.0,
            });
            Ok(())
        }).map_err(|e| format!("owned Present peer terminal owner failure (native call or copyback may already have occurred): {e:?}"))?;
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

    /// The exact owned scope ends before any real owner resize or teardown.
    /// On successful work, actually retired private arena counts must be zero.
    fn with_generation<T>(
        &self,
        bridge: &mut OwnedColorBridge,
        program: &VerifiedLdrGainProgram,
        gain: LdrGain,
        work: impl for<'scope, 'native> FnOnce(
            &mut BackbufferGeneration<'scope, 'native>,
        ) -> Result<T, String>,
    ) -> Result<T, String> {
        let end = unsafe {
            bridge.with_backbuffer_gain_generation(
                Subject::OwnedSyntheticHost,
                &self.device,
                &self.context,
                BackbufferSetup {
                    chain: &self.swap,
                    extent: [self.size.0, self.size.1],
                    gain: LdrGainSetup {
                        gain,
                        program: Some(program),
                    },
                },
                |generation| {
                    if self.visible {
                        checked(
                            "owned Present peer title",
                            SetWindowTextW(
                                self.window.handle,
                                w!("GGE owned post-UI Present peer"),
                            ),
                        )?;
                        let _ = ShowWindow(self.window.handle, SW_SHOWNOACTIVATE);
                    }
                    work(generation)
                },
            )
        }
        .map_err(|e| format!("owned Present peer generation: {e:?}"))?;
        let result = end.value?;
        let retired = end
            .retired_arena
            .ok_or("missing owned Present peer retirement")?;
        if end.rejected_or_faulted
            || retired.active
            || retired.allocations != 0
            || retired.native_refs != 0
            || retired.logical_bytes != 0
        {
            return Err("owned Present peer generation not cleanly retired".into());
        }
        self.health()?;
        Ok(result)
    }
}

fn with_peer<T>(
    options: &Options,
    work: impl FnOnce(
        &Peer,
        &mut OwnedColorBridge,
        &VerifiedLdrGainProgram,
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
    let peer = Peer {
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
    let result = work(&peer, &mut bridge, &program, gain);
    bridge.shutdown();
    let result = result?;
    peer.health()?;
    Ok(result)
}

pub(super) fn run(options: &Options, max_frames: u32) -> Result<(), String> {
    if !(1..=1800).contains(&max_frames) {
        return Err("owned Present peer frame bound outside 1..1800".into());
    }
    let console = ConsoleStop::install().map_err(|e| format!("owned Present peer console: {e}"))?;
    let completed = with_peer(options, |peer, bridge, program, gain| {
        peer.with_generation(bridge, program, gain, |generation| {
            let deadline = Instant::now() + TIME_LIMIT;
            let stop = || console.requested() || Instant::now() >= deadline;
            let (mut owner, handle) =
                RuntimeOwner::new().map_err(|e| format!("owned Present peer owner: {e}"))?;
            if stop() || !peer.ready()? {
                return Ok(None);
            }
            let mut last = peer.step(generation, &mut owner, stop, |_, _, _| Ok(()))?;
            if last.frame != 1
                || last.revision != 0
                || last.route != BackbufferRoute::OriginalUntouched
                || last.optional_counts() != (0, 0, 0)
                || last.present_hresult != S_OK.0
            {
                return Err("first actual owned Present did not accept original-only baseline".into());
            }
            let server =
                OwnedServer::start(handle).map_err(|e| format!("owned Present peer server: {e}"))?;
            println!(
                "OWNED_LDR_PRESENT_PEER_READY driver={} frame=1 revision=0 scope=owned_current_backbuffer effects_applied=false; Ctrl+C to stop",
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
                    let next = peer.step(generation, &mut owner, stop, |_, _, _| Ok(()))?;
                    if next.revision != last.revision {
                        println!(
                            "OWNED_LDR_PRESENT_PEER_CONFIG frame={} revision={} local_route={:?} snapshot_copies={} gain_draws={} copybacks={} native_present_hresult={} effects_applied=false",
                            next.frame, next.revision, next.route, next.snapshot_copies, next.draws, next.copybacks, next.present_hresult
                        );
                    }
                    last = next;
                    // CPU pacing after real S_OK; not a measured display rate.
                    std::thread::sleep(Duration::from_millis(16));
                }
                Ok(())
            })();
            let stopped = server.stop().map_err(|e| format!("owned Present peer stop: {e}"));
            result?;
            stopped?;
            let (snapshots, draws, copybacks) = generation_counts(generation);
            if generation.last_prepared().map(NonZeroU64::get) != Some(last.frame)
                || snapshots != draws
                || copybacks != draws
                || last.frame != owner.submitted_frames()
                || last.revision != owner.revision()
            {
                return Err("owned Present peer terminal receipt mismatch".into());
            }
            Ok(Some((last, snapshots, draws, copybacks)))
        })
    })?;
    if let Some((last, snapshots, draws, copybacks)) = completed {
        println!(
            "OWNED_LDR_PRESENT_PEER_OK accepted_present_s_ok={} revision={} owner_full_writes={} snapshot_copies={} gain_draws={} copybacks={} source=owned_current_backbuffer game=0 displayed_frames=unmeasured fps=unmeasured",
            last.frame, last.revision, last.frame, snapshots, draws, copybacks
        );
    }
    Ok(())
}

#[cfg(test)]
use crate::native::test_compiler as compiler;

#[cfg(test)]
fn apply_master(
    peer: &Peer,
    generation: &mut BackbufferGeneration<'_, '_>,
    owner: &mut RuntimeOwner,
    revision: u64,
    enabled: bool,
    mut inspect: impl FnMut(&ID3D11Texture2D, Phase, Inspection) -> Result<(), String>,
) -> Result<u64, String> {
    use gge_ipc::{
        protocol::{Command, ConfigDocument, Reply, Request},
        transport,
    };
    use gge_presets::{BuiltinProfile, Preset};
    let mut json: serde_json::Value = serde_json::from_slice(
        &Preset::builtin(BuiltinProfile::Natural)
            .unwrap()
            .to_json()
            .unwrap(),
    )
    .unwrap();
    json["master_enabled"] = serde_json::json!(enabled);
    let config = ConfigDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap();
    let request = Request::new(
        revision,
        Some(owner.session()),
        Command::ApplyConfig {
            expected_revision: revision - 1,
            config: config.clone(),
        },
    )
    .unwrap();
    let mut first_adopted = None;
    let mut gain_frames = 0;
    let response = std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = send.send(transport::request(&request));
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        for _ in 0..128 {
            let receipt = peer.step(generation, owner, || false, &mut inspect)?;
            let active = receipt.revision == 1;
            let delta = u64::from(active);
            assert_eq!(
                receipt.route,
                if active {
                    BackbufferRoute::GainCopybackIssued
                } else {
                    BackbufferRoute::OriginalUntouched
                }
            );
            assert_eq!(receipt.optional_counts(), (delta, delta, delta));
            assert_eq!(receipt.present_hresult, S_OK.0);
            gain_frames += delta;
            if receipt.revision == revision {
                first_adopted.get_or_insert(receipt.frame);
            }
            if let Ok(result) = receive.recv_timeout(Duration::from_millis(5)) {
                return result.map_err(|e| format!("owned current backbuffer config request: {e}"));
            }
            assert!(
                Instant::now() < deadline,
                "bounded actual LDR Present owner pump"
            );
        }
        panic!("bounded actual Present owner pump exhausted");
    })?;
    assert_eq!(
        (
            response.request_id(),
            response.session(),
            response.runtime_revision()
        ),
        (revision, owner.session(), revision),
    );
    assert!(
        matches!(response.reply(), Reply::AppliedConfig { frame_id, config: accepted }
        if accepted == &config && Some(*frame_id) == first_adopted)
    );
    Ok(gain_frames)
}

#[cfg(test)]
pub(super) fn exercise() {
    use crate::native::{descriptor, texture};
    use gge_gfx_d3d11::owned_color_bridge::{
        BridgeError,
        presentation::{PresentationError, backbuffer::BackbufferError},
    };
    use gge_ipc::{
        protocol::{Availability, Command, Reply, Request},
        transport,
    };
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
    let (frames, gain_frames) = with_peer(&options, |peer, bridge, program, gain| {
        let staging = texture(&peer.device, &D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING, BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..descriptor(peer.size.0, peer.size.1)
        })?;
        let ui_offset = ((peer.size.1 / 12 * peer.size.0 + peer.size.0 / 8) * 4) as usize;
        assert_eq!(&peer.image[ui_offset..ui_offset+4], &[160, 80, 40, 255]);
        assert_ne!(&peer.image[ui_offset..ui_offset+4], &chart(peer.size)?[ui_offset..ui_offset+4]);
        let (mut owner, handle) = RuntimeOwner::new().unwrap();
        let session = owner.session();
        let inspect = |back: &ID3D11Texture2D, phase: Phase, point: Inspection| -> Result<(), String> {
            let pixels = super::readback(&peer.context, &staging, back, peer.size)?;
            match point {
                Inspection::Original => assert_eq!(pixels, peer.image),
                Inspection::Prepared => {
                    let changed = super::validate_pixels(&peer.image, &pixels, phase, gain.value())?;
                    assert_eq!(changed > 0, phase.active());
                    assert_eq!(pixels[ui_offset..ui_offset+4] != peer.image[ui_offset..ui_offset+4], phase.active());
                }
            }
            Ok(())
        };

        // First actual fixed generation: the one real owner/server adopts ON
        // only after a fully prepared real S_OK Present. The worker is local
        // to this callback until a successful intentional generation end.
        let (server, old_token, first_gain_frames) = peer.with_generation(
            bridge, program, gain, |generation| {
                let first = peer.step(generation, &mut owner, || false, inspect)?;
                assert_eq!(
                    (first.frame, first.revision, first.route, first.optional_counts(), first.present_hresult),
                    (1, 0, BackbufferRoute::OriginalUntouched, (0, 0, 0), S_OK.0)
                );
                let server = OwnedServer::start(handle).unwrap();
                let gain_frames = apply_master(peer, generation, &mut owner, 1, true, inspect)?;
                assert!(gain_frames > 0);
                assert!(server.is_running());
                assert_eq!(generation_counts(generation), (gain_frames, gain_frames, gain_frames));
                assert_eq!(generation.last_prepared().map(NonZeroU64::get), Some(owner.submitted_frames()));
                Ok((server, generation.token(), gain_frames))
            },
        )?;
        let before_resize = owner.submitted_frames();
        assert_eq!((owner.session(), owner.revision()), (session, 1));
        assert!(server.is_running());
        // The helper has checked actual private retirement. There are no
        // outstanding borrowed backbuffer refs or staging maps; staging is
        // a separate owner resource. Actually resize this exact same chain,
        // even at the same positive extent, with the same RuntimeOwner.
        let chain_id: IUnknown = checked("owned Present peer chain identity", peer.swap.cast())?;
        peer.health()?;
        checked("owned Present peer actual ResizeBuffers", unsafe {
            peer.swap.ResizeBuffers(0, peer.size.0, peer.size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
        })?;
        let current_chain: IUnknown = checked("owned Present peer resized chain identity", peer.swap.cast())?;
        assert_eq!(current_chain, chain_id);
        peer.health()?;
        // No RuntimeOwner callback, frame advancement, config adoption or
        // ACK during native retirement/resize. The worker is queue-only.
        assert_eq!((owner.session(), owner.revision(), owner.submitted_frames()), (session, 1, before_resize));
        assert!(server.is_running());
        let next_gain_frames = peer.with_generation(bridge, program, gain, |generation| {
            assert_ne!(generation.token(), old_token);
            let stale = unsafe {
                generation.prepare(
                    BackbufferFrame {
                        chain: &peer.swap,
                        subject: Subject::OwnedSyntheticHost,
                        generation: old_token,
                        offer: HostOfferV1::owned_post_ui_srgb(
                            [peer.size.0, peer.size.1],
                            old_token,
                            NonZeroU64::new(before_resize.checked_add(1).unwrap()).unwrap(),
                        ),
                    },
                    PresentationChoice::Gain,
                )
            };
            assert!(matches!(stale, Err(BackbufferError::BeforeCopyback {
                error: PresentationError::Bridge(BridgeError::StaleGeneration),
                device_error: None,
            })));
            assert!(generation.last_prepared().is_none());
            assert_eq!(generation_counts(generation), (0, 0, 0));
            assert_eq!((owner.session(), owner.revision(), owner.submitted_frames()), (session, 1, before_resize));
            let result = (|| -> Result<u64, String> {
                let resumed = peer.step(generation, &mut owner, || false, inspect)?;
                assert_eq!(
                    (resumed.frame, resumed.revision, resumed.route, resumed.optional_counts(), resumed.present_hresult),
                    (before_resize + 1, 1, BackbufferRoute::GainCopybackIssued, (1, 1, 1), S_OK.0),
                );
                let gain_frames = 1 + apply_master(peer, generation, &mut owner, 2, false, inspect)?;
                // Actual same endpoint capability response still has no applied game effects.
                let request = Request::new(3, Some(owner.session()), Command::GetCapabilities).unwrap();
                let response = std::thread::scope(|scope| {
                    let (send, receive) = std::sync::mpsc::sync_channel(1);
                    scope.spawn(move || { let _ = send.send(transport::request(&request)); });
                    let deadline = Instant::now() + Duration::from_secs(8);
                    for _ in 0..128 {
                        let receipt = peer.step(generation, &mut owner, || false, inspect)?;
                        assert_eq!(
                            (receipt.revision, receipt.route, receipt.optional_counts(), receipt.present_hresult),
                            (2, BackbufferRoute::OriginalUntouched, (0, 0, 0), S_OK.0),
                        );
                        if let Ok(result) = receive.recv_timeout(Duration::from_millis(5)) {
                            return result.map_err(|e| format!("owned current backbuffer capability request: {e}"));
                        }
                        assert!(Instant::now() < deadline, "bounded actual capability pump");
                    }
                    panic!("bounded actual capability pump exhausted");
                })?;
                assert_eq!((response.request_id(), response.session(), response.runtime_revision()), (3, session, 2));
                assert!(matches!(response.reply(), Reply::Capabilities { effects } if effects.len() == 11 && effects.iter().all(|effect| effect.availability == Availability::Unavailable && !effect.applied)));
                Ok(gain_frames)
            })();
            // The same server stops on every final outcome before the
            // resumed native scope and actual owner resources are released.
            let stopped = server.stop().map_err(|e| format!("owned Present peer fixture stop: {e}"));
            let gain_frames = result?;
            stopped?;
            assert_eq!(generation_counts(generation), (gain_frames, gain_frames, gain_frames));
            assert_eq!(generation.last_prepared().map(NonZeroU64::get), Some(owner.submitted_frames()));
            Ok(gain_frames)
        })?;
        assert_eq!((owner.session(), owner.revision()), (session, 2));
        assert!(owner.submitted_frames() > before_resize);
        Ok((owner.submitted_frames(), first_gain_frames + next_gain_frames))
    }).unwrap();
    use std::io::Write;
    writeln!(std::io::stdout().lock(), "OWNED_IPC_LDR_PRESENT_OK revision=2 accepted_present_s_ok={} owner_full_writes={} snapshot_copies={} gain_draws={} copybacks={} current_backbuffer_raw=true authored_ui_gain=true same_chain_resize=1 effects_applied=0 game=0", frames, frames, gain_frames, gain_frames, gain_frames).unwrap();
}
