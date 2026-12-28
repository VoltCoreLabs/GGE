# Owned shared-surface geometry pack

The offline one-program `gge.d3d11.shared-surface-owned-lab.v1` layout is
the existing stationary floor/wall/sky chart used by the shared-surface
checked graph. Its HLSL was moved byte-for-byte from that native fixture.
No shipped shader or old layout is replaced.

Build on Windows with the trusted x64 Windows SDK compiler:

```powershell
cargo run --locked -p gge-shader-pack -- build-shared-surface-owned-lab --fxc <absolute SDK fxc.exe> --shaders shaders/scene --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-shared-surface-owned-lab --bundle <directory>
```

The exact single pixel program is `shared_surface_geometry_ps.dxbc`,
`PSOwnedGeometry`, `ps_5_0`. Use the separately verified
`gge.d3d11.copy.v1:fullscreen_vs` for the fullscreen triangle. The reviewed
owner contract requires one sample, origin-zero 33 × 25 viewport, no
blending, depth LESS with writes enabled into current D32_FLOAT, and the
16-byte PS b0 UINT4 `ExtentVariant = [33, 25, variant, 0]` (variant 0 or 1).
No VS inputs beyond SV_VertexID, and no texture SRV, UAV, sampler or class
instance in the pixel program.

Outputs are four distinct ordered R32G32B32A32_FLOAT render targets:

0. explicit world normal xyz + validity;
1. previous-minus-current UV xy + validity + reason;
2. explicit reflection material;
3. explicit diffuse albedo.

SV_Depth is the current device depth (near .1 m, far 40 m, authored view
tangent .9/.7). On the authored sky aperture, all four MRTs are zero and
depth is 1; valid stationary motion is zero XY with validity 1/reason 4.
Variant 1 intentionally refuses part of the motion field. These values are
not inferred from arbitrary scene color, depth format or weather. The
shader does not validate all owner controls itself; correct fixed controls,
distinct exact same-owner current native resources, writer lineage and
retirement are the checked graph/owner's responsibility.

Pack verification checks a fixed manifest and captured bytecode/hash, not
publisher identity or arbitrary shader semantics. Only use reviewed SDK
output; there is no runtime compiler or externally supplied native
capability. Existing Windows FXC and native shared graph fixtures qualify
the exact bytecode and actual CB/signature, one real current geometry draw
and independent AO/SSR/diffuse readers. The old layered test uses the same
source literal. This is not a layered warm-history owner, game adapter,
GTA effect, performance measurement or quality setting.
