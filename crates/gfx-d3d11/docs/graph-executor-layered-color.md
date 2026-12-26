# Closed owned AO → joint diffuse → SSR radiance path

The original two-stage prerequisite still only qualifies an internal source.
The optional dependent reflection completion now produces an actual final
owned HDR texture, not gameplay effect admission. All stages reuse the
**existing** native shader bytecode/ABI with more restrictive graph recipes
and exact internal color roles.

1. `LayeredAmbientComposite` reads the exact current original scene-linear
   input, its separately authored diffuse ambient subset and the resolved
   AO from the exact current cold AO resolve/gather attached to a valid
   `SharedSurfaceGeometry` producer. It writes distinct F4
   `AmbientAdjustedLinear`. Only actual ambient is subtracted; direct/other
   lighting and original alpha retain the old shader's semantics.
2. `LayeredDiffuseComposite` reads precisely that current ambient-adjusted
   output and both exact newly resolved bounce/visible-sky lanes from the
   same cold joint diffuse resolve/gather. Their geometry pass and current
   D32/normal must be identical to AO's actual shared producer; diffuse
   albedo is that producer's exact separate MRT. It writes distinct F4
   `AoDiffuseLinear` with the old independent lane-add/clamp/alpha semantics.
   GI gather still reads only separately authorized original direct/explicit
   sky inputs; it never feeds back the adjusted or added color.

Both are single-mip, single-sample, equal nonzero RGBA32F extents, <=4096
each axis and <=262144 pixels; private internal retained/transient
scratch only. Neither typed intermediate can be imported, exported,
converted by a generic recipe, used as history, or silently supplied to an
old HDR consumer. Exactly one ambient/diffuse pair per participating plan;
the first family intentionally excludes mixed warm AO/GI resolves. The old
unlayered families and their original APIs/names are unchanged.

**Source authority:** the legitimate native owner must already know the
actual current original finite raw nonnegative RGB is <=64 (not the broader
old standalone AO allowance of 10000), straight alpha is valid, ambient
nonnegative and <= original (W=0), and actual direct/ambient/sky sources
are separate, with the new bounce/visible-sky additions not already in
the original. Never derive them from rendered RGB. This is the existing
trusted owned source/bytecode contract tightened for the layered pair;
native resource/shape/identity/lineage admission does not inspect arbitrary
GPU image content, and these roles do not certify every pixel's validity
or effect application. The same actual bounded-source contract must hold for
every active frame, not just during graph registration. Invalid individual
AO/layer inputs retain the original program's established fallback. Unknown source decomposition cannot be
admitted by this owner contract. No hot-path CPU readback or extra shader
compilation in the native graph.

The same current actual native shared chart fixture uses known authored
opaque direct+ambient and separate genuine sky aperture data, checks the
independent old AO/GI gather, cold resolves and ambient-only then additive
composition arithmetic including exact alpha and nonvacuous both-stage
contribution, alias/wrong-role/old-warm refusal, unchanged source/state and
true OFF. It exports only the exact original input; actual two intermediate
pixels are inspected privately. The new mixed profiling schedule refuses
rather than inventing individual/budget timing. No native run is claimed
merely from authoring a test. No new release ABI, runtime FXC, game authority,
physical GPU/FPS comparison. For this original-only pair, no final artifact
or composition export is claimed.

## Exact dependent reflection completion

- `LayeredReflectionTrace` uses the original SSR trace ABI, reading precisely
  the actual current `AoDiffuseLinear` output produced by the single approved
  layered AO→GI pair. Its D32, normal and explicitly authored reflection
  material must come from the same exact current `SharedSurfaceGeometry`
  producer as the two earlier lanes. It does not read the unadjusted original,
  an arbitrary imported HDR, or any previous reflection/composited scene.
- Existing `ReflectionResolve` is admitted on this trace only in its exact
  cold form, including explicit null previous-history SRV tail. The layered
  reflection family refuses any mixed warm SSR variant as well as mixed
  warm AO/GI. No intermediate color history is introduced.
- `LayeredReflectionComposite` uses the original SSR composite ABI. It
  reads the exact same current internal base and material as that actual
  trace and its actual cold resolved reflection. Only this real final shader
  write is an ordinary `SceneLinearRec709` result, to a distinct private
  scratch texture and the plan's sole declared export. No separately exported
  intermediate, generic conversion, identity relabel or arbitrary external
  output authority. Each participating plan registers exactly one complete
  layered pair and, if selected, exactly one complete reflection pair.
  Existing unlayered and original-only layered routes remain unchanged.

The optional dependent native fixture reuses the original-only fixture's
known authored chart, geometry, controls and full earlier AO/GI oracle. It
adds the actual three original SSR dispatches, verifies actual discrete hit
coordinates/metric depth and exact RGB from the *modified current* layered
texel (including nonvacuously modified hit sources), independently compares
every final reflection-composite pixel, and checks raw original alpha. It
requires the actual final export backing distinct from both source and
intermediate, a separate native consumer CopyResource→Flush→device-health
boundary and bit-exact consumer pixels. OFF still returns the exact original
without any optional dispatch and preserves old private/consumer data.
Native execution is authored, not claimed; no actual runtime IPC response,
game integration, applied effects, physical timing or FPS are asserted.
