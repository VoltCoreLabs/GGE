# Legacy D3D11 synthetic scene: color and depth

The fixed bundle `gge.d3d11.scene-depth.v1` is separate from the fullscreen copy
fixture. The vertex shader transforms world geometry. The pixel shader writes
unlit vertex RGBA to target 0. Depth comes from the rasterizer/depth-stencil
unit, **not** from a color value or a shader-generated fake depth buffer.

| Input | IA format | Byte offset |
| --- | --- | --- |
| POSITION0 (world position) | R32G32B32_FLOAT | 0 |
| NORMAL0 (world-space normal) | R32G32B32_FLOAT | 12 |
| COLOR0 (straight RGBA) | R32G32B32A32_FLOAT | 24 |

Triangle list, slot 0, stride 40, per-vertex data, no culling. Row-vector, left-handed
world (+Z forward). The CPU supplies row-major view × projection; the VS computes
`mul(float4(position, 1), CurrentVP)`. NDC z is 0..1. Use D32_FLOAT, clear to
1, LESS + depth writes on, color RTV RGBA8_UNORM, no MSAA/blend/stencil.
For a deterministic unlit oracle use a constant color per triangle, no texture or sampler.

VS b0 layout is 144 bytes: row-major CurrentVP at 0, PreviousVP at 64 and
float4 controls at 128. Only CurrentVP affects this tier. Normal is carried in the
vertex interface; there is **no** normal RT, velocity RT or previous-frame effect.
Future motion, if implemented separately, is previousUV minus currentUV, y down,
with explicit history validity. Color+depth alone does not establish those inputs.

From repo root, verify without a compiler with `cargo run -p gge-shader-pack --
verify-scene-depth --bundle shaders/scene/depth-sm5`. Developers regenerate into
a *new* directory with `build-scene-depth --fxc <absolute SDK fxc.exe> --shaders
shaders/scene --out <new-directory>` on Windows. The loader
`verify_scene_depth_bundle` returns the exact verified bytes for `scene_vs` and
`scene_color_ps`; the copy-only loader rejects this manifest and vice versa.

Manifest schema 2 describes the reserved (inactive) previous matrix and controls,
the CPU-owned camera and geometry, and the fixed-function depth output. The schema
version is independent from the unchanged scene ABI. Use artifacts + parser from
one checkout; the pre-v2 manifest is intentionally not accepted by a v2 loader.

All scene HLSL is original, MIT. The checked-in bundle is from the x64 Microsoft
Windows SDK FXC 10.0.26100.0 (file 10.0.26100.7705), `/Ges /WX /O3` SM5/DXBC.
It is for GGE's own stand-alone device. No GTA graphics data, geometry or assets
are read. Runtime draw/depth acceptance is separate from shader compilation.
