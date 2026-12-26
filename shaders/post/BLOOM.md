# G01 explicit owned natural HDR bloom (provisional)

A separate four-stage **owned scene-linear Rec709 HDR** operator before
tone mapping or any display transfer/HUD. The caller must attest the exact
current original known owned HDR and producer stage. This is not a GTA
stage, inferred game PreUI/HUD, an encoded sRGB or display-linear effect,
new preset fields, an exposure change, or a duplicate tone map. Existing
G01 programs, ABI and separate HUD semantics stay unchanged. A future
qualified tone-map consumer may use the explicitly composed HDR result.

Qualified F4 source RGB is finite nonnegative HDR [0,64], straight alpha
[0,1]. Classification checks raw sign/magnitude before arithmetic (±0
valid, negative nonzero including subnormals/NaN/Inf or out-of-range
invalid). A malformed source pixel contributes zero bright energy and is
copied unchanged at composition, not certified valid.

Explicit owner controls: threshold [.25,16] relative Rec709 luminance;
knee 0 or [1/256, threshold]; strength [0,.5] relative addition;
integer half-resolution kernel radius 1/2/3. Finite, raw-positive checks;
positive subnormal strength becomes canonical +0, no optional bloom.
OFF or zero strength exports the actual original without optional shader,
CB, arena, blur or draw/dispatch. No auto inferred threshold or hidden
preset/tier knob. The bounded additive result is not a calibrated optical
energy-redistribution model.

## Four bounded stages
1. At ceil(W/2)×ceil(H/2), extract hue-preserving bright RGB. Let
   luminance Y = .2126R + .7152G + .0722B. Hard excess is max(Y−threshold,0).
   With positive knee k, soft excess is
   clamp(Y−threshold+k,0,2k)²/(4k); use the greater of hard and soft excess
   and multiply original RGB by min(excess/Y,1), zero when no excess/Y.
   This smooth quadratic starts at threshold−k and joins the hard excess
   at threshold+k. Average over the actual in-bounds 2×2 source pixels
   (including invalid-as-zero); odd edges do not invent or duplicate pixels.
2. Horizontal and vertical half-resolution triangular blur with weight
   radius+1−|i|, normalized by (radius+1)², integer clamped edge coordinates.
   Fixed separable 3/5/7 taps, RGB only, reserved W +0. Invalid internal
   samples conservatively contribute zero; qualified lineage produces
   finite bounded layers.
3. Full-resolution center-aligned normalized mapping between the actual
   full and ceil-half grid (half coordinate
   (fullPixel+.5)*halfExtent/fullExtent−.5), explicit four-load bilinear
   interpolation and clamped edges. Add the owner's strength times the
   blurred RGB to the same actual original, cap only the active addition
   at RGB64; zero or positive subnormal extra leaves the raw original channel
   (signed zero/subnormals included, canonical SM5 FTZ contribution). Straight alpha is carried raw, never blurred.
   Malformed source or sampled layer returns the actual original pixel.

All four original SM5 8×8 entries share the exact 32B b0:
FLOAT4 threshold/knee/strength/reserved, UINT4 full extent/radius/reserved.
Extract/H/V t0/u0; compose t0 original, t1 vertical bright, u0 output.
No sampler. Source/full maximum 4096 per dimension and 262144 pixels.
Private typed half bright/horizontal/vertical roles are internal only,
not previous history, general inputs, generic shader roles or exports.
Checked native graph requires exactly one of each stage, same actual
private CB/current native device/context/epoch/submission, exact ceil-half
extent and writer/read chain, same logical/native original at extraction
and composition, distinct correctly qualified output. Malformed control
wire/extent may write nothing in direct shader invocation, never an
accepted result; native preadmission refuses before work. No existing G01
exposure/preview/HUD marker is assigned.

Offline trusted development (real Windows SDK):
```powershell
cargo run --locked -p gge-shader-pack -- build-bloom-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-bloom-owned-lab --bundle <directory>
```
The fixed manifest/hash gives byte identity, not publisher authentication.
Existing actual WARP graph test target reuses strict test-only SM5 compile,
named fixed bundle verification, exact reflection, actual odd 5×3 HDR
source→3×2 stages→distinct native output consumer CopyResource/Flush and
device health, all three actual half layers plus full color/alpha compared
to an independent f64 oracle. Soft/hard threshold, three radii, odd-edge
coverage, dark exact-original, true OFF/zero, malformed source, mixed
source/control lineage and stale/malformed control refusal are witnessed.
No native execution claim before Windows CI, physical/GTA/render completion,
GPU timing or FPS claim.
