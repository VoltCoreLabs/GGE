# G01 explicit owned conservative contrast-adaptive sharpen (provisional)

A separate optional known **display-linear Rec709** local luma detail
operator after tone mapping, before any display transfer/HUD. The caller
attests the exact actual current owner source and stage; format alone is
not color-space/producer authority. No game stage, external CAS copy or
equivalence, detail synthesis, temporal history, motion, AA, tone mapping,
exposure, gamma/transfer or preset/UI fields. Existing G01, grade and HUD
programs/ABI are unchanged; output remains explicitly display-linear.

Explicit finite threshold [1/256,.5] relative Rec709 luminance and strength
[0,.5]. Raw sign/magnitude before arithmetic prevents DAZ from authorizing
negative tiny controls. Positive subnormal strength becomes canonical
+0. OFF, effective zero, or a valid extent too small for a full 3×3
neighborhood returns the actual original with no optional native
shader, CB, allocation or dispatch.

## Bounded local luma detail
Only actual in-bounds interior 3×3 RGBA32F neighborhoods with finite
RGB and straight alpha [0,1] are used. Raw validity allows exact ±0
but rejects negative nonzero, NaN, Inf and out-of-range values. Border,
malformed center/neighbor, flat or low contrast data return exact raw
original. Per-pixel fallback during an active dispatch is not a
zero-dispatch or certified valid image claim.

- Calculate nine Rec709 lumas (unit-domain rounding protection). Require
  local max−min > threshold. Normalized Gaussian low-pass uses the
  separable 1 2 1 kernel on each axis (nine weights, sum 16).
- High-pass is center luma minus low-pass. Requested neutral RGB offset
  is strength × high-pass × clamp((contrast−threshold)/threshold,0,1).
  Constrain that offset to the intersection of three intervals:
  local luma extrema relative to the center, ±one eighth of local
  luma contrast, and actual RGB gamut headroom [−min(R,G,B),1−max(R,G,B)].
  The mathematical result cannot introduce a new local luma extremum
  or require individual RGB channel clipping. A binary hard step or
  isolated local extremum cannot overshoot. It is conservative local
  sharpening, not an aesthetic guarantee or recovery of missing detail.
- Apply the same nonzero normal offset to each RGB channel (chroma
  differences preserved in exact arithmetic), final saturation only protects
  rounding. Canonical SM5 tiny/zero offset returns the raw original; straight
  alpha is always carried raw. One output store per valid extent pixel;
  no sampler or off-image support.

The closed development bundle `gge.d3d11.sharpen-owned-lab.v1` contains one
SM5 8×8 program (t0 DisplayLinear, u0 SharpenedLinear; b0 32B FLOAT4
threshold/strength/reserved, UINT4 extent/reserved; no sampler). Exact
current `DisplayLinearRec709` F4 input and distinct current private F4
output, one mip/slice/sample, each active dimension 3–4096 and at most
262144 pixels. Actual native device/context, graph epoch/extent and
monotonic submission are checked through a private stamped CB. Malformed
direct control/extent can write nothing; native preadmission refuses before
work. No existing G01 profiling marker is assigned to this new operator.

Offline trusted development (real Windows SDK):
```powershell
cargo run --locked -p gge-shader-pack -- build-sharpen-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-sharpen-owned-lab --bundle <directory>
```
Fixed manifest/hash is byte identity, not publisher authentication.
Existing actual WARP graph test target reuses strict test-only SM5 compile,
named byte verification and native reflection, actual owned 5×3 midtone
positive/negative detail and positive contrast-cap charts, hard-step/
flat/low-contrast/malformed exact fallback and positive-conditioned gamut
limit, independent f64 interval intersection and all-pixel color/luma/alpha
checks, distinct native consumer CopyResource/Flush/health and state, raw
original/OFF/zero and current-control/domain refusal. Actual native CI
must run on Windows; not physical performance/FPS, GPU completion or game.
