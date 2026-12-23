# GGE reference shader pack (P01.2)

`shaders/post/reference-sm5/` contains two original, precompiled DXBC shaders and a
versioned, deterministic manifest. This is a pipeline reference for the standalone
D3D11 test harness, **not** a ready post-processing effect, a GTA adapter or an
in-game master-disable path. Master disable should skip the pass entirely.

## Runtime contract: gge.d3d11.copy.v1

- `fullscreen_vs.dxbc`: `VSMain`, `vs_5_0`. No input layout/vertex buffer,
  constants or sampler. Bind TRIANGLELIST, `Draw(3, 0)`. `SV_VertexID` produces one
  full-screen triangle; output is `SV_Position` (z=0, w=1).
- `copy_ps.dxbc`: `PSMain`, `ps_5_0`. t0 = non-MSAA `Texture2D<float4>`, source mip
  zero relative to the SRV. Read one texel at integer pixel coordinates derived
  from `SV_Position.xy`; write all four channels, including alpha, to `SV_Target0`.
  No interpolation of source texels, gamma function, tone mapping, or sampling state.
- Origin (0,0), equal integer extents, full viewport, no scissor, cull/depth/stencil
  and blending disabled, all color writes enabled. The harness must use distinct
  source and destination subresources and restore bindings/state it changes.
  The reference format is RGBA8_UNORM on both views, **not** sRGB; an sRGB SRV/RTV
  can apply implicit transfer functions. No claim of arbitrary-format bitwise copies;
  use CopyResource for exact compatible-resource transfers.
- Load an explicitly trusted release directory with `gge_shader_pack::verify_bundle`.
  Pass the returned byte slices directly to CreateVertexShader/CreatePixelShader.
  A machine consuming this bundle needs no FXC, Windows SDK or HLSL compilation.

## Verify / build

Run from the repository root. Verification is portable:

```text
cargo run --manifest-path crates/shader-pack/Cargo.toml -- verify --bundle shaders/post/reference-sm5
cargo test --manifest-path crates/shader-pack/Cargo.toml
```

Offline regeneration on a Windows *development* machine, with a Microsoft Windows
SDK installed and Cargo dependencies cached. Output must be a **new directory**
under an existing parent. This writes nothing to the game or an installed bundle:

```powershell
$fxc = "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe"
cargo run --offline --manifest-path crates/shader-pack/Cargo.toml -- build --fxc "$fxc" --shaders shaders/post --out reference-sm5-new
cargo run --offline --manifest-path crates/shader-pack/Cargo.toml -- verify --bundle reference-sm5-new
```

Both programs use `/Ges /WX /O3` and compile before a new output directory is
claimed; previously published outputs are never replaced. Publication writes the
manifest last. A disk error during publication can leave an incomplete **new**
directory, which fails verification. Only developer-selected trusted source trees
and SDK executables are supported. The Windows test discovers the newest installed
x64 SDK FXC, or accepts an explicit absolute path in `GGE_FXC`. It compiles the
real sources twice, compares manifests and shipped-vs-fresh SDK disassembly, exercises FXC
failure after the VS step, and checks that existing output stays untouched.

Manifest schema 2 identifies both fixed ordered files, entries, targets, byte sizes
and SHA-256 digests. It binds the actual formats, resource slots, pipeline requirements,
provenance and revision to a known synthetic effect. Neither reference fixture has effect
dependencies, user-adjustable parameters or quality presets; these lists are explicitly empty.
The shipped ABI and DXBC did not change. Schema 1 belongs to the old tool/bundle pair;
the new verifier rejects it with the version number and never retries a weaker parser.
External bundles and presets cannot invent formats, slots, parameters or code.
The loader caps manifest/shader sizes and validates the bounded
DXBC chunk layout and embedded SM5 stage, not all shader instructions or arbitrary
bytecode. A modified manifest and matching blobs can still be substituted:
this is an **integrity** check, not publisher authentication. Presets must not
supply HLSL, the compiler path or this directory. Signed release packaging and driver
acceptance/pixel validation are separate gates.

Bundle provenance: original MIT HLSL in this repository; Microsoft Windows SDK
10.0.26100.0 x64 FXC (file version 10.0.26100.7705). No ENB or game assets.
Compiler version changes may change the bytecode; rebuild both outputs together.
GPU/frametime/VRAM before or after: *not measured*. GPU timestamp/disjoint samples
from the P01.1/P01.3 harness are needed; instruction counts are not timings.
