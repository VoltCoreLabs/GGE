# P04.2 provisional adaptive budget policy

`gge_core::adaptive_budget` is a finite Rust decision policy, not a native GPU
recorder, game integration, performance claim or an implementation of a full
P04.2 release feature. It has no new dependencies, heap-backed per-frame
history, I/O, native handles, resource creation, shader dispatch or ability to
modify the user's stored preset. One finite explicit proposal can await its
actual owner settlement. It does not claim that a supplied observation really
came from native hardware.

## Data and authority boundaries

- A native recorder must provide a **single complete aggregate interval** around
  the explicitly owned GGE render scope at its actual submitted frame, with
  integer timestamp start/end and the same valid disjoint-query frequency. Do
  not add arbitrary per-effect intervals (GPU scheduling may overlap). Individual
  timings remain diagnostics, not substitutes for the aggregate evidence. No
  CPU/FPS estimate, synthetic WARP number, skipped pass or unqualified native
  result becomes hardware GPU evidence. Integer flooring preserves all u64 tick
  arithmetic in u128 nanoseconds; measured-zero interval and explicit unavailable
  statuses remain distinct. A zero-frequency or reversed interval is invalid.
- The owner binds observations to an exact device epoch, graph generation,
  config revision, independent active-quality revision, adapter kind and active
  tier. Frame numbers are nonzero strictly ordered submitted-frame identifiers,
  **not** actual Present IDs. Pending is nonterminal and cannot influence a
  decision; its eventual exact completion may still arrive. Replays, mismatched
  state, retired device/plan and out-of-order results refuse without changing
  the watermark. A gap or terminal invalid/unavailable interval breaks a timing
  streak; no missing value is fabricated as zero. A valid zero duration only
  means the supplied complete native interval was below tick resolution.
- `max_owned_logical_bytes` is the resource planner's explicit logical byte
  limit, not measured VRAM. `ProcessVideoMemory` is a separate reported actual
  DXGI-like *process total* usage/budget observation, never allocated GGE-only or
  per-effect VRAM. Logical limit and process budget pressure are checked and
  labelled separately. Upscaling requires both observations with qualified
  headroom; unknown/insufficient memory cannot authorize higher quality. Native
  allocation admission still has to enforce its own hard limits irrespective of
  this policy. No actual reduction in memory use is inferred from a proposal.
- Manual mode requires active tier exactly match explicit requested tier and
  never proposes automatic changes, even with high timings or memory pressure.
  Disabled state and WARP never propose either. In adaptive mode requested tier
  is a ceiling; lower active tier does not change user's requested preset.

## Deterministic bounded engineering choices (not a measured optimum)

- Fixed thresholds: strictly over 110% target for 3 adjacent terminal valid
  frames proposes one tier lower; strictly below 75% target for 30 adjacent
  terminal valid frames plus both memory observations each strictly below 75%
  of their own limit proposes one tier higher. Equality remains in the neutral
  band. Opposite/in-band/invalid evidence clears the relevant streak, counters
  saturate and cannot overflow. The minimum tier is Performance and maximum
  requested tier is never exceeded. Target range is the existing policy codec's
  bounded positive ns envelope (up to 1 s); owner performs checked conversion
  from the preset milliseconds and MiB, never rounds missing input to zero.
- An actual valid owner settlement starts a 120-frame cooldown. New ordinary
  timing proposals wait until strictly after that boundary; timing evidence may
  count during cooldown but must remain consecutive. Independently observed
  logical limit or process budget overrun can suggest one conservative downstep
  despite timing unavailability/cooldown; this is explicitly tagged pressure,
  not fictitious measured GPU timing or guarantee of memory savings. Floor with
  pressure is reported; no implicit changes in Manual/Off/WARP.
- The proposal binds a process-unique controller identity, monotonic ticket,
  exact prior plan/config/quality and evidence frame. No tier changes until
  exact owner `Applied` at a later actual successful submitted boundary with
  same device/config/adapter, the exact one-step requested target, nonrewinding
  graph generation and quality revision incremented by exactly one. A valid
  explicit `RefusedUnchanged` must observe the same active state at a newer
  boundary. Late/foreign/wrong acknowledgements cannot declare success. Unknown
  outcome requires actual owner reconciliation before a new proposal; timeout
  alone is not settlement. A pending owner action must settle before rebinding;
  explicit reset/reconfigure requires fresh owner observation and nonrewinding
  counters or new device epoch. Device and revision/serial exhaustion fail
  closed rather than wrapping. Actual native owner serializes all this with
  render graph application; no blind retries and no mutation by pure policy.

`cargo test --locked -p gge-core --all-targets` exercises deterministic integer
intervals, invalid/pending vs actual zero, gap/replay/foreign binding, hysteresis,
headroom and cooldown, strict manual/disabled/WARP, one-tier proposal/owner ACK,
uncertain/stale/foreign ticket refusal and fresh rebind. These are policy tests,
not real timing or FPS. Full P04.2 requires actual qualified P01.3 native/hardware
aggregate timing, accepted P04.1 AO native integration, actual owner transition
at the render boundary, verified resource/memory observations and physical QA.
