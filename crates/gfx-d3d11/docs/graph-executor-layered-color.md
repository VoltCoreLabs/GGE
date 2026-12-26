# Closed owned AO → joint diffuse internal radiance pair

This prerequisite is deliberately not a gameplay effect admission or final
composited scene. It reuses the **existing** native AO ambient-composite and
joint diffuse-composite shader bytecode/ABI, with two more restrictive graph
recipes and exact internal color roles.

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
or effect application. Invalid individual AO/layer inputs retain the original
program's established fallback. Unknown source decomposition cannot be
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
physical GPU/FPS comparison or final artifact/composition claim.

A future separately reviewed SSR stage can consume the *exact*
`AoDiffuseLinear` output only through a dedicated typed current reflection
trace and trace-matched final composition of that same source, material and
shared geometry. It cannot retag this intermediate as generic scene HDR,
feed back prior reflection, or claim combined radiance before actual consumer
admission. This candidate intentionally does not add that SSR path.
