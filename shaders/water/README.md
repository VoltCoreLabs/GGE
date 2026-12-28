# G09 owned water/wetness lab (P06.4, provisional)

This original compute reference deliberately leaves the existing gge.d3d11.lit-water.v1
opaque tagged MRT fixture intact. That older ABI proves an owned material-mask
producer, not optics. This additive lab is not a GTA V Legacy water hook, not
calibrated real rain/material data, not a physical GPU budget, and not full card
acceptance. P05.1/P04.3 are provisional independent predecessors and P01.5 actual
Legacy stage/source acceptance and real visual/timing gates remain separate.

## Authoritative inputs and bounds

Separate native owned Original, SurfaceDepth, SurfaceNormal, OwnedMaterial,
OwnedDiffuse, BackgroundDepth, BackgroundNormal, BackgroundColor at t0–t7.
All resources have distinct backing and typed exact views. Surface depth and
normal are explicit: for wettable earth they must exactly match the actual
background's native depth/normal and original radiance. Water is an explicit
authored visible plane/patch above the actual separately rendered opaque
background (test-only native D32 upload, not inferred from source alpha or RGB).
Class float4 x=1 dry /2 wettable /3 water (unknown otherwise); y=wettable response,
z=roughness, w=1 valid. Water must have y=z=0, zero diffuse component and a
closer valid known surface than opaque background. Wettable requires nonzero
normal response up to one, roughness .1–1 and exact known nonnegative diffuse
component within original RGB; raw bit ordering refuses negative subnormals or
out-of-base channels. No guessed emissive/diffuse/background/sky.

WaterOwnedLab gge.d3d11.water-owned-lab.v1: 96 bytes at b0, five float4 rows and
one uint4: perspective projection, metric max ray distance/residual thickness/
water strength/wetness, RGB absorption (reserved0), unit sun (reserved0),
known adjusted linear sun RGB (reserved0), extent/coarse steps/fixed 5 refinement.
8x8 groups up to 262144 pixels, dimensions <=4096, single sample, native fixed
axis forward perspective. Distinct float4 UAVs: u0 output color original alpha,
u1 and u2 actual reflection and transmission hit texel xy, sampled metric z and
ray path, u3 lane (2 wettable /3 water), effective wetness or Fresnel factor,
actual native ray sample count and valid flag. Failed/unclassified/dry paths
leave exact original and neutral diagnostics; malformed original diagnostic
zero, wrong dimensions no writes.

## Model and limitations

A bounded reflection ray and Snell transmitted ray start from a small explicit
normal offset around the actual water surface. Both trace the separate actual
opaque depth screen with 16/32/64 fixed coarse steps and at most five crossing
refinements each, plus initial and final samples. View exit, unknown/clear
depth, unqualified hit normal/source, excessive residual, or missing either
hit returns original; no offscreen fabricated fallback, environment lighting,
or inferred sky. The same background texel may be a valid transmission hit
because it is *distinct* geometry under the water, not the current front surface.
Use fixed air/water IOR 1.333 and Schlick Fresnel, bounded RGB Beer–Lambert optical
attenuation over the actually traced transmitted path, then blend with explicit
original by water strength. This is a conservative two-hit screen-space
engineering reference, not multi-bounce radiative transport or a wave solver.

Wettable materials darken just known diffuse and add bounded explicit
directional specular lobe (known sun, native normal/view and roughness), no
inferred environment or unqualified light. Unchanged channels and alpha retain
raw source bits. Weather wetness is a closed engineering profile, explicit
owner time/weather and solar authority, smooth interrupted transitions from
exact sampled current coefficient and no image history or reseeding. A known
zero-wetness dry endpoint or initial ramp retains only parameter authority
without optional allocation/dispatch. Explicit OFF/zero controls, invalid
newer attempts and generation/cut invalidate prior authority; stale/foreign
cannot consume or retag it. No GPU receipt from parameter-only ramp.

Offline developer build:
cargo run -p gge-shader-pack -- build-water-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/water --out <new-directory>
and verify-water-owned-lab --bundle <directory>. Manifest describes byte identity
and exact ABI but not release trust or substitute for native reflection.
Independent portable oracle: cargo test -p gge-shader-pack --test water_policy.
The Windows-only native fixture (cargo test -p gge-shader-pack --test d3d11_water_owned)
builds twice with actual SDK FXC, checks exact DXBC/manifest and native D3DReflect
bindings, then executes actual WARP: all quality tiers/every readback pixel with
independent f64 optics, actual dual hits and misses, matched rain/shore/dry exact
same source, known dry-only wetness ramp without allocation, movement/resize/cut,
all six wetness profiles and solar wrap, two native devices/foreign view/stale
receipt, positive-conditioned malformed source/controls, raw alpha and exact
dry/unknown fallback. Native execution is pending Windows CI; software adapter
is not physical timing/FPS/Legacy, sample count is bounded work not GPU milliseconds.

The validated v2 `water_wetness.enabled` and master flags only gate the
existing owned water/wetness planner. The v2 document has no water or wetness
strength, ray quality, or explicit light/weather control for this effect:
the current owner supplies those independently, along with distinct
surface/background native source evidence. Do not equate any preset appearance
label or G11 weather request with observed water/geometry. OFF retires prior
work and returns original; the existing planner can also keep a logical
known dry transition without GPU work. Its sealed active 96B wire and exact
native graph receipt remain required before an owner commits active work.

## Distinct owned detail normal and foam v2

The additive `gge.d3d11.water-detail-foam-owned-lab.v2` uses its own shader,
manifest, typed owner receipt and closed current graph recipe. It retains the
original 96-byte constant wire and four native output lanes; t8
`OwnedDetailFoam` is a distinct, current Rgba32Float owner input. The original
v1 shader, pack, route, OFF and old G09 profiler marker remain unchanged.
There is no standalone game or harness CLI; the trusted development pack
entry points are `build-water-detail-foam-owned-lab` and
`verify-water-detail-foam-owned-lab`.

An all-raw-zero texel (including signed zero) uses the original optics or
wetness path. Other texels require an explicit qualified water class, finite
unit world-space normal with normal-or-zero components, dot(geometric,detail)
>=0.94 and facing the same incident ray. Coverage w is raw finite
nonnegative normal/zero <=1. Geometric front depth and normal are unchanged:
ray origins offset using geometric normal, while the explicitly qualified
detail normal determines Snell transmission, Schlick Fresnel and reflection.
Both directions must leave the correct opposing geometric hemispheres before
the existing bounded real opaque dual-hit trace. Invalid fields and failed
hits preserve the raw original and neutral receipts; no fallback is invented.

A nonzero foam coverage additionally needs a positive .02–.45m local
separation between the actual front and opaque depth points projected along
the geometric normal. This only guards explicit authored shore coverage; it
does not discover a physical shore or thickness. Blend the known two-hit
water optical target with bounded achromatic Lambert foam under the explicit
solar-adjusted directional light, according to coverage:
`(1-coverage)*water + coverage*(.78/pi)*max(Ndetail·sun,0)*SunRadiance`.
No additive emissive foam, ambient/environment invention or unowned scene
relighting. Water strength blends this target onto the original, exactly as
in v1. The existing dry/wettable weather transition remains independent.

The analytic owned-plane helper authors the gradient of two small traveling
sine-height components in current world coordinates and a bounded periodic
clock. It uses a separately supplied distance to an authored shore edge for
a smooth coverage band. The actual front D32 plane is not displaced; this is
detail shading rather than physical wave simulation or vehicle interaction.
The existing named native graph fixture uses an explicit owned water plane,
known opaque wall and known boundary; actual raw t8 inputs, native dual-hit
receipts and independent f64 energy, malformed/zero coverage, nonwater,
current alias/stale/OFF and profile refusal are checked. No GTA material,
tessellation, physical performance or visual acceptance claim.

## Distinct owned water medium v3

The optional `gge.d3d11.water-medium-owned-lab.v3` is a closed two-dispatch
owned route: actual unchanged compiled detail/foam v2 with its private 96B
b0 writes four distinct current-only transient outputs, then a different
shader receives those exact writer resources and the same current original,
native opaque D32, background radiance, material and detail/foam source IDs.
A single private holder pins the actual nine texture/SRV identities and one
submission, and uploads an exact same 96B prefix plus two additional float4
rows in a separate private 128B b0. The rows are raw finite nonnegative normal
or zero RGB scattering coefficients [0,2]/m and explicit effective in-water
source RGB [0,16], each reserved w=0. No guessed sky, refraction hit, game water
or physical illumination measurement. All-zero scattering selects the old
detail/foam route, without a new 128B upload or second dispatch.

The existing actual visible bounded dual hits/Fresnel and foam coverage are
not retraced. The new pass validates current water lane, actual receipt integer
texels and bounded positive path lengths with current opaque D32 metric
concordance. It initializes its four outputs from the raw baseline, retains
the original alpha, wet/dry/malformed/missed or full-foam output and each
zero-scattering lane exactly, and only evaluates an eligible lane:
`sigma_t=sigma_a+sigma_s; T=exp(-sigma_t*d); L_t=L_hit*T + L_source*(sigma_s/sigma_t)*(1-T)`.
Stable small optical depth evaluation avoids cancellation of the last term.
The actual reflection colour/Fresnel and known Lambert foam coverage partition
remain unchanged, then the explicit old water strength blends the result to
the original (clamped 0–64). This is an independently evaluated bounded
single-scattering proxy, not a physical multiple-scattering solver. If the
transmitted lane does not change it retains actual old bits; a zero-source
positive scattering lane cannot brighten the actual old result due to
independent rounding. RR/TR/diagnostic are always raw actual baseline copies.

Trusted offline development pack: `build-water-medium-owned-lab` and
`verify-water-medium-owned-lab` with the same options as v2. Both programs
are included; manifest integrity does not authenticate a publisher or game
source. No old profile marker or shipping game CLI. The existing named
Windows native detail graph fixture reuses the actual v2 native result,
verifies four baseline outputs raw, actual scattering gain/loss and partial/
full-foam witnesses against an independent f64 formula, current pinned
alias/stale/OFF and old marker refusal. No additional named test, measured GPU
timing, FPS or GTA acceptance claim.

## Distinct owned wet-land puddle SSR

The optional `gge.d3d11.water-puddle-owned-lab.v1` is an explicit current-only
route. It uses the actual unchanged G09 detail/foam v2 program (96B), followed
by the actual unchanged G05 current SSR trace (48B) and a separate 144B puddle
composition. The private holder pins eleven distinct native current views
(including both actual D32-capable depths), the exact same projection/extent
and the actual prior native writer resources. The original, known diffuse
and opaque ray source are explicitly attested to exclude this same puddle/SSR
effect. No inferred class, feedback, history or old profile marker.

The new film input is coverage, independently authored film roughness
(.02–.8), reserved zero and valid one. Its roughness must match the separate
native G05 material; that material supplies the sole authored cap. Only
the actual old wettable class2 receipt with positive effective wetness and
exact original/background depth, normal and radiance is admitted. The actual
G05 integer nonself hit, metric D32, target facing and sampled source color
must concord; a miss/unknown has no invented fallback. Native confidence
already contains roughness and trace strength; neither is applied twice.

The bounded wet-film proxy uses Schlick at fixed air/water IOR1.333. The
weight is coverage × actual wetness × authored cap × actual native confidence
× Fresnel. It replaces only a known remaining diffuse proxy
`D*(1-.35*wetness)` toward the sampled opaque reflection, using a signed
delta on the actual old color with represented residual and source-envelope
bounds. A saturated old cap, absent diffuse, invalid/unsupported or
unrepresentable tiny lane retains exact native old bits. Old solar and other
nonambient contribution is not recomputed. Dry, water, invalid/miss and
zero-coverage lanes keep the actual old output, all old RR/TR/diagnostics
and original alpha. Global zero strength selects literal old v2, OFF
returns Original with no optional work. This is not a physical transparent
layer model, a GTA adapter or physical GPU/FPS claim.

The offline trusted development pack crosses the existing source directories:
`build-water-puddle-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders --out <new-directory>`
and `verify-water-puddle-owned-lab --bundle <directory>`. The existing named
native water graph fixture runs the additional case after its old native
resources return, using real controlled opaque floor/wall D32 and current
source charts, actual old/G05 outputs and independent f64 calculations.
No standalone shipping CLI or extra named test.
