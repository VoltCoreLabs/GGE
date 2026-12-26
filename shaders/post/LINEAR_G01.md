# Explicit split owned G01 (development)

The existing fused exposure/preview/HUD bundle and original graph markers
remain unchanged. This additive route is for an explicitly qualified **owned
scene-linear Rec709 HDR** external current owner input (`Storage::Input`),
not an assertion of a discovered GTA V PreUI stage. Internal HDR producers
(Bloom, reduced AO, hierarchy SSR/GI, layered compositions or generic copies)
do not become an implicit split route. It admits the exact current tone
producer, optionally that
producer's actual current color-grade writer, and one final display transfer.

`gge.d3d11.linear-g01-owned-lab.v1` is a separate four-program SM5 pixel
bundle, with the original copy-v1 fullscreen VS dependency. Build in an
explicit fresh developer output directory using the existing offline
`build-linear-g01-owned-lab --fxc ... --shaders <shaders/post> --out <new>`
command, and `verify-linear-g01-owned-lab --bundle <directory>`. The verifier
checks the closed contract and exact bytes; it does not authenticate a publisher
or certify opaque GPU shader behavior. No compiler is introduced into runtime.

| Entry | Inputs | Outputs |
|---|---|---|
| PSToneLinearNeutral | t0 owned SceneLinear HDR | Target0 F4 DisplayLinearRec709 |
| PSToneLinearAuto | t0 same owned HDR, t1 actual current 1×1 meter of that exact graph HDR | Target0 same linear F4 |
| PSLinearEncode | t0 current qualified linear writer | Target0 RGBA8 UNORM encoded, Target1 R32_UINT marker |
| PSLinearHudEncode | t0 same qualified linear writer, t1 separately owned current RGBA8 display HUD | same required MRT pair |

Neutral and Auto retain the original bounded neutral peak shoulder, no changed
exposure adaptation, but do **not** encode/quantize in the intermediate. Valid
straight alpha remains raw F4 metadata. Grade's planned 48-byte controls are
not producer evidence: only the closed native same-plan writer and the current
private CB upload authorize its actual pass. Neutral/no-grade route omits it.
The scene receives its single IEC sRGB transfer at the final encode; only the
already encoded HUD RGB is decoded for partial coverage. HUD alpha zero keeps
hidden scene RGB; opaque HUD or transparent scene copies exact HUD codes.
Partial source-over uses the unquantized linear straight scene alpha and one
final nearest-even alpha conversion, deliberately avoiding the old fused
intermediate quantization. No second tone map, exposure, or scene decode.

Every admitted split route uses the bounded same extent and exactly the
current encoded + integer validity pair as ordered exports. The paired validity
is mandatory, not an optional diagnostic. Tone invalid source or invalid Auto
meter fully writes F4 [0,0,0,-1]; grade preserves that invalid sentinel. Final
invalid pixels fully write transparent zero with validity 0, even with opaque
HUD. They are **not valid display pixels**; a consumer must inspect both
actual outputs before claiming a valid frame. Marker 1 qualifies the admitted
pixel, not proof of GPU completion or an owner acknowledgement. No stale output,
generic producer retag, previous color image, unrelated meter, or encoded-only
export qualifies. Bypass returns exact original HDR, not a purported encoded
SDR result. The old profiling schedule explicitly refuses the new recipe
instead of reporting a partial G01 marker set.

The existing mandatory native graph test target includes a compact companion
with actual strict SM5 compile, exact verified bytes/native reflection, real
WARP F4 tone and current grade, independent f64 per-pixel reference, real
histogram and cold/warm adaptation, source/HUD pairing and alpha endpoints,
malformed source/meter marker checks, refusal before work, and distinct actual
consumer copies of both MRT outputs. This is owned-lab evidence only after
actual Windows execution, not hardware/game/FPS or physical visual acceptance.
