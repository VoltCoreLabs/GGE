# G10 owned material lighting lab (P06.5, provisional)

Original compute fixture with explicit material authority, actual owned D32
geometry and normals, distinct old direct/ambient source components, and known
light. Not a game hook, GTA character mesh, automatic skin/material recognition,
or accepted physical material implementation. P05.3 provisional and P01.5 actual
Legacy verified class/roughness/metallic/masks remain separate. No scene-color
heuristics, texture inference, environment/reflected light, or automatic material
classification. Prior bundles/ABI unchanged.

## Inputs and source authority

MaterialOwnedLab gge.d3d11.material-owned-lab.v1: 80-byte b0: perspective projection,
unit light direction and explicit strength, nonnegative linear direct radiance,
known ambient irradiance (reserved zeros), extent/reserved uint4. Single-sample
fixed-axis metric D32 native geometry, exact distinct native views/mip/slice,
8x8 compute groups max 262144 pixels, no loop over samples or history.

t0 Original, t1 DeviceDepth, t2 WorldNormal, t3 OwnedMaterial, t4 OwnedAlbedo,
t5 OwnedOldDirect, t6 OwnedOldAmbient, t7 OwnedSkinProfile. Material class x:
1 dielectric, 2 conductor, 3 explicit known skin surrogate; unknown otherwise.
Roughness y .2–1, metallic z exactly 0 for dielectric/skin or 1 for conductor,
w=1 valid. Linear albedo RGB in [0,1], reserved alpha zero. Skin RGB transmission
coefficients and independent fraction w in [0,1] only on qualified class 3,
all others require skin texture zero. This explicit coefficient is a thin-sheet
proxy, not anatomical thickness, realistic subsurface transport or a face model.
The owned fixture classifies an actual native plane as a *skin material surrogate*,
not a real character and not a guess about gameplay.

Old direct and ambient RGB must be finite nonnegative normal/zero, within original
RGB by exact raw magnitude and Sterbenz sum-fits contract; reserved zero. Leave
unclassified/emissive residual alone, replacing only the known lane contribution.
Original alpha is raw metadata, never a material mask. Unknown/unqualified/malformed
material, depth, normals or source decomposition returns original and neutral
receipts; invalid original itself diagnostic zero. Wrong extent no writes. OFF
or effective-zero strength same qualified original resource, no optional allocation
or dispatch; stale/foreign attempts do not consume or relabel current receipts.

## BRDF and bounded response

Single-scatter Cook–Torrance GGX normal distribution, exact Smith separable
masking, Schlick Fresnel, bounded normal/view facing and roughness. Dielectric
F0=.04, conductor F0=albedo and no diffuse lobe. Direct diffuse shares
(1-metallic)*(1-Fresnel) rather than adding unrestricted diffuse to specular.
Known ambient is explicitly diffuse irradiance only; no fabricated conductor
environment specular. This is a conservative bounded engineering BRDF, not a
claim of calibrated complete multi-scattering or global energy proof.

An explicit thin-skin fraction partitions the diffuse budget; the optional
tinted scattering share is split equally across front and back hemispheres,
never duplicated. The front diffuse lobe retains the remaining fraction. Known
back light can therefore contribute to the explicit skin surrogate, never to
a dielectric/conductor, and only from the actual supplied directional light.
Ambient uses the front portion only. The f64 independent test includes normal
incidence analytic specular/diffuse and a numerical hemispheric energy witness
for the declared roughness values at normal viewing; it is not a general
radiometric validation of every material/angle.

Target owned direct and ambient radiance bounded to [0,64]; blend the target
minus old owned lane by explicit strength onto original. Bounded HDR saturation
clips only excess owned contribution, no invented source. Raw inactive channels
and original alpha stay exact; unknown and failed qualification leave all bits
of valid original. Outputs u0 MaterialColor, u1 DirectTarget, u2 AmbientTarget
(target linear RGB, reserved zero), u3 Diagnostic (class, signed N·L, N·V, valid).
No temporal image feedback, no offscreen lighting, no speculative history.
Fixed per-pixel cost not GPU timing/fps.

Offline developer build:
cargo run -p gge-shader-pack -- build-material-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/material --out <new-directory>
and verify-material-owned-lab --bundle <directory>. Manifest describes exact ABI
and byte identity, neither release signature nor substitute for native reflection.
Independent portable oracle: cargo test -p gge-shader-pack --test material_policy.
The Windows-only native fixture (cargo test -p gge-shader-pack --test d3d11_material_owned)
builds twice with actual SDK FXC, checks DXBC/manifest and native D3DReflect
bindings, then executes actual WARP: independent f64 per readback pixel, actual
known dielectric/conductor/skin surrogate and unknown, exact normal-incidence
GGX/front/back skin formula, matched geometry with directional light reversed,
raw component sum/alpha and malformed positive-conditioned direct source,
strength blend, movement/resize/OFF/zero and actual owner/foreign/stale receipts.
Native execution is pending Windows CI; WARP is software adapter, not physical
timing/FPS or gameplay.

The validated v2 `materials.enabled` and master flags only gate the existing
owned material lighting planner. The v2 document contains no strength,
roughness or skin control for this effect. The owner must independently
supply current qualified geometry, material/skin class, source decomposition,
lighting and strength. OFF or an effective zero owner strength is Original;
there is no inferred character classification or game capability. The
existing sealed active 80B wire, current native graph evidence and exact
successful owner receipt remain required. The toggle alone is never an ACK.

## Distinct owned clear-coat v2

`gge.d3d11.material-clear-coat-owned-lab.v2` adds a ninth exact current owner
SRV t8 `OwnedClearCoat` (Rgba32Float) and its own shader/manifest/recipe.
The v1 shader, layout, 80-byte constant wire, four output roles and original
receipt behavior remain unchanged. V2 uses the same validated private b0;
the input-only coat role cannot alias any original or target, and its route is
not the old per-effect profiler marker.

A raw-zero float4 denotes no coating; the existing material BRDF path is then
used. Otherwise x is finite positive normal coverage <=1, y finite roughness
.2–1, z reserved raw zero and w exact 1. Only qualified dielectric or conductor
sources accept a nonzero coat. Invalid mask, skin coating or other unqualified
source preserves the exact original/zero target receipts. No mask inference.

The coat is fixed-IOR dielectric lacquer (F0=.04), a distinct single-scatter
GGX/Smith/Schlick lobe with independent roughness. Coverage mixes the uncoated
base with a coated base attenuated through both incoming/outgoing interfaces
plus the coat specular lobe from the actual known light. For existing known
diffuse ambient irradiance only, use the outgoing transmission and the
cosine-hemisphere average approximation of incoming Schlick transmission
(`1 - (.04 + .96/21)`). Conductor ambient remains zero; there is no invented
environment reflection, thickness, multiple scattering or calibrated vehicle
paint claim. Existing finite component bounds and raw alpha/unowned residual
preservation still apply. Fixed optional work: one 8×8 compute dispatch with
one additional SRV and no history or sample loop. Physical visual/timing and
GTA Legacy known-material authority remain separate acceptance.

## Distinct owned spatial skin diffusion

The optional `gge.d3d11.skin-diffusion-owned-lab.v1` is an explicit current
two-pass engineering approximation, not an actual character mesh or multi-
scattering solver. The actual unchanged compiled v1 material shader with
private 80B b0 writes four distinct current-only transient baseline outputs.
A separately reflected shader reads precisely those writer outputs and the
same current Original, native D32, normal, class, albedo and thin-skin profile.
One sealed same-current holder pins all eight original texture/SRV identities
plus a distinct actual region view (Rgba32Float, native same extent). The
private second 96B b0 has the exact 80B prefix and an additional float4
metric radius [.005,.5] m, reserved zero. A signed raw zero radius selects
unchanged v1 with no region or extra dispatch. OFF/zero material strength is
the original resource without optional work.

The actual owner supplies region x exactly integer 1–65535, y/z raw reserved
zero, w exact 1. Zero/malformed region, unqualified original baseline or
non-skin material cannot acquire optional diffusion. Only existing qualified
class 3 thin profiles accept neighbors: exact region ID, profile and
roughness, native metric D32 and actual old signed light/view diagnostics,
same-facing normals with dot >=.98, both symmetric surface-plane distances
<= min(.015m,.1radius), actual world endpoint distance <=radius. This is
endpoint qualification, not an inferred intervening occluder. Exactly eight
unique surrounding in-range endpoints are considered, no clamped duplicates;
center weight 4, cardinal 2, diagonal 1, normalized across qualified taps.
The shader recomputes only the known old direct thin-sheet share
`kd*albedo/pi * .5*fraction*skinRGB*abs(NL)*DirectRadiance`,
using the actual owner view/light, old Fresnel case and native baseline
diagnostic. Each share is capped by its actual old direct contribution.
The weighted share difference is convex and clamped to admitted per-channel
min/max. Add this difference only to the actual old direct target (clamped
[0,64]); apply the effective bounded direct difference at the original
material strength to the old color, bounded [0,64]. No full RGB blur, no
specular/ambient retag or feedback, no global energy-conservation claim.
Equal/no-support/invalid/zero-profile channels, original alpha, and ambient
and diagnostic outputs retain raw actual baseline data.

Trusted offline development build/verify commands:
`build-skin-diffusion-owned-lab`, `verify-skin-diffusion-owned-lab` with
the same options as original G10. This bundle has the literal original and
new shader, but manifest integrity is not publisher authentication. No
clear-coat combination, old profiler marker or shipping game CLI. The
existing named Windows material graph fixture extends its native owned
D32 chart with explicit same-region bright/dark skin patches; actual old
standalone baseline raw comparison, independent f64 thin-share spread,
distinct region/profile/no-support and raw zero tint/non-skin, plus current
alias/stale/OFF/old marker refusal. No new named test, hardware timing/FPS,
GTA Legacy character or actual visual acceptance claim.
