# GGE directional contact shadows — owned reference (G06)
Original, bounded SM5 developer lab. Additive bundle
`gge.d3d11.contact-owned-lab.v1`; existing GI/SSR/AO/cloud/post/scene layouts
unchanged. This is a conservative **screen-space** directional contact blocker
approximation, not a projected world shadow map, full ray-traced shadows or
known GTA V stage.

## Required source ownership
Conventional forward perspective LESS D32 actual depth with an exact R32_FLOAT
SRV, valid world normal XYZ+W=1, metric projection with fixed world/view axes,
static geometry and camera translation, known normalized world vector **toward
one directional light** (binary32 squared-norm tolerance 1e-4), exact per-pixel
receiver/caster mask [binary receiver, binary opaque caster, valid=1, reserved=0],
explicit direct-light contribution for that one light RGB nonnegative no greater
than owned base (raw finite nonnegative magnitude ordering, even subnormals), reserved W zero, known linear HDR base RGB [0,64] straight alpha
[0,1] and actual prior motion/status. The private fixture explicitly authors
these masks and direct contribution from known world-plane chart, not inverse
lighting or grayscale heuristics. The original source includes known other local
light that is **not** to be shadowed. Clear depth means no actual screen geometry;
missing/offscreen/unsupported caster cannot invent a blocker or a light.
Reversed Z, rotation, moving/deforming geometry, MSAA, real-game inputs/light
authority/material masks and world occlusion outside the screen are unsupported.

## Three compute programs
All use 8×8 groups and bounded 4096 per side/262144 total pixels.

- `CSContactTrace`: b0 64 bytes projection near/far/tan half-FOV XY, normalized
  light XYZ+strength, metric max ray distance (0.25–3m)/thickness
  (0.015–0.25m)/reserved zero, extent/coarse/refinement uint4. t0 actual D32,
  t1 normal, t2 receiver/caster mask, t3 explicit direct, t4 base.
  u0 shade [visibility, metric blocker distance, valid=1, reserved=0],
  neutral [1,0,0,0]; u1 actual blocker [discrete texel XY, sampled metric Z,
  valid bit]; u2 actual [coarse sample count, refinement probe count,
  accepted blocker bit, reserved]. Receiver must face camera and actual
  light, have explicit receiving mask and qualified positive direct term.
  Ray origin offset 0.04m along receiver normal, 16/32/64 fixed coarse samples
  within max distance. Project each metric sample into actual native depth.
  Accept distinct actual qualified opaque caster texel at least 0.08m from
  ray origin with behind-surface depth gap in [0,thickness]; refine sign
  or thickness-band crossing using four bisections **only across the same
  qualified caster** (normal, mask, metric depth, adjacent texel continuity).
  Unknown blocker/missing depth or offscreen aborts without inferred shadow.
  Visibility attenuates contact according to strength × squared radial falloff;
  no accepted hit for effectively rounded-zero *darkening*. Positive subnormal
  strengths canonical off before optional work (SM5 FTZ), negative subnormal
  controls/masks/radiance cannot be mistaken for signed zero. This finite
  sampled thickness approximation can miss thin surfaces, cannot establish
  offscreen occlusion, and intentionally does not process a broad distant shadow.
- `CSContactTemporal`: b0 64 bytes projection/current origin+0.625
  exact weight/previous origin+raw exact-zero reserved/extent+history uint4; t0–t4 actual fresh
  shadow, hit, depth, normals and mask; t5 qualified previous-minus-current
  UV motion (valid=1, reason=4) and t6–t10 prior resolved shadow, raw blocker,
  actual previous depth/normal/mask. u0 resolved visibility/current blocker
  distance and valid flag; u1 [weight, prior receiver XY, reason]. Current
  actual distinct valid blocker required; current newly-lit/no blocker can
  never resurrect past shadow. Reproject both receiver and current blocker
  with actual metric positions and motion agreement within 1/8 pixel, exact
  nearest prior texel, metric depth tolerance max(0.035m,2%), same normal
  cosine >=0.92, exact receiver/caster mask and actual old blocker correspondence.
  Also require previous visibility and blocker distance within 0.25 of current,
  and clamp old visibility in current same-receiver/same-valid-caster
  3×3 neighborhood (actual candidate depth, nonself, exact caster mask).
  Reasons 0 fresh/lit/invalid current blocker, 1 receiver reject, 2 blocker
  reject, 3 old blocker/value reject, 4 history admitted. No old radiance or
  old shadow on a current lit pixel. Stored binary32 temporal admission,
  independent f64 metric trace/radiometric evaluation.
- `CSContactComposite`: t0 exact owned base, t1 known direct light, t2 mask,
  t3 resolved visibility, u0 distinct output. Subtract only known direct ×
  (1−visibility); no attenuation of the other actual lighting or alpha.
  Invalid/unknown light decomposition, receiver mask, or lit/no blocker
  returns actual original RGBA. No arithmetic on inactive per-channel values,
  preserving raw signed-zero/subnormal original and alpha bits. Malformed
  base is diagnostic zero, not a valid rendering result.

Private host verifies exact native view/backing identity/device/formats,
dimensions/sample/mip/slice and ordered nonalias roles. Private actual
SurfaceMotion geometry loan, explicit separate mask/direct chart, last
successful exact canonical COM pins for previous D32/normal/mask/direct +
actual ping-pong slot and frame. Stale/retagged attempts reject before work.
Cut/resize/generation, gap, changed projection/camera/clock/light/settings,
missing/foreign predecessor motion force fresh. Off/zero or positive subnormal
strength yields actual original texture without cold optional allocations or
additional dispatch. Only exact current committed receipt can read scratch;
old receipts after accepted replacement/invalid/bypass/resize are refused.

## Verification
```powershell
cargo run --locked -p gge-shader-pack -- build-contact-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/contact --out target/contact-owned-new
cargo run --locked -p gge-shader-pack -- verify-contact-owned-lab --bundle target/contact-owned-new
cargo test --locked -p gge-shader-pack --test contact_policy
cargo test --locked -p gge-shader-pack --test d3d11_contact_owned -- --nocapture
```
Actual bounded SDK FXC compilation twice and exact DXBC/manifest check,
D3DReflect cs_5_0 variables, bindings, 8×8 group; genuine WARP D32+normal/motion
MRT using existing SurfaceMotion of four finite static metric world planes.
All three native outputs verified per pixel against independent ray-plane/
f64 metric reference across each quality. Actual near-caster wall/floor
shadowing, distant foreground silhouette on wall neutral, freshly lit no
old shadow, actual moved/admitted/shifted and rejected or newly lit geometry,
stationary replay, changed light direction exact original and restored light
paired raw output, source exact other light and alpha. Actual native positive
same-caster contact-band refinement and malformed-wire differential witnesses,
actual direct dual receiver/blocker temporal positive/reject, explicit caster
mask, foreign backing and different actual previous producer same Frame,
stale/zero/off/cut/gap/resize/sentinel. Native receipts print actual diagnostic
counts and verified manifest SHA only after genuine checks; authored fixtures
are not claimed to have been run here.

Fixed ray/refinement limits and native candidate counts are **not GPU timing**.
Physical performance, visual temporal QA, actual render graph/state integration,
real GTA Legacy confirmed light/mask/stage and full acceptance remain blocked
on their prerequisites. No fabricated gameplay/FPS or released DXBC.

The validated v2 master and `contact_shadows.enabled` flags only gate the
existing owned directional contact-shadow path. Distance, thickness, strength,
quality, current light/masks and valid previous native history remain explicit
owner evidence, not preset-derived quantities. The existing typed 64B trace
and resolve plans are unchanged. OFF/effective zero is Original and invalidates
the owner's retained history; the checked graph still requires actual qualified
resources, ordered native geometry/trace/resolve/composite and a successful
submission before the next frame may use that predecessor. A toggle is not
a game effect or application acknowledgement.


## Owned tangent-plane material heightfield micro-shadow

This separate current lab uses an actual current native material-chart
geometry draw with a real forward D32 DSV and distinct normal, receiver,
right-handed tangent U and continuous chart coordinate/exact region
outputs. The explicit current owner maps its actual receiving point to
a separately authored, ordinary bounded (2..256 per axis) native height
atlas. Chart V is cross(N,T), no inferred or mirrored normal-map height.
Each atlas texel explicitly describes an opaque piecewise-constant column
top height [0,1], integer same material region [1,65535], raw validity1 and
reserved0. The virtual micro-relief top does not displace actual D32
geometry. No unknown scene/caster, inferred game material or physical
displacement claim.

The exact private current 80-byte b0 carries the actual fixed-axis
projection, explicit unit toward-light and strength, metric reach
[.005,.2]m, relief height [.001,.05]m, physical chart U/V cell metres
[.001,.05], bias [.0001,.005]m smaller than relief height, and exact
screen/atlas extents. Explicit current base and known unshadowed direct
component for this one light and local chart, together with the actual
atlas texture/SRV, are canonical native pinned current inputs. The closed
geometry/compute pair uses the same actual current writer, never history.
It cannot coexist with an old contact/AO correction on the same direct
lane, or be labelled with the old contact profiler marker.

The receiver must face the actual camera and light (NoL>.05) with an
explicit valid geometry/tangent/chart/receiver. Actual continuous cell
coordinates and the explicitly authored right-handed frame determine a
bounded metric two-dimensional DDA toward the known light from the
actual current virtual column top plus bias. Compare metre distance
against relevant finite reach before axis division; irrelevant axes use
a finite reach-plus-one sentinel. Strictly advancing crossings, exact
ties advancing both axes, at most 16 actual positive-width traversed-cell
loads (the initial receiver atlas load is separate). Even tiny positive
intervals validate actual same-region cells; no clipped texel clamp, wrap,
unknown-region borrowing or inferred off-chart occlusion. Unknown,
malformed or out-of-chart cell before a confirmed blocker returns the
actual current original; bounded exhaustion is conservative unshadowed.
A blocker must be a nonself same-region actual opaque column and a
strictly interior probe (interval width≥1e−5m, entry≥.0001m, probe
entry+min(width/2,1e−5m)) strictly below the actual column top by the
bounded height guard.

Only the actual known direct component receives bounded squared radial
attenuation with local hit distance. The represented other-light residual
is retained, the output bounded between that residual and original,
unchanged/nonrepresentable lanes preserve original raw bits and alpha.
A malformed base retains the old finite diagnostic convention. OFF or
explicit zero strength/height returns actual Original without optional
work. Diagnostic [actual traversed-cell count, confirmed interior hit
metres, visibility, accepted] is work/qualification only, not GPU timing.

Separate trusted developer shader pack:
```powershell
cargo run --locked -p gge-shader-pack -- build-contact-relief-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/contact --out target/contact-relief-new
cargo run --locked -p gge-shader-pack -- verify-contact-relief-owned-lab --bundle target/contact-relief-new
```
The existing named real WARP contact fixture adds one sequential owned
raster material chart/atlas and compares actual output and work against
an independent f64 geometric cell-slab interval oracle (not duplicated
DDA rounding), including real positive local shadows, stronger bias,
invalid region/boundary/unknown, backface, raw unchanged direct/alpha,
current canonical refusal and OFF. No new named test, physical timing,
world shadow, screen/game visual or GTA acceptance inferred.
