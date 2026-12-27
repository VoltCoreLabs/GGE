# P04.4 provisional owned GPU diagnostics recorder

This isolated example joins the bounded P01.3 native timestamp query ring to
the P04.4 allowlist-only diagnostic JSON. It does not connect to a runtime peer,
read game files, use a game window, write an export file, transmit anything, or
assert physical GPU memory, FPS, effects applied in GTA or optimization results.

```powershell
cargo test --locked -p gge-test-harness --example owned_diagnostics
cargo run --release --locked -p gge-test-harness --example owned_diagnostics -- --warp
# Optional real hardware driver; no automatic WARP fallback:
cargo run --release --locked -p gge-test-harness --example owned_diagnostics -- --hardware
```

The example accepts exactly one explicit backend flag and writes the bounded
compact report to stdout. No output filename or arbitrary path. The current IPC
runtime section is explicitly **not read**; it is not linked to laboratory
samples. The game fields are unavailable. Native adapter classification is
checked from the actual local device, not caller labels; the export contains no
description, LUID, subsystem, driver string, path or persistent session ID.

## Query and submission contract

* Setup admits at most 8 distinct typed effect/pass lanes, with at most 32
  **total** existing timestamp-ring slots (3 queries/slot), and preallocates at
  most 512 raw rows. The example uses only **G01 pass 0**, the complete actual
  cold/reset-mode histogram clear+dispatch, reset reduction and SDR compositing
  pipeline using verified existing SM5 shader bytecode, fixed synthetic
  scene-linear inputs and an offscreen owned target. No temporal/game claims.
* A fresh recorder has a unique process-local identity plus the caller's exact
  owned epoch. Strictly increasing native owner frame indices (may start at 0),
  exact issued tickets and one admitted pass per lane/frame; stale, foreign or
  duplicate admission invokes no callback. Every configured lane must be
  explicitly recorded or skipped and settled before the exact frame can receive
  an ACK, even after report capacity is reached. Omitted or admitted-but-
  unrecorded lanes refuse native submission/ACK and retire the incomplete frame;
  no silent partial schedule. Losing an active ticket does not retire it:
  finish/abandon exactly or recreate the recorder. Recreating never
  adopts old query receipts or rows, even at the same frame index.
* A valid callback runs exactly once even if the native ring is full, query
  creation failed or the bounded report is full. A full query ring reports
  skipped. Once the immutable report capacity is reached, new work still runs
  but is not sampled/retained; no old rows/pending slots are evicted. Explicit
  disabled/input-unavailable/non-dispatched lanes have no query/numeric timing.
* This standalone owner explicitly submits its actual offscreen commands with
  native Flush and observes GetDeviceRemovedReason. That exact frame ACK is
  required before a later resolved query can produce a numeric interval.
  Flush is not hidden in recording or polling and is not GPU completion,
  Present, or a displayed-frame acknowledgement. Failed callbacks, unwind,
  abandoned frames, missing submissions and device removal cannot acquire a
  successful numeric receipt. A failure during GPU query collection quarantines
  the lane, correlates exact outstanding entries as unavailable, and never
  recycles unresolved slots. No unapproved positive HRESULT becomes an invented
  failure code.
* Polling attempts one lane's oldest interval once, at most three native
  DONOTFLUSH getters. No polling loop, wait, allocation, Map, Flush or readback
  in adapter record/poll paths. The example's separate **explicit teardown**
  polls with a bounded 5-second deadline; pending intervals at that actual
  deadline are unresolved, not zero. Export sorts the bounded raw receipts by
  effect/frame/pass and uses the pure validated JSON projection; no identifier
  or guessed timing is added.
* This module assumes a genuine private immediate context, trusted declared
  recipe/actual frame owner and sequential nonoverlapping disjoint intervals.
  Never nest with other lanes or with the separate P04.2 frame-wide budget
  profiler on the same context. Future integration must choose mutually exclusive
  sampling windows or explicitly qualify a common calibration bracket; summing
  independent effect periods is not aggregate GPU cost. This example does not
  create a new worker, generic game rendering/diagnostic access or install path.

## Evidence and limits

Portable ledger fixtures exercise exact admissions, independent per-lane FIFO,
frame ACK/abandonment, capacity, report sorting, invalid intervals, failure
quarantine and teardown. Windows-only fixtures exercise the actual existing
G01 shader pipeline and WARP query ring, including real output pixels/histogram
population by test-only readback outside intervals, full ring/no-dispatch,
failed/unwound work, late or foreign tickets and fresh epoch. Native fixtures
require actual calibrated WARP receipts and never synthesize them from CPU time.
Actual Windows CI/hardware execution and integration into the Manager's native
RU/EN diagnostics UI are separate acceptance work; Windows cross-compilation
alone is not evidence that these native tests ran.

## Optional common aggregate + three actual G01 stage receipts

The existing one-lane invocation above remains unchanged. Explicitly add
`--common-bracket` after the backend flag to exercise the newer shared-calibration
bridge:

```powershell
cargo run --release --locked -p gge-test-harness --example owned_diagnostics -- --warp --common-bracket
cargo test --locked -p gge-test-harness --example owned_diagnostics
```

This path reuses exactly the previously verified/reset-mode G01 pipeline's
actual native commands, split into histogram/resolve/SDR-composite stage
callbacks (G01 ordinals 0/1/2); the old `render()` still invokes those same
three callbacks in the same order. No synthetic clear is mislabeled as G01.
One native `FrameRing` disjoint interval surrounds all three stage marker pairs;
its aggregate is raw common-clock endpoint timing, not a sum of the lane samples.
The private bridge admits only the exact fixed schedule with all three active or
all three explicitly disabled, not generic mixed/other skipped or foreign plans.
Direct baseline clear in a disabled frame is actual standalone baseline owner
work outside optional timing, not G01. No other disjoint ring is nested or used
on the common-bracket context.

The bridge reserves at most 32 frame rows (96 per-stage rows), an 8-slot-bounded
FIFO of actual ring receipts and exact `StateKey`. It checks strict owner frame
admission and immutable ring owner/receipt frame + exact scheduled lane/order/
calibration containment. Native scope success is **not** owner ACK: the actual
local offscreen owner explicitly Flushes and checks device health before its ACK.
Failed/partial/unwound work, an unacknowledged receipt, missing slot/teardown,
foreign same-plan/same-frame ring, duplicate receipt and native quarantine do
not produce successful numeric diagnostics or policy authority. Actual old raw
intervals are never retagged or re-used under a different owner. The normal
example intentionally fills two slots with three actual G01 submissions, then
one actual disabled baseline, then a later actual G01 frame on drained slots.
No queries/CPU reads or sleeps inside the effect stages. Teardown collection is
explicit, bounded at 5 seconds and never creates an ACK for previously unsubmitted
work. The standalone wrapper does not implement a general renderer scheduler.

The `diagnostics` object uses the existing allowlist JSON; the sibling bounded
`aggregate_scopes` contains only report-local frame number, actual owner
submission status, aggregate raw ticks/frequency/elapsed decimal strings (or
typed unavailable/discard), and policy disposition. No raw owner/epoch/handle,
path, user data or GPU model string is exported. Each valid aggregate is fed once
in original acknowledged frame order into the pure adaptive controller; no
sum of per-effect timings, no invented VRAM or fallback sample. WARP exercises
adaptive policy's explicit software-no-change; hardware invocation is explicit
Manual because this fixed G01 recipe has no implemented native quality actuator.
There is no automatic config/preset change, native IPC runtime connection,
frame Present, game effect application or physical GPU/FPS claim. This separate
report is not a GUI export or a certified performance benchmark.

Windows-only tests require genuine actual G01 shader pixels/histogram and
common-clock rows, actual full ring/disabled baseline pixel readback, independently check each
aggregate/per-stage common frame/frequency/order and exact integer arithmetic,
and exercise real partial G01 work without ACK and an actual foreign same-plan/
same-frame ring receipt refused before replacing the rightful one. Native
fixtures additionally require mixed/foreign schedule refusal with exact same
frame still admissible, and a real native popped receipt with corrupted private
metadata fatally retiring the owner before any later callback/poll/teardown or
report. Legitimate native timeout/unavailability can still produce only typed
unavailable rows; fatal correlation loss produces no report. Portable
projection tests verify typed invalid/missing mapping without invented native
measurements. Actual Windows CI execution, hardware validation and real game
input/owner integration remain separate evidence.


## Optional explicit video-memory budget snapshot

```powershell
cargo run --release --locked -p gge-test-harness --example owned_diagnostics -- --hardware --video-memory
cargo run --release --locked -p gge-test-harness --example owned_diagnostics -- --warp --video-memory
```

This mutually exclusive mode (not combined with `--common-bracket`) runs
the same actual existing finite owned G01/disabled submission scenario
and the existing bounded profiler collection, then samples the actual
live owner device once while its pipeline is still alive. No additional
render frame, query in a measured callback, memory polling, readback,
wait or allocation estimate is introduced. If the owner itself cannot
run its original scenario, the invocation fails normally; it does not
fabricate a memory observation.

Only this explicit option emits the separate closed
`owned_video_memory_v1` JSON receipt (not the existing importable
timeline report). Its scope is `owned_d3d11_process_node0` and boundary
`after_owned_submissions_and_bounded_profile_collection`. Actual hardware observations
contain separate LOCAL / NON_LOCAL segment statuses; a reported segment
has exact decimal-string u64 `budget_bytes`, `current_usage_bytes`,
`available_for_reservation_bytes` and `current_reservation_bytes`. A
zero-budget or native query failure has an explicit nonnumeric segment
status. Actual software/WARP, a backend mismatch, unavailable adapter
interface or device removal has a closed unavailable observation and
no segment byte counts. Native HRESULT fields are failure reasons, not
memory counts. No reservation is changed.

The numbers are one point-in-time actual Windows current-process
budget/usage/reservation observation, not GGE-only VRAM, physical
residency, a peak, an adapter-wide total, FPS or GTA evidence. LOCAL and
NON_LOCAL remain independent (including UMA); never sum them or infer
dedicated VRAM from the names. The ordinary `--warp`, `--hardware`,
`--common-bracket` timeline JSON and IPC wire contracts are unchanged.
The existing native WARP fixture exercises the same actual owner path and
requires a software-unavailable receipt without memory byte fields.
Actual hardware values require a separate real hardware invocation;
WARP and cross-compilation do not provide that evidence.
