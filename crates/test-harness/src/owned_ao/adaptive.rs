//! Explicit finite native owned AO budget experiment. No IPC/game authority,
//! external context, displayed FPS, physical VRAM or automatic preset changes.
use super::*;
use gge_core::adaptive_budget::{
    Adapter, Cause, Decision, Hold, MAX_OWNED_LOGICAL_BYTES, MAX_TARGET_NS, Mode, Settings,
    Settled, Settlement, StateKey, Tier,
};
use gge_gfx_d3d11::device_session::{DeviceSession, Driver, NativeOutcome};
use gge_profiler::{
    Poll, Submission as QuerySubmission,
    d3d11::describe_adapter,
    owned_budget::{
        OwnedBudget, OwnerCompletion, PolicyReceipt, PollResult, ProcessMemoryRead, Suppression,
    },
    report::Backend,
};
use std::{
    io::Write,
    time::{Duration, Instant},
};

const STRENGTH: f32 = 1.0;
const WARMUP: u64 = 8;
const SLOTS: usize = 8;
const PERIOD: Duration = Duration::from_nanos(33_333_333);
const DEADLINE: Duration = Duration::from_secs(60);
const CHANGE_INTERVAL: Duration = Duration::from_secs(1);
const IMAGE_BYTES: u64 = W as u64 * H as u64 * 16;
const ARENA_BYTES: u64 = W as u64 * H as u64 * (4 + 7 * 16);
pub const ACTIVE_BYTES: u64 = ARENA_BYTES + 3 * IMAGE_BYTES + 16 + 48 + 64;
pub const OFF_BYTES: u64 = 2 * IMAGE_BYTES;
// One sequential post-loop diagnostics staging texture at a time; explicitly
// excluded from the caller's ACTIVE/Off render working-set logical cap.
pub const DIAGNOSTIC_STAGING_BYTES: u64 = IMAGE_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Workload {
    Off,
    Active {
        mode: Mode,
        requested: Tier,
        target_ns: NonZeroU64,
    },
}
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub driver: Driver,
    pub workload: Workload,
    pub working_set_limit: NonZeroU64,
    pub frames: u64,
}
#[derive(Debug)]
pub struct Receipt {
    pub frames: u64,
    pub active_tier: Option<Tier>,
    pub quality_revision: u64,
    pub draws: u64,
    pub dispatches: u64,
    pub owner_copies: u64,
    pub working_set_bytes: u64,
    pub adopted: u64,
    pub refused: u64,
    pub valid_aggregate: u64,
    pub unresolved: usize,
    pub software_holds: u64,
    pub final_pixels: Vec<[f32; 4]>,
    pub final_depth: Option<Vec<f32>>,
}

fn err(e: impl std::fmt::Debug) -> String {
    format!("owned AO budget: {e:?}")
}
fn n(v: u64) -> Result<NonZeroU64, String> {
    NonZeroU64::new(v).ok_or_else(|| "zero owned frame/generation".into())
}
fn ensure(ok: bool, reason: &'static str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(reason.into()) }
}
fn quality(tier: Tier) -> Result<ao::Quality, String> {
    match tier {
        Tier::Performance => Ok(ao::Quality::Low),
        Tier::Balanced => Ok(ao::Quality::Balanced),
        Tier::Quality => Ok(ao::Quality::High),
        Tier::Ultra => Err("AO has no qualified Ultra actuator".into()),
    }
}
fn validate(options: Options, bundle: Option<&Path>) -> Result<(), String> {
    ensure(
        (1..=512).contains(&options.frames),
        "AO budget frames must be 1..512",
    )?;
    ensure(
        options.working_set_limit.get() <= MAX_OWNED_LOGICAL_BYTES,
        "invalid AO working-set cap",
    )?;
    let required = match options.workload {
        Workload::Off => {
            ensure(bundle.is_none(), "AO Off does not load a bundle")?;
            OFF_BYTES
        }
        Workload::Active {
            requested,
            target_ns,
            ..
        } => {
            quality(requested)?;
            ensure(
                options.frames > WARMUP,
                "active AO needs eight warmup and at least one measured frame",
            )?;
            ensure(target_ns.get() <= MAX_TARGET_NS, "invalid AO target ns")?;
            ensure(
                bundle.is_some(),
                "active AO needs the trusted development bundle",
            )?;
            ACTIVE_BYTES
        }
    };
    ensure(
        required <= options.working_set_limit.get(),
        "AO fixed logical working set exceeds explicit cap",
    )
}
fn health(device: &ID3D11Device) -> Result<(), String> {
    native(unsafe { device.GetDeviceRemovedReason() }).map_err(err)
}
fn texture_bytes(device: &ID3D11Device, t: &ID3D11Texture2D, bind: u32) -> Result<u64, String> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut d) };
    ensure(
        d.Width == W
            && d.Height == H
            && d.MipLevels == 1
            && d.ArraySize == 1
            && d.Format == DXGI_FORMAT_R32G32B32A32_FLOAT
            && d.SampleDesc.Count == 1
            && d.SampleDesc.Quality == 0
            && d.Usage == D3D11_USAGE_DEFAULT
            && d.BindFlags == bind
            && d.CPUAccessFlags == 0
            && d.MiscFlags == 0
            && same(device, &native(unsafe { t.GetDevice() }).map_err(err)?).map_err(err)?,
        "AO actual private texture descriptor mismatch",
    )?;
    Ok(u64::from(d.Width) * u64::from(d.Height) * 16)
}
fn active_bytes(s: &Setup) -> Result<u64, String> {
    let stats = s.arena.stats();
    ensure(
        stats.active
            && stats.allocations == 8
            && stats.native_refs == 24
            && stats.logical_bytes == ARENA_BYTES,
        "AO actual arena accounting mismatch",
    )?;
    let mut bytes = stats.logical_bytes;
    for (texture, bind) in [
        (&s.original.texture, D3D11_BIND_SHADER_RESOURCE.0 as u32),
        (&s.ambient.texture, D3D11_BIND_SHADER_RESOURCE.0 as u32),
        (&s.consumer, 0),
    ] {
        bytes = bytes
            .checked_add(texture_bytes(&s.device, texture, bind)?)
            .ok_or("AO logical byte overflow")?;
    }
    for (cb, expected) in [
        (&s.program.geometry_cb[0], 16),
        (&s.program.gather_cb[0], 48),
        (&s.program.resolve_cb[0], 64),
    ] {
        let cb = cb.as_ref().ok_or("missing actual AO constant buffer")?;
        let mut d = D3D11_BUFFER_DESC::default();
        unsafe { cb.GetDesc(&mut d) };
        ensure(
            d.ByteWidth == expected
                && d.Usage == D3D11_USAGE_DEFAULT
                && d.BindFlags == D3D11_BIND_CONSTANT_BUFFER.0 as u32
                && d.CPUAccessFlags == 0
                && d.MiscFlags == 0
                && d.StructureByteStride == 0
                && same(&s.device, &native(unsafe { cb.GetDevice() }).map_err(err)?)
                    .map_err(err)?,
            "AO actual constant descriptor mismatch",
        )?;
        bytes = bytes
            .checked_add(u64::from(d.ByteWidth))
            .ok_or("AO logical byte overflow")?;
    }
    ensure(bytes == ACTIVE_BYTES, "AO actual working-set mismatch")?;
    Ok(bytes)
}
fn pace(start: Instant, frame: u64) -> Result<(), String> {
    ensure(start.elapsed() < DEADLINE, "AO budget cooperative deadline")?;
    let scheduled = start + PERIOD * (frame - 1) as u32;
    if let Some(wait) = scheduled.checked_duration_since(Instant::now()) {
        std::thread::sleep(wait);
    }
    Ok(())
}
fn exact(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}
fn fixed(pixels: &[[f32; 4]], value: [f32; 4]) -> bool {
    pixels.len() == PIXELS
        && pixels
            .iter()
            .all(|p| p.map(f32::to_bits) == value.map(f32::to_bits))
}
fn rgba(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> Result<Vec<[f32; 4]>, String> {
    capture::read::<4>(device, ctx, texture, DXGI_FORMAT_R32G32B32A32_FLOAT).map_err(err)
}
fn arena_texture(s: &Setup, index: usize) -> Result<&ID3D11Texture2D, String> {
    match s.arena.view(s.tickets[index]).map_err(err)?.native {
        NativeView::Texture { texture, .. } => Ok(texture),
        _ => Err("AO actual texture view missing".into()),
    }
}
fn native_pixels(
    lab: &Lab<'_>,
    frame: u64,
    tier: Tier,
) -> Result<(Vec<[f32; 4]>, Vec<f32>), String> {
    let s = lab.setup;
    let ctx = lab.context;
    let d = &s.device;
    let original = rgba(d, ctx, &s.original.texture)?;
    let ambient = rgba(d, ctx, &s.ambient.texture)?;
    let pixels = rgba(d, ctx, &s.consumer)?;
    let selected = rgba(d, ctx, arena_texture(s, 7)?)?;
    ensure(
        fixed(&original, COLOR) && fixed(&ambient, LIGHT) && exact(&pixels, &selected),
        "AO original/ambient/consumer actual bytes mismatch",
    )?;
    let NativeView::Depth { texture, .. } = s.arena.view(s.tickets[0]).map_err(err)?.native else {
        return Err("AO depth view missing".into());
    };
    let depth = capture::read::<1>(d, ctx, texture, DXGI_FORMAT_R32_TYPELESS)
        .map_err(err)?
        .into_iter()
        .map(|p| p[0])
        .collect::<Vec<_>>();
    let normals = rgba(d, ctx, arena_texture(s, 1)?)?;
    ensure(
        depth.len() == PIXELS && normals.len() == PIXELS && pixels.len() == PIXELS,
        "AO actual native pixel extent mismatch",
    )?;
    let f = make_frame_quality(s.epoch, frame, STRENGTH, quality(tier)?).map_err(err)?;
    let surface = ao::Surface {
        depth: &depth,
        normals: &normals,
    };
    let mut contact = 0usize;
    for (i, pixel) in pixels.iter().enumerate() {
        let x = i % W as usize;
        let y = i / W as usize;
        let sky = y < 3;
        let caster = (12..=17).contains(&x) && (8..=18).contains(&y);
        let expected_normal: [f32; 4] = if sky { [0.; 4] } else { [0., 0., -1., 1.] };
        let z =
            f64::from(NEAR) / (1. - f64::from(depth[i]) * (1. - f64::from(NEAR) / f64::from(FAR)));
        ensure(
            normals[i].map(f32::to_bits) == expected_normal.map(f32::to_bits)
                && if sky {
                    depth[i] == 1.
                } else {
                    (z - if caster { 3.45 } else { 4. }).abs() < 2e-4
                },
            "AO actual current depth/normal chart mismatch",
        )?;
        let sample = ao::reference(f, [x as u32, y as u32], surface).map_err(err)?;
        let wanted = std::array::from_fn::<_, 4, _>(|k| {
            if k == 3 {
                f64::from(COLOR[k])
            } else {
                f64::from(COLOR[k]) - f64::from(LIGHT[k]) * (1. - sample.visibility)
            }
        });
        ensure(
            pixel
                .iter()
                .zip(wanted)
                .all(|(&a, b)| (f64::from(a) - b).abs() <= 3e-4)
                && pixel[3].to_bits() == COLOR[3].to_bits()
                && (!sky || pixel.map(f32::to_bits) == COLOR.map(f32::to_bits)),
            "AO native selected-kernel f64 pixel mismatch",
        )?;
        if pixel[0] < COLOR[0] - 0.0001 {
            contact += 1;
        }
    }
    ensure(contact > 0, "AO native result unexpectedly neutral")?;
    health(d)?;
    Ok((pixels, depth))
}
fn off(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    options: Options,
    out: &mut impl Write,
) -> Result<Receipt, String> {
    // No AO program, SRV view, arena, CB, query ring or dispatch in this mode.
    let original = f4_texture(device, Some(COLOR)).map_err(err)?;
    let consumer = f4_texture(device, None).map_err(err)?;
    ensure(
        !same(&original, &consumer).map_err(err)?,
        "AO OFF native alias",
    )?;
    let bytes = texture_bytes(device, &original, D3D11_BIND_SHADER_RESOURCE.0 as u32)?
        + texture_bytes(device, &consumer, 0)?;
    ensure(bytes == OFF_BYTES, "AO OFF working set mismatch")?;
    writeln!(out,"GGE_AO_BUDGET_SCOPE,off,working_set_bytes={bytes},limit_bytes={},diagnostic_staging_limit_excluded_bytes={DIAGNOSTIC_STAGING_BYTES},two_native_textures_no_ao_program",options.working_set_limit).map_err(err)?;
    let before = rgba(device, ctx, &original)?;
    ensure(
        fixed(&before, COLOR),
        "AO OFF actual original preflight mismatch",
    )?;
    let start = Instant::now();
    for frame in 1..=options.frames {
        pace(start, frame)?;
        health(device)?;
        unsafe {
            ctx.CopyResource(&consumer, &original);
            ctx.Flush();
        }
        health(device)?;
        writeln!(out,"GGE_AO_BUDGET_ORIGINAL,{frame},unmeasured,owner_copy=1,optional_dispatches=0,optional_draws=0").map_err(err)?;
    }
    let source = rgba(device, ctx, &original)?;
    let final_pixels = rgba(device, ctx, &consumer)?;
    ensure(
        exact(&source, &before) && exact(&source, &final_pixels),
        "AO OFF changed actual original",
    )?;
    ensure(start.elapsed() < DEADLINE, "AO budget cooperative deadline")?;
    health(device)?;
    Ok(Receipt {
        frames: options.frames,
        active_tier: None,
        quality_revision: 0,
        draws: 0,
        dispatches: 0,
        owner_copies: options.frames,
        working_set_bytes: bytes,
        adopted: 0,
        refused: 0,
        valid_aggregate: 0,
        unresolved: 0,
        software_holds: 0,
        final_pixels,
        final_depth: None,
    })
}

#[derive(Default)]
struct Counts {
    valid: u64,
    software_holds: u64,
    adopted: u64,
    refused: u64,
}
fn policy(
    out: &mut impl Write,
    frame: NonZeroU64,
    receipt: PolicyReceipt,
    calibrated: bool,
    settings: Settings,
    adapter: Adapter,
    counts: &mut Counts,
) -> Result<(), String> {
    match receipt {
        PolicyReceipt::Observed(Ok(observation)) if observation.frame == frame => {
            match observation.decision {
                Decision::Hold(hold) => {
                    if hold == Hold::SoftwareAdapter {
                        counts.software_holds += 1;
                    }
                    writeln!(out, "GGE_AO_BUDGET_POLICY,{frame},Hold,{hold:?}").map_err(err)
                }
                Decision::Propose(p) => {
                    ensure(
                        settings.mode == Mode::Adaptive
                            && adapter == Adapter::Hardware
                            && p.evidence_frame() == frame,
                        "AO unauthorized proposal",
                    )?;
                    if matches!(p.cause(), Cause::GpuOverBudget | Cause::SustainedHeadroom) {
                        ensure(
                            calibrated,
                            "AO timing proposal without admitted calibrated sample",
                        )?;
                    }
                    writeln!(
                        out,
                        "GGE_AO_BUDGET_POLICY,{frame},Proposed,{},{:?},{:?}",
                        p.serial(),
                        p.target(),
                        p.cause()
                    )
                    .map_err(err)
                }
            }
        }
        PolicyReceipt::Suppressed(Suppression::CorrelationLost) => {
            Err("AO query correlation lost".into())
        }
        PolicyReceipt::Suppressed(reason) => {
            writeln!(out, "GGE_AO_BUDGET_POLICY,{frame},Suppressed,{reason:?}").map_err(err)
        }
        PolicyReceipt::Observed(Err(e)) => Err(err(e)),
        _ => Err("AO policy frame mismatch".into()),
    }
}
fn poll(
    out: &mut impl Write,
    result: PollResult,
    settings: Settings,
    adapter: Adapter,
    counts: &mut Counts,
) -> Result<(), String> {
    match result {
        PollResult::Empty => Ok(()),
        PollResult::Pending { state, frame } => writeln!(
            out,
            "GGE_AO_BUDGET_TIMING,{frame},{},{:?},pending,,,,",
            state.quality_revision, state.active_tier
        )
        .map_err(err),
        PollResult::Completed(receipt) => {
            let frame = receipt.frame;
            ensure(
                receipt.owner_completion == OwnerCompletion::Submitted
                    && receipt.state.adapter == adapter,
                "AO timed result not actual submitted owner",
            )?;
            let calibrated = match receipt.raw {
                Poll::Ready(sample) if sample.frame == frame.get() => {
                    let ns = sample
                        .elapsed_ns()
                        .ok_or("invalid AO calibrated interval")?;
                    counts.valid += 1;
                    writeln!(
                        out,
                        "GGE_AO_BUDGET_TIMING,{frame},{},{:?},valid,{},{},{},{ns}",
                        receipt.state.quality_revision,
                        receipt.state.active_tier,
                        sample.start_tick,
                        sample.end_tick,
                        sample.frequency_hz
                    )
                    .map_err(err)?;
                    true
                }
                Poll::Discarded { frame: raw, reason } if raw == frame.get() => {
                    writeln!(
                        out,
                        "GGE_AO_BUDGET_TIMING,{frame},{},{:?},discarded_{reason:?},,,,",
                        receipt.state.quality_revision, receipt.state.active_tier
                    )
                    .map_err(err)?;
                    false
                }
                _ => return Err("AO timed result frame/status mismatch".into()),
            };
            policy(
                out,
                frame,
                receipt.policy,
                calibrated,
                settings,
                adapter,
                counts,
            )
        }
        PollResult::CorrelationLost => Err("AO query correlation lost".into()),
        PollResult::NativeUnavailable { hresult, abandoned } => writeln!(
            out,
            "GGE_AO_BUDGET_QUERY_UNAVAILABLE,native,{hresult},{abandoned}"
        )
        .map_err(err),
        PollResult::UnavailableAtSetup(reason) => {
            writeln!(out, "GGE_AO_BUDGET_QUERY_UNAVAILABLE,setup,{reason:?}").map_err(err)
        }
        PollResult::Quarantined => {
            writeln!(out, "GGE_AO_BUDGET_QUERY_UNAVAILABLE,quarantined").map_err(err)
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Boundary {
    Warmup,
    Measured,
    Applied,
    RefusedRate,
    RefusedMemory,
}
fn active(
    lab: &mut Lab<'_>,
    options: Options,
    settings: Settings,
    adapter: Adapter,
    out: &mut impl Write,
) -> Result<Receipt, String> {
    ensure(
        lab.last.is_none()
            && lab.runtime_session.is_none()
            && lab.session.is_none()
            && lab.counts() == (0, 0)
            && !lab.poisoned,
        "AO budget requires a fresh exact owned graph",
    )?;
    let logical = active_bytes(lab.setup)?;
    ensure(
        logical <= options.working_set_limit.get(),
        "AO actual working set exceeds cap",
    )?;
    let e = lab.setup.epoch;
    let mut state = StateKey {
        device_epoch: n(e.device_generation)?,
        graph_generation: n(e.resource_generation)?,
        config_revision: 0,
        quality_revision: 0,
        adapter,
        active_tier: if settings.mode == Mode::Manual {
            settings.requested_tier
        } else {
            Tier::Performance
        },
    };
    let ctx = lab.context;
    let setup = lab.setup;
    let device = &setup.device;
    writeln!(out,"GGE_AO_BUDGET_SCOPE,active,{:?},requested={:?},target_ns={},working_set_bytes={logical},limit_bytes={},diagnostic_staging_limit_excluded_bytes={DIAGNOSTIC_STAGING_BYTES},device_generation={},graph_generation={},local_config_revision=0,bundle_manifest_sha256={},scope=cb_upload_geometry_gather_resolve_composite_consumer_copy,flush_after_end,no_ipc_no_fps",
        settings.mode,settings.requested_tier,settings.target_gpu_ns,options.working_set_limit,state.device_epoch,state.graph_generation,lab.bundle_manifest_sha256()).map_err(err)?;
    let mut budget = None;
    let mut counts = Counts::default();
    let start = Instant::now();
    let mut last_change = start;
    let route = AoRoute::Active { strength: STRENGTH };
    for frame in 1..=options.frames {
        pace(start, frame)?;
        let id = n(frame)?;
        if frame == WARMUP + 1 {
            // Actual completed warmup; once-only ring setup before measured work.
            budget = Some(
                unsafe { OwnedBudget::new(ctx, SLOTS, settings, state, Some(n(WARMUP)?)) }
                    .map_err(err)?,
            );
        }
        if let Some(b) = &mut budget {
            poll(out, b.poll_once(), settings, adapter, &mut counts)?;
            ensure(
                b.controller().active() == state && !b.controller().needs_reconcile(),
                "AO owner state not reconciled",
            )?;
        }
        let proposal = budget.as_ref().and_then(|b| b.controller().pending());
        let (boundary, next) = if let Some(p) = proposal {
            ensure(
                p.prior() == state
                    && p.evidence_frame() < id
                    && settings.mode == Mode::Adaptive
                    && adapter == Adapter::Hardware,
                "AO stale/foreign quality proposal",
            )?;
            if !matches!(p.cause(), Cause::GpuOverBudget | Cause::SustainedHeadroom) {
                (Boundary::RefusedMemory, state) // same fixed allocation footprint
            } else if last_change.elapsed() < CHANGE_INTERVAL {
                (Boundary::RefusedRate, state)
            } else {
                quality(p.target())?;
                (
                    Boundary::Applied,
                    StateKey {
                        active_tier: p.target(),
                        quality_revision: state
                            .quality_revision
                            .checked_add(1)
                            .ok_or("AO quality revision exhausted")?,
                        ..state
                    },
                )
            }
        } else if frame <= WARMUP {
            (Boundary::Warmup, state)
        } else {
            (Boundary::Measured, state)
        };
        let selected = quality(next.active_tier)?;
        let before = lab.counts();
        let query = if boundary == Boundary::Measured {
            let b = budget
                .as_mut()
                .ok_or("AO missing same-context aggregate owner")?;
            let memory = if adapter == Adapter::Hardware {
                // Actual same-state LOCAL process observation, outside measured commands.
                Some(b.sample_memory(state, id, Some(logical)).map_err(err)?)
            } else {
                None
            };
            let process = memory.map(|m| m.process());
            // Same exclusive owner/context. The aggregate includes actual CB
            // upload and graph+consumer copy; the legacy owner Flush is deferred
            // until the query End. Never await timing readiness or read back here.
            let result = unsafe {
                b.record_scope(state, id, memory, |actual| {
                    if !std::ptr::eq(actual, ctx) {
                        return Err(Error::Foreign);
                    }
                    lab.render_quality(frame, route, selected, false)
                })
            }
            .map_err(err)?;
            ensure(
                result.render.map_err(err)? == route
                    && result.completion == OwnerCompletion::Submitted,
                "AO aggregate owner submission failed",
            )?;
            unsafe { ctx.Flush() };
            health(device)?;
            match process {
                Some(ProcessMemoryRead::Reported(p)) => writeln!(
                    out,
                    "GGE_AO_BUDGET_MEMORY,{id},reported,{},{}",
                    p.usage_bytes, p.budget_bytes
                )
                .map_err(err)?,
                Some(ProcessMemoryRead::UnavailableNative(hr)) => {
                    writeln!(out, "GGE_AO_BUDGET_MEMORY,{id},native_unavailable_{hr},,")
                        .map_err(err)?
                }
                Some(ProcessMemoryRead::UnavailableZeroBudget) => {
                    writeln!(out, "GGE_AO_BUDGET_MEMORY,{id},zero_budget,,").map_err(err)?
                }
                None => writeln!(out, "GGE_AO_BUDGET_MEMORY,{id},software_unavailable,,")
                    .map_err(err)?,
            }
            if let Some(receipt) = result.immediate_policy {
                policy(out, id, receipt, false, settings, adapter, &mut counts)?;
            }
            Some(result.query)
        } else {
            // Actual unmeasured warmup/transition/refusal, including consumer
            // health and owner Flush. Never retag an old queued measurement.
            ensure(
                lab.render_quality(frame, route, selected, true)
                    .map_err(err)?
                    == route,
                "AO owner route mismatch",
            )?;
            None
        };
        ensure(
            lab.counts() == (before.0 + 3, before.1 + 1),
            "AO native dispatch/draw count mismatch",
        )?;
        health(device)?;
        if let Some(p) = proposal {
            let b = budget.as_mut().ok_or("AO missing proposal owner")?;
            let settlement = if boundary == Boundary::Applied {
                Settlement::Applied {
                    actual: next,
                    frame: id,
                }
            } else {
                Settlement::RefusedUnchanged {
                    actual: state,
                    frame: id,
                }
            };
            let settled = unsafe { b.settle(p, settlement) }.map_err(err)?;
            match (boundary, settled) {
                (Boundary::Applied, Settled::Adopted) => {
                    state = next;
                    last_change = Instant::now();
                    counts.adopted += 1;
                }
                (Boundary::RefusedMemory | Boundary::RefusedRate, Settled::Unchanged) => {
                    counts.refused += 1
                }
                _ => return Err("AO proposal settlement did not match actual owner state".into()),
            }
            writeln!(
                out,
                "GGE_AO_BUDGET_SETTLEMENT,{id},{},{boundary:?},{settled:?}",
                p.serial()
            )
            .map_err(err)?;
        }
        let [dirs, rings] = selected.kernel();
        writeln!(out,"GGE_AO_BUDGET_FRAME,{id},quality_revision={},tier={:?},kernel={dirs}x{rings},{boundary:?},query={query:?},dispatches=3,draws=1,owner_copy=1,history=cold",
            state.quality_revision,state.active_tier).map_err(err)?;
        ensure(
            query != Some(QuerySubmission::SkippedDuplicateOrOlder),
            "AO query submission replay",
        )?;
    }
    // Bounded control-path collection only after all actual frames. No new
    // actuator boundary here, so teardown proposals are never applied.
    let b = budget.as_mut().ok_or("AO missing measured scope")?;
    let until = Instant::now() + Duration::from_millis(100);
    while b.pending_count() != 0 && Instant::now() < until {
        poll(out, b.poll_once(), settings, adapter, &mut counts)?;
        if b.pending_count() != 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let unresolved = b.pending_count();
    if let Some(p) = b.controller().pending() {
        writeln!(
            out,
            "GGE_AO_BUDGET_UNSETTLED,{},no_later_owner_boundary",
            p.serial()
        )
        .map_err(err)?;
    }
    drop(budget);
    ensure(start.elapsed() < DEADLINE, "AO budget cooperative deadline")?;
    let (final_pixels, depth) = native_pixels(lab, options.frames, state.active_tier)?;
    let (dispatches, draws) = lab.counts();
    ensure(
        dispatches == options.frames * 3 && draws == options.frames,
        "AO final actual counts mismatch",
    )?;
    ensure(active_bytes(lab.setup)? == logical, "AO working-set drift")?;
    ensure(start.elapsed() < DEADLINE, "AO budget cooperative deadline")?;
    Ok(Receipt {
        frames: options.frames,
        active_tier: Some(state.active_tier),
        quality_revision: state.quality_revision,
        draws,
        dispatches,
        owner_copies: options.frames,
        working_set_bytes: logical,
        adopted: counts.adopted,
        refused: counts.refused,
        valid_aggregate: counts.valid,
        unresolved,
        software_holds: counts.software_holds,
        final_pixels,
        final_depth: Some(depth),
    })
}

/// Explicit standalone local owner, no game/IPC or arbitrary adapter selection.
/// The optional bundle is the existing trusted first-party development bundle.
pub fn run(
    options: Options,
    bundle: Option<&Path>,
    out: &mut impl Write,
) -> Result<Receipt, String> {
    validate(options, bundle)?;
    let mut session = DeviceSession::<()>::new().map_err(err)?;
    let ticket = session
        .start_with(options.driver, |_, _| Ok::<(), String>(()))
        .map_err(err)?;
    let adapter = match options.driver {
        Driver::Hardware => Adapter::Hardware,
        Driver::Warp => Adapter::Warp,
    };
    let backend = match adapter {
        Adapter::Hardware => Backend::Hardware,
        Adapter::Warp => Backend::Warp,
    };
    let result=session.with_current(ticket,|_,device,ctx| {
        let evidence=describe_adapter(device,backend).map_err(err)?;
        let m=evidence.metadata();
        writeln!(out,"GGE_AO_BUDGET_ADAPTER,driver={},feature_level={},software={},vendor_id={:04x},device_id={:04x}",
            backend.as_str(),m.feature_level.as_str(),m.software,m.vendor_id,m.device_id).map_err(err)?;
        match options.workload {
            Workload::Off=>off(device,ctx,options,out),
            Workload::Active{mode,requested,target_ns}=>{
                let mut setup=unsafe {Setup::new(device,ticket.generation(),bundle.ok_or("missing AO bundle")?)}.map_err(err)?;
                let mut lab=unsafe {setup.attach(ctx)}.map_err(err)?;
                active(&mut lab,options,Settings {enabled:true,mode,requested_tier:requested,target_gpu_ns:target_ns,
                    max_owned_logical_bytes:options.working_set_limit},adapter,out)
            }
        }
    });
    let observed = session.check_health(ticket);
    session.shutdown();
    let r = result.map_err(err)??;
    ensure(
        matches!(observed.map_err(err)?, NativeOutcome::Forward(_)),
        "AO actual device retired",
    )?;
    writeln!(out,"GGE_AO_BUDGET_DONE,frames={},active_tier={:?},quality_revision={},draws={},dispatches={},owner_copies={},working_set_bytes={},adopted={},refused={},valid_aggregate={},unresolved={},software_holds={},pixels=verified,no_game_no_fps_no_physical_vram",
        r.frames,r.active_tier,r.quality_revision,r.draws,r.dispatches,r.owner_copies,r.working_set_bytes,r.adopted,r.refused,r.valid_aggregate,r.unresolved,r.software_holds).map_err(err)?;
    Ok(r)
}
