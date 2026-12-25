# Verify an existing owned matched visual pair

The read-only Windows x64 example checks the exact **internal consistency**
of a completed case from [visual-evidence.md](visual-evidence.md). It
supports the 23 currently authored case/quality combinations across nine
owned shader fixtures. It does not create, edit, repair or remove
captures, run a shader, generate a new image, authenticate a capture or
claim native execution, actual GTA V, physical GPU, FPS or visual quality.

Run with an explicit existing private case directory and the **exact
trusted development shader bundle** used by that case:

```powershell
cargo run --locked -p gge-shader-pack --example matched_visual_verify -- --case 'C:\private\visual-run\g11-weather-reference' --bundle 'C:\private\exact-weather-fxc-bundle'
```

Choose the actual case directory (its last component must equal the receipt
case name) and exact associated bundle for the chosen effect. The bundle
must contain its manifest and all original DXBC program files. Capture
directories retain the manifest, not the compiled programs. If the
temporary fixture bundle no longer exists, supply an independently built
exact matching development bundle; different bytes are refused, never
reconstructed or accepted using declared hashes alone.

Both roots must be explicit, existing, trusted private local exact
normalized long-name/case paths. No network, namespace, reparse, hardlink,
ADS or case/path aliases; no unexpected inventory entries. The reader
uses the shared exact native read-only evidence IO also used for the cloud
capture verifier. All six expected case files and the original bundle
programs/manifest are opened with bounded actual native reads and
write/delete sharing denied, exact normalized name and default stream
identity verified. Their handles are retained through verification and
inventory checked again. The input folder is assumed privately owned and
offline, not transactionally authenticated against a malicious same-user
process; imported receipts and SHA256 hashes are not a protected signing
authority.

## Exact checks

- Strict original completion object, no duplicate JSON object keys at any
  level, unsupported schema, unknown/missing fields, altered claims or
  contradictory values. Object key order alone is not data authority;
  preserve-order and non-preserve-order builds are both checked.
- The closed case/effect/quality combinations, exact selected fixture
  generation/frame/submission, current and prior owner time, extent,
  projection, camera/cut and cloud seed. For fields actually represented in
  a constant buffer, the actual recorded raw wire values must agree;
  true absent fields remain explicitly owner-attested. The current schema
  refers only to the existing selected native fixture cases, not arbitrary
  captured game frames.
- Exact independently checked development program bytecode and manifest
  with native pinned file-byte comparison, not just self-reported hashes.
  Bounded exact constant program IDs/slots/lengths/hex SHA256, current and
  temporal prior camera/projection/extent/flag and quality/seed.
- Exact raw original/on RGBA32F shape and binary32 bits (bounded finite
  values, alpha bit equality, at least one source RGB value positive and a
  positive numeric changed RGB witness), exact original and on BMP V4
  re-encoding from the actual provided raw values using the original
  diagnostic Reinhard → IEC sRGB once, top-down straight-alpha conversion.
  Compare bytes, counts, max/mean linear differences, all five expected
  payload file lengths/SHA256 and the entire recomputed original receipt
  schema. No missing pixels or images are synthesized as evidence; the
  in-memory re-encoding is only an integrity/consistency check of what is
  already present.
- The declared WARP/software metadata, actual-receipt executable hash
  syntax and acceptance flags. The executable itself is not provided to
  this verifier; its captured hash and adapter provenance are explicitly
  declarations, not independently authenticated execution. Passing is a
  consistent imported receipt, not a proof of device/driver identity,
  visual quality, actual game acceptance or a measured performance result.

The default existing G11 native weather-light test already emits an actual
qualified pair within its temporary self-test directory, and now runs this
read-only verifier on those very same files and exact FXC bundle before
the temp fixture is removed. No additional pictures are produced and
persistent output stays opt-in. The native run authored here must still
execute on Windows in CI; portable format-only tests use clearly synthetic
in-memory records to cover every closed case and adversarial shape/stamp/
hash/wire/preview mismatch. No successful actual native run is claimed
merely from these tests or from Windows-target compilation.
