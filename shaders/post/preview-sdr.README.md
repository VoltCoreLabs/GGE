# Owned scene-linear HDR → SDR preview

A fixture and verified shader, not a game hook, HDR10 output, automatic exposure,
or the complete G01 effect. Source primaries are linear Rec.709/sRGB, no gamut
conversion. A float texture alone does **not** prove a scene-linear or pre-HUD
source. Only the producer of this owned scene may supply matching frame,
generation, resource identity and stage. A game adapter is not provided.

**Input:** one non-MSAA R32G32B32A32_FLOAT SRV at t0. RGB finite nonnegative
scene-linear, alpha straight in [0,1]. **Output:** distinct equal-extent
R8G8B8A8_UNORM RTV containing sRGB *encoded values*. No sRGB view or hardware
encoding on either side. Use the existing verified fullscreen VS (vertex-ID
triangle, no sampler/blending, origin zero). Alpha never receives the transfer
or tone curve; the shader chooses the eight-bit code with float32 ×255 and nearest-even rounding, then writes that representable code. This makes alpha=0.5 consistently 128 across drivers.

**Preview-only fixed curve.** Let x=max(R,G,B). For x≤0.25 no compression. For
0.25<x<4 use f(x)=1−0.75((4−x)/3.75)^5, and f(x)=1 above scene white 4.
Rescale all channels by f(x)/x together (black stays black). This preserves RGB
ratios in linear light and neutral greys, has unit slope at the knee and zero
slope at white. This is an original neutral shoulder, not ACES, inverse tone
mapping or a claim of artistic/filmic parity. Convert each resulting channel
once by linear sRGB at and below 0.0031308 (multiply by 12.92), else
1.055·x^(1/2.4)−0.055. Fixed exposure 1; no adaptation or per-user controls.

| Scene-linear neutral | 0 | 0.001 | 0.0031308 | 0.018 | 0.18 | 0.25 | 0.5 | 1 | 2 | 4 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Expected RGB8 code | 0 | 3 | 10 | 36 | 118 | 137 | 182 | 225 | 251 | 255 |

Master off returns the original resource **without allocating/drawing a
replacement or claiming that an HDR original is an SDR display image**. Already
display-referred sRGB bytes with matching evidence are also returned untouched.
Missing/stale/foreign or post-UI HDR evidence, mismatched dimensions, same
source/target, multisampling or a second transfer function are refused. For
malformed samples presented during diagnostics the PS discards (it does not
invent credible color); this is not a GPU-wide validation scan. No statement
about HUD/stage in GTA is made. Readbacks are blocking laboratory tests, not
profiling or a production frame loop. No FPS/timing is inferred.

## Reproduce the stand-alone evidence

`cargo test --locked -p gge-shader-pack --test d3d11_preview_sdr -- --nocapture`
runs WARP. Qualify an actual hardware adapter separately with `-- --ignored
--nocapture`; software is not substituted. The compiled test executable can
run without Cargo or FXC: point `GGE_SDR_SHADERS` to an absolute, trusted copy of
the repository's `shaders` directory. Missing/wrong bundles cause an error.
To regenerate just this packet, use `build-preview-sdr --fxc <absolute SDK fxc.exe>
--shaders shaders/post --out <new-directory>`; offline verification uses
`verify-preview-sdr --bundle shaders/post/preview-sdr-sm5`.

The test first uses a 24-texel float chart including dark values, highlights,
varying alpha, and invalid samples; verifies all 256 exactly representable alpha
codes; and checks that bypass/refusal does not touch the output. It then renders
an original lit-water triangle into four real MRTs and samples its actual
RGBA32F radiance resource, not a reconstruction from CPU values. All 24 source
pixels must match [1.03125, 2.125, 3.375, 1] exactly; the independent double
precision oracle gives [150, 208, 255, 255] in SDR (RGB tolerance at most one
8-bit code; alpha exact). This validates color data, not a screen/display profile.
