//! Explicit same-user Manager-controlled owned cloud tour. Only actual
//! native accepted Original/cloud + neutral SDR Present can advance IPC.
use super::super::swapchain::CloudPreviewSurface;
use super::{
    visible::{Display, Untimed},
    *,
};
use gge_ipc::{
    runtime::RuntimeOwner,
    transport::{ConsoleStop, OwnedServer},
};
use gge_presets::{BuiltinProfile, Preset, owned_intent};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Submitted {
    frame: u64,
    revision: u64,
    coverage_bits: Option<u32>,
    history: Option<History>,
    dispatches: u64,
}

struct Peer<'a> {
    display: Display,
    lab: Lab<'a>,
    surface: CloudPreviewSurface,
    extent: [u32; 2],
    quality: Quality,
    title: Option<(bool, bool)>,
}
impl<'a> Peer<'a> {
    fn new(
        lab: Lab<'a>,
        extent: [u32; 2],
        quality: Quality,
        visible: bool,
    ) -> Result<Self, String> {
        let display = Display::new(&lab, extent, 1)?;
        let surface = CloudPreviewSurface::new(lab.device, extent, visible)?;
        if surface.rtv_creations() != 1 {
            return Err("owned cloud Manager requires one cached setup RTV".into());
        }
        surface.title_manager(false, false)?;
        surface.show()?;
        Ok(Self {
            display,
            lab,
            surface,
            extent,
            quality,
            title: Some((false, false)),
        })
    }

    fn window_open(&self, stop: &impl Fn() -> bool) -> Result<bool, String> {
        Ok(!stop() && self.surface.poll_manager()?)
    }

    /// One actual owner boundary, never retry after an attempted native
    /// frame. The inspect callback is a no-op in production, and may only
    /// borrow the current selected/source/backbuffer for the native fixture.
    fn submit(
        &mut self,
        owner: &mut RuntimeOwner,
        tick: u64,
        stop: &impl Fn() -> bool,
        inspect: impl FnOnce(&Lab<'_>, &Receipt, &Scene, &ID3D11Texture2D) -> Result<(), String>,
    ) -> Result<Submitted, String> {
        if !self.window_open(stop)? {
            return Err("owned cloud Manager stopped before native frame".into());
        }
        let frame = owner
            .submitted_frames()
            .checked_add(1)
            .ok_or("owned cloud Manager frame capacity")?;
        let cycle = cloud_scene::light_cycle_frame(frame, 1, tick, self.extent, self.quality)?;
        let scene = cycle.scene()?;
        let mut admitted = None;
        owner
            .submit_frame(|preset| -> Result<(), String> {
                let requested = match owned_intent::clouds(preset)
                    .map_err(|why| format!("owned cloud Manager request: {why:?}"))?
                {
                    owned_intent::CloudsRoute::Original => None,
                    owned_intent::CloudsRoute::Active { coverage } => {
                        Some(CoverageScale::new(coverage).map_err(refused)?)
                    }
                };
                let current = CoveredFrame {
                    frame: cycle.frame,
                    coverage: requested.unwrap_or(CoverageScale::FULL),
                };
                let expected =
                    match temporal::select_covered(requested.is_some(), current, self.lab.previous)
                        .map_err(refused)?
                    {
                        CoveredAction::Original => None,
                        CoveredAction::Active(plan) => Some(plan),
                    };
                if !self.window_open(stop)? {
                    return Err("owned cloud Manager stopped before native render".into());
                }
                checked("owned cloud Manager pre-frame health", unsafe {
                    self.lab.device.GetDeviceRemovedReason()
                })?;
                let dispatches = self.lab.dispatches;
                let before = self.display.stats();
                let receipt = self.lab.render_for_display(
                    requested.is_some(),
                    current,
                    &scene,
                    &mut Untimed,
                )?;
                let expected_dispatches = if expected.is_some() { 2 } else { 0 };
                if receipt.plan != expected
                    || receipt.stamp
                        != (ReceiptStamp {
                            generation: 1,
                            sequence: frame,
                            extent: self.extent,
                        })
                    || self.lab.previous != expected.map(|plan| plan.current())
                    || self.lab.dispatches.checked_sub(dispatches) != Some(expected_dispatches)
                {
                    return Err("owned cloud Manager native selection/dispatch mismatch".into());
                }
                let title = (requested.is_some(), expected.is_some());
                if self.title != Some(title) {
                    self.surface.title_manager(title.0, title.1)?;
                    self.title = Some(title);
                }
                let lab = &self.lab;
                let surface = &self.surface;
                let status = self.display.submit(lab, &receipt, surface, |back| {
                    inspect(lab, &receipt, &scene, back)?;
                    // Still before raw Present, after the neutral draw's
                    // native state scope. A close/refusal terminates the
                    // peer even if private cloud work already happened.
                    if stop() || !surface.poll_manager()? {
                        return Err("owned cloud Manager stopped before Present".into());
                    }
                    checked("owned cloud Manager pre-Present health", unsafe {
                        lab.device.GetDeviceRemovedReason()
                    })?;
                    Ok(())
                })?;
                let after = self.display.stats();
                // Surface accepts only actual raw S_OK and post-Present
                // device health. Occlusion is terminal, never a successful
                // RuntimeOwner frame; private history must not be reused.
                if status != "accepted"
                    || !receipt.displayed.get()
                    || after.copies.checked_sub(before.copies) != Some(1)
                    || after.draws.checked_sub(before.draws) != Some(1)
                    || after.accepted.checked_sub(before.accepted) != Some(1)
                    || after.occluded != before.occluded
                    || surface.rtv_creations() != 1
                {
                    return Err("owned cloud Manager Present/display boundary refused".into());
                }
                admitted = Some((
                    requested.map(|scale| scale.value().to_bits()),
                    expected.map(|plan| plan.history()),
                    expected_dispatches,
                ));
                Ok(())
            })
            .map_err(|why| format!("owned cloud Manager native submit: {why:?}"))?;
        let (coverage_bits, history, dispatches) =
            admitted.ok_or("owned cloud Manager missing native boundary")?;
        if owner.submitted_frames() != frame {
            return Err("owned cloud Manager runtime frame mismatch".into());
        }
        Ok(Submitted {
            frame,
            revision: owner.revision(),
            coverage_bits,
            history,
            dispatches,
        })
    }

    fn first_original(&self, first: Submitted) -> bool {
        first.frame == 1
            && first.revision == 0
            && first.coverage_bits.is_none()
            && first.history.is_none()
            && first.dispatches == 0
            && self.lab.previous.is_none()
            && self.lab.resources.is_none()
            && self
                .lab
                .inputs
                .as_ref()
                .is_some_and(|inputs| inputs.rays.is_none())
    }
}

pub(super) fn run(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    pack: &CloudTemporalPack,
    quality: Quality,
) -> Result<String, String> {
    let console = ConsoleStop::install().map_err(|e| format!("cloud Manager console: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let stop = || console.requested() || Instant::now() >= deadline;
    let lab = Lab::without_readback(device, ctx, pack);
    let mut peer = Peer::new(lab, cloud_scene::CAPTURE_EXTENT, quality, true)?;
    let (mut owner, handle) =
        RuntimeOwner::new().map_err(|e| format!("cloud Manager owner: {e}"))?;
    let first = peer.submit(&mut owner, 0, &stop, |_, _, _, _| Ok(()))?;
    if !peer.first_original(first) {
        return Err("cloud Manager initial native Natural frame was not Original".into());
    }
    if !peer.window_open(&stop)? {
        return Err("owned cloud Manager stopped before endpoint startup".into());
    }
    let server = OwnedServer::start(handle).map_err(|e| format!("cloud Manager endpoint: {e}"))?;
    println!(
        "GGE IPC owned cloud preview ready: scope=owned_harness quality_steps={} effects_applied=false; Manager cloud request only, close or Ctrl+C to stop",
        quality.steps()
    );
    let mut active = 0u64;
    let result: Result<&str, String> = (|| {
        let period = Duration::from_nanos(1_000_000_000 / u64::from(cloud_scene::TIMEBASE));
        // First actual frame already presented. Never burst to catch up.
        let mut next_tick = Instant::now() + period;
        for tick in 1..cloud_scene::CAPTURE_FRAMES {
            loop {
                if !peer.window_open(&stop)? {
                    return Ok(if console.requested() {
                        "cancelled"
                    } else if Instant::now() >= deadline {
                        "deadline"
                    } else {
                        "window_closed_or_changed"
                    });
                }
                if !server.is_running() {
                    return Err("owned cloud Manager endpoint stopped".into());
                }
                let remaining = next_tick.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
            let started = Instant::now();
            let receipt = peer.submit(&mut owner, tick, &stop, |_, _, _, _| Ok(()))?;
            active += u64::from(receipt.history.is_some());
            next_tick = started + period;
        }
        Ok("finished")
    })();
    // In all ordinary success/error paths, stop the actual endpoint before
    // dropping the owned surface, private lab or device. Drop also guards
    // unwind; a failed native callback is never followed by another frame.
    let stopped = server
        .stop()
        .map_err(|e| format!("cloud Manager endpoint stop: {e}"));
    let reason = result?;
    stopped?;
    let frames = owner.submitted_frames();
    let stats = peer.display.stats();
    if peer.lab.dispatches != active * 2
        || stats.copies != frames
        || stats.draws != frames
        || stats.accepted != frames
        || stats.occluded != 0
        || peer.surface.rtv_creations() != 1
    {
        return Err("owned cloud Manager cumulative native boundary mismatch".into());
    }
    Ok(format!(
        "OWNED_CLOUD_MANAGER_PREVIEW scope=owned_synthetic_not_game stopped={reason} submitted_frames={frames} revision={} cloud_original={} cloud_active={active} cloud_dispatches={} display_copies={} display_draws={} present_accepted={} effects_applied=false no_readback_no_gpu_timing",
        owner.revision(),
        frames - active,
        peer.lab.dispatches,
        stats.copies,
        stats.draws,
        stats.accepted,
    ))
}

// Existing ordinary balanced WARP CLI fixture only. Retain the old light
// cycle's two-Present witness independently and use the exact same peer
// boundary for these real local IPC submissions, with test-only readback.
struct Witness {
    submitted: Submitted,
    pixels: Image,
    changed: usize,
}

fn step(
    peer: &mut Peer<'_>,
    owner: &mut RuntimeOwner,
    staging: &ID3D11Texture2D,
    previous: &mut Option<Observed>,
) -> Result<Witness, String> {
    let mut evidence = None;
    let submitted = peer.submit(owner, 898, &|| false, |lab, receipt, scene, back| {
        let inputs = lab
            .inputs
            .as_ref()
            .ok_or("owned cloud Manager missing fixture input")?;
        let raw = lab.read(&inputs.background.tex)?;
        if raw
            .iter()
            .map(|p| p.map(f32::to_bits))
            .ne(scene.source.iter().map(|p| p.map(f32::to_bits)))
        {
            return Err("owned cloud Manager raw source mismatch".into());
        }
        let pixels = if let Some(plan) = receipt.plan {
            let rays = lab.read(&inputs.rays()?.tex)?;
            if rays
                .iter()
                .map(|p| p.map(f32::to_bits))
                .ne(scene.ray_pixels.iter().map(|p| p.map(f32::to_bits)))
            {
                return Err("owned cloud Manager raw current rays mismatch".into());
            }
            let actual = lab.read_active(receipt)?;
            super::validate(plan, scene, &actual, plan.previous().and(previous.as_ref()))?;
            let selected = actual.composite.clone();
            *previous = Some(actual);
            selected
        } else {
            let actual = lab.read(&receipt.texture)?;
            if lab.previous.is_some()
                || receipt.texture.as_raw() != inputs.background.tex.as_raw()
                || actual
                    .iter()
                    .map(|p| p.map(f32::to_bits))
                    .ne(raw.iter().map(|p| p.map(f32::to_bits)))
            {
                return Err("owned cloud Manager Original changed native source/history".into());
            }
            *previous = None;
            actual
        };
        let changed = super::capture::verify_preview_pixels(lab.ctx, staging, back, &pixels, &raw)?;
        if (changed > 0) != receipt.plan.is_some() {
            return Err("owned cloud Manager native preview is not a real visible route".into());
        }
        evidence = Some((pixels, changed));
        Ok(())
    })?;
    let (pixels, changed) = evidence.ok_or("missing owned cloud Manager fixture pixels")?;
    Ok(Witness {
        submitted,
        pixels,
        changed,
    })
}

fn config(enabled: bool, coverage: f64) -> Result<gge_ipc::protocol::ConfigDocument, String> {
    use gge_presets::{
        EffectId,
        parameter_edit::{Setting, Value},
    };
    let preset = Preset::builtin(BuiltinProfile::Natural)
        .and_then(|p| p.with_setting(Setting::Master, Value::Bool(true)))
        .and_then(|p| p.with_setting(Setting::Enabled(EffectId::G08), Value::Bool(enabled)))
        .and_then(|p| p.with_setting(Setting::CloudCoverage, Value::Fraction(coverage)))
        .map_err(|e| format!("{e:?}"))?;
    let wire = preset.to_json().map_err(|e| format!("{e:?}"))?;
    gge_ipc::protocol::ConfigDocument::from_json(&wire).map_err(|e| e.to_string())
}

fn exchange(
    peer: &mut Peer<'_>,
    owner: &mut RuntimeOwner,
    staging: &ID3D11Texture2D,
    previous: &mut Option<Observed>,
    request: gge_ipc::protocol::Request,
    revision: Option<u64>,
) -> Result<(gge_ipc::protocol::Response, Option<Witness>), String> {
    let id = request.request_id();
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        scope.spawn(move || {
            let _ = send.send(gge_ipc::transport::request(&request));
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut first = None;
        for _ in 0..256 {
            if let Ok(response) = receive.try_recv() {
                let response = response.map_err(|e| format!("cloud Manager fixture IPC: {e}"))?;
                if (response.request_id(), response.session()) != (id, owner.session()) {
                    return Err("cloud Manager fixture IPC correlation".into());
                }
                return Ok((response, first));
            }
            if Instant::now() >= deadline {
                break;
            }
            let actual = step(peer, owner, staging, previous)?;
            if first.is_none() && revision == Some(actual.submitted.revision) {
                first = Some(actual);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err("owned cloud Manager bounded actual IPC fixture pump exhausted".into())
    })
}

pub(super) fn exercise(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    pack: &CloudTemporalPack,
    quality: Quality,
) -> Result<(), String> {
    use gge_ipc::protocol::{Availability, Command, Reply, Request};
    let extent = cloud_scene::FIXTURE_EXTENT;
    let lab = Lab::new(device, ctx, pack);
    let mut peer = Peer::new(lab, extent, quality, false)?;
    let staging = texture(
        device,
        &D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..crate::native::descriptor(extent[0], extent[1])
        },
    )?;
    let (mut owner, handle) = RuntimeOwner::new().map_err(|e| e.to_string())?;
    let mut previous = None;
    let initial = step(&mut peer, &mut owner, &staging, &mut previous)?;
    if !peer.first_original(initial.submitted) || initial.changed != 0 {
        return Err("owned cloud Manager fixture initial actual Original".into());
    }
    let server = OwnedServer::start(handle).map_err(|e| e.to_string())?;
    let result: Result<String, String> = (|| {
        let mut apply = |id, enabled, amount, wanted, history, dispatches| {
            let config = config(enabled, amount)?;
            let revision = owner.revision();
            let request = Request::new(
                id,
                Some(owner.session()),
                Command::ApplyConfig {
                    expected_revision: revision,
                    config: config.clone(),
                },
            )
            .map_err(|e| e.to_string())?;
            let (response, first) = exchange(
                &mut peer,
                &mut owner,
                &staging,
                &mut previous,
                request,
                Some(revision + 1),
            )?;
            let first = first.ok_or("missing cloud Manager actual mutation boundary")?;
            if !matches!(response.reply(), Reply::AppliedConfig { frame_id, config: c }
                if *frame_id == first.submitted.frame && c == &config)
                || response.runtime_revision() != revision + 1
                || first.submitted.revision != revision + 1
                || first.submitted.coverage_bits != wanted
                || first.submitted.history != history
                || first.submitted.dispatches != dispatches
            {
                return Err("owned cloud Manager actual apply ACK/native route mismatch".into());
            }
            Ok::<_, String>(first)
        };
        let full = apply(
            1,
            true,
            1.,
            Some(1.0_f32.to_bits()),
            Some(History::NoPrevious),
            2,
        )?;
        let partial = apply(
            2,
            true,
            0.25,
            Some(0.25_f32.to_bits()),
            Some(History::Weather),
            2,
        )?;
        let off = apply(3, false, 0.25, None, None, 0)?;
        let differing = full
            .pixels
            .iter()
            .zip(&partial.pixels)
            .filter(|(a, b)| a[..3] != b[..3])
            .count();
        // Both actual SDR backbuffers were independently verified within
        // one code value of these reference codes. A separation >2 proves
        // a real native difference without retaining extra staging frames.
        let mut distinct_sdr = 0;
        for (&a, &b) in full.pixels.iter().zip(&partial.pixels) {
            let a = crate::native::preview::reference_code(a)?;
            let b = crate::native::preview::reference_code(b)?;
            distinct_sdr +=
                usize::from(a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2));
        }
        if differing == 0
            || distinct_sdr == 0
            || full.changed == 0
            || partial.changed == 0
            || off.changed != 0
            || off
                .pixels
                .iter()
                .map(|p| p.map(f32::to_bits))
                .ne(initial.pixels.iter().map(|p| p.map(f32::to_bits)))
            || previous.is_some()
            || peer.lab.previous.is_some()
        {
            return Err("owned cloud Manager actual coverage/Original pixels/history".into());
        }
        let request = Request::new(4, Some(owner.session()), Command::GetCapabilities)
            .map_err(|e| e.to_string())?;
        let (caps, _) = exchange(
            &mut peer,
            &mut owner,
            &staging,
            &mut previous,
            request,
            None,
        )?;
        if caps.runtime_revision() != 3
            || !matches!(caps.reply(), Reply::Capabilities { effects }
            if effects.len() == 11 && effects.iter().all(|effect|
                effect.availability == Availability::Unavailable && !effect.applied))
        {
            return Err("owned cloud Manager game capability boundary changed".into());
        }
        let frames = owner.submitted_frames();
        let stats = peer.display.stats();
        if stats.copies != frames
            || stats.draws != frames
            || stats.accepted != frames
            || stats.occluded != 0
            || peer.surface.rtv_creations() != 1
            || owner.revision() != 3
        {
            return Err("owned cloud Manager fixture native cumulative boundary".into());
        }
        Ok(format!(
            "PASS GGE_CLOUD_MANAGER_NATIVE initial=Original full_frame={} partial_frame={} off_frame={} revisions=1,2,3 full_dispatches=2 partial_dispatches=2 off_dispatches=0 full_changed_pixels={} partial_changed_pixels={} distinct_coverage_pixels={differing} distinct_sdr_pixels={distinct_sdr} original_exact=true history=NoPrevious,Weather,Original submitted_frames={frames} present_accepted={} cached_rtv=1 game_capabilities_unavailable=11 effects_applied=false",
            full.submitted.frame,
            partial.submitted.frame,
            off.submitted.frame,
            full.changed,
            partial.changed,
            stats.accepted,
        ))
    })();
    let stopped = server.stop().map_err(|e| e.to_string());
    let receipt = result?;
    stopped?;
    println!("{receipt}");
    Ok(())
}
