# Lit material / water-coverage fixture

`gge.d3d11.lit-water.v1` is an additional synthetic-scene pixel-shader pair.
Use the original, verified `surface_vs` from `gge.d3d11.surface-motion.v1`;
the new bundle supplies **only the two PS**. None of the previous programs or
manifests change. Both passes call the same normal/reprojection implementation.
The current camera, mesh inputs, generations, viewport and native depth are those
of the [surface fixture](surface-sm5.README.md).

| Slot | Format | Meaning |
| --- | --- | --- |
| RTV 0 | R32G32B32A32_FLOAT | unchanged signed world normal and validity |
| RTV 1 | R32G32B32A32_FLOAT | unchanged previous-minus-current UV, validity and reason |
| RTV 2 | R32G32B32A32_FLOAT | scene-linear diffuse RGB, alpha 1 for written geometry; **no** sRGB curve, saturation or tonemap |
| RTV 3 | R32_UINT | 1 only for actual visible water geometry, 0 for other surfaces/background |
| DSV | D32_FLOAT | same conventional LESS, clear 1, writes enabled, no blending/MSAA |

Clear color/sky is a host decision, not a water sample. Clear the mask to zero.
Draw opaque geometry and an actual water mesh with their own constants and
shared depth state. Here water is an **opaque tagged lab material**, not a
refraction, reflection, absorption, wave, or transparency implementation.
Occluded water must not write through an opaque foreground; host QA checks
both visible and occluded patch positions without changing the camera.
Swap only the PS: no history or reset uses `PSLitNoHistory` with no t0;
valid prior generation uses `PSLitHistory` with the distinct previous depth t0,
as specified by surface-motion. Bind the same verified VS. No dummy history.

## Per-draw pixel b1: 48 bytes

| Byte offset | Float4 fields | Domain |
| --- | --- | --- |
| 0 | surface-to-light world XYZ; intensity W | finite unit vector (squared norm within 0.001 of 1), intensity ≥ 0 |
| 16 | scene-linear RGB albedo; water flag W | albedo in [0,1], flag exactly 0 or 1 |
| 32 | ambient RGB; reserved W | finite nonnegative ambient, reserved zero |

The directional/ambient scales are diffuse illumination (irradiance divided by
π); they are not absolute calibrated lux. `rgb = albedo * (ambient + intensity *
max(dot(unitSurfaceNormal, surfaceToLight), 0))`. The host must refuse invalid
constants or stale inputs before drawing. The PS discards fragments on invalid
normal/constants or nonfinite radiance rather than producing plausible HDR or
a false mask. An HDR field requires demonstrated readback **above 1**.
Example fixed numeric oracle: N=(0,1,0), albedo=(1/4,1/2,3/4), ambient=(1/8,1/4,1/2),
intensity=4. L=(0,1,0) gives (1.03125,2.125,3.375); L=(1,0,0) gives
(0.03125,0.125,0.375). The camera, normals, depth and material flag do not change.

Validated implementation requires actual lab mesh/occlusion plus isolated light
changes and floating-point readback. A shader package alone establishes no
game support, water effect, HDR display output, timing, or gain in FPS.
