//! Explicit standalone adaptive view-cloud owner. Only this mode has an aggregate
//! timer; it never creates the existing split march/resolve query rings.
use super::{Image, Lab, Observed, Tex, WorkTiming, checked, cloud_scene, validate};
use crate::{CloudBudgetMode, CloudBudgetOptions};
use gge_core::adaptive_budget::{
    Adapter, Cause, Decision, Mode, Proposal, Settings, Settled, Settlement, StateKey, Tier,
};
use gge_profiler::{
    Poll, Submission,
    owned_budget::{OwnedBudget, OwnerCompletion, PolicyReceipt, PollResult, ProcessMemoryRead},
};
use gge_shader_pack::cloud::temporal::{CoveredFrame, History, Quality};
use std::{
    fmt::Write,
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{Win32::Graphics::Direct3D11::*, core::Interface};

const WARMUP: u64 = 8;
const CHANGE_INTERVAL: Duration = Duration::from_secs(1);
const SLOTS: usize = 8;
const OWNER_PERIOD: Duration = Duration::from_nanos(33_333_333);

fn n(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).expect("positive bounded owner identity")
}
fn tier(quality: Quality) -> Tier {
    match quality {
        Quality::Low => Tier::Performance,
        Quality::Balanced => Tier::Balanced,
        Quality::High => Tier::Quality,
    }
}
fn quality(tier: Tier) -> Result<Quality, String> {
    match tier {
        Tier::Performance => Ok(Quality::Low),
        Tier::Balanced => Ok(Quality::Balanced),
        Tier::Quality => Ok(Quality::High),
        Tier::Ultra => Err("cloud has no qualified Ultra actuator".into()),
    }
}
fn error(e: impl std::fmt::Debug) -> String {
    format!("owned cloud budget: {e:?}")
}

// Exact logical allocation descriptions, NOT process, resident or physical VRAM.
// Input source/ray/staging (3), cloud scratch/color/diagnostics/history (8),
// distinct owner consumer (1), and the unchanged 144/112-byte constant buffers.
// The march step count does not resize or free any of these resources.
fn planned_bytes(extent: [u32; 2]) -> u64 {
    u64::from(extent[0]) * u64::from(extent[1]) * 16 * 12 + 144 + 112
}

fn copy_to_consumer(
    ctx: &ID3D11DeviceContext,
    device: &ID3D11Device,
    consumer: &ID3D11Texture2D,
    output: &ID3D11Texture2D,
) -> Result<(), String> {
    if consumer.as_raw() == output.as_raw() {
        return Err("cloud consumer aliases submitted output".into());
    }
    // SAFETY: single private context and distinct, same-extent, same-format,
    // single-mip F4 textures allocated by this owner. The two passes have
    // unbound every used SRV/UAV. No readback, wait or forced Flush here.
    unsafe { ctx.CopyResource(consumer, output) };
    checked("cloud adaptive consumer device status", unsafe {
        device.GetDeviceRemovedReason()
    })
}

struct Work<'a, 'ctx> {
    ctx: &'ctx ID3D11DeviceContext,
    device: &'ctx ID3D11Device,
    consumer: &'a ID3D11Texture2D,
    budget: Option<&'a mut OwnedBudget<'ctx>>,
    state: StateKey,
    sequence: NonZeroU64,
    logical: u64,
    query: Option<Submission>,
    immediate: Option<PolicyReceipt>,
    memory: Option<ProcessMemoryRead>,
    copied: bool,
}
impl WorkTiming for Work<'_, '_> {
    fn admit_frame(&self, frame: u64) -> Result<(), String> {
        if self.sequence.get() != frame || self.copied {
            Err("cloud budget scope does not own this frame".into())
        } else {
            Ok(())
        }
    }
    fn poll_frame(&mut self) -> Result<(), String> {
        // The owner polls once *before* selecting its next actual frame.
        Ok(())
    }
    fn original(&mut self, frame: u64, source: &ID3D11Texture2D) -> Result<(), String> {
        self.admit_frame(frame)?;
        if self.budget.is_some() {
            return Err("unexpected bypass of active timed cloud scope".into());
        }
        copy_to_consumer(self.ctx, self.device, self.consumer, source)?;
        self.copied = true;
        Ok(())
    }
    fn passes(
        &mut self,
        frame: u64,
        output: &ID3D11Texture2D,
        march: impl FnOnce() -> Result<(), String>,
        resolve: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.admit_frame(frame)?;
        let device = self.device;
        let consumer = self.consumer;
        let submit = |ctx: &ID3D11DeviceContext| {
            march()?;
            resolve()?;
            copy_to_consumer(ctx, device, consumer, output)
        };
        if let Some(budget) = self.budget.as_deref_mut() {
            // Explicit lab control-path observation after admission/uploads and
            // before the interval, never a guess at resident GGE memory. Missing
            // native process budget remains missing; it cannot grant upscale.
            let memory = budget
                .sample_memory(self.state, self.sequence, Some(self.logical))
                .map_err(error)?;
            self.memory = Some(memory.process());
            // SAFETY: the owner exclusively owns this ordinary same-thread
            // immediate context for the entire run. No other disjoint ring is
            // ever created. Both real passes and the explicit output consumer
            // copy are the complete intended aggregate scope. No alias loans,
            // readback, wait, or nested profiling inside the callback.
            let result =
                unsafe { budget.record_scope(self.state, self.sequence, Some(memory), submit) }
                    .map_err(error)?;
            self.query = Some(result.query);
            self.immediate = result.immediate_policy;
            result.render?;
            if result.completion != OwnerCompletion::Submitted {
                return Err(error(result.completion));
            }
        } else {
            // Warmup, or a separately admitted transition/refusal boundary:
            // never retag an interval from the preceding quality revision.
            submit(self.ctx)?;
        }
        self.copied = true;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Boundary {
    Off,
    Warmup,
    Measured,
    Applied,
    RefusedRate,
    RefusedMemory,
}

fn select_boundary(
    proposal: Proposal,
    state: StateKey,
    sequence: NonZeroU64,
    last_change: Option<Instant>,
) -> Result<(Boundary, StateKey), String> {
    if proposal.prior() != state
        || proposal.evidence_frame() >= sequence
        || state.adapter != Adapter::Hardware
    {
        return Err("foreign or stale cloud quality proposal".into());
    }
    // Lowering sample steps cannot relieve this lab's fixed allocation
    // footprint. Do not pretend a memory-driven proposal is a VRAM saving.
    if !matches!(
        proposal.cause(),
        Cause::GpuOverBudget | Cause::SustainedHeadroom
    ) {
        return Ok((Boundary::RefusedMemory, state));
    }
    if last_change.is_some_and(|last| last.elapsed() < CHANGE_INTERVAL) {
        return Ok((Boundary::RefusedRate, state));
    }
    quality(proposal.target())?;
    let revision = state
        .quality_revision
        .checked_add(1)
        .ok_or("cloud quality revision exhausted")?;
    Ok((
        Boundary::Applied,
        StateKey {
            active_tier: proposal.target(),
            quality_revision: revision,
            ..state
        },
    ))
}

fn append_poll(out: &mut String, result: PollResult, valid: &mut u64) -> Result<(), String> {
    match result {
        PollResult::Completed(receipt) => {
            let frame = receipt.frame.get();
            let revision = receipt.state.quality_revision;
            let steps = quality(receipt.state.active_tier)?.steps();
            match receipt.raw {
                Poll::Ready(sample) if receipt.owner_completion == OwnerCompletion::Submitted => {
                    let ns = sample.elapsed_ns().ok_or("invalid calibrated aggregate")?;
                    if sample.frame != frame {
                        return Err("cloud budget receipt frame mismatch".into());
                    }
                    *valid += 1;
                    writeln!(
                        out,
                        "GGE_CLOUD_ADAPT_TIMING,{frame},{revision},{steps},valid,{},{},{},{ns}",
                        sample.start_tick, sample.end_tick, sample.frequency_hz,
                    )
                    .map_err(error)?;
                }
                Poll::Discarded { reason, .. } => {
                    writeln!(
                        out,
                        "GGE_CLOUD_ADAPT_TIMING,{frame},{revision},{steps},discarded_{reason:?},,,,"
                    )
                    .map_err(error)?;
                }
                _ => return Err("unexpected terminal cloud aggregate".into()),
            }
            append_policy(out, frame, receipt.policy)
        }
        // Pending is not a terminal missing or measured-zero observation.
        PollResult::Pending { .. } | PollResult::Empty => Ok(()),
        other @ (PollResult::NativeUnavailable { .. }
        | PollResult::UnavailableAtSetup(_)
        | PollResult::Quarantined) => {
            writeln!(out, "GGE_CLOUD_ADAPT_QUERY_UNAVAILABLE,{other:?}").map_err(error)
        }
        PollResult::CorrelationLost => Err("cloud aggregate lost exact owner correlation".into()),
    }
}

fn append_policy(out: &mut String, frame: u64, receipt: PolicyReceipt) -> Result<(), String> {
    match receipt {
        PolicyReceipt::Observed(Ok(observation)) if observation.frame.get() == frame => {
            match observation.decision {
                Decision::Hold(hold) => {
                    writeln!(out, "GGE_CLOUD_ADAPT_POLICY,{frame},Hold,{hold:?}")
                }
                Decision::Propose(p) => writeln!(
                    out,
                    "GGE_CLOUD_ADAPT_POLICY,{frame},Proposed,{},{:?},{:?}",
                    p.serial(),
                    p.target(),
                    p.cause()
                ),
            }
            .map_err(error)
        }
        PolicyReceipt::Observed(Err(e)) => Err(error(e)),
        PolicyReceipt::Suppressed(reason) => {
            writeln!(out, "GGE_CLOUD_ADAPT_POLICY,{frame},Suppressed,{reason:?}").map_err(error)
        }
        _ => Err("cloud adaptive policy frame mismatch".into()),
    }
}

fn exact(a: &Image, b: &Image) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}

pub(super) fn run(
    lab: &mut Lab<'_>,
    options: CloudBudgetOptions,
    requested: Quality,
    software: bool,
) -> Result<String, String> {
    let enabled = options.mode != CloudBudgetMode::Off;
    let settings = Settings {
        enabled,
        mode: if options.mode == CloudBudgetMode::Adaptive {
            Mode::Adaptive
        } else {
            Mode::Manual
        },
        requested_tier: tier(requested),
        target_gpu_ns: options.target_ns,
        max_owned_logical_bytes: options.owned_limit,
    };
    let mut state = StateKey {
        device_epoch: n(1),
        graph_generation: n(1),
        config_revision: 0,
        quality_revision: 0,
        adapter: if software {
            Adapter::Warp
        } else {
            Adapter::Hardware
        },
        active_tier: tier(requested),
    };
    let extent = if software {
        cloud_scene::FIXTURE_EXTENT
    } else {
        cloud_scene::CAPTURE_EXTENT
    };
    let logical = planned_bytes(extent);
    if enabled && logical > settings.max_owned_logical_bytes.get() {
        return Err("cloud fixed logical allocation exceeds explicit cap".into());
    }
    // One fixed scene, extent, generation and consumer, not a moving-capture
    // benchmark. Only the validated native sample count changes. The first
    // actual active warmup allocates the Lab's private resources; every later
    // attempt reuses the same textures/programs/CBs, without readback in-loop.
    let scene = cloud_scene::scene(cloud_scene::frame(1, 1, 1, extent, requested, Some(35.)))?;
    let consumer = Tex::new(lab.device, extent, false, false)?;
    if consumer.evidence()?.extent != extent {
        return Err("cloud adaptive consumer extent mismatch".into());
    }
    let mut budget: Option<OwnedBudget<'_>> = None;
    let mut last_change = None;
    let mut previous = None;
    let mut valid = 0;
    let mut adopted = 0;
    let mut refused = 0;
    let mut out = String::with_capacity(options.frames as usize * 512);

    writeln!(
        out,
        "GGE_CLOUD_ADAPT_SCOPE,adapter={:?},mode={:?},target_ns={},owned_limit_bytes={},scope=two_passes_and_consumer_copy,owned_lab_not_benchmark",
        state.adapter, options.mode, settings.target_gpu_ns, settings.max_owned_logical_bytes
    )
    .map_err(error)?;
    let schedule_start = Instant::now();
    for sequence in 1..=options.frames {
        // Explicit standalone producer cadence (not presentation or measured
        // FPS). Deliberately independent of query readiness/ring capacity.
        let scheduled = schedule_start + OWNER_PERIOD * (sequence - 1) as u32;
        if let Some(wait) = scheduled.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        let id = n(sequence);
        if enabled && sequence > WARMUP && budget.is_none() {
            // SAFETY: actual selected owned serialized context and completed
            // warmup owner frame; no other timestamp ring exists in this mode.
            budget = Some(
                unsafe { OwnedBudget::new(lab.ctx, SLOTS, settings, state, Some(n(sequence - 1))) }
                    .map_err(error)?,
            );
        }
        if let Some(budget) = &mut budget {
            append_poll(&mut out, budget.poll_once(), &mut valid)?;
            if budget.controller().active() != state || budget.controller().needs_reconcile() {
                return Err("cloud budget owner state not reconciled".into());
            }
        }
        let proposal = budget.as_ref().and_then(|b| b.controller().pending());
        let (boundary, next) = if let Some(p) = proposal {
            select_boundary(p, state, id, last_change)?
        } else if !enabled {
            (Boundary::Off, state)
        } else if sequence <= WARMUP {
            (Boundary::Warmup, state)
        } else {
            (Boundary::Measured, state)
        };
        let chosen = quality(next.active_tier)?;
        let frame = cloud_scene::frame(sequence, 1, 1, extent, chosen, Some(35.));
        let before = lab.dispatches;
        let mut work = Work {
            ctx: lab.ctx,
            device: lab.device,
            consumer: &consumer.tex,
            budget: if boundary == Boundary::Measured {
                budget.as_mut()
            } else {
                None
            },
            state: next,
            sequence: id,
            logical,
            query: None,
            immediate: None,
            memory: None,
            copied: false,
        };
        let receipt = lab.render_with(enabled, CoveredFrame::full(frame), &scene, &mut work)?;
        if !work.copied {
            return Err("cloud adaptive missing actual consumer".into());
        }
        // This headless owner has no Present. Submit the real consumer work
        // on every accepted boundary, independent of query status; never
        // Flush inside an interval or to gain a slot/wait for a query.
        unsafe { lab.ctx.Flush() };
        checked("cloud adaptive submitted device status", unsafe {
            lab.device.GetDeviceRemovedReason()
        })?;
        let history = if enabled {
            let plan = receipt.plan.ok_or("cloud adaptive unexpectedly bypassed")?;
            let expected = if sequence == 1 {
                History::NoPrevious
            } else if boundary == Boundary::Applied {
                History::Settings
            } else {
                History::Reproject
            };
            if plan.current() != CoveredFrame::full(frame)
                || plan.history() != expected
                || plan.previous().is_some() != (expected == History::Reproject)
                || lab.previous != Some(plan.current())
                || lab.dispatches - before != 2
            {
                return Err("cloud adaptive exact native quality/history mismatch".into());
            }
            Some(expected)
        } else {
            if receipt.plan.is_some()
                || lab.previous.is_some()
                || lab.resources.is_some()
                || lab.inputs.as_ref().is_none_or(|i| i.rays.is_some())
                || lab.dispatches != before
                || work.query.is_some()
            {
                return Err("cloud adaptive OFF acquired optional work".into());
            }
            None
        };
        // Query/observation logging is outside the actual aggregate callback.
        if let Some(memory) = work.memory {
            match memory {
                ProcessMemoryRead::Reported(m) => writeln!(
                    out,
                    "GGE_CLOUD_ADAPT_MEMORY,{sequence},{logical},reported,{},{}",
                    m.usage_bytes, m.budget_bytes
                ),
                m => writeln!(out, "GGE_CLOUD_ADAPT_MEMORY,{sequence},{logical},{m:?},,"),
            }
            .map_err(error)?;
        }
        if let Some(immediate) = work.immediate {
            append_policy(&mut out, sequence, immediate)?;
        }
        let query = work.query;
        // The actual new quality was submitted AND accepted by the distinct
        // consumer/health check above. Only now can the owner settle its permit.
        if let Some(p) = proposal {
            let b = budget.as_mut().ok_or("missing cloud proposal owner")?;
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
            // SAFETY: serial exact actual successful owner boundary, newer
            // than every previous attempted timed frame; no query retagging.
            let settled = unsafe { b.settle(p, settlement) }.map_err(error)?;
            if boundary == Boundary::Applied && settled == Settled::Adopted {
                state = next;
                last_change = Some(Instant::now());
                adopted += 1;
            } else if boundary != Boundary::Applied && settled == Settled::Unchanged {
                refused += 1;
            } else {
                return Err("cloud proposal did not settle exact actual state".into());
            }
            writeln!(
                out,
                "GGE_CLOUD_ADAPT_SETTLEMENT,{sequence},{},{boundary:?},{settled:?}",
                p.serial()
            )
            .map_err(error)?;
        }
        writeln!(
            out,
            "GGE_CLOUD_ADAPT_FRAME,{sequence},{},{},{boundary:?},{},{},{query:?}",
            chosen.steps(),
            state.quality_revision,
            history.map_or("Original", |h| match h {
                History::NoPrevious => "NoPrevious",
                History::Settings => "Settings",
                _ => "Reproject",
            }),
            lab.dispatches - before,
        )
        .map_err(error)?;
        previous = Some(receipt);
    }

    // Only after the last actual owner boundary, independent of adaptation:
    // drain a bounded number of pending diagnostics, never wait for a slot
    // on the render path. A teardown proposal has no later actual frame and
    // is explicitly not adopted.
    let mut unresolved = 0;
    if let Some(budget) = &mut budget {
        if budget.pending_count() != 0 {
            // SAFETY: no active interval or owner submission remains.
            unsafe { lab.ctx.Flush() };
            let deadline = Instant::now() + Duration::from_millis(100);
            while budget.pending_count() != 0 && Instant::now() < deadline {
                append_poll(&mut out, budget.poll_once(), &mut valid)?;
                if budget.pending_count() != 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        unresolved = budget.pending_count();
        if let Some(p) = budget.controller().pending() {
            writeln!(
                out,
                "GGE_CLOUD_ADAPT_UNSETTLED,{},no_later_owner_boundary",
                p.serial()
            )
            .map_err(error)?;
        }
    }
    // A real native final output and its distinct actual consumer, plus the
    // independent existing f64 march/resolve oracle. No render-path readback.
    let receipt = previous.ok_or("no owned cloud budget frame")?;
    let consumed = lab.read(&consumer.tex)?;
    let source = lab.read(
        &lab.inputs
            .as_ref()
            .ok_or("missing producer")?
            .background
            .tex,
    )?;
    if !exact(&source, &scene.source) || !exact(&consumed, &lab.read(&receipt.texture)?) {
        return Err("cloud adaptive actual producer/consumer bytes disagree".into());
    }
    if let Some(plan) = receipt.plan {
        let rays = lab.read(&lab.inputs.as_ref().ok_or("missing producer")?.rays()?.tex)?;
        if !exact(&rays, &scene.ray_pixels) {
            return Err("cloud adaptive actual ray producer bytes disagree".into());
        }
        let resources = lab.resources.as_ref().ok_or("missing cloud scratch")?;
        let old = if plan.previous().is_some() {
            Some(Observed {
                composite: Vec::new(),
                fresh_composite: Vec::new(),
                fresh: Vec::new(),
                geometry: lab.read(&resources.geometry[1 - receipt.slot].tex)?,
                resolved: lab.read(&resources.resolved[1 - receipt.slot].tex)?,
                diagnostic: Vec::new(),
            })
        } else {
            None
        };
        validate(plan, &scene, &lab.read_active(&receipt)?, old.as_ref())?;
    } else if !exact(&source, &consumed) {
        return Err("cloud adaptive OFF changed original".into());
    }
    writeln!(
        out,
        "GGE_CLOUD_ADAPT_DONE,mode={:?},frames={},extent={}x{},requested_steps={},actual_steps={},quality_revision={},adopted={adopted},refused={refused},valid_aggregate={valid},unresolved={unresolved},pixels={},dispatches={},active_logical_plan_bytes={:?},no_game_no_fps",
        options.mode,options.frames,extent[0],extent[1],requested.steps(),quality(state.active_tier)?.steps(),
        state.quality_revision,consumed.len(),lab.dispatches,enabled.then_some(logical),
    )
    .map_err(error)?;
    Ok(out)
}
