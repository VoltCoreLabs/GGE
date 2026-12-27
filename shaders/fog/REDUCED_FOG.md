# Conservative reduced-resolution owned fog (G07)

This remains an explicit, independently selected owned D3D11 lab path. The
original full FogVolume shader/ABI and full-path marker retain their meaning.
No game adapter, history, interpolation across unknown sources, frame timing
or physical performance claim is provided.

The seed uses the actual upper-left ray of each in-bounds ceil-half 2×2 tile.
A tile is usable only if every in-bounds pixel has the same exact raw forward
D32 key and known geometry/sky class, valid exact original→background
decomposition, and no front. The private pair stores scatter RGB + transmission
and two exact 16-bit numeric lanes for raw depth bits, class, and actual seed
intervals. Other tiles store an invalid zero pair. No scene radiance is reduced.

Resolve re-qualifies each actual original pixel, then checks the exact key of
every positive bilinear tap, including the pixel's own tile. Integer half-step
weights normalize to four; odd edges explicitly clamp to valid texels. Where
admitted, the reconstructed optical field is applied to the current pixel's
own radiance, not borrowed source color. RGB identity and raw original alpha
are preserved. This spatial result is intentionally approximate; transmission
comes from representative rays, not a full integral along the current ray.

A mixed key, unknown classification, real front layer, invalid pixel, or
missing matching tap invokes the exact original per-pixel full integration
and malformed/neutral fallback. A fixed source pass never labels estimated
transmission as an original full integral: the final private diagnostics
explicitly distinguish reduced reuse from actually executed full intervals.
Seed counts are separate. OFF uses the original bypass, and no optional work
or memory is required for an OFF-only setup.

The closed two-pass native graph allows only the same six actual current
sources and same private stamped 128-byte controls in both stages. The half
pair and diagnostics are private ordinary resources, never imported, history,
or exported. Only the original-HDR-domain final color is exportable; the old
single-stage marker refuses the new route before any query. Fallback, reduction
nonvacuity, alpha, actual consumer, and bound state are covered in the existing
named Windows WARP fog graph fixture.

Developer pack: `gge-shader-pack build-fog-reduced-owned-lab` with trusted SDK
FXC, the `shaders/fog` source directory and a fresh output directory. Both
strict SM5 entries share the unchanged full source include. Verification
reports byte/layout integrity, not permission to acquire a game frame.
