# Optional full-resolution G02 spatial denoise (owned developer lab)

The original three-program G02 bundle, gather footprint, previous AO history,
temporal rejection and ambient-only compositor remain the same. This is a
separate selectable **presentation-only** recipe after the actual current
cold/warm resolve; it is not the independent half-resolution reconstruction
or an assertion of a qualified game depth/normal/lighting stage.

`gge.d3d11.ao-spatial-owned-lab.v1` contains one original SM5 compute entry,
`CSAoSpatial`, 8×8 groups. Build an explicit new developer output with
`gge-shader-pack build-ao-spatial-owned-lab --fxc <absolute SDK fxc.exe>
--shaders shaders/ao --out <new>`, then
`verify-ao-spatial-owned-lab --bundle <directory>`. The original common AO
include is unchanged. No constant buffer, sampler, previous-image read or new
stored preset controls.

- t0 actual current resolved AO, t1 actual metric position from that resolve's
  own gather, t2 its exact same current world-normal source, all F4 and the
  same bounded extent and the existing qualified fixed world/view axes. No
  inferred normals or rotated/missing camera convention. u0 distinct private spatial AO factor. The native graph
  qualifies the exact writers, ordered roles, extent, device/backing and
  current frame. The output must feed exactly one actual closed ambient
  composite; it cannot be exported or used as previous/next history.
- Symmetric 3×3 [1,2,1] × [1,2,1] kernel, center weight 4. Only actual valid
  supported neighbors within the image count. Compact continuous weights use
  axial difference below max(0.025m,min(0.1m,2% center metric Z)), Euclidean
  distance below 0.5m, both normal-plane distances below 0.025m and normal
  cosine above 0.95. All weights reach zero at their cutoff. Renormalize actual
  accepted weights, blend 50% toward that mean, and constrain to the admitted
  center/neighborhood visibility range. No extrapolation across sky, unknown
  geometry or unrelated depth/normal discontinuities.
- Exact neutral or zero-support center unchanged, no darkening a neutral
  receiver from neighbor values. Invalid geometry/factor gets the original
  neutral invalid marker [1,0,0,0]. Center support/valid/reserved bits stay
  exact on an admitted filtered sample. Full valid output coverage; native
  recipe rejects mismatched extent rather than presenting a partial write.
- Previously accepted unfiltered factor remains the **only** temporal history.
  Composition still subtracts only explicitly supplied owned ambient light
  and preserves original alpha/direct/emissive channels. Omit the filter
  independently, or master OFF returns exact original with no optional pass.
  Existing G02 marker schedule explicitly refuses a graph with the new filter
  rather than calling a partial measurement the full filtered effect.

The existing mandatory native graph test extends its actual cold/warm geometry,
metric gather and temporal oracle to the new path, using exact verified DXBC
and native reflection, independent f64 per-pixel bilateral reference, genuine
non-neutral contact changes and sky/neutral/receiver/depth edge witnesses,
unchanged unfiltered history and raw alpha, wrong current source/orphan refusal,
and actual distinct consumer copy/device health outside the pass. A compact
positive-conditioned direct probe separately rejects valid differing normals,
metric-depth discontinuity, malformed raw neighbor reserved data,
and preserves neutral/invalid centers; these are not accepted graph frames. Bounded
work is not a GPU time or physical quality claim. Actual Windows native
execution and physical visual/timing or GTA V acceptance are separate gates.
