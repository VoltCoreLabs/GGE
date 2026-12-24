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
Each ray still uses at most 64 midpoint samples, with two bounded lattice
fields per sample. No physical GPU cost has been measured.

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
