# Bounded owned cloud volume (P06.1a)

This original MIT laboratory shader integrates a real finite 3D participating
medium in world metres. It is not a game adapter, production cloud quality claim,
finished G08, or a measured performance result.

- One SM5 compute dispatch, 8x8 threads per group, extent 1..4096 per axis and at
  most 64 midpoint density samples per ray. Clip the positive ray to its finite
  world-space AABB and first opaque distance. The supplied distance is metres
  along the unit ray, not D3D device depth; a sky ray uses 100,000 m. The source
  and ray texels must be from a qualified same-frame synthetic producer.
- t0: scene-linear Rec.709 RGBA32F background; t1: RGBA32F direction XYZ and
  opaque distance W. u0: linear RGBA32F composite; u1: RGBA32F premultiplied
  scattering RGB and transmittance A. All textures distinct, same extent, single
  mip/slice and sample. b0: 128 bytes, seven float4 rows and one uint4, register
  and row names in the HLSL and canonical bundle manifest.
- Horizontal wind advects a seeded 3D smoothed lattice density field in world
  metres. The homogeneous density mode is an analytic test witness. The
  heterogeneous field has a vertical taper and a continuous optical-depth
  integration with bounded steps. Constant effective light per ray and the
  Henyey-Greenstein phase model are evaluated in scene-linear space; alpha
  passes through unchanged. No secondary sun shadow march, temporal history,
  noise textures, tone mapping, transparency integration or GTA resources.
- Invalid host settings/views are refused. Master off returns the untouched
  upstream resource, without a dispatch. The sample-level defense treats an
  invalid ray as no cloud and an invalid source as finite diagnostic zero,
  never a valid radiance observation. This is not a production substitute for
  trustworthy source validation; unknown real game inputs remain unavailable.
  HLSL also refuses mismatched native dimensions by writing nothing. Ray and
  sun direction admission uses the same finite-component bounds `[-1, 1]`
  and ordered binary32 `abs(((x*x + y*y) + z*z) - 1) <= 1e-4` on CPU and
  GPU (no fused operations); the CPU radiometric oracle still uses f64.
- Shader-pack checks the fixed schema and manifest-declared bindings, size
  and digest consistency, and bounded DXBC stage. This is not bytecode
  reflection or publisher authentication. No runtime consumes a cloud
  artifact, and no release DXBC is shipped. Windows development builds are
  created from the trusted source by the SDK FXC offline compiler path;
  the test exercises those exact bytes on a private WARP device.

From the repo root, portable:

```sh
cargo test --locked -p gge-shader-pack --test cloud_policy
```

Windows x64 SDK / development only (new output path, not an installed bundle):

```powershell
$fxc = "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe"
$out = Join-Path $env:TEMP ('gge-cloud-development-' + [guid]::NewGuid().ToString('N'))
cargo run --locked -p gge-shader-pack -- build-cloud-reference --fxc "$fxc" --shaders shaders/cloud --out "$out"
cargo run --locked -p gge-shader-pack -- verify-cloud-reference --bundle "$out"
cargo test --locked -p gge-shader-pack --test d3d11_cloud -- --nocapture
```

The native test discovers a trusted Windows SDK FXC (or an explicit absolute
GGE_FXC override), builds twice using /Ges /WX /O3, checks same manifest and
DXBC, rejects tampering, then compares each pixel in an owned 8x3 fixture
against a separately evaluated f64 reference. Declared tolerance: abs 0.0002
plus 0.00015 times reference magnitude for RGB/scatter/T; alpha bits and the
no-cloud bypass are exact. Adjacent direction inputs test attenuation just
inside both admission limits and exact bypass just outside them; a boundary
sun direction is tested too. Other witnesses cover replay, wind translation,
invalid data and untouched output resources on off. This is software correctness
evidence, not physical-GPU speed. No timings are fabricated.

## Weather-shaped coverage and transition (P06.1b)

`CloudWeatherReference` (`gge.d3d11.cloud-weather-reference.v1`) is an additional
owned-lab shader program. Its b0 rows at offsets 0..127 retain the base fields;
the new float4 at 128..143 holds coverage, extinction gain, edge feather and
vertical taper in that order. The original CloudReference has its own unchanged
128-byte b0 and manifest; the two verifiers cannot substitute their ABIs.
The weather wrapper compiles the shared original source with a distinct entry,
so ray admission, clipping, color/scattering and resource roles remain common.

The host accepts typed synthetic `Profile` endpoints and a `Blend` with finite
fraction in [0, 1]. It resolves four binary32 controls with exact endpoints
and continuous bounded interpolation. The shader receives those explicit
controls, not inferred Legacy weather values or arbitrary external presets:

| Profile | Coverage control | Extinction gain | Edge feather | Vertical taper |
| --- | ---: | ---: | ---: | ---: |
| Clear | 0 | 0 | 0.125 | 0.25 |
| Cumulus | 0.375 | 0.625 | 0.1875 | 0.21875 |
| Overcast | 0.875 | 0.75 | 0.125 | 0.09375 |
| Storm | 1 | 1 | 0.1875 | 0.15625 |

Coverage is a threshold control, not a measured visible-area percentage.
A continuous broad horizontal lattice signal at one quarter of the detail
frequency gates density with a smooth edge from `1 - coverage`. A vertical
taper and the existing 3D detail field then shape the participating medium;
`variation` interpolates detail strength without disabling the broad mask.
The gain scales optical extinction, not scene exposure. The seed, world
coordinates and scripted wind advection are unchanged between weather
endpoints, so blending never reseeds the volume or crossfades finished images.
Each ray still uses the same at most 64 midpoint samples. An exact shared
weather-density branch skips the second (3D detail) lattice field when the
computed broad mask is zero, or when validated variation is zero (the old
finite detail lerp is exactly one). The original sample positions, threshold,
vertical taper, optical integration, centroid and final alpha are unchanged;
all other samples evaluate the original detail and product. The temporal
march and qualified ground-shadow use this same helper and retain their
existing ABIs. This is not a new transparency cutoff, adaptive step change,
or inference about unknown game weather.

The existing native weather fixture uses the same chart and strict SDK FXC
to compare the ordinary verified program against test-only unconditional
and counted variants of this same source, preserving the independent f64
check and exact raw composite/scatter bytes. The counter UAV exists only
in that explicit diagnostic variant and reports original midpoint samples,
actual logical detail-function invocations, exact zero-mask skips, and
exact zero-variation skips. A mixed Cumulus frame requires both skipped and
evaluated detail; zero variation requires positive attenuation without any
detail. Wind and reversed wind use the same world field. The recorded counts
are source-level per-lane evaluation counts, not physical instructions,
transactions, elapsed GPU time, frame rate or measured speedup.

Master off bypasses all optional inputs as before. Enabled requests validate
base settings and blend before selecting. Globally empty weather returns
the actual upstream texture without allocation, binding, dispatch or copy.
The binary32 mask threshold `1 - coverage` rounding to 1 gives no coverage;
the binary32 peak product `base extinction * gain` below the minimum normal
float is treated as zero by the SM5 flush-to-zero policy. This includes
zero/subnormal coverage or extinction, even when individual controls are
normal but their computed threshold or product is empty. No optional cloud
resources are needed on that path. These are global admission gates, not a
prediction that every ray or pixel in an admitted pass contains visible cloud.
For active weather, the same native ownership/view contract applies.
The shader defensively returns no cloud for malformed or precision-empty
constant rows or invalid rays; invalid source color retains the finite
diagnostic behavior.

Portable tests:

```sh
cargo test --locked -p gge-shader-pack --test weather_policy
```

Windows x64 SDK development-only pack (new directory):

```powershell
$fxc = "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe"
$out = Join-Path $env:TEMP ('gge-weather-development-' + [guid]::NewGuid().ToString('N'))
cargo run --locked -p gge-shader-pack -- build-cloud-weather-reference --fxc "$fxc" --shaders shaders/cloud --out "$out"
cargo run --locked -p gge-shader-pack -- verify-cloud-weather-reference --bundle "$out"
cargo test --locked -p gge-shader-pack --test d3d11_cloud verified_weather_shaped_cloud_volume_warp_and_strict_fxc -- --nocapture
```

Portable witnesses compare different horizontal columns with equal path lengths:
a clear hole in Cumulus becomes attenuated under Overcast/Storm while another
column already has Cumulus extinction. They also cover endpoint exactness,
adjacent blend fractions, deterministic replay, world-wind translation,
opaque clipping, alpha and malformed/bypass admission, including independent
rounded-threshold and peak-product cutoffs on both sides. The native weather test
builds the real SDK program twice, checks the separate manifest and tamper
rejection, compares every active 8x3 output pixel to the f64 oracle at fixed
endpoints/mid-transition/wind, and verifies exact upstream identity with
untouched target sentinels for clear/off and precision-empty inputs.
Explicitly malformed and precision-empty weather b0 rows exercise defensive
shader rejection in a separate native test path. The
existing absolute/relative pixel tolerance is unchanged; there is no runtime
shader pack, weather feed hook, temporal upsampling, shipped cloud bytecode,
or claim about the final GGE grade.

P06.1 remains partial until full owned-harness integration, a ≥60 s moving
cloud scene with independent visual QA and physical GPU per-pass timing using
P01.3. P06.2 and P06.3 require proven real Legacy sky/depth/lighting contracts.

## Temporal owned cloud laboratory (P06.1 implementation)

`CloudTemporalLab` (`gge.d3d11.cloud-temporal-lab.v1`) is an additive development
bundle; neither previous ABI changed. The march wrapper still consumes the
144-byte weather b0, t0 linear background and t1 unit world ray plus opaque
metric distance; u0 fresh composite and u1 scatter/transmittance are accompanied
by u2 `[extinction-weighted metric centroid, clipped entry, clipped exit,
first opaque distance]`. Empty/invalid geometry has no positive centroid (a
miss has `w=-1`). Optical depth and its first moment are integrated together.
The original radiometric oracle evaluates independent f64 midpoint quadrature.

The resolve's separate **112-byte b0** consists of six float4 rows and one
uint4: current camera origin; previous origin and tan horizontal half-FOV;
previous right and tan vertical half-FOV; previous up and history weight;
previous forward; horizontal wind displacement to subtract; extent xy and
admission bit z. The remaining fields are reserved zeros. t0/t1 are the same
current-frame background/rays; t2/t3 current scatter/geometry; t4/t5 the prior
resolved scatter and prior geometry only when history is admitted. Outputs u0
composite/current alpha, u1 resolved scatter/T and u2 diagnostic `[weight,
previousPixelX,previousPixelY,reason]`. Reasons 0–4 are no admitted history,
current opaque/empty/unqualified, projection outside/behind, prior depth or
optical/data mismatch, and valid reuse. Missing-history bindings are null,
not dummy textures. Metadata describes declared layouts; the Windows fixture
also independently reflects the actual SDK-compiled blobs (resource types,
slots, buffer sizes and offsets, thread-group dimensions).

A true world-space optical centroid is projected into the *previous* camera
using the current ray and back-advection by wind × elapsed synthetic time.
Nearest valid prior texel selection intentionally avoids interpolating a prior
opaque edge. Both rays must represent qualified sky, the previous centroid
must agree with the reprojected distance (2 m or 2.5% max), and T must agree
within 0.15. A current 3×3 sky neighbourhood clamps prior scatter/T before a
bounded 0.75 history weight. No temporal reuse on current opaque rays, missing
or disoccluded prior cloud/depth, or empty/invalid samples; all still receive
current fresh clipped integration. The current source alpha never accumulates.
The exact shader/CPU binary32 opacity cutoff and camera-basis admission avoid
precision-boundary disagreement. The host rejects cut, new extent/generation,
nonconsecutive sequence, backwards or >0.25 s clock jump, sizeable camera/FOV
change, seed/lighting/quality changes and abrupt resolved weather control
change. Small continuous weather changes do not reseed or reset history.

Fixed laboratory Low/Balanced/High = 16/32/64 midpoint samples, at most 262,144
pixels and two 8×8 compute dispatches per active frame. No jittered sampling,
secondary sun-shadow march or performance uplift claimed; this deterministic
nearest-centroid resolve intentionally favors stable conservative rejection over
unverified production quality. Off/precision-empty returns actual upstream
without creating cloud shaders/rays/scratch or dispatch; no optional cloud
work until active. The separate producer background/staging and preallocated profiler
queries are diagnostic resources; polling existing intervals is not new cloud work.
Strict increasing native frame admission rejects duplicate/older attempts before
any history mutation or GPU work (a newly attempted malformed frame may consume
its sequence and clears old history). The owned context verifies canonical
IUnknown identity and actual SRV/UAV format/dimension/base mip/backing,
ping-pongs separate textures and clears
used bindings, not a general state guard for arbitrary game context.

```powershell
$fxc = "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe"
$bundle = Join-Path $env:TEMP ('gge-temporal-development-' + [guid]::NewGuid().ToString('N'))
cargo run --locked -p gge-shader-pack -- build-cloud-temporal-lab --fxc "$fxc" --shaders shaders/cloud --out "$bundle"
cargo run --locked -p gge-shader-pack -- verify-cloud-temporal-lab --bundle "$bundle"
cargo test --locked -p gge-shader-pack --test cloud_temporal_policy
cargo test --locked -p gge-test-harness --test cloud_lab -- --nocapture
cargo run --locked -p gge-test-harness -- --cloud-lab --cloud-bundle "$bundle" --warp
```

The last test builds both real SM5 programs twice with `/Ges /WX /O3`, verifies
manifest/digests, reflects the DXBC and launches the **actual** harness entry
point on an owned WARP device. The native fixture checks every small motion
frame's current march and temporal resolve against independent f64 oracles,
including exact alpha, previous-pixel/decision, stationary replay, real moved
history/clamp, deliberate cut, sequence gap, resize, opaque/reveal, clear/off
source identity and untouched scratch, malformed admission, plus direct
negative GPU b0 and prior data/binary32 boundary witnesses. A byte-corrupted
bundle must fail before running GPU work. These are intended Windows gates,
not claims that this source alone passed them.

### Opt-in 60-second synthetic motion evidence

```powershell
$out = Join-Path $env:TEMP ('gge-cloud-capture-' + [guid]::NewGuid().ToString('N'))
cargo run --release --locked -p gge-test-harness -- --cloud-lab --cloud-bundle "$bundle" --cloud-quality balanced --export-cloud "$out"
```

No automatic software fallback: the command above requests hardware; `--warp`
is explicit software evidence only. Capture writes **1800 actually rendered
256×144 frames** at a scripted 30 Hz timebase, for 60 seconds of sequence
content (wall runtime is not FPS). It includes deterministic changing camera,
wind, continuous Cumulus→Overcast→Storm→Cumulus coverage, clipped opaque
plates, explicit cut and fixed seed. A private existing local parent and new
output directory are required, not a shared/concurrently modified path. More
than 1 GB disk space is needed (1,061,683,200 raw image bytes + PNGs and reports).
Files are created exclusively; partial failure leaves an incomplete directory
without `complete.txt`, never silently replaces existing data.

- `frame-NNNN.rgba32f`: exact native linear RGBA32F little-endian top-left rows;
  `.png`: corresponding lossless diagnostic display code (Reinhard compression
  then sRGB, straight alpha), no game capture or generated video.
- `frames.csv`: per-frame tick, camera basis, weather controls, seed, wind,
  history diagnostics, dispatch count and exact raw/PNG SHA-256. `manifest.json`
  is the actual checked input manifest; `capture.csv` names the adapter ID,
  driver, feature level, dimensions, timebase, quality, shaders and hashes.
- `gpu-queries.csv`: separate sequential **nonoverlapping** existing D3D11
  query-ring intervals for march and resolve (raw ticks/calibration/ns only
  when valid, invalid/skipped/no-dispatch/unavailable separate with native
  HRESULT on query failures). The raw rows must exactly cover admitted frames
  for both passes. One non-flushing oldest
  poll per ring per frame; a bounded teardown-only drain. Staging-map and file
  output are explicit diagnostics after measured intervals and must not be used
  to calculate render throughput. `complete.txt` is last after final device and
  optional debug audit. WARP ticks are not physical-GPU performance evidence.

To view as a 60-second video, if FFmpeg is installed, encode the captured PNGs
from a completed output directory (use a new video path):

```powershell
ffmpeg -n -framerate 30 -start_number 0 -i "$out/frame-%04d.png" -frames:v 1800 -c:v libx264 -pix_fmt yuv420p "$out/cloud-motion.mp4"
```

The command is a separate operator-side playback conversion, not an already
rendered video or software dependency of GGE. P06.1 code can be checked on the
owned lab; **full acceptance still needs actual Windows FXC/WARP evidence,
P01.3 physical GPU timing and independent inspection of the ≥60 s captured
motion/video for temporal quality**. The project still makes no GTA claims.
P06.2 remains separate and requires real Legacy source contracts.

### Explicit owned v2 coverage intent

The owned harness may use the validated v2 `effects.clouds.coverage` value
in [0,1] as a multiplier on an independently supplied known weather mask.
This scalar does not discover weather, change extinction or light, select
quality, or measure actual percentage of sky. The original FULL APIs and
144-byte ABI remain unchanged: only byte 128..131 (the coverage float)
varies. Zero or a binary32-rounded empty mask requires no optional
allocation or dispatch; OFF and empty requests preserve the original.
The covered temporal plan compares the effective current and preceding
weather controls with the existing 0.02 discontinuity threshold; the
owner must invalidate retained history after bypass or failure.
The standalone ground-shadow planner can consume the same sealed current
covered frame, with independently qualified receiver/light evidence.
The native checked graph checks the shared actual volume bytes and retains
the existing geometry, ownership and submission rules. This is an owned
reference integration, not a game weather feed or a runtime effect ACK.

The separate short real owned view-only CLI accepts an explicit finite
normalized multiplier, for example:

```powershell
cargo run --locked -p gge-test-harness -- --warp --cloud-lab --cloud-bundle "$bundle" --cloud-quality balanced --cloud-coverage 0.45
```

This uses the same typed coverage/temporal admission as the v2 scalar and the
owner's known synthetic weather, camera, seed and wind. It renders three
bounded native frames with per-pixel reference checks and direct
`GGE_CLOUD_COVERAGE` records (frame, tick, scale/effective IEEE-754 bits,
history, dispatches, reused/changed pixel counts, exact source/output and
submitted wire SHA-256). Valid zero or precision-empty requests return actual
original identity/bytes without optional native ray/scratch allocations or dispatch;
the original upstream scene is still authored. This short mode creates each
native timer ring only on an admitted active pass and skips its teardown Flush
when no query is pending, including an all-Original run.
An admitted positive request need not affect visible pixels on every authored
scene. This view-only cloud pack has no qualified native ground receiver/light
source and does not synthesize ground shadows; the separate checked combined
graph supports the same explicit covered volume for both paths.

The multiplier is **incompatible with** `--export-cloud`, even at 1.
The original default full-scale fixture and exact 1800-frame capture schema,
motion/video verifier and physical acceptance requirements are unchanged.
No game rendering, hardware performance comparison or FPS claim.

## Distinct current-only reduced spatial cloud lab
This optional owned two-pass family shares one private current 192-byte b0:
the unchanged weather volume prefix (144 bytes) and three current calibrated
camera basis/tangent rows. Only the single admitted current owner submission
may use the actual pair. Old reference/weather/temporal programs, ABI, history
and profiling ordinals are unchanged and cannot label this family.

The first pass writes optical depth, entry/exit in metres and the actual
midpoint count to ceil(width/2) × ceil(height/2) scratch. A complete 2×2 block
requires all four actual full unit rays to agree with the explicit camera
and the exact 100000-m sky sentinel. Both corresponding world-space interval
endpoints must agree within a quarter noise lattice cell and a bounded metric
distance. Odd incomplete, non-sky, invalid and incoherent blocks are empty
scratch, never edge-clamped or borrowed.

The full pass uses the actual current ray and original linear source. Four
positive finite coherent optical-depth taps of bounded spread are required
for convex bilinear reconstruction; all other valid intersecting rays execute
the same full weather density midpoint path. The full actual ray still sets
the analytic phase and source alpha. No-hit/invalid rays preserve the original
valid source, and malformed source retains the original finite zero diagnostic.
There is no temporal feedback or inferred geometry, and no implication of
measured GPU performance. Quarter-area refers to the scratch dimensions;
actual coarse/fallback density-evaluation counts are reported independently,
and total work depends on scene coherence.

Offline distinct development bundle (no runtime compiler):
```powershell
cargo run --locked -p gge-shader-pack -- build-cloud-reduced-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/cloud --out target/cloud-reduced-new
cargo run --locked -p gge-shader-pack -- verify-cloud-reduced-owned-lab --bundle target/cloud-reduced-new
```
The existing checked-graph WARP fixture includes the distinct actual native
route, independent per-cell/pixel f64 reference, full fresh parity with the
existing native volume, odd/mixed/invalid/no-hit handling and exact OFF. These
are authored checks, not a physical GPU/FPS, full visual capture, or game claim.

### Owned current-only volumetric self-shadow

The separate `CloudSelfShadowOwnedLab` bundle contains the exact unchanged native `CSCloudTemporalMarch` shader and a distinct self-shadow composite. One sealed current owner holder uploads the original 144-byte weather prefix and its exact 160-byte extension to separate private native b0s. Actual current native scene-linear and metric-world-ray texture/SRV identities must match the one-use selection. OFF or empty weather returns Original before optional source evidence or dispatch. The original, reduced and temporal routes are unchanged and cannot be retagged as this closed pair.

The first pass writes actual original march color, premultiplied scatter/transmittance and geometry into three internal current-only scratch slots (never previous/next history). The second pass reads exactly those same registered writer outputs and original current source/rays. It copies raw first-pass T and alpha in every case, and raw color/scatter on zero direct loss, miss or malformed source. Its active loss integrates independent opacity over the actual first-pass current entry/exit, not `1−T` (which cannot recover the old stable-opacity formula), and 2 or 4 additional same-advected-density midpoint samples per positive primary optical along the actual forward sun box ray (400 km conservative finite clip). The separated ambient/attenuated direct terms and active composite are capped by the actual first-pass scatter/color. No external scene/ground occlusion, multiple scattering, history, game weather or GTA compatibility is inferred.

The diagnostic records actual **second-pass** primary/secondary density evaluations, direct loss and independently integrated opacity. Worst case 64 original + 64 second-pass primary + 64×4 secondary = 384 total density evaluations per ray, at most 100,663,296 for the bounded 262,144-pixel lab. These are sample counts, not measured GPU time/FPS. The existing native sparse cloud fixture checks both actual first-pass outputs and their strict raw parity to the unchanged independent native march, exact inherited raw T/alpha/no-loss, active f64 and dense tiny-positive ambient; no new named test.

Build/verify the separate trusted offline `build-cloud-self-shadow-owned-lab` / `verify-cloud-self-shadow-owned-lab` bundle from the owned shader source directory; the old markers and profiles do not authorize this distinct mode.


### Distinct owned bounded isotropic cloud redistribution

The optional current-only third pass uses the actual unchanged native
`CSCloudTemporalMarch` and `CSCloudSelfShadow` first two passes in one
closed current graph. One private holder wraps their exact 144/160-byte
controls and canonical current native source/ray pins, and uploads an exact
176-byte prefix extension with an explicitly authored redistribution
fraction [0,0.5], normal-or-zero and reserved-zero lanes. A failed extra
upload revokes the actual old proof; no independently callable old holder
or retagged native reference exists. Zero fraction selects the literal
old self-shadow route, while OFF or empty weather remains Original.

The third pass consumes actual current unshadowed color/scatter/transmittance,
geometry, exact current single-shadow color/scatter/transmittance and the
second native diagnostic. The dimensionless actual lost direct weight and
separately integrated opacity are not reconstructed from the old returned T.
The third pass requires finite valid current geometry/ray, exact raw T/alpha
agreement with the actual prior writers/source, nonnegative ordered native
first and second RGB pairs (no arbitrary source-color cap on actual
composites), exact integer primary/secondary counts and 0 < loss ≤ opacity ≤ 1.
The explicit fraction bounds the approximate isotropic additional-interaction
candidate `fraction * opacity * loss * incident_sun_rgb / (4*pi)`.
This is a heuristic redistribution proxy, not physical multiple-scatter
transport, conservation, a scene occluder or an inferred light source.

Each lane starts from raw actual second-native color/scatter. The candidate
can fill only actual native unshadowed-minus-single scatter headroom.
The actual positive rounded scatter delta is applied to current single color
and independently capped by actual unshadowed color. Unchanged channels,
malformed data, no contribution, zero incident sun, no loss or room keep
the actual raw second output, including alpha and transmittance. There is
no claim of exact recomposed identity across independent binary32 rounding.

The third pass uses no additional density evaluations; the two prior
native passes retain their original upper bound of 384 evaluations per
full ray. There is an additional arithmetic/read/write dispatch, not a
timing/FPS or physical performance claim. Old weather/reduced/temporal
and self-shadow packs, ABI, history and timing markers remain unchanged.

Offline distinct additional trusted development program, independently
verified old self-shadow pair required:
```powershell
cargo run --locked -p gge-shader-pack -- build-cloud-multiple-scatter-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/cloud --out target/cloud-multiple-scatter-new
cargo run --locked -p gge-shader-pack -- verify-cloud-multiple-scatter-owned-lab --bundle target/cloud-multiple-scatter-new
```
The existing named sparse native WARP fixture runs a sequential helper with
actual first/second/third native outputs, independent f64 density and measured
loss/opacity redistribution oracle, positive bounded fill, thick tiny ambient,
zero-sun/no-room/raw/no-loss/malformed/OFF and exact current input refusal.
No new named test, no GTA or physical acceptance inferred.


## Distinct owned longitudinal stratified temporal march (G08 Jitter8)

The opt-in `gge.d3d11.cloud-jitter-owned-lab.v1` is a separate actual
cloud march and the unchanged `CSCloudTemporalResolve` native program.
It changes the longitudinal locations of the same bounded quadrature
samples, not the camera projection, ray UV, weather field or shutter.
It is a deterministic stratified jitter pattern, not a blue-noise texture,
not a convergence, flicker reduction, visual quality or GPU-timing claim.

The private immutable jitter-only holder has one 160B march b0 (literal
old 144B weather prefix, UINT4 at byte144: actual native submission modulo
eight and three zero reserved words) and the literal old 112B resolve b0.
The existing current owner-selected covered work, extent, camera, exact
adjacent accepted submission, weather, settings, clock, wind reprojection,
cut and resource-generation proof still gate history. The actual native
source and metric ray/depth texture and SRV are separately qualified and
pinned for this exact submission, never inferred from color or from game
depth. The matching two registered passes share the exact holder and actual
current source/ray IDs, and commit history after real native issue and
successful logical finish. A jitter holder cannot be registered as the
old midpoint recipe; jitter graphs cannot mix the old cloud families.
Switch mode with a distinct holder/session, discard old history and
select cold. The old source, old 144B shader and its profile/pack remain
unchanged. OFF/empty weather selects the actual original before optional
setup/dispatch using the existing covered selector.

For the actual raw clear-sky distance 100000m only, hash the integer
screen pixel and fixed density seed with a distinct tag (unsigned 32-bit
wrapping operations). XOR the three-bit integer hash with the bit-reversed
actual submission residue and use `(ordinal+0.5)/8` inside each original
segment step. The eight residues span all eight interior fractions once
per stationary pixel. The foreground does not use temporal history and
retains the midpoint estimator. At a represented narrow or collapsed
stratum use the literal midpoint estimator rather than claim a distinct
interior location. Never evaluate outside the actual clipped opaque
interval; if no legal represented point is available, retain the
original and neutral optical result. There are at most the original
16/32/64 density evaluations per ray, with the original weather/advection,
premultiplied scatter, stable opacity and optical centroid equations.
No old history or optical quantity is fabricated on a miss. New active
DXBC arithmetic is verified by an independent f64 oracle, not claimed
bit-identical to the separately compiled active midpoint shader.

Offline development commands:
```powershell
cargo run --locked -p gge-shader-pack -- build-cloud-jitter-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/cloud --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-cloud-jitter-owned-lab --bundle <directory>
```

The existing checked-cloud graph native test uses the unchanged old
fixture first, then a separate tiny owned WARP graph and actual verified
jitter/resolve pack. It checks all eight actual submission phases, an
independent f64 integral of current fresh optics/centroid and subsequent
actual temporal output, real foreground/sky/no-hit/malformed/alpha,
a positive but collapsed represented clip, current native pin and
mode/previous/cut refusals, and exact original OFF. These are authored
checks until ordinary Windows execution; no extra named test or claimed
physical/GTA/FPS result.
