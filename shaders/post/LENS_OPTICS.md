# G01 explicit owned optical lens finish (provisional)

A distinct optional `gge.d3d11.lens-optics-owned-lab.v1` compute route uses
only an explicitly known, already tone-mapped **display-linear Rec709** F4
source, before the one display transfer and at the owner's declared pre-HUD
boundary. This is not a claim that the actual game supplies that stage. Never
infer stage from format or RGB, or apply to unknown HDR, encoded SDR, menus or
HUD text. No effect is enabled by default, no preset, UI or schema changes.
Global OFF or both signed-zero coefficients choose the literal actual original
before optional shader/CB allocation or evidence.

Private current 32B b0: FLOAT4 vignette strength [0,.4], lateral dispersion
pixels [0,2] at the sensor diagonal, reserved zero words; UINT4 exact extent
and reserved zero. Nonzero subnormal controls, negatives, NaN and infinity
are refused. Actual canonical native current source texture/SRV and device,
context, epoch and submission are pinned by the closed route; source and
output are distinct single-sample F4, at most 262144 pixels and 4096 per side.

Use pixel centers relative to the actual sensor center, normalized by half
its pixel-space diagonal (not a stretched UV circle). Let this vector be q,
and r² its bounded squared length. The optional vignette has the mild
cos-fourth-shaped proxy gain
`1 - strength * (1 - 1/(1+r²)^2)`, bounded [0.7,1]. It is uniform per RGB
lane, centered and monotone, not calibrated mechanical lens shading.
Lateral aberration samples red at p + dispersion × q × r² and blue at the
opposite offset, with green fixed. Both footprints require every actual
positive-weight current bilinear texel to be in-bounds, valid bounded color
and exactly the same raw alpha as the center. A missing, malformed or
incompatible positive tap rejects the entire aberration pair, never clamps
to a border or adds a one-sided fringe. The vignette remains independently
selectable. Weights are convex and channel output bounded by the actual
admitted tap extrema. The center, raw no-change lanes, valid tiny lanes whose
optical attenuation would be lost to FTZ and original alpha are preserved.
Malformed centers defensively copy raw rather than claiming a valid color.

One explicit current compute dispatch; no history, depth inference, HDR,
tone mapping, transfer, sharpening, exposure or synthetic detail. Separate
native graph marker refuses the old G01 profiler marker; no physical GPU/FPS
or GTA Legacy effect claim. Trusted offline build/verify:
`build-lens-optics-owned-lab` / `verify-lens-optics-owned-lab` with the usual
Windows SDK fxc arguments. The existing named native G01 grade fixture adds
one sequential verified program and actual F4 chart for vignette-only,
aberration-only, combined, cold zero/OFF, radial center, border, malformed
footprint, alpha discontinuity, raw tiny/alpha and independent f64 oracle,
current native foreign/stale/replayed binding refusal. No additional named
test or claimed timing.
