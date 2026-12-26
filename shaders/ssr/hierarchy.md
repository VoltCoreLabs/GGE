# Checked discrete hierarchy-assisted SSR (owned lab)

This separate trace program reuses the first three levels (2×2, 4×4,
8×8 source footprints) of the checked current-frame metric depth hierarchy.
It does not replace the original SSR program, its offline bundle, its fixed
16/32/64 coarse samples, five refinement steps, projection, or hit/composite
semantics. The existing original cold resolve and composite are reused. The
hierarchical trace is **cold only**: a registered execution family containing
this trace cannot also register an SSR warm resolve sharing its history.

The trusted development owner supplies the same real, known forward D32
geometry/normal/material, unreflected HDR, and actual camera convention as the
original SSR. No scene/game discovery, external ranges, sky inference, or
retagging. The typed graph requires the current same D32 producer, exact
contiguous seed/reducer chain, distinct native resource loans, and private
paired upload via `prepare_ssr_hierarchy` (same actual context, epoch, graph
session, plan and submission). Ordinary depth-only prepare is refused for
this plan. Invalid native bindings before work permit the rightful same-stamp
retry; once admitted the one-use paired proof is consumed. The original
cold resolve's b0 and geometry are still the trusted owner convention.
Master OFF is the original source with no hierarchy upload/dispatch.

## Conservative skipped sample proof

The candidate group is 8, 4 or 2 **consecutive original coarse steps**,
never added/coarsened steps. Every candidate computes the exact original
precise `t = float(step) * stride`, ray point, projectPoint, precise
`uv * extent` and integer texel, and must project in bounds. All exact
integer texels must belong to the same actual current tile of that span.
The tile must contain a complete valid count equal to its true inbounds
footprint, including truncated odd-edge tiles. Seed rejects raw negative
nonzero, NaN, infinity and clear depth; invalid or incomplete range never
proves an omitted sample. The minimum sealed metric Z must be strictly
greater than the maximum of the candidates' positive ray Z plus
`max(.004m, .005 * maxRayZ)`. This deliberate broad margin guards binary32
rounding in the same precise metric reconstruction (near/far ratio ≥ 1/4096),
not approximate interpolation or an endpoint monotonicity assumption.
No sample on or behind its actual opaque depth qualifies.

On success the original crossing predicate would be false at each omitted
sample (every delta strictly negative). It only depends on the preceding
delta's sign, so retain that sign and exact last skipped t for the next
original step or refinement. Otherwise perform the original exact D32
load, miss/offscreen check, crossing and five refinements without changing
their order. No fabricated hit, occlusion or sky.

The added private F4 `ReflectionTraceCounts` is internal-only (no history,
external input/export or generic recipe use). Channels are logical omitted
original coarse D32 Load operations, actual executed hierarchy Load probes,
actual executed D32 ray Load operations (including initial/refinement/final,
excluding receiver setup), and zero. These count shader operations, **not**
physical memory transactions, GPU time, frame rate or speedup; projection,
hierarchy construction, probing and extra storage also have cost. Profiling
registration for this schedule refuses until full attribution is separately
qualified. Standalone owned WARP comparison is authored, not physical/game
or measured performance evidence.

Build/verify the exact separate one-program SM5 development ABI with
`build-ssr-hierarchy-owned-lab` / `verify-ssr-hierarchy-owned-lab` using the
explicit original `shaders/ssr` folder and SDK FXC offline. t0–t3 remain original
depth/normal/material/HDR, t4–t6 are the exact F4 2/4/8 levels, u0–u1 the old
fresh reflection/hit, u2 counts, b0 unchanged 48-byte field ordering. Use
in addition to the prior depth hierarchy and original SSR resolve/composite
bundles. Integrity and closed ABI metadata are not shader provenance or
publisher trust; no runtime shader compiler or game installation authority.
