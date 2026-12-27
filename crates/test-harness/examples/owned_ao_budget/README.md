# Owned AO adaptive budget experiment (P04.1 / P04.2 / P04.4 precursor)

This explicit standalone Windows x64 example uses the **same checked own**
analytic D32/normal/motion geometry, current AO gather, cold resolve,
ambient-only composite and separate actual consumer as the existing AO peer.
It never opens that peer/IPC, modifies a preset, accesses a game or displays a
frame. The old peer remains fixed Balanced (8×2), including all old v2 intent
semantics. No new shader, ABI or actual game capability is introduced.

First build/verify the existing trusted development AO runtime bundle using
the commands in [the AO runtime documentation](../../../../shaders/ao/README.md).
The example does not compile shaders. The driver choice is explicit, never
hardware-to-WARP fallback. Windows x64 with the existing verified runtime
bundle and D3D11 FL11.0/11.1 is required.

```powershell
cargo run --release --locked -p gge-test-harness --example owned_ao_budget -- --warp --manual low 1500000 1000000 10 target/ao-runtime-new
cargo run --release --locked -p gge-test-harness --example owned_ao_budget -- --hardware --adaptive high 1500000 1000000 256 target/ao-runtime-new
cargo run --release --locked -p gge-test-harness --example owned_ao_budget -- --warp --off 26400 2
```

Active arguments: explicit manual/adaptive, requested ceiling low/balanced/high
(Performance/Balanced/Quality = 4×2/8×2/8×4, no Ultra), target **aggregate**
integer ns, owned **render working-set logical bytes** cap, 9–512 frames and
trusted bundle. Manual always uses its exact requested tier; Adaptive starts at
the explicitly conservative Low, ceiling as requested. The first eight actual
successful frames warm up, unmeasured; the subsequent actual complete owner
scope is one aggregate native timestamp/disjoint interval around the current
CB upload, geometry draw, three checked AO dispatches and distinct consumer
copy. The existing actual owner Flush is explicitly after query End; no extra
query readiness/wait/readback/other ring/implicit capture in measured work.
Pacing is an owner schedule, not GPU/display FPS or a timing comparison.

Active working-set accounting verifies native arena stats, actual three
external textures and actual constant-buffer descriptors: 135428 logical
bytes = 33×25×(4 + 10×16) + (16+48+64). The cap is checked before program/setup;
the active fixed allocation never changes across kernel choices. This scope
excludes the explicit post-loop serial diagnostic staging allocation (one
13200 logical-byte texture at a time), shader/query objects and driver overhead.
No numbers imply physical VRAM, GPU residency, peak or other processes.
Actual same-owner LOCAL process budget/usage, when hardware observation is
available, is a separate control-path value outside the aggregate; software or
unavailable is nonnumeric. No upsizing authority from missing memory or an
arbitrary earlier exposure/one-shot memory receipt. Lowering a kernel cannot
free this fixed footprint: memory-only proposals are refused unchanged.

One oldest DONOTFLUSH poll before each post-warmup frame. The existing
OwnedBudget policy binds the actual same context/device epoch, graph generation,
immutable local config revision 0, independent quality revision and current
owner frame. Pending is nonterminal; disjoint/invalid/full/unavailable results
are not numeric zero and old-state rows remain diagnostic-only. Manual and WARP
never auto-change. Hardware timing decisions use only previously completed
calibrated same-route submitted intervals: existing over/under thresholds,
adjacency, both memory headroom checks, 120-frame cooldown and additional
one-second minimum rate. A proposal is not an applied change. Only the exact
later unmeasured actual selected-kernel graph/consumer/health and count
verification permits the owner to settle Applied and increment quality
revision; a real refused unchanged boundary retains the old kernel. Every
active frame stays COLD with no fabricated history. No blind retry or retag of
old in-flight rows. At teardown only bounded diagnostic collection; a pending
proposal with no later native owner boundary is explicitly not adopted.

Off arguments are only cap and 1–512 frames; the native baseline uses the same
fixed original chart and distinct consumer, two ordinary private textures
(26400 logical bytes) and one actual owner copy/Flush/health per frame. No AO
program, bundle, arena, CB, query, draw or dispatch; exact original source before
and after and actual consumer bytes are independently checked. No measured
zero or active quality claim on Off. Optional diagnostic staging is likewise
separate.

The explicit local raw rows show actual adapter class, FL, PCI vendor/device,
scope, owner submissions, requested/actual kernel and quality revision,
recorded/pending/discarded/raw calibrated native intervals, separate process
memory, proposal/refusal/settlement and unresolved status. Actual final pixels
use independent f64 AO math on real native current depth/normal and exact
original/consumer copies, outside all timing. A failed owner/native/correlation
check, cap refusal, invalid input or cooperative deadline exits nonzero; no
success row on such failure. A complete run with no valid measurements or no
adoption remains a complete rendering diagnostic, not adaptive hardware proof.
The 60s cooperative deadline does not interrupt a hung driver: use an external
watchdog. Keep exact source/bundle/executable hashes and private raw output for
review. No game, display, FPS, optimization, or full P04.2/P04.4 acceptance.

The existing mandatory native AO peer fixture reuses its verified original
bundle after the peer stops, independently validates actual Manual Low/High
kernels, exact old Balanced parity, Adaptive WARP no changes with only actual
observed holds, and separate original-only Off. Physical hardware adaptation
still needs explicit actual hardware execution and independent QA.
