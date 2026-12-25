# Owned checked G08 sparse cloud-shadow graph (provisional)

This is the same original Graphics ground-to-sun shadow shader including
the exact approved P06.1 cloud volume source, not a second density/hash
implementation, a screen-space darkening filter or guessed GTA input. The
ordinary graph owner must attest the exact approved bytecode and the
qualified current `cloud_shadow::Work::constants()` from the existing P06.1
volume and matching owned geometry. This graph does not itself acquire the
independent volume provider or a real game lighting stage.

* Exact ordered sparse t2 original scene-linear RGBA32F, t3 explicit direct
  sun contribution, t4 actual ordinary single-sample D32-family receiver
  depth, t5 explicit world normal+validity, t6 explicit authorized receiver
  mask. Dedicated semantic domains are current input-only. Native whole
  backing identity/device/format/extent/epoch/submission requalified before
  work; clear depth does not prove a ground receiver. Actual u2 distinct
  scene-linear RGBA32F, u3 optical [entry, exit, T, steps], u4
  [receiver-qualified, ray-hit, changed, reserved]. Outputs are private
  arena storage: diagnostics never exported. No external/history outputs.
* The only sparse compute exception is the exact private registered G08
  plan/pass. Existing graph paths remain dense from 0. No arbitrary public
  slot offset, no binding nulls to t0/t1/u0/u1. The actual all-stage guard
  observes untouched prefix resources and rejects read/write backing
  aliases; it restores exact affected slots/counters. A native guard refusal
  after logical admission poisons the CPU frame rather than publishing an
  output or claiming work.
* Setup allocates two private DEFAULT CBs (unchanged P06.1 144-byte b0 and
  32-byte receiver b1), exact context/device/epoch/extent, no raw CB getter.
  Both wires validated against bounded raw cloud/weather/projection/strength
  ABI (positive effective peak/coverage/strength, upward sun, 16/32/64
  steps, finite ranges/reserved fields). Both full actual serialized uploads
  and device health must succeed before the current exact submission proof
  is published; any failed/stale/foreign attempt clears the proof. A sealed
  crate-private copy of exact uploaded volume **and** receiver bytes is
  published/cleared as one proof, for combined march/shadow exact density
  equality and fixed-axis camera/tan half-FOV comparison, not external
  authority. Actual D32 near/far and source/ray meaning remain explicit
  separately qualified owner attestations. Current
  proof verified before binding or frame admission. No optional per-frame
  allocation or GPU wait. OFF/effectively empty/unknown must select original
  bypass; OFF-only setup needs no optional shader/CB/arena.
* Attenuation applies only to actual qualified direct sun contribution,
  preserves raw inactive channels/original alpha, no ambient/emissive/HUD
  inference. Unknown/invalid receiver or no intersection follows existing
  fallback. Invalid base is diagnostic zero. Actual known volume field,
  explicit upward ray and bounded midpoint integration; not physical
  performance, display or GTA proof.

`cloud_shadow_graph` authored native ordinary Windows x64 WARP fixture
compiles exact checked-in shadow with a scoped one-name in-memory native
FXC include serving exact original volume bytes; also compiles actual
`CSCloudTemporalMarch` from unchanged original source and reflects both
programs (sparse shadow only t2..6/u2..4, dual exact CBs, dense original
march b0/t0..1/u0..2). Actual D32 and 5×3 chart with explicit ground receivers,
miss/invalid/fallback, known direct+neutral residual and raw alpha. Independent
f64 wrapping lattice/weighted interpolation, weather/height/detail density and
midpoint Beer–Lambert optical/color oracle for two time/strength/quality wires.
Actual original cloud march on three matching ground-to-sun rays per setting,
same volume bytes except receiver-origin coordinates, compares actual
transmittance and interval (separate private native outputs). Real bound
t0/t1/u0/u1 including native hidden counter 7, touched high slot and distinct
sentinel pixels before/after; actual prefix read→output and input→prefix UAV
aliases refuse before dispatch and preserve exact native state/content.
Wrong/stale/missing/empty/foreign dual control stamp, aliased/stale input,
exact original OFF and arena retirement checked. All readback and counter
probes outside active guard. `cloud_shadow_plan` validates portable typed
source/storage/shape. Actual WARP execution, physical/GTA/full P06.3
acceptance remain separate.

An additional native private dual-upload receipt test checks both copied wires
against actual valid/stale/invalid/foreign/epoch attempts and proves neither
wire survives a failed attempt independently; native execution remains pending.
