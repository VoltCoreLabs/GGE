# Provisional owned D3D11 compute/fullscreen graph executor (P02.1)

This component exercises the checked CPU [all-port plan and session](../../core/docs/execution-plan.md)
and the prerequisite P01.4 [affected state and resource owners](affected-state-and-resources.md)
together on an **explicit private owned immediate FL11.0/11.1 context**. It is not a
hook, game adapter, arbitrary shader sandbox or completed production render graph.

- Setup registers only immutable checked plans and the exact trusted compute or
  fullscreen recipe for every selected pass. The original compute-only `attach`
  remains available; `attach_mixed` also admits fullscreen `GraphicsRecipe`.
  Compute passes use ordered t0.. and u0..; graphics passes explicitly partition
  the ordered graph SRVs into VS t0.. and PS t0.., and write contiguous color
  RTVs plus at most one final D32 DSV. All outputs have one exact extent. No
  uninitialized-target read or blending is enabled: the fixed graph rasterizer,
  full viewport/scissor, no blend, disabled or always-write D32 depth, and no
  stencil preserve the CPU full-overwrite contract. Composition reads distinct
  declared SRVs; no arbitrary geometry, in-place load, discard, stencil or MSAA.
  The separately trusted shader contract must establish exact linkage, slots,
  group size or fullscreen coverage, semantics and every complete output write.
  The executor does not compile shaders, infer these facts from COM, or perform
  an implicit resolve. Fixed fullscreen states are created once at mixed setup,
  never in a frame; an Off-only or compute-only setup creates no such states.
- The qualified shape subset is ordinary single-mip, single-slice, single-sample
  typed RGBA8/16F/32F and R32_UINT with actual matching SRV/UAV or SRV/RTV views.
  A D32 depth family may be read through its actual R32_FLOAT SRV or written only
  by a qualified fullscreen recipe's writable D32_FLOAT DSV. Compute depth writes,
  multiple DSVs, non-final DSVs, differing output extents, MSAA,
  shared/tiled/wrapped/foreign backing, arbitrary subresource aliasing and
  unsupported format/role combinations refuse;
  callers outside the qualified subset must keep the original unaffected path.
  The native fixtures directly exercise RGBA32F compute and multislot fullscreen
  RTV, plus D32 input and output on WARP; the remaining descriptor variants and
  external DSV actor are not claimed as tested effects.
- Every active graph binding is checked before any dispatch: actual canonical
  IUnknown resource identities (including each SRV/UAV's native GetResource),
  exact native descriptor/device, current explicit producer epoch/submission,
  declared imported key, exact arena ticket and bound current ResourceSet.
  Transient aliasing is permitted only for the exact checked scratch slot with
  disjoint inclusive lifetimes; all other whole backing aliases refuse. The
  actual native producer must attest authenticity/scene semantics, never merely a
  synthetic ID. Previous-history backing must match the preceding fully committed
  frame, and the next history cannot alias it. A new generation/arena cannot reuse
  a stale executor or ticket. Off's zero-pass plan returns the actual original
  qualified SRV/texture, with no compute dispatch, allocation or history commit.
- Each active execution owns one **short** P01.4 PassScope beginning after graph
  admission and ending before any borrowed output is returned. The zero-pass Off
  execution acquires no such scope; serialized upstream producer and downstream
  readback work between executions does not interleave with a live lease. Each
  actual pass is admitted and executed by the matching scoped compute/fullscreen guard. It
  restores the exact touched state and refuses existing host binding hazards.
  Logical full-write receipts are adopted only after the actual dispatch witness
  and post-guard device-health observation; a failure or incomplete frame poisons
  the session, not a partially updated history. This does **not** establish GPU
  completion, restore modified resource contents, or verify arbitrary shader
  output correctness. NativeFrameReceipt and NativeExport expose only read-only logical/native
  getters; copying a label or view is not authority to replace or retag the receipt.
  Actual owner submission or Present remains separately checked. Exports are borrowed qualified views, not scratch leases
  or permission to retain stale COM clones.
- Setup allocates the bounded plan/recipe and CPU binding-buffer capacity. Native
  resource allocation is the external arena owner's explicit generation setup;
  the execution path uses bounded stack arrays and does no graph compilation,
  resource allocation, Flush, Map, copy or GPU wait. COM and CPU costs are not
  measured; logical texel bytes are not measured VRAM. A caller-owned arena may
  remain resident when a previously enabled plan is turned off.

Run `cargo test --locked -p gge-gfx-d3d11 --test graph_executor` on Windows x64.
The real WARP fixtures compile original test-only SM5 with D3DCompile and verify
actual reflection (typed slots/group size), then independently read every output
pixel, canonical resource identity, prior-generation history, exact scratch reuse,
prebound shader/SRV/UAV state and still-owned sentinel bytes. Cold → warm → off
uses different actual frame inputs and two native history textures; malformed
view/foreign device, actual resource alias, inconsistent scratch slot native
identity, stale/foreign arena/history, unsupported compute depth-write/MSAA and device
or resource generation admission refuse. A deliberate high-slot host SRV hazard
refuses the second native pass after the first really wrote; no next export or
history is returned and further admission remains poisoned. A separate actual
D32 clear and sampled R32_FLOAT input exercises the qualified depth read path.
A distinct mixed fixture uses real compute → fullscreen color+depth → fullscreen
MRT (with actual D32 sampling) → compute, reflected VS/PS stage SRV and color/depth
output signatures, external color RTV, one reused scratch physical texture across
UAV and RTV writers, and paired exact output pixel/native state/sentinel evidence.
Invalid DSV ordering/multiple DSV/output extent and wrong external RTV roles
refuse before any dispatch. A subsequent mixed frame really writes its first
compute scratch, then a host PS t127 alias refuses its color/depth draw: no
new external receipt, both prior external textures and B stay byte-exact, and
next frame admission is poisoned. All staging maps are explicit test diagnostics after
execution; there is no shader compiler or readback in the library path.

This provisional bridge needs the exact accepted P01.4 guard and P02.1 CPU
contract, actual Windows WARP CI and later physical adapter/real host evidence.
The finite compute/fullscreen overwrite scope does not claim arbitrary geometry,
in-place blending, D24/S8 stencil writes, MSAA, in-game PreUI/HUD, native history
quality, physical VRAM, GPU timing, FPS or GTA effects.

### Verified owned G01 histogram and exposure meter recipe

The narrow additive recipes `PassRecipe::LuminanceHistogram` and
`PassRecipe::ExposureResolve` support the **exact** existing original exposure
SM5 ABI. Unlike ordinary output-derived image compute, histogram takes exactly
one qualified single-sample R32G32B32A32 float scene-linear HDR input
(maximum 4096 per side), dispatches from **input** extent with 16×16 threads,
and writes only the exact internal typed R32_UINT Buffer[256]. After native
all-port/identity/whole-view checks and ordinary affected-state hazard admission,
the crate-private compute guard clears exactly that admitted u0 buffer to zero
before dispatch. On alias/refusal the buffer is not cleared. No caller-selected
clear target, raw/structured variants, transient/export/import buffer, counters,
or arbitrary group count are introduced. Reset/adapt consumes typed bins t0,
optional exact paired previous `ExposureMeter` t1, writes the declared
`NextHistory` float4 1×1 texture u0, one 1×1 dispatch with exact 32-byte b0.
Generic compute/fullscreen cannot access the internal histogram, and neither
can write an ExposureMeter. Generic compute/fullscreen cannot consume a
meter for arbitrary image processing either. The dedicated `ExposurePreview`
recipe is the verified SDR preview path; it requires the exact current
next-meter Resolve writer and actual Histogram writer from the identical HDR
logical source. Explicit paired history is the sole meter storage role. A
meter HistoryKey binds its stable HDR logical source and shape across all registered
cold/warm variants (native actual frame backing may still change through the
same stream). A different independently valid HDR stream cannot adopt its
prior meter without rebuilding its qualified generation. The
unsafe owner still attests the exact verified original shader bytecode, linkage,
qualified full writes and native semantics; GraphExecutor checks roles, shapes
and actual object identity, not arbitrary shader contents. Existing texture/depth
recipes, finite guard and logical receipt/Off semantics are retained.

The native `cargo test --locked -p gge-test-harness --test g01_checked_graph` fixture verifies the
checked-in exact DXBC manifests, then submits two distinct known finite owned
17×19 HDR frames so every 16×16 histogram group and every output pixel must be
covered. Actual histogram/EV/reset/adapt/SDR readback is independently computed
in f64; all bins are verified after a deliberately nonzero initialization and
again after changing input. It deliberately provides a finite nonnegative HDR
producer with valid alpha and positive metered population to fulfill the existing
fullscreen full-write trust contract: actual `PSExposedSDR` may discard malformed
inputs. This is **not** unrestricted input support or a proof that arbitrary HDR
can safely be exported. OFF returns the actual original resource, no optional
pass/clear/history or modification to the previous native output; subsequent
warm admission refuses the retired prior meter even though the bytes exist.
Wrong native meter backing substituted for histogram refuses before clear and
the same submission can still use the rightful typed arena buffer. Native high PS
slot alias blocks before any histogram clear; actual buffers/pixels, prior output,
state/poison and separate owner semantics are observed. Readbacks are explicit
outside graph scope; no native CI result, hardware timing, game or release claim.

### Separate checked G01 HUD composition (owned qualification)

The companion native test `actual_checked_g01_hud_independent_from_pre_hud_histogram_and_sdr`
in the same `gge-test-harness --test g01_checked_graph` target declares four
actual ordered passes: HDR histogram, reset meter, pre-HUD SDR, then display
HUD composite. The final fullscreen pass's four declared PS reads are the
pre-HUD SDR result (`G01SceneDisplay`, retained/transient), an independent
current authored RGBA8 UNORM HUD input (`G01HudDisplay`, Input only), the
exact qualified current next meter, and the same current HDR input (validity
only). `HudComposite` requires the actual dedicated `ExposurePreview` writer
of that same pre-display texture with the identical HDR and meter; the
original preview/HUD bytecode and full-write/finite-source qualification still
require the trusted owned adapter. Generic recipes cannot mint or consume
these dedicated display roles. The pre-display result can be explicitly
exported for owned diagnostics, never the isolated HUD source. The original
Graphics `owned_hud_composite_ps.hlsl` is compiled by actual D3DCompile in the
Windows test with strictness/warnings-as-errors/optimization; actual reflection
requires exactly four named ordered float texture SRVs and one float4 SV_Target0.
The existing shipped exposure/fullscreen source bytes still pass their exact
manifest verifier. This is test-only shader compilation; the separate Graphics
SDK FXC tests and eventual packaged bytecode remain independent.

The two actual 17×19 finite HDR inputs have identical scene bytes with varied
positive alpha and different explicit HUD bytes, including zero/opaque/partial
alpha. Every histogram bin, meter value and pre-HUD SDR byte must remain
identical across the pair; actual final composite pixels must differ, with
raw exact transparent/opaque endpoints and independently computed f64 sRGB
decode → straight-alpha source-over → encode (≤1 code partial). Both actual
inputs remain unchanged. Structurally legal actual setup variants with a
crossed HDR preview input, crossed HUD HDR input, a separate independently
valid second current histogram/resolve meter, a generic HUD domain or generic
fullscreen consumers refuse at their exact dedicated pass before any native
work. Independently legal cold/warm meter variants with different logical HDR
streams or extent changes also refuse combined registration; the same stream still registers.
A substituted HUD source aliasing the pre-HUD output
refuses before histogram clear/dispatch and preserves actual prior sentinel
bytes, then the same submission with rightful source succeeds. OFF selects the
actual original HDR object and bytes with zero optional passes; previous bins and
both SDR outputs remain unchanged. Actual affected t0..t3 and prior shader
bindings are independently observed after each call. Finite qualified ownership
is essential: existing preview/HUD shaders can discard malformed inputs; no
arbitrary input or native game stage authority is inferred. Actual Windows
execution, physical timing, real Legacy HUD capture and complete G01 acceptance
are not established by this cross-compiled fixture.

### Closed typed G02 frame graph recipe (owned qualification)

The exact `AmbientOcclusionGather`, `AmbientOcclusionResolve` and
`AmbientOcclusionComposite` native recipes accept only the reviewed owned
G02 shape/port vocabulary, bounded 8×8 groups and fixed b0 sizes. The first
reads current actual D32 forward depth + world normal from one checked
fullscreen producer and writes internal factor + metric position. Geometry and
resolved factor use explicit next-history storage, never an arbitrary imported
previous backing. Resolve checks its actual declared gather lineage: previous
factor, depth and normal are the exact corresponding history pairs, and the
current motion is from that same geometry producer. Cold resolve binds t0..2
and **explicitly nulls t3..6 through the same affected-state guard**, restoring
all slots on return; warm binds all seven. Composition reads known explicit
ambient input and current base, and only the declared resolved factor written
by the exact resolve recipe. Generic compute/fullscreen cannot access the
new AO-specific types or write their history; normal legacy shape/recipe
semantics and G01 remain unchanged. Admission is structural and native identity
qualification, not shader-bytecode introspection: the unsafe owner separately
attests exact verified original shader/linkage, correctly qualified full-write
inputs and constant values. No arbitrary game attachment or inferred ambient.

The companion exact owned fixture is `cargo test --locked -p gge-test-harness
--test ao_checked_graph` on Windows x64. It creates an actual 33×25 WARP
D3D11 scene with a private original fullscreen D32 + normal/motion MRT
producer. The fixture compiles the original reviewed three AO HLSL programs
with D3DCompile strictness/warnings-as-errors/optimization and the exact
common include, independently reflects typed resource order and groups, and
uses verified existing fullscreen VS bytes. This test-only path does not
replace the separate Graphics SDK FXC packaging/reflection contract.

The real cold and two warm frames use native ping-pong depth, normal and AO
history. Every native depth/normal/motion pixel, gathered factor and metric
position, temporal outcome and composed color is compared with the analytic
owned scene and an independent f64 oracle. Stationary history admission,
changed-depth rejection, invalid motion, contact and sky-neutral cases are
positive-conditioned. Exact original/ambient bytes, alpha and preexisting
CS t0..6 sentinel bindings are independently inspected after graph execution.
A separate motion writer, wrong generic recipe or constant size are refused
at setup. A distinct actual same-arena depth substituted for the previous
history backing refuses before dispatch; the rightful same submission then
works. OFF returns the actual original object and bytes with zero optional
passes, retains prior AO/output bytes, and expires history. The fixture is
an authored native test, not a received CI pass, physical GPU measurement,
actual game input qualification, owner Present/ACK or full-card acceptance.

Every registered AO factor history key additionally binds the complete exact
factor/depth/normal `HistoryLink` tuple at native recipe setup, even for cold
resolve without previous read ports. A matching global history schema alone
cannot admit a different geometry pair for the same factor in another variant.
The native regression declares two separately produced D32/normal/motion
sets and the same complete shared history schema: both the A-derived cold
and B-derived warm plans individually qualify, but together they refuse the
changed factor lineage. A stable A/A tuple with the same independent second
producer still qualifies. No GPU operation is needed to reject that setup.

### Closed typed G05 SSR frame graph recipe (owned qualification)

Dedicated `ReflectionGeometry` accepts exactly the no-read fullscreen owned
normal/motion/material MRT with final forward D32, one qualified geometry
writer, material/normal/depth next history. `ReflectionTrace` consumes this
exact current tuple and an explicit owned original scene-linear float4 input;
its fresh signal is internal scratch and its discrete hit is next history.
`ReflectionResolve` binds exact current trace/geometry and either cold five
SRVs with t5..10 explicitly nulled by the affected-state guard, or all eleven
warm SRVs with previous signal/hit/depth/normal/material corresponding to the
same current history links and current motion from the same geometry writer.
Every resolved reflection history key binds the stable full five-link tuple
across every registered variant, including cold. `ReflectionComposite` admits
only the exact resolved writer, current material and original input used by
its trace (no independently substituted base or material). Ordinary generic
recipes cannot access the SSR-specific domains; the dedicated native compute
recipes check exact 8×8 groups, bounded extent, fixed 48/64/no-b0 and native
constant descriptors, current device and structural port roles. The unsafe
owned caller separately attests known unreflected original radiance, verified
actual shaders and correct full-write ABI; no inferred materials, arbitrary
bytecode trust, game scope, or physical GPU evidence. Existing AO/G01 kept.

`cargo test --locked -p gge-test-harness --test ssr_checked_graph` is the
separate authored Windows x64 WARP fixture. Actual private fullscreen 33×25
D32 + world normal/motion/material MRT renders a known static floor and wall.
The original reviewed three SSR HLSL sources are compiled by actual strict
D3DCompile (one exact common include), reflected for named ordered float
texture/UAV ports and group/b0 size; existing fullscreen VS bytes pass their
manifest check. This test-only compilation is separate from the Graphics
SDK FXC bundle verification. Full actual native depth, motion, normals,
material, trace, discrete hit, temporal outcome and composed pixels are
checked against the analytic owned scene and independent f64 metric trace,
history neighborhood clamp and compositing. A deliberate small original
wall radiance change produces an actual nonzero warm blend with preserved
current confidence; a later independently invalid receiver/hit motion
partition requires both distinct rejection reasons. Miss/alpha/original
bytes are exact and real preexisting CS t0..10 sentinel slots are restored.
Generic geometry/trace recipes, wrong CB size and a different base at
composition refuse setup. A distinct actual same-arena prior hit texture
refuses before work and the rightful same submission then succeeds. OFF
exports exact original identity/bytes with zero optional passes, preserves
previous hit/reflection/output bytes and invalidates history. These are
authored native tests, not actual Windows execution, game input authority,
physical performance, or owner Present/ACK evidence.

### Closed typed G03/G04 diffuse graph recipes (owned qualification)

In the separate `graph_executor/gi.rs` setup helper, exact `DiffuseGeometry`
produces normal/motion/albedo MRT and final forward D32; the three geometry
history targets are from this same qualified native producer. `DiffuseGather`
reads exact current depth, normal, direct-only input, albedo and explicit sky
input; its independent fresh bounce+sky and gather diagnostics are internal
scratch. `DiffuseResolve` requires both fresh lanes from the same gather and
its exact current geometry tuple. Cold uses five current SRVs and explicitly
nulls t5..10 inside the same scoped guard; warm uses eleven and exact previous
bounce, sky, depth, normal, albedo links with motion from the current geometry
producer. Either resolved lane's history key binds the whole stable five-link
joint tuple across registered variants including cold, so geometry or the
other lane cannot silently change. `DiffuseComposite` accepts explicit original
HDR input and both resolved signals from the same resolve, never a generic
color/result or crossed separate resolve. Distinct semantic domains refuse
ordinary compute/fullscreen access. Exact 8×8 groups, bounded extent, fixed
48/64/no-b0 and native CB descriptors/device checked at setup. The owner
separately attests actual verified shaders, full-write source and direct-only
radiance/albedo/sky authority; no feedback, arbitrary lighting reconstruction,
actual game or physical evidence is inferred from this structural contract.

`cargo test --locked -p gge-test-harness --test diffuse_checked_graph` is the
separate authored native Windows x64 WARP fixture. Actual private 33×25
fullscreen forward D32 + normal/motion/albedo MRT paints a known floor,
wall, and explicit visible-sky aperture. Direct-only and known sky float4
radiance are independent authored sources; original contains known direct
plus local ambient, no bounced feedback. Original three reviewed GI HLSL
sources are strict test-only D3DCompile+reflection exact named ordered ports,
8×8 groups and CB sizes; existing fullscreen VS manifest verified. Actual
all native depth/geometry/material/support/blocked/temporal/composed pixels
are compared with the analytic scene and independent f64 quadrature,
visibility, history clamp and composition. Four actual graph frames exercise
both lanes cold, a changed source with true warm contribution, bounce-only
with invalid receiver motion, and sky-only that cannot resurrect its previous
disabled history. Current support and alpha, original/direct/aperture/host
pixels and actual CS t0..10 sentinel slots are checked. Generic geometry or
gather, wrong CB size and composition crossing independently produced bounce
and skylight outputs refuse setup; a distinct actual same-arena prior skylight
texture refuses before work and the rightful same submission then succeeds.
OFF returns exact original identity/bytes with no optional passes, retains
prior output/lane bytes, and clears history. This does not claim received
native CI, actual game input qualification, owner Present/ACK or physical
performance. The separate SDK FXC package verification remains unchanged.

### Closed typed G06 directional contact graph recipes (owned qualification)

Separate `graph_executor/contact.rs` admits only exact `ContactGeometry`
normal/motion/receiver-caster-mask MRT with final forward D32, exact
`ContactTrace` current geometry and original+explicit direct component inputs,
internal fresh shadow/trace diagnostics and paired blocker history. Resolve
requires both fresh signal and blocker from the same trace, same exact current
geometry, and stable full shadow/blocker/depth/normal/mask history tuple across
cold/warm variants. Warm uses actual previous corresponding history and
current motion from the same producer; cold explicitly nulls t5..10 through
scope. Composition requires the exact original *and* direct component and
mask used by that trace and its resolved shadow (no crossed light source or
separate resolve). Generic recipes cannot access these specific domains.
Exact native 64/64/no-b0 and 8×8 groups, bounded extent and typed device/views
are checked. The unsafe owner separately attests known directional light,
original/direct decomposition, verified actual shader/controls, full-write
inputs and constant values; a light/projection/config discontinuity requires
explicit history invalidation and a cold graph. No game/physical authority.

`cargo test --locked -p gge-test-harness --test contact_checked_graph` is the
separate authored native Windows x64 WARP fixture. Actual private 33×25 D32 +
normal/motion/receiver-caster MRT writes a known receiver floor and separate
caster wall. Explicit owned original and its known direct component are
independent immutable input textures. Strict test-only D3DCompile+reflection
checks the original reviewed three contact HLSL programs' exact named float
SRV/UAV slots/groups and b0 sizes; existing fullscreen VS manifest verified.
Every native geometry, mask, traced visibility/path, blocker texel/depth,
actual bounded coarse/refinement count, temporal outcome, and composed color
is compared with the analytic scene and an independent f64 directional trace,
clamp and direct-only composition. Cold then stationary warm requires an
actual refined nonneutral contact and admitted history; a changed current
caster mask removes previous shadows and independent receiver/blocker motion
invalidations require both rejection reasons. Misses and alpha/source bytes
are exact, actual previous CS t0..10 sentinel slots restored. Generic
geometry/trace, wrong CB size and alternate explicit direct component at
composition refuse setup. A distinct actual same-arena previous blocker
texture refuses before work; rightful same submission then succeeds. OFF
exports exact original object/bytes with no optional pass, prior blocker,
shadow and output bytes untouched and history expires. This is separate from
SDK FXC bundle verification, not executed native CI, actual game/physical GPU,
or independent owner Present/ACK evidence.

### Closed typed G10 native material lighting recipe (owned qualification)

Independent `graph_executor/material.rs` defines `MaterialLighting` with
exact original, explicit forward D32, known normal, material class, albedo,
old direct, old ambient and skin profile inputs; writes distinct owned
scene-linear result, direct/ambient internal targets and diagnostic. All
semantic sources are exact input roles with current producer epoch/submission
and actual distinct native backing/device/format; no generic recipe accesses
material-specific domains or exports diagnostics/target components. Private
thread-affine `MaterialConstants` owns exact native DEFAULT 80-byte b0 and
one immediate context/device/epoch/extent; validated raw finite projection,
unit light/normal positive strength, bounded nonnegative normal-or-zero
radiance and exact reserved/extent words. Actual full update and health
publish only the precise nonzero monotonic submission. Failed/foreign/stale
updates invalidate proof; graph checks current proof before bindings/pass
work, OFF does not require it. No arbitrary CB handle, no allocation/wait in
frame admission. The owner separately attests exact original verified shader,
qualified actual material/decomposition/source and known current lighting;
no inferred class, skin, game hook, physical GPU or release authorization.

`cargo test --locked -p gge-test-harness --test material_checked_graph` is the
separate authored Windows x64 WARP fixture. Actual private D32 is initialized
by native DSV clear; known normal/class/albedo/old direct/ambient/skin and
original color are independent native input textures of an authored 7×3
chart. Actual original reviewed shader is strictly D3DCompiled in the test
and reflects named t0..7/u0..3, fixed 80-byte b0 and 8×8 groups. Every output
pixel, direct/ambient target and diagnostic is compared against independent
f64 owned GGX/Smith/Schlick+bounded skin surrogate across forward and reverse
explicit light, including unclassified and inconsistent old component
refusal, exact original alpha/signed-zero/subnormal bits and skin-only
backlight. A separate actual WARP device/control cannot rebind the graph;
absent or malformed extent/zero/negative-subnormal control, stale submission,
actual alias and stale input producer stamp refuse before dispatch and preserve
native poison/previous output. The rightful same admitted frame succeeds.
Actual affected CS t0..7 and unrelated PS t127 native state, all immutable
input textures and D32 raw bytes remain unchanged. ON two submissions and
OFF exact original/no optional work; OFF-only graph needs no material CB or
arena. This is separate authored test-only native compilation, not a received
Windows CI pass, game qualification, physical performance or owner Present/ACK.

### Closed typed P06.1 owned cloud march/temporal graph recipes

Independent `graph_executor/cloud_temporal.rs` registers exactly one current
march and one resolve per active cloud plan. Both share the same private
actual native control object: exact validated 144-byte weather volume and
112-byte resolve b0, current camera+origin/extent, unit axes with right-handed
basis, finite bounded raw wire, nonempty volume and 16/32/64 march quality.
Cold has exact current camera as canonical prior, zero weight/advection,
history flag0 and explicit null t4..5 inside the affected-state guard. Warm
requires exact preceding successfully submitted graph session's camera,
volume, sequence, same density/seed/wind/quality and bounded clock/camera/
weather continuity, exact derived backward advection and fixed 0.75 weight.
Only a complete pair of actual native buffer uploads and health publishes a
current nonzero monotonic stamp; failure/foreign/stale clears proof. The
current proof is consumed once after genuine logical admission, before the
first native scope; prior private authority is then cleared and an admitted
work failure/unwind cannot publish old or partial history. Pre-admission
wrong loans/session refusals preserve the rightful retry. The
private prior camera/volume is session-bound and published only after both
actual guarded dispatches, final native device health and logical frame
finish; no physical GPU fence, Present or external owner ACK. OFF/non-cloud
successful frame and explicit history invalidation clear that prior. The
setup lineage binds the stable full scatter+geometry history links and
actual same private control instance across cold/warm variants, same March
producer and same original background/ray; generic recipes cannot read or
write specific cloud domains. An orphan marching recipe cannot register.
When the independently closed sparse G08 recipe is selected in the same
plan, compare both exact sealed current 144-byte weather volume wires before
any loan/logical/native admission or one-use temporal proof consumption. The
shadow shader assumes fixed +X/+Y/+Z camera axes; the current temporal camera
must have this exact basis and its two half-FOV values must match the current
G08 receiver CB exactly. No inferred near/far/geometry, public raw buffer,
or invented game provider. Caller still
attests exact original shader sources, correct full-write native ray producer
and explicit camera cuts/scene semantics, never actual game or physical GPU.

`cargo test --locked -p gge-test-harness --test cloud_checked_graph` is the
separate authored Windows x64 WARP fixture. The exact reviewed original
volume and temporal wrapper (single fixed known include expanded from the
exact checked-in volume source) and resolve are compiled with strict native
D3DCompile warnings-as-errors and actual reflection of the named full
resource/CB/group contract. An explicit actual 17×13 RGBA32F background and
world-ray/opaque-distance chart includes sky, partial volume clipping and
foreground before the volume. Three checked native frame submissions use the
same admitted arena, actual dual private controls and real ping-pong scatter/
geometry; the independent f64 weather integral and optical centroid oracle
compare every native march pixel. The separate f64 world reprojection,
nearest prior test, depth/optical rejection and current neighborhood clamp
verify all resolved/diagnostic/composited pixels, including actual admitted
history with nonzero contribution and previously occluded sky revealed on the
third submission. Current background and alpha are preserved. Actual alternate
ray/controls, orphan march and arbitrary generic recipes refuse setup; a
second graph session cannot reuse the first session's camera/volume history,
and wrong actual prior geometry backing refuses before dispatch. An already
consumed COLD upload cannot be reused by a second graph. The rightful next
warm submission succeeds. Actual first march then high-slot resolve-output
alias refusal leaves the resolve targets intact, consumes the attempted
upload and invalidates prior authority. Actual affected CS bindings and high PS sentinel,
untouched source bytes, exact OFF original/no optional writes, old history
refusal following OFF, empty-volume control refusal and cold recovery are
checked. This is authored native code/test, not received Windows runtime,
physical GPU timing, gameplay, displayed video or external owner ACK evidence.

The same test binary also authors a real combined owned WARP plan:
actual separate scene-linear cloud and direct-light-shadow output branches
from one explicit current base and matching authored native D32/ray projection.
No two independent colors are represented as a final combined game frame.
Two independently valid CB uploads with different volume time, receiver
half-FOV or rotated camera basis refuse before either branch touches
any native output, state, history, dispatch or proof. The rightful exact
current pair submits three native passes (march, resolve, sparse shadow),
cold then warm, with independent per-pixel f64 cloud radiance/centroid/
reprojection and direct-only shadow transmittance/optical interval checks.
Native source/depth and high-slot state remain exact; OFF is the actual
original with no new work and unchanged retained outputs. These are authored
owned Windows fixtures only, not actual native CI, production lighting-stage
qualification, visible GTA clouds, physical timing or Present acceptance.

### Connected owned G02 → G01 checked graph fixture

The `actual_ao_hdr_feeds_g01_meter_and_separate_hud_in_one_checked_graph`
test in `gge-test-harness --test ao_checked_graph` demonstrates a real
connected dependency, not two independent effect colors. The existing actual
33×25 D32 + normal/motion MRT producer feeds the guarded AO gather, paired
cold/warm resolve and explicit ambient-only composition; its native retained
scene-linear HDR output is the sole current input to the exact typed G01
histogram, reset/adapt meter, dedicated display preview and separate encoded
HUD. The original verified exposure/vertex DXBC and exact original HUD source
(strict actual native test-only D3DCompile/Reflect) are unchanged. The explicit
owned grayscale fixture near a real exposure bin edge ensures actual ambient
attenuation produces genuinely different histogram counts from the raw original,
not just equivalent data attached to a different handle. The existing AO f64
geometry/visibility/temporal/composition oracle is reused with this explicit
palette; each actual AO HDR pixel is metered by an independent log-bin and
trimmed-mean/adapt calculation, and the actual preview and final HUD pixels
are compared against independent f64 neutral display and straight-alpha sRGB
operations. HUD-only changes on the second stationary frame leave AO HDR,
histogram, meter and preview bytes exact but change the native final display;
the third known changed geometry exercises actual temporal rejection and fresh
metering. Crossed original-before-AO histogram, preview or HUD inputs form
otherwise valid graph plans but fail the dedicated native recipe lineage
before touching native outputs. Actual wrong previous meter backing refuses
before any pass, preserving the rightful same current submission. Source and
native state bytes remain exact; explicit OFF returns the original HDR with no
additional work, retains old native outputs and invalidates warm history.
Three submitted active owned frames each execute five actual compute dispatches
and three fullscreen draws. This is authored Windows WARP native fixture,
not a received native run, physical GPU measurement, gameplay effect or
GTA/ENB/production quality comparison.

### Optional owned graph profiling bracket

The existing unprofiled entry point and guard behavior remain unchanged.
`GraphExecutor::create_profiler` qualifies a fixed, bounded ring against the
exact private graph session/epoch and registered active variants. It currently
supports the following closed single-effect recipe labels (effect, ordinal):

- G01 histogram/resolve/preview/HUD (1, 0..3)
- G02 gather/resolve/composite (2, 0..2)
- G05 reflection trace/resolve/composite (5, 0..2)
- G06 contact trace/resolve/composite (6, 0..2)
- G07 fog volume (7, 0)
- G08 cloud volume march/temporal resolve/ground shadow (8, 0..2)
- G09 water/wetness (9, 0), G10 material lighting (10, 0), G11 weather (11, 0)

Every selected active variant must have the same ordered set of these labels,
within the existing 16-lane bound. Duplicate labels or more than 16 refuse
setup, never truncate or sum subsets. Generic owned graph work and the explicit
SSR/contact geometry prerequisite stay unlabelled but contribute to the whole
graph interval. Joint G03/G04 native gather/resolve/composite (and its dedicated
geometry) refuse profiling setup: a single shader performs both lanes and no
independent per-effect interval can be inferred or duplicated. An OFF variant
has all lanes disabled and submits no optional marker or pass.

`execute_profiled_frame` performs the same actual source/arena/native binding
and logical admission before opening one native aggregate/disjoint bracket.
Each measured pass gets its own short `PassScope` inside the actual marker
callback; the guard is dropped before the end marker. Unattributed passes also
use a short lease inside the aggregate. No producer upload, independent
consumer copy, Flush, readback or Present is inside the measured bracket. A
failed native or logical pass returns no graph receipt and the native ring
classifies the whole frame without numeric intervals. A final device-health
failure following the bracket invalidates any logical history and returns no
graph receipt. Full/unavailable timing still executes the same owned graph
work, never an omitted render; no new native query slots are allocated in the
execution path. Polling is one bounded oldest DONOTFLUSH check.

The immutable `ProfileSubmission` identifies actual ring owner, frame,
admission and status. It is not a consumer acknowledgement. Correlate a raw
completed timing receipt to that exact owner/frame and **separately** prove the
actual successful output-consumer boundary before attributing any timing or
feeding policy; never treat an unacknowledged, failed, unavailable or retired
frame as measured accepted work. The aggregate is the actual graph interval,
not a sum of lanes or a whole application/display frame. It is not physical
GPU, FPS, GTA or performance-target evidence by itself.

The companion `actual_profiled_ao_g01_graph_keeps_pixels_and_reports_one_clock`
uses the very same independent connected-graph pixel/histogram/exposure/HUD
oracles as the unprofiled test. It submits the genuine eight-pass owned graph
(one unlabelled actual geometry draw and seven closed measured stages) using a
one-slot native ring, verifies the second frame still renders fully when the
slot is occupied, then really retires and reuses the slot. The separate actual
owner consumer copies the current SDR output (or OFF original HDR) and checks
Flush/health and exact pixels outside the bracket. Actual calibrated valid
rows must share their frequency, fit the aggregate in exact order and satisfy
independent integer nanosecond arithmetic; invalid clock rows are entirely
typed discarded. A rival graph, zero submission or wrong previous meter
cannot open a bracket. A genuine host PS high-slot alias on the last HUD
output refuses after earlier passes, preserving the old output, consumer and
host state; the actual failed ring receipt discards every stage and aggregate,
with no consumer ACK, no later graph admission, and no fabricated numeric
receipt. These are authored native WARP tests, not a received native run.

Additional native companion fixtures exercise G05/G06 cold and warm geometry,
trace, paired temporal and composition, G08 exact same current volume and
receiver paired cloud/shadow cold and warm, and G10 explicit current material
lighting with their prior full per-pixel f64/native state/original OFF
oracles. The old unprofiled tests remain separate test entries and use the
same original path. Profile-only fixtures separately consume the actual
exported RGBA32F native outputs by exact distinct offscreen copy, health and
raw pixel readback outside every actual marker scope; only then poll the
one-slot ring and verify exact ordered keys, same raw frequency, containment
and independent integer nanoseconds. A failed clock is wholly typed discard,
not numeric timing; fixture output logs actual raw rows without inventing
measurements. Invalid prior history, mismatched qualified cloud volume or
stale material controls produce no query or output before rightful admission.
The independently qualified actual joint G03/G04 graph remains executable
without profiling but explicitly refuses single-effect timing setup. These
are owned WARP test fixtures only; neither Present, real gameplay timing nor
physical GPU measurements are implied.

### Joint G03/G04 native marker scope

The existing single-effect marker API continues to refuse the joint diffuse
shader graph. A separate `create_joint_diffuse_profiler` qualifies only
registered variants with the exact native **joint** gather, resolve and
composite sequence; the dedicated diffuse geometry and generic owned
prerequisites remain unlabelled in the aggregate. Other dedicated effect
recipes/geometry are refused by this joint API. OFF remains a disabled
schedule with no optional native query or pass. No G03/G04 per-effect
`PassKey`, raw `FrameReceipt`, or underlying single-effect `GraphProfiler`
escapes the joint wrapper. Its immutable `JointDiffuseReceipt` contains only
actual common native aggregate and three closed `JointDiffuseStage` values
for the combined native work, with exact opaque ring owner/frame. Never split,
duplicate, apportion, or project this interval into individual G03/G04
per-effect diagnostics or imply an independent cost. Native timing setup and
polling retain the existing finite ring/query limits and exact native
correlation. Ordinary native timing full/unavailable still renders the
complete qualified graph. A fatal internal correlation mismatch is distinct:
it retires the joint wrapper and later joint execution is refused before any
graph work. The native owner may separately execute a new compatible ordinary
unprofiled submission; it must not replay an already consumed logical frame.
This is not a public source of independently authenticated timings: a copied
raw interval alone has no authority for a third-party effect projection.
Timing remains distinct from actual output-consumer acceptance, physical GPU
measurement, FPS, and game work.

The companion actual WARP joint profile fixture retains the existing four
cold/warm/bounce-only/sky-only native source and output oracles, exact old
unprofiled test, actual wrong previous sky loan before query and rightful
same-frame warm submission, real one-slot full render and reuse, exact
separate offscreen consumer copies/health/raw pixel comparisons, and explicit
OFF current original with no query. A real late composition target alias in
host PS t127 refuses after earlier actual native geometry/gather/resolve,
leaves the previous output and host binding intact, emits only discarded
aggregate and joint-stage timing, never a successful consumer acknowledgement,
and poisons the graph against retry. Actual joint stage raw ticks are checked
for one common frequency, monotonic containment and independent integer
nanosecond arithmetic; wholly invalid clock rows are typed discarded. The
actual G01/G02 graph rejects the joint-only setup before work. The existing
single-effect profiler continues to refuse the actual joint graph. No native
run is claimed until Windows execution receipt.

### Explicit selected markers with actual complete graph aggregate

`create_selected_profiler` is separate from the all-registered and joint-only
profilers. This owner explicitly chooses a nonempty closed subset of actual
single-effect families; repeated or missing families and incompatible active
variant order refuse setup before queries. The selected family includes every
stage of that family actually registered in that plan, not unimplemented or
absent effect work. The original 16 marker / 8 slot bound is unchanged; too
many or duplicate marker keys fail rather than truncating, dynamically
choosing or fabricating a remainder. Every actual graph pass still executes
in the common native aggregate. Nonselected single-effect work, joint
G03/G04 work, explicit unlabelled geometry and generic owned work are distinct
coverage counts and have no numeric individual-marker rows. Each successful
`SelectedProfiledFrame` seals its exact native graph loan, immutable actual
selected/omitted coverage and timing submission; a copied setup declaration
alone provides no runtime authority. Correlate actual owner/frame and separate
successful consumer boundary, never infer an omitted cost from a difference
of common-clock intervals or attach it to the wrong effect. OFF remains the
true original with no stage or query, even with selected requested families.

The native connected companion selects only G01 in the actual G02→G01 eight
pass graph. Cold/warm coverage is four measured G01 stages, three explicitly
unlabelled G02 stages and one generic actual geometry draw, total eight; the
actual same full f64 AO/HDR/histogram/exposure/HUD oracle and independent
native consumer copy and state evidence are retained. The raw aggregate and
only the four ordered G01 markers are verified under one calibration; no
numeric G02 rows are invented. The same actual ring-full, wrong previous,
rival, OFF and late native failure/poison witnesses remain, with exact raw
bounded stdout for both all-registered and selected profiling. A joint-only
actual diffuse graph refuses an absent selected independent family. These are
authored native WARP fixtures, not a received native run or physical/GTA/FPS
result.

### Explicit owned cloud quality change in one native generation

The additional `actual_owned_cloud_quality_transition_cold_then_temporal_same_current_shadow`
companion uses the original typed `cloud::temporal::select` and checked native
G08 volume/temporal/shadow graph. Its explicit authored quality choices are
Low/Balanced/High = 16/32/64 march steps in the same actual native resource
and device generation. No preset tier is inferred or production adaptive
quality change claimed. Apart from the explicit clock and steps, exact actual
current volume bytes stay matched across the test. Each successful submission
uses the same exact current native paired volume wire in cloud and shadow,
independently compares every native pixel/optical/temporal diagnostic against
the existing f64 reference, verifies actual mixed geometry state, and submits
both actual current exports to separate exact offscreen consumers outside the
native profiling bracket. Same-tier adjacent actual accepted frames are warm;
a changed tier is cold. During 16→32, a forged warm host resolve first fails
the typed host encoder, then the actual qualified native private CB admission
refuses the same changed-tier warm proof without issuing a pass/query or
changing any graph output. No frame or consumer is accepted; explicitly
retire the old actual logical/native history and submit a later rightful
32-step cold frame. The subsequent 32→64 transition is directly classified
Settings/cold by the real typed host planner with no invented history; each
tier has a genuine warm successor, and final OFF is the original with no
optional pass/query. The old ordinary and profiled cloud fixtures remain as
separate test entries. This is authored native WARP quality-control and
history regression, not a received native run, physical GPU sample, realized
adaptive performance, product profile, or GTA result.

### Setup-time mixed physical scratch allocator

The optional `graph_scratch::GraphScratchLayout` bridges the checked compiler's
selected transient slot table into the existing actual `OwnedResources` arena.
The older callback-based `TransientPool` remains unchanged. For one exact
checked plan, list each scratch-writing pass's intended native recipe kind
(Compute or Fullscreen) in the checked order. The layout derives the single
physical descriptor per compiler slot: SRV+UAV, SRV+RTV, or both when disjoint
logical lifetimes need different writer kinds on that slot. Single-sample
D32 is admitted only for fullscreen writes and R32_UINT only for compute
storage in this allocator; ordinary RGBA8/16F/32F support either kind. An
unsupported shape, missing/extra writer, empty/Off plan, or invalid descriptor
refuses before native allocation. All extra explicitly owned descriptors
are appended outside the scratch mapping in the same budgeted table; neither
those allocations nor the writer-kind labels attest shader semantics or
authorize a retained/history/import/export port.

Allocate once on the serialized owned device, with the exact logical-byte
budget including all extras. The existing native arena creates, verifies and
owns every distinct allocation/view, rejecting unsupported native formats,
foreign identity, excess budget or partial creation. The resulting dedicated
arena exposes a shared borrow to the existing GraphExecutor and maps exact
plan+logical scratch ID to a generation-checked native ticket. A changed plan
(including one reusing its numeric PlanId) cannot use this mapping. Extra
tickets use a separate explicitly indexed tail.

Create a new arena for a different selected variant/extent. Retire only the
owned generation after use or on a health failure; no automatic reuse across
variant families and no context clearing, Flush, waiting or hot-path resource
allocation. The original GraphExecutor still checks every native binding,
actual registered recipe and lifetime/alias/epoch/current-content contract.
No initialized contents, physical VRAM, FPS or game application claim
follows from the logical allocation count.

The existing actual mixed native fixture now obtains its two physical slots
and separate D32 through this allocator, rather than hand-authoring the
scratch table. It retains all previous actual pass/output/hazard/poison and
state checks; the reused slot has both view types, the other only RTV/SRV,
and the exact total accounts for two F4 textures plus one D32. No new test
target or test case is required.

### Dedicated retained allocation for an exact variant family

The optional `graph_retained::GraphRetainedFamily` allocates one dedicated
resource per active retained logical ID across an exact checked setup
family. It requires the complete retained-write roster in each selected
pass order and refuses missing/reordered/extra or repeated writers. Only
the same logical ID with identical full shape/domain, pass ID and writer
kind can share a family allocation. A selected member switching that ID to
another storage role refuses. Distinct retained IDs are never pooled by
shape or lifetime. The exact typed compute histogram is Buffer[256],
not an R32 texture. Ordinary single-writer descriptors reuse the narrow
scratch allocator policy, without that allocator's role unions.

The retained descriptors are ordered by logical ID; independent explicit
owner extras follow separately. Every descriptor and the complete logical
byte total are validated against bounds and the owner budget before native
allocation. The existing actual OwnedResources arena qualifies and owns
the distinct allocations. An OFF-only/no-retained family never allocates.
The exact-plan, active-retained ticket lookup provides no initialization,
history authority, shader admission or frame advancement. Scratch and
explicit previous/next history retain their separate contracts.

The actual standalone no-HUD exposure Setup now derives its histogram
and SDR allocations from the exact OFF/COLD/WARM plans and the existing
fixed native writer program. It keeps two separate explicit meter extras
and the prior logical ticket ordering, with the same four native arena
allocations and 2348 logical bytes. Cold and warm obtain the same dedicated
histogram/SDR tickets; OFF cannot obtain them from its member plan.
Attachment reuses the admitted setup plans, and the existing frame path,
history ping-pong, consumer, profile and owner IPC logic require no new
frame allocation/readback. The existing native exposure witness checks
actual arena accounting before and after the original sequence. These
are logical bytes and owned allocations, not physical GPU residency,
performance or GTA compatibility evidence.
