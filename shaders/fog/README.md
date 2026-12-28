# G07 owned participating-medium fog lab (P05.4, provisional)

This original SM5 compute reference is an independent owned fixture, not a game hook,
production fog, measured graphics budget, or acceptance of the full card. No GTA V
Legacy source, atmospheric measurements, physical GPU timings, screenshots/video or
gameplay results are claimed. P04.1/P04.3 and the game admission/physical gates remain
separate. No existing shader bundles, compatibility ABI, or release DXBC are replaced.

## Authority and color

An actual single-sample forward D32 opaque scene is composed with an explicit known
sky lane (depth clear alone is insufficient). The producer also authors separate
straight linear front RGB, coverage, and a distinct forward depth resource. This is
a controlled transparent layer fixture, not inferred raster/game transparency. The
complete linear pre-fog original must exactly match the specified source-over RGB
coverage decomposition; alpha remains original source metadata. Unknown sky,
unqualified decomposition, malformed depth/mask, nonfinite source, or unsupported
projection cannot invent fog. Valid original color is preserved on rejection;
invalid original itself produces a diagnostic zero. Actual depth outside the declared
single-sample fixed-axis perspective model is not supported.

FogOwnedLab gge.d3d11.fog-owned-lab.v1: 128 bytes at b0, six read-only
views t0–t5 (distinct underlying resources), three separate float4 UAVs u0–u2.
Float4 rows: projection (near, far, tan half-FOV x/y), camera xyz and finite maximum
distance, effective density/height falloff/base height/anisotropy, explicit unit
sun direction, adjusted direct sun and ambient radiance, medium tint. Last uint4:
width, height, quality steps (16/32/64), reserved zero. Every light row's w is zero.
Inputs: Original, Background, BackDepth, FrontLayer, FrontDepth, SurfaceMask.
Mask x=1 geometry /2 known sky, y=0 absent /1 explicit front, z=1 valid, w=0.
For an absent front layer its depth must be 1 and float4 all zero. A zero-coverage
explicit layer does not affect the result. Nonzero front coverage requires a valid
closer depth; mixed coverage uses explicitly canonical SM5 binary32 FTZ arithmetic
and disallows nonzero subnormal RGB inputs/coverage. Coverage endpoints preserve
the exact original source bit semantics; alpha is never recomputed.

The clock and six closed weather modes are owner supplied; the solar profile is
from the separate G11 contract. The medium shape is a bounded engineering reference
profile, *not* weather inferred from image pixels. Interrupted interpolation begins
from the exact sampled current profile, repeats do not restart it, and cut/new
generation/unknown or invalid newer input clears previous authority. Explicit off,
zero/FTZ effective density returns the same qualified original resource with zero
optional allocation and no dispatch. Source production and read-only identity
validation are not optional fog work.

## Integration and limits

Metric normalized perspective ray traverses up to the actual opaque point or
explicit known-sky horizon, clipped to 5–512 m configured maximum. Height density
is sigma times an exponential above the declared base height. Bounded midpoint
Beer–Lambert transmittance and single-scattered known ambient plus normalized
Henyey–Greenstein directional phase are accumulated front to back. At most one
additional segment splits exactly at the explicit front layer; background and
front are integrated independently to their depths and then coverage-composed.
No offscreen geometry, unbounded shadow ray, volumetric light from unknown sources,
temporal image feedback, or partial inference from source alpha. Interpolation is
in parameters, not cached image pixels.

u0 is bounded linear RGB and original alpha; u1 is back/front metric path length
and transmittance; u2 is actual segment count, front coverage, valid flag, reserved.
Diagnostics and the bound of 16/32/64 + at most one segment are work semantics, not
GPU duration/FPS. WARP is software adapter, never physical timing. Wrong extents
are refused before writes. Defensive per-pixel malformed inputs produce the valid
original with neutral diagnostic; no promise of valid image for malformed base.

Offline developer build:
cargo run -p gge-shader-pack -- build-fog-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/fog --out <new-directory>
and verify-fog-owned-lab --bundle <directory>. The manifest describes exact ABI
and byte identity, not a trusted signature nor substitute for actual reflection.
Portable independent oracle: cargo test -p gge-shader-pack --test fog_policy.
The Windows-only native fixture (cargo test -p gge-shader-pack --test d3d11_fog_owned)
independently builds twice with actual SDK FXC, verifies manifest byte identity
and exact native D3DReflect SM5 bindings, then executes actual WARP. Authored
tests check all quality tiers against the independent f64 oracle per readback
pixel, exact raw alpha and source qualification, known sky/opaque/front
coverage/split/changed witnesses, analytical homogeneous medium, malformed
wire/inputs/sentinel, two native devices and stale owner receipts, camera
movement, weather continuity, OFF/effective zero, cut and resize. Native execution
is pending Windows CI; no native result inferred from cross-compilation.

## Explicit owned local emissive medium

A separate `FogLocalOwnedLab` bundle uses the exact unchanged native CSFogVolume and a distinct local emission shader. One sealed current owner selects the actual fog planner Work and six native source texture/SRV identities, then uploads private paired 128/160-byte b0s. The appended rows are explicitly authored sphere centre/radius in the existing fixed-axis world metres and bounded RGB effective local source radiance per optical depth. This is a local luminous participating-medium volume, not an external point light, inferred scene visibility or game effect. Absent or exactly zero local radiance chooses the literal existing fog path (no local work); global fog OFF/empty returns Original before optional inputs.

The local pass uses the actual same registered first writer's raw color, metric far/front intervals and known coverage/validity. Closest-point ray-sphere intersection is clipped to actual opaque/known sky and full-front boundaries; invalid/tangent/no support preserves raw old color and alpha. Analytic clamped exponential height optical depth (stable positive slope formulation and base-plane split) attenuates camera-to-entry and local segments. Up to 16 local midpoint radial source samples plus one exact front split integrate bounded nonnegative radiance, blend convexly for separately authored partial front coverage, add only to the actual old baseline and cap RGB at 64. No light behind the applicable opaque endpoint is integrated. Diagnostics count actual local segments (not GPU time). No local light occlusion outside the visible ray, external weather or GTA compatibility is claimed.

Offline `build-fog-local-owned-lab` / `verify-fog-local-owned-lab` use the separate trusted pair, not old G07 profiling markers. The existing native fog fixture checks actual old baseline raw parity, current identity and clipped emissive sphere against independent f64, including zero support and OFF.

## Explicit owned local density medium

A distinct `FogDensityOwnedLab` bundle and sealed same-current native owner
keep the literal old 128-byte CSFogVolume and its three actual raw outputs.
The separate 160-byte constant buffer appends an authored world-metre sphere
centre/radius and peak extinction per metre (0–0.15, reserved lanes zero).
Both depth inputs must actually support D32 binding. The six old source
resources and SRVs, including known independent source/coverage, are the exact
same canonical native current inputs in both passes; no imported old pixels,
inferred game fog, inferred contributions from composited RGB or history. Global OFF or empty
density remains Original, while zero local peak selects literal old volume.

Local density is peak × max(1−r²/R²,0)². A closest-point ray/sphere clip in
relative chord offsets limits its interval separately to the actual applicable
opaque/known-sky or transparent-front endpoint. Three positive GL nodes
integrate the degree-four radial polynomial in real arithmetic; finite bounded
binary32 is the native approximation. No additional march through the global
height field is needed. The local medium has exactly the old effective
constant per-ray source L (existing tint × adjusted ambient and HG direct).
With the old native layer transmittance Tg, the ideal same-source combination
gives a signed layer delta (L−authored layer RGB) × Tg × stable(1−exp(−local τ)).
The exact coverage endpoint or known convex front mix is applied once to the
actual old raw color. This is a bounded rounded delta approximation rather than
bit-identical recomposition of the old recurrence or a claim of conservation
or physical atmospheric transport. No support/invalid/unchanged lanes retain
raw old bits and alpha; active RGB is bounded [0,64].

The separate diagnostic is actual local back/front optical depth (unused
coverage endpoint is zero), old explicit coverage and valid-support flag.
No history, external light/shadow source, local-only operation without global
fog, game integration or GPU/FPS claim. Build/verify with
`build-fog-density-owned-lab` / `verify-fog-density-owned-lab`; no old G07
profiling marker. Existing sequential native G07 fixture uses the actual old
writer and independent f64 polynomial antiderivative, not copied quadrature.
