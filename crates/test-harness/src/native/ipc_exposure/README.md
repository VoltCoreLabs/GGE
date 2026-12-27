# Explicit owned G01 Auto exposure peer (no HUD)

Windows x64, opt-in standalone offscreen development lab:

```
cargo run --locked -p gge-test-harness -- --ipc-owned-exposure --warp
```

Without `--warp` this explicitly selects hardware D3D11 with no fallback.
The actual adapter's software flag must match the request. Stop with Ctrl+C.
This mode is mutually exclusive with baseline `--ipc-owned`, cloud, export,
window/offscreen-only and debug options. It uses the same fixed local
same-user/session named-pipe endpoint and rejects another live instance;
it does not modify the existing Manager UIA/baseline peer or the original
wire-v1 method/reply contracts.

The runtime first submits the original private synthetic HDR consumer before
starting the server. Existing checked v2 master/post gates select original or
Auto only. Active Neutral/legacy intent refuses before native work and gets
an actual Unavailable response without adopting its configuration/revision;
the unchanged prior accepted owner continues. All other effects remain
unavailable/unapplied to the game, including G01 in the protocol, which is not
a hardware or actual GTA capability receipt.

The reusable `owned_exposure` module verifies the existing embedded reference
and exposure DXBC (no runtime FXC), sets up fixed native shader/state/constants,
resources and checked COLD/WARM/OFF plans once. This no-HUD plan uses the
current original HDR -> 256-bin histogram -> next exposure meter -> ordinary
RGBA8 display-encoded export. The fixed synthetic adaptation step is not a
measured runtime delta. The existing actual separate-HUD test uses the same
immutable program and chart but still proves its own HUD composition and
lineage. Original bypass executes zero optional passes; configured optional
resources are retained for subsequent explicit requests, not allocated per frame.

Each successful owner submission verifies the sealed actual native graph epoch,
plan, submission, origin and current export identity. It copies into the distinct
same-format private F4 original consumer or RGBA8 active consumer, submits via
`Flush` and checks device health before runtime adoption. No view is retagged
across formats and no synchronous staging readback is done in the live loop.
Other native/consumer errors stop and retire the owner rather than reuse uncertain
history. Ctrl+C is observed between owner submissions and transport retains the existing bounded stop; no hard native-driver-call timeout is promised.
CPU submission timing is not display/GPU completion or FPS.

The existing serialized fixed-endpoint native harness test runs the new actual
WARP owner only after its baseline/restart children stop. It reuses the independent
G01 f64 oracle to check actual full consumer bytes outside the live callback,
exact COLD/WARM/OFF transitions, active Neutral refusal without revision/frame
adoption, previous config readback and successful cold restart. No extra competing
pipe fixture or new test scenarios are needed. Neither this lab nor the separate
HUD fixture establishes GTA, physical GPU timings, real PreUI/HUD admission or
production release readiness.

## Explicit finite timing capture

Add `--profile-active N` (canonical integer `1..32`, only legal with
`--ipc-owned-exposure`) for one bounded common G01 marker capture. Omitting the
option preserves the ordinary peer with no profiling queries or report.

The capture opens on the first actual Auto candidate, so initial idle original
frames cannot exhaust it before connection. It takes the first N **accepted
active attempts**, including full/unavailable/invalid observations, not the
first N valid timings. All in-window original and gate-refused attempts also
occupy a unique row; the total cap is 64 attempts. It closes at the active or
attempt cap (or when the owner stops). The sequence index is a local capture
ordinal, not a runtime/frame identity. A refused candidate may reuse its next
runtime frame ID; that ordinal cannot receive numeric data or accepted labels.

The existing sealed GraphProfiler owns one four-slot common disjoint ring for
histogram, resolve and preview. Producer and consumer calls remain outside the
native query interval. The ledger admits numeric data only when the exact
ring/frame receipt matches the independently accepted actual RuntimeOwner
submission after its distinct native consumer. Accepted means authoritative
owner commit; it is not proof that a remote IPC response was delivered. Full, skipped, unavailable,
invalid and unaccepted receipts remain explicit with no invented ticks. A
nonblocking oldest DONOTFLUSH poll follows actual owner return; no live query
wait, staging readback or second disjoint ring. After closure further ordinary
frames can drain pending receipts. At peer stop a finite cooperative 100ms
DONOTFLUSH teardown budget marks any unresolved receipt unavailable; no native
driver-call timeout is claimed. Native post-submission failure stops the owner.

One bounded stdout report is emitted **after** the owner loop/transport stop,
including exact raw aggregate brackets separately from the existing typed
allowlist per-pass JSON. Aggregates are not sums and not extra fabricated
passes. Local accepted frame/revision labels correlate rows without exporting
opaque ring/session tokens. Runtime-read report remains `not_read` because it
requires coherent actual protocol reads; the export does not assert game or
physical benchmark authority. No arbitrary file, endpoint, IPC command, FPS,
VRAM or GPU-completion claim. Existing test sequence verifies each numeric raw
lane belongs to an actual accepted consumer and validates raw order/calibration.

### Live local aggregate snapshot

The same explicit `--profile-active N` may emit a closed
`OWNED_EXPOSURE_LIVE_GPU` line when the bounded capture's observable state
or most recent calibrated result changes. It is projected from the existing
settled native attempt ledger only, *after* the actual owner submission and
its existing nonblocking query poll. It neither creates/opens a query,
polls again, waits for completion, reads a texture nor allocates in the
measured owner callback. The ordinary no-profile mode is unchanged.

A latest attempt's pending/skipped/discarded/unavailable outcome is not zero
GPU time. The separately labelled last calibrated aggregate has its exact
accepted local frame/revision, Cold/Warm route, raw bracket ticks/frequency
and integer nanoseconds from the native profiler arithmetic. Freshness
distinguishes the exact latest accepted frame, an earlier same-revision and
same-route frame, and a historical observation. Disabled or poisoned owner
state supplies no fake observation. A retired capture cannot label its old
samples current. Unchanged snapshots (including idle frames beyond the
finite cap) do not repeat. These are graph-only timings, not GPU utilization,
per-effect composition cost, Present/frametime, FPS, physical GPU or GTA
authority. The final bounded raw report and its existing wire-independent
diagnostic JSON remain unchanged. Protocol v1 `get_metrics` remains the
separate actual CPU-submission observation; this console projection is not
a new pipe endpoint or a Manager runtime capability.

The optional explicit known-session `get_owned_exposure_gpu_metrics_v1`
pipe read uses the same local owned runtime boundary, without opening a
capture. Exposure publishes only its validated latest accepted settled
snapshot, after the existing poll. A single-use owner stamp matches the
actual frame/revision/route; the next successful read frame may return only
that adjacent prior snapshot with the same revision. Missing/invalid/stale
observations are unavailable; disabled capture reports no measurement. The
sample and attempt remain separate and any preceding calibrated sample
retains its own accepted frame/revision/route and freshness relative to the
snapshot, not the read frame. The actual native fixture's optional read
correlates the prior and read frames with the existing owner witness, and
any calibrated sample with the unchanged raw native report. Ordinary
`get_metrics` CPU fields and final diagnostic JSON are unchanged.
