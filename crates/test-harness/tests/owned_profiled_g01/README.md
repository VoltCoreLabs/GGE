# Checked G01 common bracket → actual owned consumer (provisional)

`cargo test --locked -p gge-test-harness --test owned_profiled_g01` is an isolated
ordinary Windows x64 WARP fixture. It reuses the actual prior native G01
checked graph and independent HDR/histogram/EV/SDR/separate HUD/pixel/state
oracle. The original RuntimeOwner and overlay native tests keep their exact
unprofiled producer, bindings, graph and consumer path; the shared test-only
helper adds an alternate GraphProfiler invocation and a sealed native
consumer receipt without a fabricated runtime session or revision. No IPC
endpoint or real game.

The actual common ring qualifies four exact G01 pass markers (histogram,
resolve, preview, HUD) and a single aggregate graph-only disjoint interval.
Producer upload, consumer CopyResource→Flush/device-health, independent
readback and policy/report processing are distinct outer operations, not
nested profiler intervals. Aggregate contains actual graph work; no sum of
pass durations. Master OFF returns actual original and performs no optional
pass or timing query. Actual owner acknowledgement and local config revision
exist only after the separate native consumer boundary (not GPU completion,
Present, or an IPC ACK). Every accepted frame's original/selected output and
native state is checked after the boundary.

Two real slots record COLD and WARM. The next actual WARM frame is ring-full
but still executes all graph commands and consumer. A bounded FIFO carries
exact sealed ring owner/frame and actual consumer acknowledgements, including
immediate disabled/full evidence. Oldest actual DONOTFLUSH polls produce a
complete calibrated aggregate and four pass intervals; exact independent
integer arithmetic, order, containment, native frequency and frame checked.
This mandatory fixture requires real valid WARP intervals rather than
inventing timing on a missing or invalid native result. The COLD config
transition remains raw diagnostic evidence but is not applied against the
new adaptive state's watermark. Only current acknowledged intervals feed the
actual pure adaptive controller; WARP always holds, no hardware tier claim.
The optional arena's actual logical descriptor bytes are not measured VRAM;
separate process video-memory evidence is explicitly absent.

A genuine later G01 graph runs and produces real query timings, followed by
an injected failure before its actual consumer boundary. The owner frame,
revision and consumer bytes do not advance. The independent ledger drains
but outward raw rows are unavailable (no numeric for the unacknowledged
attempt), and no adaptive observation is made. The failed graph is poisoned,
actual device generation retired, and a fresh actual WARP generation has a
new ring owner and original OFF route. Bounded allowlist diagnostic export
prints all 20 exact frame/pass outcomes and no runtime/game FPS. Both
cooperative fixture deadlines and native query availability are honest, not
hardware or driver latency guarantees. Native execution pending ordinary
Windows CI; cross-compile is not native evidence, and no card closure claim.
