# G01 explicit owned display-linear grading (provisional)

This additive first-party shader and native graph recipe grades a **known,
already tone-mapped display-linear Rec709** RGBA32F chart. This is a separate
engineering path, not the existing fused G01 neutral HDR-to-SDR/Auto preview:
that path still tone maps and encodes once and its HUD stays separate. Never
feed encoded sRGB, scene-linear HDR, UI, unknown or retagged game pixels here.
This stage does not do a transfer function, lighting adjustment, auto
exposure, tone mapping, LUT, sharpening or bloom. A later consumer wishing
to display its linear result must explicitly apply its single display transfer.
No inferred stage, actual game PreUI/HUD source, preset fields or product
control schema are added. No physical performance claim.

Explicit normalized white-balance gains `[0.5,2]` per RGB channel, saturation
`[0,2]` and contrast `[0.5,1.5]`; all finite. Negative subnormal controls are
invalid; positive subnormal saturation is canonical zero. Neutral all-five
controls equal 1 or OFF returns the actual original native texture without any
optional grade allocations, CB, shader or dispatch. On a qualified active source:

1. Multiply RGB by the explicit gains; divide all channels by
   `max(1,max(R,G,B))` to preserve ratios at gain overflow.
2. Compute Rec709 luminance `Y` of that balanced color and chroma
   `S*(RGB-Y)`. The monotone contrast curve
   `Y' = Y + 2*(C-1)*Y*(1-Y)*(2Y-1)` keeps black, midpoint and white fixed;
   the derivative is nonnegative over the declared contrast interval.
3. Starting at the neutral vector `(Y',Y',Y')`, use one largest chroma
   scale in `[0,1]` that keeps all three channels inside the unit cube.
   This avoids independent clipping and preserves chroma direction. Last
   float saturation protects rounding only. Straight alpha is copied raw.

The shader defensively copies invalid source pixels or neutral/malformed
controls without applying grading; a malformed source is not thereby proved
to be a valid display image. An extent mismatch writes nothing; the checked
native adapter must preadmit exact extent and current CB so a normal dispatch
is full-overwrite. Active graph inputs must be explicitly current
`DisplayLinearRec709`, single-sample finite-unit color contract, not generic
scene color or encoded SDR. One distinct private F4 output is allowed as
a linear result, never as the old encoded G01SceneDisplay role.

Closed developer bundle `gge.d3d11.color-grade-owned-lab.v1`: 8×8 SM5
compute, t0 DisplayLinear, u0 GradedLinear. b0 48B, FLOAT4 gains/saturation,
FLOAT4 contrast/reserved, UINT4 extent/reserved. At most 262144 pixels and
4096 per dimension. Private native stamped CB checks actual context/device,
epoch, extent and monotonic submission; no public CB view. No old G01
per-effect profiling marker is assigned to this new recipe.

Offline Windows developer build with real SDK compiler:
```powershell
cargo run --locked -p gge-shader-pack -- build-color-grade-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-color-grade-owned-lab --bundle <directory>
```
The fixed manifest gives exact byte identity, not publisher authenticity.
The existing WARP graph test target reuses actual native F4 source/consumer,
strict test-only SM5 compile, verified bytes and native reflection, checked
graph, distinct actual consumer copy and device-health check, and independent
f64 all-pixel color/gamut/alpha comparison. It is not game or
hardware/render-completion/FPS evidence.
