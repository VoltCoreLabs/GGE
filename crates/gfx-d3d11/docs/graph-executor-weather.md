# Owned checked G11 component-light graph (provisional)

The exact original approved SM5 `CSWeatherLight` is a closed private owner
recipe, not a generic exposure or whole-frame tint. No actual GTA clock,
weather or lighting authority is invented. The existing Graphics weather/
solar timeline qualifies explicit owner-authored input and coefficients; this
graph admits those exact current coefficient bytes, not a wallclock or
unverified game inference. The unsafe owner also attests the actual reviewed
bytecode and that the native current sources represent separately authored
components. COM descriptors and a graph receipt alone cannot establish that.

* Ordered t0 original scene-linear RGBA32F; t1 direct, t2 ambient, t3 sky
  contributions; t4 explicit geometry/sky/validity mask; t5 forward D32-family
  device depth. Dedicated semantic domains are input-only and distinct from
  existing fog/GI/material roles. Single sample, exact bounded extent (4096
  per side, 262144 pixels), exact device, current epoch/submission and actual
  distinct backings/views checked before optional dispatch. A clear depth
  value is not proof of sky.
* Ordered u0 scene-linear RGBA32F, u1 internal diagnostic [valid,
  geometry/sky, changed, reserved]. No external/previous/next history output
  in this recipe; diagnostics never exported. Generic compute/fullscreen
  cannot use the dedicated G11 domains. Actual fixed 8×8 guarded dispatch,
  independent arena storage, no alias with original or other sources.
* Private 64-byte native DEFAULT CB allocated at setup; exact current owner
  upload between active-frame leases validates nine raw finite nonnegative
  normal-or-zero gains [0,2], reserved float zeros and unsigned exact extent/
  zero reserved words. Full actual upload+device health stamps exact
  submission. Any failed/stale/foreign upload invalidates previous proof;
  missing/wrong stamp refuses before resource binding/frame admission. No
  raw CB getter, no hot-path allocation or GPU wait. Retry same frame before
  admission using already-valid proof (without repeating the native upload).
* Master OFF or unknown owner source must select original bypass, including
  no optional allocation in OFF-only setup. Identity gains may be explicit
  ON for diagnostics (valid source identical raw color); zero gains are
  valid explicit attenuation of only the defined components, never a global
  black filter or master OFF. Unknown/unqualified per-pixel source preserves
  actual original (malformed base → zero/unavailable); unclassified residual
  and raw inactive color/alpha are preserved, subject to shader HDR bounds
  on changed channels. No rendered fog, precipitation or weather injection.

`weather_graph` authored native ordinary Windows x64 WARP fixture compiles
and reflects exact original HLSL test-only (9 bindings, 64-byte CB, 8×8).
Actual same static source allocations re-attested on distinct owner
submissions, real D32 and 5×3 authored geometry/explicit sky/decomposition
chart. It uses independent f64 per-component arithmetic and exact diagnostic,
fallback, signed-zero/subnormal untouched channels/alpha/source bytes for
identity, changed and zero coefficients. It checks wrong native source/
component role/alias/current stamp/CB extent/reserved/NaN/subnormal/foreign
and stale controls, exact original bypass, preadmission refusal preserving
poisoned output/state, actual dispatch counters, and stale arena ticket after
retire. Fixture-only native readback outside graph calls. Portable
`weather_plan` validates exact typed source/storage/shape. No native run,
game, physical GPU, performance or full P04.3 acceptance is inferred from
cross-compilation.

## Optional common graph marker witness (owned laboratory)

The companion ordinary Windows WARP native fixture uses the same checked
recipe and independent pixel/source/state oracle; the original unprofiled
fixture is unchanged. The closed GraphProfiler marker attribution is one
actual effect lane (ordinal zero), not an arbitrary supplied label. A missing
current native control proof refuses before any profile timing record or graph
work; the rightful same submission then records an actual native aggregate
and single calibrated pass interval. The private one-slot ring is filled:
next active graph still executes and independently verified consumer succeeds
while timing is full, then OFF returns the exact current original with no
optional pass, CB upload or new query despite full ring. Both actual selected
outputs and original are copied to a distinct same-device consumer and get
real Flush/health before any timing is accepted by the standalone owner.
After independent readbacks outside the bracket, one bounded DONOTFLUSH poll
sequence validates actual owner/frame, frequency, calibrated interval ordering
and marker containment. Direct test stdout contains the raw native aggregate
and marker receipt of exactly the recorded acknowledged frame, with exact
separate full/OFF frame labels and no invented timing values. Aggregate is graph-only (no producer/consumer/readback
work), not measured FPS or GPU completion. No GTA/physical GPU/production
capability or full-card acceptance claim. Actual native execution pending
ordinary Windows CI.

## Validated weather intent and explicit owned lab timeline

A separate test-only companion maps the exact validated v2 Master and
`effects.weather` request, phase and weather enum to the existing typed
`weather_light::Planner` / `Work`. There is no inferred game clock, player
location, lighting or preset-quality measurement. The test owner explicitly
authors a synthetic solar clock at the chosen documented anchor and supplies
all current exact ordinary native source views, COM backing identities,
semantic roles, extent, sample count and generation/submission. `Work` yields
the actual private native CB bytes, never a fabricated full-frame filter.
Producer attestation and all checked-G11 native graph bindings are separate
qualifications; an unknown/stale view cannot acquire effect authority.

The companion exhausts the closed six weather/six phase mappings and rejects
legacy v1 before graph work. With actual authored WARP HDR plus explicit
direct/ambient/sky/depth/mask, Master-OFF and the individual weather toggle
OFF return actual original only; no optional control upload or pass. Day/Clear
→ Rain start/mid/end at a synthetic 2 s transition and a qualified explicit
200 s advance to Sunset exercise the exact typed plan and independent f64
profile interpolation and all-pixel native oracle. A too-fast Night jump,
missing inputs and stale produced input stamp refuse before the native graph
or consumer/config adoption. The planner's lost continuity is not silently
restored; after OFF a separately qualified fresh endpoint is valid. Every
accepted result is copied to an independent same-device owner target and
Flush/health checked before planner commit and local revision adoption.

Finally actual new Dawn/Storm-target graph work produces a demonstrably
changed optional output while an injected failure refuses the consumer
boundary. Prior consumer bytes, owner frame count and committed preset stay
exact; pending planner work does not commit and the failed lab owner is
poisoned. No retries of uncertain work. This is a standalone native fixture,
not IPC/game application or authority to infer a real host weather/solar
state. Native execution is pending ordinary Windows CI. No game, physical
GPU, visual performance, FPS or full acceptance claim. Only existing
workspace packages are added as Windows **dev** dependencies for this test.
