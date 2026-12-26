# Checked shared depth visibility for joint diffuse G03/G04 (owned lab)

Separate original SM5 gather, preserving the existing joint diffuse gather,
temporal resolve, composite, direct/explicit-sky sources, bounded 4×2/8×2/8×4
kernel and independent strengths. No guessed game input, new lighting,
off-screen radiance, fallback sky, or new temporal history claim. This first
hierarchical companion is cold-only. Do not mix it with an old warm diffuse
resolve in the same execution family.

The native graph requires exactly the actual same current forward D32
geometry/normal/albedo producer as the gather, explicit separate direct and
known sky sources, exact current depth hierarchy seed/4/8 reducers of that
same source, preallocated distinct native views and matched private current
48-byte gather/seed projection controls. `prepare_diffuse_hierarchy` qualifies
the actual context, epoch, graph session, plan and current submission; only
paired preparation may publish the depth admission proof for this plan.
The existing cold resolve's b0/mask and actual geometry still require the
owner's same explicit source convention. Malformed controls, both lanes
effectively off, stale proof or wrong source refuse before optional work.
An admitted frame cannot resurrect the one-use proof. OFF returns the exact
original source with no hierarchy update or dispatch.

For each eligible old segment the new gather evaluates each **exact** old
interior point at 0.25/0.5/0.75, including precise original projectPoint and
integer texel. It checks the tile containing all three observed texels (not
an endpoint interpolation inference), largest 8/4/2 source footprint first.
Only a complete fully valid current tile whose minimum metric Z exceeds the
maximum of all three positive ray Z by `max(.004m, .005*maxRayZ)` proves
visibility. Full valid/footprint counts include true truncated odd edges.
The seed uses the same precise metric-Z arithmetic with bounded near/far
ratio ≥1/4096; conservative separation deliberately exceeds ordinary
binary32 rounding. The guard is stricter than the original thickness rule.

On this proof all three original samples had valid opaque D32 and necessarily
passed the old metric comparison. Omit just those three loads and return
the same old visible=true. Otherwise run the original ordered checks
unchanged (including real clear+D32 plus separately explicit sky authority,
invalid/offscreen rejection, actual depth and thickness). No inferred sky or
hit. Both lane RGB/support, blocked candidate count and original composite
alpha retain their exact semantics.

Internal-only F4 `DiffuseVisibilityCounts` channels: omitted original
visibility D32 Load operations (multiples of three), actual executed
hierarchy Load probes, actual executed D32 visibility Load operations
(excludes receiver/source setup), zero. These count logical shader operations,
NOT physical memory transactions, GPU time/FPS or proof of a speedup.
Hierarchy construction and exact projection/probe overhead also cost work.
Profiling this new schedule refuses until full attribution is separately
qualified; never assign partial counts/timing to one joint lane.

Build/verify the separate one-program SM5 developer bundle with
`build-diffuse-hierarchy-owned-lab` / `verify-diffuse-hierarchy-owned-lab`
using the explicit original `shaders/gi` source directory and SDK FXC offline.
t0–t4 remain depth/normal/direct/albedo/explicit sky; t5–t7 exact F4 2/4/8
levels, u0–u2 unchanged bounce/sky/diagnostic, u3 counts, b0 original exact
48-byte layout. Use alongside the existing depth and diffuse resolve/composite
bundles. Integrity and closed ABI metadata are not shader provenance or
publisher trust. No runtime compiler, new installation authority or actual
game/physical validation. Authored native WARP compares exact same-source
old/new all pixels, both independent lanes and explicit sky fallback; actual
Windows execution remains required.
