# GGE explicit solar/weather component-light lab (G11)

Original bounded SM5 color-component reference for an **owned** explicit simulated
time and weather source. Additive `gge.d3d11.weather-light-lab.v1`, no changes to
existing cloud/weather volume, contact, GI, SSR, AO, scene or G01/post programs.
The profile values are plausible bounded artistic/developer lighting coefficients,
not measured meteorology, spectral calibration or a claim of known GTA time,
weather, real sky/lighting/HUD stage or visual realism.

## Explicit time/weather and transition
Closed six weather modes matching v2 configuration vocabulary: Clear, Overcast,
Rain, Storm, Fog, Snow. They set bounded direct/ambient/sky coefficients only.
Fog/Rain/Snow here are **lighting profiles**, not rendered local fog, drops, wet
surfaces, snow accumulation or weather injection (those require later work).

Six cyclic solar anchors Night 00:00, Dawn 06:00, Morning 09:00, Day 12:00,
Sunset 18:00, Evening 21:00, Night 24:00. Explicit owner-authored
synthetic simulation time-of-day in nanoseconds within one day, independent of
the real operator wallclock. Continuous smoothstep between anchors, identical
night endpoint and derivative at wrap. Each weather mode independently provides
direct, ambient and sky RGB gains; combine with the solar profile before SM5.
Bounds [0,2] and zero or minimum positive normal only, no nonfinite/subnormal
coefficient input.

Owner timeline's explicit monotonic submitted frame/generation and clock.
Known transition duration 1–600 seconds. New target while already transitioning:
evaluate the exact current weather profile at that same clock, use it for the
new starting value, preserve the current coefficients on the interruption
boundary. Same target never restarts transition even if a different valid duration
is supplied. Initial known target or explicit cut/new generation establishes
a fresh endpoint without inventing prior weather. Ordinary simulation solar
advance must be forward cyclic and ≤128× monotonic time advance for this
bounded fixture; unannounced backward/large jump rejects. Duplicate/stale
requests reject before state mutation. Unknown/malformed/off/failed newer
attempts invalidate the anchor; no reported prior state until successful
native submission and exact planner commit. Private native provider's owner
token prevents foreign sources retargeting the timeline. This interpolation is
by explicit clock, independent of whether the geometry can prove previous
image motion (for example after a multi-second gap).

## Source and native ABI
Only already-separated **actual owned** scene-linear RGB contributions:
native base RGB [0,64], straight alpha [0,1], explicit direct RGB, explicit
ambient RGB, explicit sky RGB, all source components finite and nonnegative,
W exactly zero; nonzero components must be normal binary32. Typed explicit
geometry-or-sky mask [geometry,sky,valid,reserved], exactly one authorized
lane; actual native forward D32 depth required, geometry depth [0,1), sky depth
exact clear 1. Clear alone does not establish sky. Geometry admits only
direct+ambient whose exact nonnegative sum fits the base in each channel,
and zero sky component. Sky admits only exact sky≤base and zero direct/ambient.
The raw magnitude comparison and Sterbenz exact subtraction for nonnegative
normal components reject over-allocated source energy even where SM5 FTZ or
rounded sums would otherwise hide tiny contributions. This is a conservative
owned-source contract, not an inverse lighting or material classification method.

`CSWeatherLight` one cs_5_0 dispatch, 8×8 groups, bounded 4096 per side/262144
pixels. b0 64 bytes: direct RGB coefficient+reserved zero, ambient similarly,
sky similarly, extent+two reserved zeros. t0 actual owned base, t1 direct,
t2 ambient, t3 explicit sky, t4 mask, t5 exact native D32 SRV. u0 distinct
weather color, u1 diagnostic [valid, geometry=1/sky=2, changed, reserved].
For geometry only add direct×(direct gain−1) + ambient×(ambient gain−1) to
the original; for known sky only corresponding sky delta. Clamp HDR output
[0,64]. Unclassified/emissive/other contributions remain unchanged except
explicit HDR bound on changed channels. Preserve bit-exact original alpha and
inactive per-channel raw signed-zero/subnormal base color; no arithmetic by
neutral contribution. Identity/gain-neutral yields exact original. Invalid
coefficient/mask/decomposition returns actual base, diagnostic unavailable;
malformed nonfinite/negative base is diagnostic zero, not a valid rendering.
Master off or unknown newer input cannot schedule any optional weather output/
shader allocation or dispatch; upstream scene and explicit chart creation are
independent. Even OFF checks the original native view/device before binding an
owner; a foreign-device base cannot become this Lab's original or consume a
rightful same-stamp attempt. Established same-owner newer native view failures
invalidate the timeline/receipt; stale, foreign and retagged proofs remain
nonmutating. Distinct actual backing, native device/format/extent/mip/sample/
slice evidence and exact owner/stamp checked before work. Stale observation
receipt has private construction and read-only accessors; it cannot be
retagged to label a newer native output.

## Verification
```powershell
cargo run --locked -p gge-shader-pack -- build-weather-light-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/weather --out target/weather-light-new
cargo run --locked -p gge-shader-pack -- verify-weather-light-lab --bundle target/weather-light-new
cargo test --locked -p gge-shader-pack --test weather_light_policy
cargo test --locked -p gge-shader-pack --test d3d11_weather_light_owned -- --nocapture
```
Actual bounded SDK FXC compilation twice and exact manifest/files, native
D3DReflect cs_5_0 variables/types/slot/8×8 groups, genuine private WARP with
actual static SurfaceMotion D32/normal/motion raster and separate explicitly
authored native chart from known synthetic world planes. All output pixels
compared with independent f64 component oracle. Six solar anchors and six
weather modes, real paired identical source/clock interruption and same target
without restart, actual midpoint/endpoints, cyclic wrap identical color,
different actual source owner rejection before scratch, stale/unknown/time
failure/resize/off receipt and exact original. Actual direct positive
geometry/sky WARP shader output, malformed b0 and extent sentinels, exact
raw decomposition including tiny overflow, invalid sky/geometry mask,
negative subnormal, identity and changed component raw signed-zero/subnormal
original+alpha witnesses. Bounds and actual changed-pixel counts are not GPU
timing. Native FXC/WARP code is authored, not claimed executed here.

Real GTA Legacy time/weather/source/mask/light evidence, graph integration,
actual physical/visual QA and interaction with G01/G07/G08 remain required.
No fabricated gameplay/visual/performance or external release-authentication
claim. P04.3 full acceptance remains pending.

## Distinct owned sky atmosphere v2

The additive `gge.d3d11.weather-atmosphere-owned-lab.v2` uses its own shader,
manifest, typed planner and closed current graph. The original component-light
v1 shader, 64B ABI, old profile marker and OFF behavior are unchanged. V2's
112B b0 retains the exact 64B coefficient/extent prefix then:
- float4 unit world direction to sun, Rayleigh density;
- float4 known directional incident irradiance RGB, Mie density;
- float4 independent uniform ambient radiance RGB, reserved raw zero.

Densities are exact zero or finite [0.01,2]; irradiance [0,8] and ambient
radiance [0,4], raw nonnegative normal/zero. The distinct current t3
`OwnedBoundarySky` is an explicitly known unscattered boundary contribution
within the original base, not an already completed sky reclassified as
unscattered. Geometry still needs zero sky and current D32/known direct and
ambient. The additional t6 `OwnedSkyRay` is a distinct, current
Rgba32Float world direction unit vector in the upper hemisphere, w positive
normal coverage <=1. All-raw-zero (including signed zero) is no atmosphere;
a malformed/nonzero geometry ray, missing sky/depth/decomposition or invalid
source returns original and neutral receipt. Density zero with a qualified ray
also runs the original component branch. No airlight/fog on geometry.

A bounded finite-column engineering proxy uses vertical optical-depth
coefficients Rayleigh [0.062,0.12,0.29]*density and achromatic Mie 0.08*density.
Air mass is 1/sqrt(mu²+0.0225*(1−mu²)), zenith 1 and horizon <=1/.15.
RGB transmittance is exp(−tau*mass). Rayleigh's normalized 3(1+c²)/16pi and
Henyey-Greenstein Mie phase (g=.65) are mixed by optical-depth fractions.
The known directional incident irradiance is scaled only by the existing
direct coefficient, sun-path transmission and smooth horizon visibility
(zero below horizon); the independent uniform ambient radiance is scaled
only by the existing ambient coefficient. The source term is mixed with
the actual boundary times the existing sky coefficient:
`T*boundary_weather + (1−T)*source`. Coverage mixes this with the old
weather-boundary term, replacing only the qualified old sky component in the
original base. No duplicated old sky, invented environment light, disk, ozone,
spherical atmosphere, multiple scattering, or calibrated atmospheric claim.
Preserve existing bounded HDR, raw unchanged channels and alpha.

The standalone owner has an explicit fixed-inclination authored solar orbit
from its synthetic day clock (no actual place/timezone/game), with the same
existing temporal weather coefficients. This is separate from the authored
cloud capture's artistic sky and G07 geometry fog; no cloud integration or
double relighting is inferred. V2's exact current 112B private CB and
input-only boundary/ray roles cannot be substituted by the original 64B
weather recipe. Old G11 profiling refuses this new route rather than
retagging it. Existing named Windows native fixture covers actual independent
f64 qualified rays/geometry and raw zero density/ray parity, day/sunset/night,
incorrect/aliased/stale sources and actual original OFF. These are native
test paths, not claimed executed here.

Build/verify the distinct trusted development bundle with
`build-weather-atmosphere-owned-lab` and
`verify-weather-atmosphere-owned-lab`. The existing explicit owned example
has a mutually exclusive `--atmosphere-bundle` option.
