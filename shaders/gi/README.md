# GGE owned diffuse bounce and visible sky aperture (G03/G04)

Original, deterministic bounded SM5 reference. Additive bundle
`gge.d3d11.diffuse-owned-lab.v1`, no changes to accepted AO/SSR/cloud/post/scene
layouts. This is a conservative **screen-space** diffuse bounce and skylighting
approximation, not ray-traced GI, full diffuse irradiance, cubemap/sky visibility
outside camera, or proof of a real GTA Legacy stage. It never uses its own
already-bounced result as input.

## Required actual source ownership
The private developer fixture owns conventional forward-LESS D32 depth, exact
R32_FLOAT SRV, valid world normal XYZ+W=1, metric projection with fixed world/view
axes, static world geometry and camera translation, actual previous UV motion/status,
explicit diffuse albedo RGB∈[0,1] W=1, explicit authored **direct-only** linear
radiance RGB∈[0,64] W=1, explicit radiance and authority for known clear-sky texels
RGB∈[0,64] W=1, and an owned linear base RGB∈[0,64] straight alpha∈[0,1] that
does not already include these new G03/G04 contributions. The earlier synthetic
world-plane chart separately authored direct and local ambient; the direct component
is taken from that known chart, not inverse shading from observed colors. A native
D32 clear value alone confers **no sky authority**. Invalid/unqualified depth/albedo/
normal/direct/sky is not fabricated; an unknown stage cannot enable this path.
Reversed Z, rotation, animated/deforming surfaces, MSAA, real game inputs/materials,
HDR→SDR/HUD and physical environment inference are unsupported.

## Three compute programs
All use 8×8 groups, bounded 4096 per side/262144 total pixels.

- `CSDiffuseGather` b0 48 bytes: projection near/far/tan half-FOV XY, metric radius
  (0.5–5m), thickness (0.025–0.25m), separate G03 bounce and G04 sky strengths
  [0,1], extent/directions/rings uint4. t0 depth, t1 normal, t2 direct-only radiance,
  t3 albedo, t4 explicit sky authority/radiance. u0 fresh bounce RGB+integer
  accepted support, u1 independent sky RGB+integer support, u2 actual supports and
  rejected screen-occlusion candidates [bounce support, sky support, blocked,0].
  Fixed projected disk 4×2/8×2/8×4 (Low/Balanced/High, 8/16/32 taps).
  Receiver/source normal cosine oriented diffuse quadrature and metric distance
  quadratic falloff, actual direct source only. Receiver albedo multiplies light,
  fixed denominator even when samples fail. Each eligible segment is checked at
  three interior metric points against actual projected D32; invalid/offscreen/
  unclear sky or a nearer surface rejects. Known explicit sky texel at an
  upper-hemisphere visible aperture target (depth receiver+0.6×radius within
  current far plane), receiver cosine and positive world-up directional term.
  This finite aperture is an approximation to visible sky, not a reconstruction
  of an unseen sky hemisphere. No fake radiance, no offscreen fallback, no inferred
  albedo. Separate independent strengths; nonnegative strengths below binary32 MIN_POSITIVE
  are canonical off before optional work (SM5 FTZ); raw negative nonzero values
  (including negative subnormals) in strengths, source/sky/albedo or depth
  are invalid, not accepted as −0. Minimum normal remains an
  active bounded gather, not a promise of nonzero observable radiance.
- `CSDiffuseTemporal` b0 64 bytes: projection, current origin and fixed weight
  0.625, previous origin/reserved, extent/history/lane mask (1 bounce, 2 sky, 3 both).
  t0–t4 fresh bounce/sky, current depth/normal/albedo; t5 qualified previous-minus-
  current UV motion (valid=1, reason=4) and t6–t10 prior resolved bounce/sky,
  actual previous depth/normal/albedo. u0/u1 resolved separate radiance RGB/current
  support, u2 diagnostic [prior receiver pixel XY, bounce reason, sky reason].
  Ordered binary32 discrete receiver reprojection agreement within 1/8 physical
  pixel and exact nearest prior texel, metric depth tolerance max(0.04m,2%),
  normal cosine >=0.92, exact valid albedo. Reject prior per lane if current
  lighting/support missing, prior support differs >8, or per-channel illumination
  differs >max(0.025,35% fresh). Only same-surface valid 3×3 current neighborhood
  clamps prior RGB. Current support retained; no old light can resurrect a miss
  or disabled lane. Reasons 0 fresh/no current lane, 1 motion/projection rejection,
  2 metric surface/albedo rejection, 3 lane-specific illumination/support rejection,
  4 admitted history. Independent f64 reference for radiometric/metric quadrature;
  stored binary32 operations for discrete temporal gates.
- `CSDiffuseComposite`: t0 exact owned base, t1 resolved bounce, t2 resolved sky,
  u0 distinct output. Independently validate each bounded addition and add only
  those contributions, clamp HDR to 64 and preserve original alpha bit-exact.
  Inactive per-channel contributions (including positive subnormal additions)
  perform no floating-point arithmetic on that original channel, preserving raw
  signed-zero/subnormal RGB and alpha bits. Invalid/unsupported lighting leaves
  base unchanged; malformed original is
  diagnostic zero, not an accepted rendering result. No feedback into direct
  radiance or previously-composited lighting.

Actual native view backing/device, format, dimensions, sample/mip/slice and
distinct ordered roles verified before dispatch. Current geometry is a private
native source loan. Explicit source direct/albedo/sky uploaded as separate
chart textures, pinned canonical COM current/previous D32/normal and
required source backing identities matched with committed prior slot/frame.
Old callbacks refuse before optional work; stale observation receipts cannot
label overwritten scratch. Cut, generation/resize, sequence/clock, camera
or settings mismatch, missing motion or foreign producer force fresh.
Master off/both lanes zero returns the exact original native texture without
optional shader/scratch allocation on cold bypass or dispatch on active bypass.

## Verification
```powershell
cargo run --locked -p gge-shader-pack -- build-diffuse-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/gi --out target/diffuse-owned-new
cargo run --locked -p gge-shader-pack -- verify-diffuse-owned-lab --bundle target/diffuse-owned-new
cargo test --locked -p gge-shader-pack --test diffuse_policy
cargo test --locked -p gge-shader-pack --test d3d11_diffuse_owned -- --nocapture
```
Windows fixture genuinely compiles the three DXBC programs twice with bounded
SDK FXC and validates exact manifest/files and actual D3DReflect variables,
binding slots, shaders and groups. Private WARP actually rasterizes the existing
SurfaceMotion static metric geometry to D32 and normal/motion MRT. Independent
world-plane/source chart and f64 references check every output pixel for each
quality including actual accepted bounce/sky samples and blocked depth-obstruction
candidates, per-lane temporal decisions/admitted/rejected/translated history,
stationary replay, separately disabled paired lanes, no sky receiver or previous
miss resurrection, exact base alpha/no additions. Additional actual native
direct positive dual-history RGB integration, separate rejection and 1/8-pixel
boundary, unsupported geometry/nonfinite source/independent lane mask/invalid
constant buffer/extent sentinel/foreign backing and stale receipt tests.
Malformed gather wires and invalid source lanes are also tested against
genuinely positive-capable native geometry with exact restored baseline, not
only an already neutral diagnostic surface. Actual
raw stdout diagnostics and manifest hash emitted only after verified native work.

This describes authored Windows tests, not an assertion they already ran.
Fixed kernel/visibility-probe bounds and actual support counts are not GPU timing.
Physical GPU timing, true visual/temporal evaluation, accepted render graph/state
integration and verified GTA Legacy stage/real material/radiance/sky inputs are
still mandatory. P05.2 is not closed; no fabricated visuals, FPS, quality scores,
release signatures or game effect claims.

## Distinct current spatial reconstruction
The optional owned spatial family uses the original 48-byte gather and 64-byte
resolve shader layouts plus the separate 32-byte spatial shader. Its single
context-bound private controls holder uploads all three together for one current
epoch/submission; projection/extent/lane masks and cold/warm choice are exact.
New typed recipes close the actual gather, resolve, filter and composite writer
chain. The resolved bounce/sky and same actual current D32/normal/albedo are
read together. The filtered scratch has independent native resource roles and
can never become the next temporal history. The old joint route and marker
identity are not aliases of this distinct family.

A bounded 3×3 current neighborhood accepts only real front receivers with exact
raw albedo, coherent normals, tight symmetric metric depth and plane continuity.
Each lane requires the original center and neighboring positive support, bounded
illumination differences and similar support counts. Positive geometric/support
weights form a convex RGB reconstruction without replacing center support or
creating inactive RGB from neighboring light. Invalid/missing/disabled lanes
remain zero, no qualifying neighbor preserves the exact center, and the original
composite preserves alpha and untouched color channels. This is spatial
reconstruction of authored current screen-space signals, not material inference
or additional unseen illumination.

The distinct shader bundle is built and verified offline:
```powershell
cargo run --locked -p gge-shader-pack -- build-diffuse-spatial-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/gi --out target/diffuse-spatial-new
cargo run --locked -p gge-shader-pack -- verify-diffuse-spatial-owned-lab --bundle target/diffuse-spatial-new
```
The existing checked-graph native fixture additionally exercises this separate
actual WARP route and independent f64 spatial oracle, including current support,
separate unfiltered history and original OFF. It does not claim measured FPS,
physical GPU timing, gameplay source authority or GTA visual acceptance.

## Distinct owned analytical hemisphere ambient (G04)

The optional `gge.d3d11.hemisphere-ambient-owned-lab.v1` is a current
analytical replacement of an explicitly known additive ambient component,
not an extension or reinterpretation of the earlier visible-sky aperture
gather. It uses a trusted owned producer's paired exact scene-linear original
and its actual separated prior ambient component, real current D32-capable
native depth/SRV, qualified world normal, explicit diffuse albedo, and a
distinct current normal-specific upper/lower irradiance visibility view.
The paired component must already be part of the original, not inferred
from its RGB. Generic AO, mask, depth-clear value or unknown sky radiance
does not authorize this route.

Private 80B b0: projection, uniform upper incident radiance RGB in [0,16]
(reserved zero), uniform lower incident radiance RGB in [0,16] (reserved
zero), strength [0,1] and reserved zeros, extent/reserved. Fixed world/view
axes with exact world up Y. The explicit current visibility view has
x/y cosine-weighted upper/lower irradiance availability in [0,1], z raw
reserved zero and w exact 1. These coefficients belong to this particular
receiver normal and uniform incident-radiance model, not to an inferred AO
buffer. Each input is a distinct canonical native current texture/SRV
pinned by the private current holder; the depth must have an actual D32
depth-stencil-capable backing. No history or mixed old G03/G04/AO/material
ambient recipe in this closed route.

For a qualified front-facing receiver with unit normal N, the uniform
upper/lower hemisphere's projected cosine integrals, divided by pi, are
`u=(1+N.y)/2` and `1-u`. These produce a Lambertian RGB contribution
`albedo*(u*upperVisibility*upperRadiance+(1-u)*lowerVisibility*lowerRadiance)`.
The pi division in the diffuse BRDF cancels the projected integration;
the owner rows are incident radiance, not already-integrated irradiance.
Equal radiance and full visibility make the target independent of normal
direction. Bounded actual target ambient replaces only the known old
component at the authored strength; direct, emissive and unrelated residual
remain in the original. Invalid geometry/authority/component or depth-clear
sky returns the raw valid original; malformed original is finite diagnostic
zero. Zero strength/OFF alone requires no optional allocation or dispatch.
Exact cancellation, raw inactive channels and original alpha are retained.
The two diagnostic outputs are actual current target ambient RGB/reserved
zero and [upper cosine weight, upper visibility, lower visibility, valid].

Offline build/verify: `build-hemisphere-ambient-owned-lab` and
`verify-hemisphere-ambient-owned-lab` with the original GI bundle options.
This fixed developer bundle is distinct from all existing roles, shader ABIs
and old profiler markers. No automatic sky/ground occlusion, unseen scene
radiance, game data, physical GPU timing or FPS claim. The existing named
checked diffuse WARP fixture continues its old tests and sequentially checks
the actual new native route on explicit floor/wall/ceiling/sky geometry,
independent f64 orientation and equal-hemisphere invariance, known ambient
pair, exact raw cancellation, invalid source/depth authority, current alias/
stale refusal and actual OFF. No new named test or temporal feedback.
