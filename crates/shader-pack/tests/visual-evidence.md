# Opt-in owned visual evidence (P07.1/P07.2 precursor)

This is **developer-fixture visual evidence**, not game integration or a
performance result. It reuses the actual verified effect input and output in
nine independent Windows x64 D3D11 **WARP** tests. The original is the same
current native upstream texture used by the active effect, not a second
whole-engine OFF workload. The fixture separately verifies exact OFF bypass;
the capture is not a Vanilla/ENB/GGE comparison. No capture is synthesized,
no desktop/game is recorded, and no physical-GPU or FPS claim is made.

## Run on Windows

Run the ordinary verified SDK FXC / WARP fixture tests. For persistent output,
set `GGE_VISUAL_CAPTURE_PARENT` to an **existing private local directory that
you explicitly own**. Use its exact normalized long-name/case drive-letter
path. Do not use shared, remote, redirected, junction, reparse, short-name,
SUBST or device-namespace paths. The collector does not create missing
parents, overwrite existing case directories or remove partial files.

Example (PowerShell; substitute your own existing private directory):

```powershell
$env:GGE_VISUAL_CAPTURE_PARENT = 'C:\GGE-private-visual-run'
cargo test --locked -p gge-shader-pack --test d3d11_ao_owned --test d3d11_ssr_owned --test d3d11_diffuse_owned --test d3d11_contact_owned --test d3d11_weather_light_owned --test d3d11_fog_owned --test d3d11_water_owned --test d3d11_material_owned --test d3d11_cloud_shadow_owned
Remove-Item Env:GGE_VISUAL_CAPTURE_PARENT
```

All nine existing test binaries still run their full actual native FXC,
reflection, all-pixel independent oracle and other defensive witnesses.
Persistent collection selects one previously verified positive frame for
each case. The four temporal tests select the moving frame with an admitted
prior; fog, water and weather use a known transition; material and cloud
shadow use a known active light/receiver. This produces up to 23 separate
case directories (three fixture qualities for seven effects, and one
reference quality each for weather and material). Choose a different
existing private parent for each subsequent run. Default tests do not write
persistent captures; the native weather fixture exercises the complete real
readback/file/receipt path in its private temporary directory and the native
cloud-shadow fixture tests the writer's no-clobber refusals.

Existing independent G01 HDR/SDR/HUD and P06.1 cloud temporal 1800-frame
capture are not altered or represented by this collector. This does not
replace the required actual game and physical-adapter visual suite.

## Each completed pair

- `original.rgba32f` and `effect-on.rgba32f`: **exact actual sampled native
  RGBA32F** bits as top-left tightly packed little-endian 16 bytes/pixel.
  Fresh native staging readbacks must exactly match the already verified
  current source/result, with distinct same-device ordinary textures and
  identical raw alpha. Reject nonfinite or unbounded values, unchanged
  pairs, descriptor/identity mismatches and stale readbacks.
- `original.bmp` and `effect-on.bmp`: deterministic top-down BGRA8 BMP V4
  previews from those linear RGB values using neutral Reinhard then IEC
  sRGB once, rounded UNORM8 straight alpha. This diagnostic view is **not**
  the G01 product tone mapper, a quality score, a retouched image, or
  evidence of established display/color calibration.
- `shader-manifest.json`: exact manifest bytes of the effect's checked FXC
  bundle used by the fixture; live readback and compiled program verification
  are separate from manifest metadata claims.
- `complete.json`: bounded per-pair schema, fixture and shader ABI, actual
  WARP software adapter descriptor, feature level, actual native test EXE
  SHA256, UTC time, current frame stamp/clock, extent, camera/projection
  values and exact bits, prior frame stamp/clock and camera/projection bits
  where used, cloud seed, quality, actual constant wire bytes and SHA256 for
  every used constant block, effect bytecode hashes and the exact five
  payload file lengths/SHA256. Where the effect CB represents projection,
  camera origin, prior origin or cloud time, the exact recorded metadata
  must match those actual binary32/uint wire words. Axes/stamps/cut and
  fields absent from shader buffers are explicitly marked owner-fixture
  attestation (G11 no geometry CB; water/material projection only).
  Changed RGB count and linear absolute
  differences describe only those same sampled native image values; no
  timing, quality score, frame rate or real game inference.

Before any output the pair is validated and encoded in memory. Extent is
limited to 4096 per side, 262144 pixels total, with bounded finite RGB
[0,64], alpha [0,1], bounded manifest/receipt (128 KiB each); maximum raw
pair 8 MiB and preview pair just over 2 MiB. All ancestors are pinned
against replacement, the fresh case directory is created once, and fixed
files are create-new, exclusive and readback-verified with live handles
retained through the last receipt. This is intentionally a trusted-private
owner-output contract, not transactional or tamper-authenticated storage
against a malicious concurrent same-user process. A failure may leave a
partial new case; there is no success receipt until the pair files are
complete. Conversely a pair receipt is **not a claim that the enclosing
fixture, complete CI, release, actual game or physical GPU passed**.

Windows CI/native execution, independently reviewed images and videos,
actual user profiles/weather, whole-scope raw GPU timing and physical/game
acceptance remain separate evidence gates. There are no captured visual
artifacts committed by this change.
