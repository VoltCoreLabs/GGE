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

P06.1 remains partial until full owned-harness integration, a ≥60 s moving
cloud scene with independent visual QA and physical GPU per-pass timing using
P01.3. P06.2 and P06.3 require proven real Legacy sky/depth/lighting contracts.
