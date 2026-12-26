# Optional current-frame SSR roughness spatial filter (owned developer lab)

The original three-program G05 bundle, trace, temporal confidence/rejection,
paired history and original HDR composite remain unchanged. This additive
presentation-only pass is optional after the actual current cold/warm resolve;
it is independent of Hi-Z traversal or any real-game stage qualification.

`gge.d3d11.ssr-spatial-owned-lab.v1` contains one original SM5 compute entry,
`CSSsrSpatial`, 8×8 groups. Use the existing offline
`build-ssr-spatial-owned-lab --fxc <absolute SDK fxc.exe> --shaders shaders/ssr
--out <new>` and `verify-ssr-spatial-owned-lab --bundle <directory>` commands.
The original common SSR include and original three ABI programs are unchanged.
No new constant buffer, sampler, previous-image read or stored preset knob.

- t0 actual current resolved RGB/confidence, t1 its exact current trace hit,
  t2–4 the same current native forward D32/R32_FLOAT SRV, normal and explicit
  material used by the same trace/resolve. u0 distinct private spatial signal.
  Native qualification checks current ordered roles, extent, actual backing
  and writer lineage; storage and typed graph require exactly one actual
  matching original/material composite. The spatial texture cannot be an
  exported color or previous/next history. No arbitrary source retag.
- Roughness <=0.125 preserves the actual qualified current signal exactly;
  roughness >=0.9/nonreflective material or current miss yields no reflection,
  as in the original trace/composite. Invalid center geometry, hit, material
  or signal never acquires neighbor radiance.
- Bounded symmetric 3×3 [1,2,1] × [1,2,1] spatial kernel. Current center has
  weight 4; neighbor weights include their existing confidence. Require
  exact equal **actual** D32 receiver texels and exact equal actual D32 hit
  texels, exact same current metric hit.z from the trace, both receiver and
  hit normals cosine >=0.98, both explicit material records exact, nonself
  valid hit and at most two physical pixels between actual hit coordinates.
  This is a conservative equal-depth surface subset, not a nonlinear-depth
  threshold pretending to be metric geometry, nor a physical rough cone.
  Slanted/unqualified surfaces, disocclusion and off-screen information
  remain unfiltered/missing rather than inventing a source. No claim every
  same-depth pair is proven to be one geometric object.
- Normalize accepted actual neighbor RGB. Roughness controls a bounded blend
  up to 0.5 of the weighted mean; constrain to current admitted RGB range.
  Unchanged raw channels and exact center confidence are preserved. No
  borrowing a neighbor confidence or resurrecting a miss. The existing
  composite alone applies material reflectivity/current confidence, keeps
  original straight alpha and exact miss; no extra lighting/exposure.
- The unfiltered resolved texture remains the only temporal predecessor.
  Independent optional filter selection does not change original SSR behavior;
  master OFF returns exact original with no optional work. Existing G05
  marker schedule refuses the new route rather than claiming a partial
  measurement of the filtered effect.

The existing mandatory native graph test extends its actual geometry, trace,
dual receiver/hit temporal oracle and known original composite to the filtered
path; independently checks the f64 spatial result, exact center confidence,
miss, actual visible-hit color change, distinct actual consumer copy and OFF,
wrong current hit producer/orphan/crossed original refusal. Compact positive
direct probes use actual native D32 from the retired graph and test-only
synthetic signals/masks to show mirror identity, stronger roughness smoothing,
same-depth different hit material/normal rejection, different actual D32 despite
matching claimed metric hit, raw reserved corruption, current miss and self-hit
rejection. Direct probes are diagnostics, not accepted graph frames. Actual
Windows execution and physical timing/quality/game acceptance remain separate.
