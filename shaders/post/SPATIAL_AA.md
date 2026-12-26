# G01 explicit owned conservative spatial AA (provisional)

A separate optional **known display-linear Rec709** edge-smoothing operator
after tone mapping, before any display transfer/HUD. The caller must attest
the actual exact current owner source in this space; format alone is not
color-space/producer authority. No game stage, FXAA/MSAA/TAA equivalence,
all-edge quality, temporal history, motion vectors, jitter, sharpening,
tone mapping, exposure, transfer or preset/UI fields. The existing G01,
HUD and grade shader ABIs are unchanged. Output remains explicitly linear.

Explicit finite threshold in [1/256,.5] relative Rec709 luminance and
strength in [0,.5]. Raw sign/magnitude before arithmetic prevents DAZ
authorizing negative tiny controls. Positive subnormal strength becomes
canonical +0. OFF, zero, or a valid extent too small for a real 3×3
neighborhood returns the actual original with no optional native allocation,
shader, CB or dispatch.

## Intentionally conservative spatial operator
Only actual in-bounds interior 3×3 RGBA32F neighborhoods with finite RGB and
straight alpha [0,1] are considered. Raw validation accepts exact ±0
but rejects negative nonzero, NaN, Inf and out-of-range where applicable.
Border, invalid center/neighbor, flat or low contrast data return the raw
original pixel; this is a per-pixel fallback during an active dispatch,
not a valid-image certification or zero-dispatch promise.

- Compute all nine Rec709 lumas. Require local max−min > threshold.
  From the actual 3×3 Sobel luma orientation, require both nonzero gradient
  components and min(abs(gx),abs(gy))*4 ≥ max; straight axes are left alone.
- Real opposing axial sample differences E−W and S−N must each exceed/equal
  half threshold and agree in sign with their respective gradient; center
  luma must be inside the actual four axial luma range. This conservatively
  rejects unsupported corner-only evidence and isolated peaks.
- Average each opposite axial pair symmetrically. Combine the two pair
  averages by nonnegative normalized gradient magnitudes (cross-normal
  weighting). Blend with center by at most strength times
  2*min(abs(gx),abs(gy))/(abs(gx)+abs(gy)) and a contrast ramp
  clamp((range−threshold)/threshold,0,1).
  This is a bounded convex local RGB blend, not a reconstruction of actual
  subpixel coverage or a claim that every jagged edge is fixed.
- Preserve raw straight alpha and raw channels whose delta is zero or
  subnormal (canonical SM5 tiny contribution); a final saturation protects
  rounding of active normal deltas only. One full output store per valid
  extent pixel. No sampling outside the actual image.

The verified development bundle `gge.d3d11.spatial-aa-owned-lab.v1` contains
one SM5 8×8 program (t0 DisplayLinear, u0 SmoothedLinear, b0 32B FLOAT4
threshold/strength/reserved and UINT4 extent/reserved; no sampler). Exact
current `DisplayLinearRec709` F4 input and distinct current private F4
output, one mip/slice/sample, each dimension 3–4096 and at most 262144
active pixels. A private native stamped control buffer checks actual
device/context, graph epoch/extent and monotonic submission. Wrong direct
control wire/extent may write nothing, never a valid graph receipt;
native preadmission refuses before work. No existing G01 profiling
marker is assigned to this new operator.

Offline trusted development (real Windows SDK):
```powershell
cargo run --locked -p gge-shader-pack -- build-spatial-aa-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-spatial-aa-owned-lab --bundle <directory>
```
The fixed manifest/hash gives byte identity, not publisher authentication.
Existing actual WARP graph test target reuses strict test-only SM5 compile,
named byte verification and native reflection, actual owned diagonal and
moderate-contrast charts, straight/flat/low-contrast/isolated/malformed
nonedges, independent f64 matrix gradient/convex blend for all pixels, raw
alpha/inactive/borders, distinct native consumer CopyResource/Flush/health
and original/OFF/current controls. No actual native CI execution claim
before Windows, physical GPU/FPS, GPU completion or game claim.
