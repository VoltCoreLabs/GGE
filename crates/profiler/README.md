# Owned D3D11 query ring and raw lab receipt (P01.3)

The profiler records a calibrated **GPU** interval, not CPU wall time, present
frametime, FPS, shader speedup or an in-game baseline. Call it with a genuinely
owned, serialized immediate context. Create a fixed ring of 1–32 slots (three
COM queries per slot) on setup; sample at most once per host frame. The render
closure runs exactly once even when profiling skips a full ring or repeated/
older frame. Its error or unwind does not turn a partial pass into a valid time.

`poll_oldest()` tries one slot with at most three GetData(DONOTFLUSH) calls;
Pending gives no numbers and consumes no slot. No loop, flush, sleep, map,
CPU/GPU wait, per-frame allocation or hidden software fallback is in that path.
S_FALSE is not S_OK. A disjoint clock, zero frequency or reversed interval has
no duration. A driver failure quarantines the ring and reports how many
outstanding intervals were abandoned; recreate after a verified device change.
An application's render thread must not spin on Pending. Equal timestamps mean
below the clock's resolution and are retained as a zero tick interval.

The included **windowless test producer** clears its own RGBA8 512×512 target
16 times per frame. Four three-frame batches intentionally fill the two-slot
ring: eight frames submit a query interval and four still render but skip
profiling. Its control path flushes explicitly *after* completing each batch
to submit the standalone workload, then drains with a bounded timeout. No such
flush or wait occurs in the ring's render/poll methods.

The binary uses the actual device's `IDXGIDevice`/`IDXGIAdapter1` descriptor and
selected FL11.0/11.1. `--warp` requires an observed software adapter; `--hardware`
requires a non-software adapter. A failed/mismatched request does not retry or
silently fallback. No adapter LUID, user path, driver version or GPU-memory
measurement is invented. This observation is made once at setup, not per pass.

```powershell
cargo test --locked -p gge-profiler --all-targets
cargo run --release --locked -p gge-profiler --bin gpu_query_fixture -- --hardware
cargo run --release --locked -p gge-profiler --bin gpu_query_fixture -- --warp
```

The previous `--example gpu_query_fixture` form remains available and delegates
to the same entrypoint. Standard output is a 12-row canonical CSV sorted by
submission frame id (0–11); actual timestamp ticks, frequency and independently
validated integer nanoseconds are present only for valid calibrated samples.
Discarded and deliberately skipped intervals have empty timing fields, not zeros.
The original eight timing columns are retained; appended metadata records actual
adapter description (exact lowercase hexadecimal UTF-8 bytes, not unescaped CSV
text), PCI descriptor IDs/revision, software flag, selected FL, and the run's actual
pending-observation count. The human-readable adapter summary and counts are
written to stderr. The report collector checks exact expected submissions, ordered
unique terminal ids, calibration, counts and completeness before output. If every
interval is invalid, the full report retains the refusal rows and the command exits
nonzero with GPU time N/A. No benchmark or FPS is computed from these samples.

The ordinary native integration test starts the actual `gpu_query_fixture.exe`
with `--warp`, using a bounded child lifetime and bounded simultaneous stdout/
stderr capture, independently verifies all 12 rows and observed WARP adapter
metadata/clock arithmetic, rejects missing/unknown/duplicate/mixed CLI mode,
and emits the real receipt to
CI logs. The report never substitutes CPU wall time for GPU time. Portable tests
only validate the report contract with synthetic fixtures. A WARP receipt is real
software-device query evidence, **not** physical GPU performance; P01.3's physical
hardware report must still be collected on an available physical Windows D3D11
adapter. Capture the exact source SHA (`git rev-parse HEAD`) and SHA-256 of the
actual release binary (`Get-FileHash target/release/gpu_query_fixture.exe
-Algorithm SHA256`), UTC, physical adapter/driver, raw CSV and stderr, preserving
invalid/sampled/unsampled rows. Use the actual build path if a custom target
folder is configured. The workload is not game work and does not subtract an Off/Vanilla baseline.

[GetData return codes](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-getdata),
[timestamp/disjoint semantics](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_query),
[DONOTFLUSH submission caveat](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_async_getdata_flag).

## P04.2 provisional aggregate native budget adapter

`owned_budget::OwnedBudget` (Windows x64) joins the existing `TimestampRing`
with `gge_core::adaptive_budget`. Its explicitly owned private immediate context
is qualified at setup through actual `describe_adapter`; a WARP context cannot
be called Hardware. A different actual device/epoch requires a new native
adapter. The existing query ring code is unchanged. The new dependency is the
one local `gge-profiler` → `gge-core` edge; no new native dependency.

The caller loans one **complete aggregate GGE scope** on one exact current
state key/submitted frame. The timed callback must actually submit all its
intended owned work and return success only for a complete submission. The
adapter independently checks the device after submission; a failed/error or
unwound callback does not fabricate a submitted frame. A native query interval
is a bounded diagnostic receipt, not GPU completion, FPS or proof of effect
application. The owner separately performs actual quality change or refusal
and supplies exact frame/revision/generation settlement; no preset or graph
mutation comes from this adapter. An actual owner transition with an older
boundary than a later attempted scope refuses and requires reconciliation.

- One finite 32-slot metadata FIFO accompanies the real query ring; original
  state/epoch/graph/config/quality/frame and memory receipt are retained per
  recorded interval. No per-frame heap allocation, query wait, Flush, CPU
  readback or retry loop. `poll_once` is one native oldest DONOTFLUSH poll.
  A pending result does not advance adaptive policy. Valid raw ticks retain
  exact integer calibration, invalid clock/frequency/reversed ticks retain
  their exact reason, failed/unwound work never labels a valid submission.
  Native failure quarantines unresolved queries, reports actual count and
  preserves fail-closed missing evidence rather than reusing query objects.
- Optional telemetry must never prevent an admitted regular scope from
  rendering: ring-full or query-unavailable still calls the owner exactly
  once and emits an explicit missing timing receipt only if actual successful
  submission occurred. Failed/partial/unwound scope clears policy streak
  without inventing a frame, and all old pending rows across a known gap are
  retained only as raw diagnostics, never fed to a later wrong plan or
  optimistic tier proposal. State rebind/actual owner ACK retires old evidence.
  Replays and mismatched state/memory token refuse before callback. OFF uses
  `skip_frame` only for an actual unchanged original owner submission; zero
  context getters, query allocations or dispatch via the adapter.
- `sample_memory` is a separately explicit owner/control-path observation:
  actual selected device's `IDXGIAdapter3::QueryVideoMemoryInfo`, node 0 LOCAL
  process total usage/budget. Unsupported/error or zero budget is typed
  unavailable. It is not GGE-owned/per-effect/physical VRAM. Logical admitted
  bytes come separately from the trusted owner planner; a private receipt binds
  both observations to exact state and frame, actual attempt/policy watermark and
  explicit owner settlement/rebind boundary. The monotonic age must be ≤1 s
  (conservative engineering freshness, not GPU timing). Any intervening attempt,
  accepted observation, owner boundary, quarantine or expiry refuses the old
  token before callback or attempt, including a token labelled for a future frame;
  the owner can explicitly sample fresh at that exact frame or omit telemetry.
  No automatic native memory calls in the interval. Missing memory prevents upscale.
- This aggregate disjoint interval may **not** overlap/nest with another
  TimestampRing on the same context (including a per-effect recorder). A future
  actual shared owner must use nonoverlapping measurement windows or a common
  disjoint bracket with per-pass/aggregate markers sharing calibration; summing
  arbitrary possibly overlapping intervals is not an aggregate measurement.

The actual Windows WARP regression entry is
`cargo test --locked -p gge-profiler --test owned_budget -- --nocapture`. It
creates private real WARP textures, issues bounded native clears as a synthetic
aggregate workload (not a simulated G01 effect), verifies actual readback
pixels, full ring continued rendering, raw native calibrated intervals, exact
adapter and optional real native process-budget observation, fresh/retired
state, real failed scope and unwind, no fake submitted frame, original bypass,
no native adaptation on WARP. Explicit fixture-only Flush and bounded polling
run outside the intervals; no claim of native CI execution until the Windows
job really passes. Full P04.2 still needs P01.3 physical hardware timing, P04.1
qualified native AO/actual graph application, joined native measurement owner,
verified budgets and independent QA. No GTA/FPS/performance claim.

## Shared frame disjoint bracket (provisional multi-marker architecture)

`frame_query::Plan` defines up to 16 unique typed G01–G11/local-pass ordinal
lanes in execution order; an exact per-frame `Schedule` gives each one active or
an explicit skipped reason. The owner attests real lane identity and complete
scope; native timestamp objects cannot discover effect semantics. This is a
separate bridge toward unified P04.2/P04.4 instrumentation; existing single
`TimestampRing`, `OwnedBudget` and per-effect recorder APIs are unchanged.

The Windows x64 `frame_query::d3d11::FrameRing` preallocates at most eight frame
slots, one DISJOINT query + two aggregate timestamps + two end-only timestamps
per planned lane per slot (≤280 query objects total). One actual complete frame
bracket contains all ordered active pass marker pairs, with single calibration.
Every active lane must be executed once in exact order. The schedule cannot
silently omit lanes and a foreign plan refuses before callback. Whole callback
runs once for a qualified schedule even with timing ring full/unavailable or
old frame label; rendering authority/replay prevention remains the actual owner.
All-skipped schedules submit no optional native query or device getter; no GGE
work should be issued in that callback. Wrong/duplicate/out-of-order/missing
pass or callback failure/unwind never produces a qualified aggregate receipt.
Pass and frame end guards close native timestamps/disjoint even when unwinding;
actual device health is observed **after** the final aggregate endpoint, not
inserted inside the measured bracket.

One oldest poll examines the common disjoint calibration then at most two
aggregate and 32 active-lane timestamp payloads (≤35 actual nonflushing GetData
calls). S_FALSE remains pending, no wait/Flush/Map/heap allocation or query reuse
while unresolved. Negative/unexpected native result quarantines unresolved
slots with the actual abandoned count. A valid common-clock receipt requires
ordered aggregate begin≤end and each active interval strictly contained in
that bracket in declared nonoverlapping command order (equal ticks legal).
Frame receipts expose immutable getters and a process-unique opaque ring identity;
copying cannot retag aggregate/frame or mutate pass rows. This identity is not an
owner ACK and must never be serialized into public diagnostics. A joined owner
correlates exact ring/frame and actual submitted boundary separately. All rows
have the same actual frame and frequency, skipped lanes have explicit
reason and no numeric payload; invalid frequency/disjoint/reversed/outside/
missing marker or any incomplete frame discards all numeric timings rather than
publishing a partial valid report. Aggregate is its actual raw endpoint interval,
**not** the sum of effect samples; independent elapsed integer ns can be calculated
from raw ticks. Work between declared marker pairs remains included in aggregate.
No external or nested clock intervals on the context. A successful native scope
receipt is distinct from actual Present, GPU completion of arbitrary later work,
physical GPU benchmarks, a real owner quality commit or game effect application.

Actual Windows test entry: `cargo test --locked -p gge-profiler --test frame_query
-- --nocapture`. Private WARP with two actual RGBA8 targets and distinct synthetic
clear workloads through typed lanes, real bounded readback outside intervals,
raw calibrated aggregate/per-pass frame/frequency/order/containment, known
explicit skipped row, ring full & duplicate timing still render exactly once,
all-skipped no work, foreign order/plan and deferred context rejection, true
partial callback errors and pass/outer unwinds, no numeric for incomplete scope,
capacity-one actual failed/unwound slot retirement then successful reuse, and
separate ring identities even for the same frame and plan. Pure tests validate hostile plan and
marker vectors, exact u128 arithmetic, measured zero, gaps and invalid receipt.
The authored native tests require actual Windows CI; WARP synthetic labels are
not measured G01/G03 on a physical GPU. Future actual owner must feed exact
qualified `Aggregate` and pass receipts to policy/diagnostics together (with
current owner state/epoch/settlement) instead of running overlapping legacy
rings. No hardware/GTA/FPS/performance claim or full card acceptance.


## Explicit owned DXGI process memory snapshot

The separate `owned_budget::sample_owned_video_memory` is an explicit
developer-owner control/reporting-path observation, not automatic capture
or a frame metric. It uses the actual live owned D3D11 device's
`IDXGIDevice::GetAdapter` → `IDXGIAdapter1::GetDesc1` software flag;
the requested backend alone is not evidence. WARP/software, backend
mismatch, unavailable adapter interface or actual device removal produces
typed unavailable without memory numbers. No adapter enumeration, fallback,
reservation mutation or game/foreign-device access is performed.

On a qualified hardware adapter, it queries that same adapter's
`IDXGIAdapter3::QueryVideoMemoryInfo` once for node 0 LOCAL and once for
node 0 NON_LOCAL, with actual device-health checks before and after the
queries. Each successful nonzero budget retains the four raw byte counts:
Budget, CurrentUsage, AvailableForReservation and CurrentReservation.
A zero budget or native query error is explicit unavailable for that
segment. Usage above budget is legitimate pressure; no value is clamped,
estimated or inferred from the arena. If device health fails, discard
numeric observations and report the device failure. The segments may
reflect different memory architectures (including UMA), are not summed,
and do **not** identify GGE-only allocations, physical/dedicated VRAM,
GPU residency or a memory peak. These are point-in-time OS process-budget
observations, not a benchmark, adapter-wide total or game measurement.

The existing adaptive `OwnedBudget::sample_memory` uses the same private
single-segment query, with its original LOCAL usage/budget mapping and
unchanged receipt, logical-byte separation, age, state, policy and
unavailable semantics. No new query is introduced in its measured
callback. The separate standalone explicit diagnostic is documented in
`crates/test-harness/examples/owned_diagnostics/README.md`.
