# Matched owned D3D11 raw timing fixture (P01.3 / P07.2 precursor)

This explicit standalone example is a **laboratory workload**, not GTA,
Vanilla, ENB, a G01–G11 visual effect, a physical GPU result or the full Q01
acceptance comparison. It is separate from the existing IPC peer, actual G01
recorder and GPU-query fixture. It never acquires another process/device,
starts the game, opens a window, or writes a file. The owner selects the actual
local adapter; no hardware→WARP fallback. Windows x64 only.

```powershell
cargo run --release --locked -p gge-test-harness --example owned_benchmark -- --warp --pairs 4
cargo run --release --locked -p gge-test-harness --example owned_benchmark -- --hardware --pairs 64 --extent 1920x1080
cargo test --locked -p gge-test-harness --example owned_benchmark -- --nocapture
```

Exactly one driver flag is required. Optional pair count is even, 4–64 (default
16), extent exactly `320x180` (default) or `1920x1080`. Actual selected
`IDXGIAdapter1` software bit and native FL11.0/11.1 must match; otherwise refuse.
Record exact source and actual release executable SHA-256, UTC, hardware and
driver/environment separately, using a distinct raw stdout CSV and stderr per
run. Do not mix runs/adapters/extents. Keep failed attempts. Hardware execution
must be explicit on available approved hardware; hosted WARP is software
correctness/query evidence only. No driver/result is synthesized.

## Matched commands and receipt

Both members of a pair use the exact same deterministic RGBA8 UNORM scene:
actual GPU full-target clear plus real moving 17×13 colored patch copy, with
varying position/background across pairs. Both copy the selected image into an
independent ordinary consumer texture. OFF issues no optional draw and selects
the actual original. `reference_copy` adds **one** genuine fullscreen draw
through the affected-state guard into a distinct texture using the verified
checked-in reference SM5 DXBC (exact copying, not enhancement). The guarded
draw uses a short native context lease strictly between the raw producer and
consumer copies; OFF never attaches it. Its native output
is then selected. Each pair alternates AB/BA order; rows identify actual attempted
submission ordinal, pair, order, mode, color, patch size/color/position, requested query slots and actual poll policy. Fixed private
textures, shaders, states, and query objects are allocated before timing. Four
balanced warm-up pairs run outside the measured schedule. Separate full-pixel
and native-state probes qualify both modes before warm-up and immediately before
measurement; OFF preserves a poisoned optional target, ON overwrites it, both
preserve original and produce the independent expected consumer image. The
**last measured pair's actual retained output, original, consumer and state**
are checked before the separate final two-mode pixel probe. The probes perform
blocking staging Map only outside reported timing. No image or runtime side
effect is claimed from a raw logical label alone.

Each measured owner submission calls the real `TimestampRing` on the same
immediate context (nonoverlapping disjoint brackets). Actual timestamp endpoints
bracket clear, patch copy, optional guarded fullscreen draw and consumer copy,
not explicit Flush or readback. The standalone owner explicitly Flushes and
checks actual device health before acknowledging a frame. CPU-submit interval
uses `Instant` around native recording/issue and that Flush/health boundary,
including CPU profiling and short guard admission overhead; it is **not** per-present frame delta, display
latency, CPU/GPU bottleneck diagnosis or GPU execution time. No FPS/1% Low or
speedup is computed. A skipped/full ring still renders the complete real workload;
its CPU overhead may differ from a recorded row, another reason not to infer a
performance result. One oldest DONOTFLUSH poll after each successful submission;
a separate bounded control-path drain (5 s, sleep outside timing) after the last
submission. Bounded measured frame schedule and 60 s cooperative submission
limit; no claim to interrupt a hung driver/native API call. A supervising process
should enforce an external timeout. No overlapping profiler interval, GPU wait,
Map, disk or CSV serialization inside timed frame work.

The report includes a row for **every** planned measured submission, including
unacknowledged and not attempted after a failure/deadline. Native query failure,
ring full, unsupported/missing queries, disjoint/invalid timing and timeouts
retain explicit status with empty ticks/frequency/ns. Readiness is never
substituted with CPU timing/zeros. Valid raw actual ticks/frequency carry
checked integer floor nanoseconds; equal ticks are a valid resolution-limited
interval. A native timing failure quarantines all outstanding samples; an
unacknowledged owner boundary stops the schedule. CPU-submit values and optional
draw count exist only after the actual native acknowledgement. `paired_valid_gpu`
counts pairs with two valid intervals, not a trimmed estimate; all rows stay in
CSV. Setup/preflight error exits nonzero before measurement; incomplete run,
failed postflight or zero fully calibrated pairs emits raw available rows and
exits nonzero. A complete run with at least one valid pair is a receipt, **not**
an acceptance/performance threshold. `post_pixels_verified` specifically refers
to the measured tail and final separate probes, not a readback every frame.

The ordinary Windows example tests exercise the normal eight-slot per-submission poll collection and also the same actual WARP collection with
an intentionally two-slot ring held until the drain: first matched pair gets real
native query receipts, other six submissions must still execute the actual
workload and have `ring_full` with no numeric timing. They independently check
raw calibration, complete plan, actual adapter, balanced matching, native
state/pixel qualification and writes the complete raw CSV to CI using locked stdout (including ordinary
libtest success without `--nocapture`). Portable tests validate
only the closed CLI/schedule and collection provenance/format, including invalid,
missing and unacknowledged rows. They cannot establish GPU timings. Exact native
execution and eventual physical/real Legacy matched Q01 runs remain required;
this is not a replacement for the durations, modes, scene and repetitions in
[`docs/qa/acceptance.md`](../../../../docs/qa/acceptance.md).
