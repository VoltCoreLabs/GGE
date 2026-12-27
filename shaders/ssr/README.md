# GGE owned SSR reference (G05)
Original bounded SM5 developer lab for qualified explicit static world geometry,
not game injection, depth/normal inference, or proof of GTA V reflection support.
This adds `gge.d3d11.ssr-owned-lab.v1` and does not change existing AO/cloud/scene
or post-processing layouts. No DXBC artifacts or release authentication are supplied.

## Contract
One actual conventional forward LESS D32 depth, exact R32_FLOAT SRV, valid world
normal (XYZ and W=1), known view projection/world origin with fixed axes, and
explicit owned material (roughness, blend reflectivity, valid=1, reserved zero).
Only known unreflected scene-linear HDR RGB [0,64] and straight alpha [0,1] are
accepted. Reflection cannot be derived from an arbitrary color buffer or
albedo/normal guessed from game pixels. Static world geometry and camera
translation only; reversed Z, rotation, MSAA, deforming/moving objects, real game
materials/HUD/lighting, ray tracing and offscreen probes are not supported.

- `CSSsrTrace`: b0 = 48 bytes [projection near/far/tanX/tanY; max ray distance
  metres/thickness metres/strength/reserved; extent/steps/refinement uint4].
  D32, normal, material, base at t0–t3. u0 fresh reflection RGB+confidence and
  u1 hit discrete texel XY, actual sampled metric Z, validity. Extent limited
  to 4096 per side/262144 total pixels. Reconstruct the camera-space metric origin,
  reflect the normalized incident ray about the qualified receiver normal, offset
  by 0.06m, bounded 1–12m trace with 16/32/64 fixed coarse samples and exactly five
  bisections on a front-to-back visible-depth crossing. Accept only a distinct
  on-screen native hit after self/bias, thickness and hit frontface checks.
  Stop on missing depth/sky/leave-screen, never synthesize an environment hit.
  Edge confidence fades over three physical pixels and squared (1−roughness)
  reduces confidence; roughness >=0.9 and zero material reflectivity/strength
  yield no reflection. This is a conservative single-ray reference, not a
  rough-cone/BVH estimator; thin geometry or screen-space disocclusion may miss.
- `CSSsrTemporal`: b0 64 bytes projection/current origin+weight 0.625/previous
  origin/reserved/extent+history uint4; t0–t4 actual fresh RGB/confidence,
  current hit, depth, normals, material, t5 current previous-minus-current UV
  motion (valid=1, reason=4) and t6–t10 prior resolved reflection, prior raw
  hit, depth, normals and material. u0 resolved RGB/current confidence,
  u1 diagnostic [weight, prior receiver pixel XY, reason]. A current miss can
  never resurrect history. Independently reproject receiver **and** reflected
  hit using actual motion and metric world position, 1/8-pixel consistency,
  exact previous nearest texel, metric depth tolerance max(0.04m,2%), same normal
  cosine >=0.92 and exact material. Previous hit must target the reprojected
  actual hit with same metric depth; reject large reflected radiance changes
  (>max(0.125,35% fresh channel)). Clamp prior RGB to a same-receiver/same-hit
  surface 3×3 current neighborhood, including candidate's actual sampled hit depth,
  normal and exact valid hit material. Current/neighbor self-hits are malformed and
  cannot establish a reflection or enlarge the clamp. Keep **current confidence**, no previous
  confidence or color if invalid. Ordered binary32 discrete history admission,
  independent f64 trace/lighting interpolation. Diagnostics: 0 no history or
  no fresh hit; 1 receiver reject; 2 reflected hit reject; 3 prior hit/radiance
  consistency reject; 4 admitted history.
- `CSSsrComposite`: t0 explicit owned unreflected base, t1 material, t2 resolved
  reflection; u0 distinct output. Bounded energy-conserving mix using
  reflectivity × confidence, preserve exact original alpha. Invalid/missing
  material or reflection returns original without fabricated fallback. Invalid
  source is diagnostic zero, not a valid rendering result. This composition
  works only for the explicit unreflected synthetic base, not an already lit
  game buffer with unknown specular content.

Private host checks exact view/backing identity including device, formats, extent,
mips/samples, all ordered roles distinct. Current geometry is a private actual
surface-producer loan minted on submitted D32+normal/motion MRT. Known synthetic
material is authored independently per plane, not inferred from source colors.
Retain canonical COM pins for actual previously committed D32/normal/material
and match exact old producer, frame identity and SSR ping-pong slot before history.
Reject stale/retagged attempts before additional work. Cut, resize/generation,
gap, unsupported/changed camera/projection/clock/config, missing/wrong motion
force fresh. Master off/zero returns exact upstream native texture, no optional
SSR allocation/dispatch on cold bypass. Malformed newer requests refuse and
invalidate previous receipt. A receipt only observes its exact current committed
frame/slot/output; no stale scratch attribution.

## Verification
Real Windows SDK environment:
```powershell
cargo run --locked -p gge-shader-pack -- build-ssr-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/ssr --out target/ssr-owned-new
cargo run --locked -p gge-shader-pack -- verify-ssr-owned-lab --bundle target/ssr-owned-new
cargo test --locked -p gge-shader-pack --test ssr_policy
cargo test --locked -p gge-shader-pack --test d3d11_ssr_owned -- --nocapture
```
Actual bounded SDK FXC compilation twice and exact DXBC/manifest check,
D3DReflect cs_5_0 slots/types/variable offsets/8×8 groups, genuine WARP private
native D32 forward raster and motion from the existing SurfaceMotion bundle,
independent ray-plane reference. For each quality, all pixels of the three
native SSR passes are compared with the independent reference, including visible
floor→world reflections, miss/edge/sky/roughness/alpha and prior motion. Native
fixtures cover positive temporal blend, stationary replay, real moving admission
and rejection, actual foreign prior producer with same stamps, stale diagnostic
receipt, cut/gap/resize/bypass, malformed direct inputs/wires/dimension sentinel,
nonfinite/changed radiance, hit/receiver/normal/depth/material rejection and
actual foreign resource backing. Native diagnostic rows and FXC hash print only
after actual measurements/readback and checks. This describes authored Windows
tests, not a claimed native pass.

Fixed coarse/refinement bounds are algorithmic limits, not GPU timing. Physical
GPU profiling, render-graph/state integration, quality/visual comparisons and
actual GTA Legacy stage/material inputs remain prerequisites, not fabricated
PSNR/FPS or future claims. P05.1 is not closed by this provisional lab.

## Distinct current optical Fresnel presentation
The optional owned Fresnel route uses explicit independent current RGB F0
in a separate native float4 input (raw W=1, normal-or-zero RGB in [0,1]).
The legacy material's existing scalar remains a separately authored blend
cap, not a physical F0 estimate. All-zero F0 is an intentional no-layer
sentinel; malformed, unknown, nonreflective and matte receivers return the
original valid source. No material is inferred from arbitrary scene color.

The distinct composition reads the same actual current D32 receiver and hit,
normal, old material, unweighted current resolved reflection, exact current
nonself trace hit and original unreflected base. The sealed native holder
uploads the original trace48 and resolve64 wires together; the new composite
uses the actual same private trace b0 and exact fixed-axis perspective.
Warm use additionally requires the actual previous committed unweighted
frame of this same native execution session. F0/composite never enter history.
No old spatial/Hi-Z/layered routes or G05 profiling markers are aliases here.

For a qualified current receiver, NoV is the negative ordered dot of the
actual normalized reconstructed view ray and current world normal. Backfaces,
invalid geometry or near-grazing outside the original trace's facing gate
are refused. A bounded current nonself hit must agree with the exact native
D32 metric depth and hit normal. Schlick RGB F0+(1−F0)(1−NoV)^5 is then
multiplied by the current reflection confidence and the separately authored
legacy blend cap. The resulting per-channel convex mix of original and
reflected linear color preserves alpha and untouched raw zero-weight channels.
This is a bounded owned SSR optical approximation, not complete surface PBR,
world-probe fallback or game material/vehicle/skin authority.

Offline distinct development bundle (the original trace/resolve bundle remains
required independently):
```powershell
cargo run --locked -p gge-shader-pack -- build-ssr-fresnel-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/ssr --out target/ssr-fresnel-new
cargo run --locked -p gge-shader-pack -- verify-ssr-fresnel-owned-lab --bundle target/ssr-fresnel-new
```
The existing checked-graph WARP fixture additionally uses actual native
floor/wall rays, separately authored dielectric/conductor optical colors,
independent f64 per-pixel angle/convex blend, real cold/warm unweighted history
and malformed/zero/matte/miss/alias/current/OFF admission. This specifies
authored native checks, not a claimed physical performance or GTA result.
