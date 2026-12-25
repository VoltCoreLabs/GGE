# Owned checked G07 fog recipe (provisional)

This extends the owned graph only; no GTA hooks, live weather acquisition, frame
presentation, production capability claim or physical performance evidence.
The exact reviewed original SM5 `CSFogVolume` shader is a trusted recipe of the
private serialized owner. Native COM descriptors do not prove its semantics or
that a producer identifies real scene geometry.

* All six ordered reads are explicit current-submission inputs: scene-linear
  RGBA32F original; independent background; D32-family back depth; straight
  RGBA32F front layer/coverage; separate D32-family front depth; and explicit
  surface mask. The two depth roles are distinct semantic domains even though
  they share a native format. Typed single-sample views, exact extent/device/
  epoch/submission and distinct backing are requalified before work. A clear
  depth alone never proves sky. No implicit reconstruction or old-frame loans.
* The three ordered RGBA32F writes are internal arena storage: scene-linear
  fog output and two non-exportable optical/sample diagnostics. Their backing
  must not alias each other or any input. Only the scene-linear color can be
  exported. Generic recipes cannot access the dedicated fog domains. The graph
  uses the actual checked 8×8 dispatch and existing scoped native state guard.
* Setup allocates one private 128-byte constant buffer per registered controls
  object. The owner uploads exact current validated fog control bytes between
  native leases. Validation includes dimensions, finite radiance/projection,
  reserved fields, effective positive density and bounded 16/32/64 steps.
  The actual serialized upload and health check publish the exact submission
  stamp; foreign, stale or invalid upload attempts invalidate it. No arbitrary
  raw CB access, optional per-frame allocation or GPU wait. Wrong/missing
  controls refuse before native binding or frame admission, not after a partial
  dispatch. A successful upload can be reused for a retry of the same
  submission before actual admission (without another upload).
* Master OFF/neutral effective density must select the original bypass variant
  (no optional shader/CB allocation required for OFF-only setup, no dispatch,
  no output initialization, no state changes). Within the ON shader, unknown
  mask, inconsistent explicit source composition, invalid front depth and
  malformed pixels follow existing deterministic per-pixel fallback. No
  undeclared blending or hidden state.

`fog_graph` is an ordinary authored Windows x64 WARP fixture. It compiles the
exact original shader with real test-only FXC and reflects bindings, thread
group and CB offsets. It creates genuine typed D32/SRV scene sources and actual
arena output textures; checks the full odd 5×3 chart at two density/quality
settings with independent f64 homogeneous Beer–Lambert/isotropic radiance,
exact fallback/alpha/diagnostic rows, original identities/pixels, real guarded
native state and no-write/no-dispatch refusals. Native reads occur only in the
fixture outside the pass lease. The portable `fog_plan` tests enforce distinct
semantic domains, bounded formats, authority and internal diagnostic storage.
Cross-compilation does not execute WARP or establish physical GPU, game or
effect acceptance.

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

## Validated fog intent does not invent the environment

The separate native test-only companion accepts only exact schema-v2 Master
and `effects.fog.enabled` as an explicit **gate** for G07, not a density or
performance claim. The actual owned chart and fixed camera/light/tint
constants are already explicit; each active call additionally receives an
independently authored normal finite effective density and 16/32/64 steps.
Missing/invalid medium refuses before CB upload, native graph, consumer or
local config commit. Zero/positive-subnormal effective density uses current
original only; raw negative nonzero and NaN/excess/invalid steps refuse.
Disabled Master or disabled fog needs no optional environment or pass.

The fixture's three actual WARP fog dispatches use the exact checked G07
native graph, full existing independent f64 fog/pixel/source/state oracle,
then a distinct same-device actual consumer CopyResource/Flush/health.
Weather/phase/quality of a separately validated preset may change but with
the identical authored medium actual fog/output diagnostics remain byte exact;
conversely the same preset with independently changed medium changes actual
native pixels but does not invent a preset revision. Rejected requests and
original-only paths keep optional output and native host state unchanged.
The local test owner commits config only following the genuine consumer,
not an IPC ACK, game effect or physical performance inference. The existing
native unprofiled and profiled cases are unchanged. Windows native run still
pending CI; no new dependencies beyond the companion G11 Windows test edges.
