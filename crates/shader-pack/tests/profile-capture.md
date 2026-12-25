# Opt-in persistent matched owned profile snapshots

The existing [owned profile matrix](profile-lab.md) performs genuine
native Windows WARP four-label comparisons using the same actual current
source and independent per-pixel verification. This optional writer retains
one exact **common original** and the four final, already-current-verified
immutable native readback snapshots: Natural, Performance, Balanced,
Quality. It is not a new render, screen/game capture, generated image,
product preset, physical-GPU or measured FPS comparison.

Use a separate explicitly owned existing private local directory:

```powershell
$env:GGE_PROFILE_CAPTURE_PARENT = 'C:\private\gge-profile-run'
cargo test --locked -p gge-shader-pack --test d3d11_ao_owned --test d3d11_ssr_owned --test d3d11_diffuse_owned --test d3d11_contact_owned --test d3d11_fog_owned --test d3d11_water_owned --test d3d11_material_owned --test d3d11_weather_light_owned --test d3d11_cloud_shadow_owned
Remove-Item Env:GGE_PROFILE_CAPTURE_PARENT
```

By default there is no profile image encoding or persistent file output.
The original separate `GGE_VISUAL_CAPTURE_PARENT` 23-case visual pair
collector and its independent read-only verifier retain their exact prior
case names, filenames and receipt schema. This separate group path covers
the nine existing RGBA32F native profile matrices only. G01's separate
fixed HDR/SDR/HUD path and P06.1 cloud-volume profile experiment are not
represented by these groups.

Each complete effect matrix creates one fixed, **new**
`<effect>-profile-matrix` directory under the explicit parent. No parent
creation, overwrites, automatic deletion or reuse of existing case
directories. Use a new private parent for a new run. The same native
directory/file-handle constraints and no-clobber/readback logic as the
existing visual pair writer apply: exact normalized local paths, pinned
ordinary directories, exclusive create-new, exact fixed filename
inventory per kind and readback-verified live handles retained through the
completion receipt. This is a trusted private owner-output contract and
not a transactional/authenticated store against hostile same-user
concurrent edits.

## Each completed profile group

- `original.rgba32f`: exact actual common final-frame upstream image, one
  copy. `natural.rgba32f`, `performance.rgba32f`, `balanced.rgba32f` and
  `quality.rgba32f`: exact immutable already-validated current native
  final-frame readback bytes from the four independent matched runs. All
  original and result snapshots were acquired while their native frame
  receipt was current and compared by the existing independent GPU
  fixture oracle. The writer does **not** reread expired resources or
  invent any missing image. Raw is top-left RGBA32F little-endian exactly;
  alpha bits must equal original and each output has a positive RGB
  difference from original. Equal outputs for intentionally fixed modes
  remain equal, not artificially altered.
- Five corresponding same-named `.bmp` files: original codec top-down
  BGRA8 BMP V4 diagnostic preview, neutral Reinhard then IEC sRGB once,
  rounded straight alpha. Not product tone mapping, invented imagery,
  comparison score or monitor calibration.
- `source-inputs.bin`: exact final shared native input snapshot from the
  existing matched matrix reporter, including frame stamps/clock/extent/
  camera/projection and role-labelled raw source depth, normal, motion,
  original, ambient, and additional explicitly owned effect inputs.
  This packet's SHA256 must be the same across all four modes. This is
  synthetic owned fixture authority, not inferred game data.
- `shader-manifest.json`: exact checked FXC bundle manifest, with actual
  in-memory loaded program byte lengths/hashes checked against the
  original closed verification contract.
- `complete-profile.json`: emitted last only after all twelve fixed
  payload files are written and exact readback-verified and actual native
  device health checked. Includes exact final common-frame and source
  hashes/metadata, all four existing per-frame profile receipts and
  constant wires, actual claimed software adapter descriptor, actual
  test-EXE and exact FXC manifest/program hashes, frame counts, quality
  controls and structural (not timing) loop bounds, and exact file
  lengths/SHA256. Earlier frames are only hashes/metadata, not omitted
  pixels reconstructed afterwards. Each mode's actual current final raw
  output hash must correspond to the same validated profile receipt.
  Timing/FPS fields remain null; production, physical, game and entire
  test/release acceptance false.

Maximum 262144 pixels and finite bounded RGB/alpha as in the visual codec;
five raw and five preview images, at most 4 MiB source input packet, 128 KiB
manifest and 128 KiB receipt. All bytes are validated/encoded in bounded
memory before the output folder is touched. If an output fails, a partial
new group may remain without completion; no fake completion is emitted.
A successful group is not an assertion that the enclosing test, CI,
physical quality or GTA acceptance passed.

Portable format-only in-memory tests check the original+four raw/BMP
roundtrip, exact closed filenames, alpha including signed zero, finite
values, nonzero source and positive difference, and refusal of malformed
extents. Authored Windows native writer tests check the separate group
inventory and no-overwrite semantics in a private temp fixture. The native
export path requires executing the genuine Windows WARP fixture with
explicit owner output. No actual profile group is committed or claimed
produced by these source changes.
