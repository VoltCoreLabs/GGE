# Optional cold finite angular contact-light disk (owned developer lab)

The original directional G06 three-program bundle, 64B controls, temporal
receiver/blocker history and raw direct-only composite remain unchanged.
This separate **cold-only** local contact approximation models a small known
finite angular light source instead of one point direction. It is not a broad
world-space shadow map, an inferred sun or GTA lighting stage.

`gge.d3d11.contact-disk-owned-lab.v1` contains one original SM5 compute entry,
`CSContactDisk` (8×8 groups). Build an explicit new developer output with
`build-contact-disk-owned-lab --fxc <absolute SDK fxc.exe> --shaders
shaders/contact --out <new>`, then `verify-contact-disk-owned-lab --bundle
<directory>`. The original common include is unchanged. Current source
authority is the same qualified forward D32/normal/opaque caster and receiver
mask with fixed, known world/view axes, explicit base and the known direct
component of this light; no other light is attenuated.

- The new private submission-stamped 80B wire retains the old 64B projection,
  normalized toward-light, effective strength, bounded metric reach/thickness,
  extent and fixed Low quality (16 coarse / 4 refine). Adds an explicit
  normalized perpendicular unit tangent XYZ and tangent of angular radius W
  from the owner. Native live buffer is validated for exact device/context,
  epoch/extent and nonzero strictly ordered current upload/health before any
  graph work. No automatically inferred radius, orientation or preset knob.
- Four equally weighted symmetric samples at disk radius r/sqrt(2), along
  ±explicit tangent and ±its bitangent, use normalized toward-light vectors.
  Fixed deterministic quadrature matching the tangent-plane disk's second
  moment, not exact area-light integration. Up to 16 coarse metric probes
  and at most one four-bisection same-caster crossing per ray. Confirm only
  distinct actual opaque caster texels in the qualified metric thickness band
  and bounded local distance, with original radial attenuation. A missing,
  unknown, off-screen or non-facing ray is lit. Divide the total attenuation
  by **four regardless of accepted count**, never amplify surviving rays.
- t0–t4 actual current depth, normal, mask, known direct, original base.
  u0 private combined visibility/minimum effective confirmed blocker
  distance/valid/reserved. u1 actual coarse probe attempts/refinement
  attempts/effective accepted blocker rays/attempted facing rays, bounded
  64/16/4/4. These counts are not GPU duration. New visibility compatible with
  the existing raw direct-only composite is never old directional history,
  exported color or previous/next history. Exact current geometry writer and
  exactly one original/direct/mask-matching compositor; old directional
  trace/resolve cannot coexist in this cold disk plan.
- Pure `contact_disk::plan` returns *planned bytes*, not native evidence.
  Master OFF/effective zero strength -> exact original, no disk resources.
  Zero/precision-small angular radius -> exact old directional 64B plan
  (preserve its existing quality), no disk pass; active radius in
  [1/4096,0.125] requires explicit Low per-ray quality, never silently
  downgrading an existing Balanced/High request. Unknown inputs refuse.
  No old temporal image, no extra light/darkening of unrelated ambient or
  alpha. Existing G06 profiler schedule refuses this new disk recipe rather
  than claiming old directional marker coverage/duration.

The existing mandatory real G06 checked graph test extends its known native
floor/caster chart to the new program once, using strict actual compiled
DXBC/manifest/native reflection and independent f64 oriented rays/current
actual D32, exact probe counts, confirmed partial disk/freshly lit receivers,
direct-source/alpha preservation, distinct actual consumer copy, current
control/wrong original refusal and OFF. No new named test body. Actual
Windows execution and physical timing/quality/game acceptance remain separate.
