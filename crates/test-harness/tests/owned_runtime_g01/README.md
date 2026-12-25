# Actual owned RuntimeOwner → G01 Auto + separate HUD graph (provisional)

`cargo test --locked -p gge-test-harness --test owned_runtime_g01` is an
ordinary isolated Windows x64 WARP fixture. The existing reference-copy
owned runtime example and accepted `--ipc-owned --warp` remain unchanged.
It uses existing verified exposure DXBC and actual test-only FXC/reflection
of the reviewed exact separate HUD HLSL. No new release shader compiler,
game hook, production shader capability or arbitrary endpoint.

The single actual private serialized DeviceSession owns an actual WARP
context and native checked graph/arena. Two independently authored
same-frame sources: valid scene-linear RGBA32F HDR and separate
display-referred straight-alpha RGBA8 HUD. They have distinct ordinary
native resources and exact current graph epoch/submission. No real GTA
PreUI/HUD source inference. The current checked G01 histogram, cold/reset
meter or warm/adapt meter, dedicated `ExposurePreview` producing
`G01SceneDisplay`, and `HudComposite` with explicit `G01HudDisplay` input
and the matching HDR/meter lineage issue exactly two actual dispatches and two actual draws when selected.
Meter history ping-pongs between two native allocations and is committed
only to this lab's last successful native owner frame. The graph's own
logical receipt alone is not the owner boundary. Explicit fixed .25s
adaptation parameter is deterministic test data, not measured wallclock/FPS.

Master OFF or disabled post returns the exact current original F4 resource
and performs zero optional dispatch/draw, no optional HUD upload per frame.
Only validated v2 master+post.enabled with Auto tone mapping selects the
actual G01 route. Active Neutral is explicitly refused before native work;
no hidden fallback or success ACK. Requested other effects remain data-only
(unavailable/unapplied) in this owned lab. No claim measured quality-tier
performance or any effect applied in GTA. Setup-only bounded arena/CB/
consumer allocations; no per-frame heap allocation for new native bindings
or source arrays, no CPU readback/pipe/disk wait in actual owner callback.

The actual selected native resource is copied to an independent matching
offscreen consumer (actual F4 HDR for OFF or distinct RGBA8 final SDR+HUD
for Auto), then real Flush and device health must succeed before the
existing RuntimeOwner adopts config and sends exact frame/revision ACK.
Flush is not GPU completion or Present. Injected failure after genuine
graph work but before this owner boundary must not adopt a candidate or
advance revision/frame. The exact device/resource graph generation is
retired; no retry of the consumed stamp or hidden exposure history. A fresh
actual device generation reuses only prior authoritative runtime intent,
and first active frame is COLD again. Unsupported active Neutral never
issues graph work and leaves prior valid generation/history untouched.

The actual fixed same-user pipe starts only after first genuine native
owner frame and refuses an occupied endpoint. Real request/response workers
remain off owner thread. Exact request/epoch/config/revision/frame and
replay/conflict/refusal, capture-only and unavailable capabilities checked.
Independent fixture-only native readback after callbacks validates all HDR,
HUD, histogram bins, exact meter adaptation, SDR preview and final HUD
pixels (f64 independent oracle, raw endpoints/alpha), actual exact consumer
copy and representative native state from genuine old bindings each frame.
No native readback in the submission callback. Wrong tone/failed boundary,
master/post OFF, COLD/WARM and fresh device proofs retained. Bounded actual
counter receipt reaches ordinary test output only after assertions. No
hardware, FPS/VRAM, game visual, release or P02.5/G01 full acceptance claim.

Native actual execution is pending Windows CI, not inferred from target
cross-compilation or portable contract tests.
