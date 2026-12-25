# Matched owned profile experiments (P07.1 precursor)

Test-only Windows x64 D3D11 **WARP** fixture profiles. These are engineering
experiments on the existing owned native shader labs, not the Manager's
bundled profile catalog (which remains conservative/off), real game presets,
runtime capability claims, or proof of budget performance. Natural is an
appearance choice, not a measured GPU tier. No production config schema,
store, game route or effect availability flag is changed.

The four closed fixture modes are:

| Mode | Bounded sampling | Requested controls |
|---|---|---|
| Natural | Balanced where applicable | Softer .625/.75 strengths below, known weather unchanged |
| Performance | Low (8 kernel taps / 16 ray steps) | Full strength, same input and lighting as other tiers |
| Balanced | Balanced (16 kernel taps / 32 ray steps) | Full strength |
| Quality | High (32 kernel taps / 64 ray steps) | Full strength |

The engineering fixture values are explicit and deliberately bounded; they
are not product defaults or a claim that one look is more realistic. The
three sampling tiers hold strength constant so cost/quality comparisons do
not silently change the intended effect. For Natural the AO, SSR, diffuse
bounce, contact shadow, fog density scale, material replacement and cloud
shadow strengths are .625; explicit sky contribution and water strength
are .75, wetness .625. Other modes use 1.0. G11 has no artificial quality or
strength knob: all four profiles preserve its same known owner weather
timeline, and must produce the exact same actual output. G10 has one fixed
arithmetic path with only explicit material strength; equal full-strength
modes must also produce exact equal output. G01 HDR/SDR/HUD and G08 cloud
volume are **unavailable in this particular paired profile matrix**; their
separate existing native harnesses are not represented as a profile pair.

## Actual owned matched paths

Ordinary Windows test runs exercise four independent real profile runs in
each of nine already-verified native fixture test binaries. G02 AO,
G05 SSR, G03/G04 diffuse/skylight, and G06 contact shadows verify the same
two stationary and one moving actual frame (including admitted predecessor
and existing full-pixel independent oracle). G07 fog, G09 water/wetness and
G11 weather verify the same three known owner-clock weather transition
frames; fog density and water/wetness effective words are checked against
the known transition and requested profile strengths. G10 materials and
G08 cloud shadows verify a matched known active receiver/light frame. No
manufactured GPU output, guessed gameplay inputs, or inferred off-screen
radiance is used.

Each row must match actual native original, D32, normal, motion and ambient
readbacks and all explicit additional actual effect input arrays (material,
light, masks, sky, background/front depth and color as appropriate) **byte
for byte** across profiles. Fixed frame/projection/origin/clock and all
nonprofile actual constant words must also match; only explicitly declared
strength/quality/effective-parameter fields may differ. The exact actual
work receipts, active dispatch count, positive contribution, raw original
alpha, temporal flags/represented geometry and per-pixel independent
oracle are checked before accepting each row. Same controls must produce
the same actual native output; distinct sample counts need not change
every pixel. The AO fixture also refuses deliberate altered copies of
actual source bytes, nonprofile wire words, duplicate profile, wrong
strength, camera wire and wrong actual dispatch count before admission.

## Receipt and limits

After a complete four-row matrix, each native fixture writes a bounded
`GGE_OWNED_PROFILE` JSON record per mode directly to ordinary test stdout.
It contains the actual software adapter description/identity+feature level,
exact checked FXC manifest SHA256, matching frame identity/clock/extent/
camera/projection, complete native input and output hashes and exact
constant wire hex/SHA256, changed RGB count, actual fixture dispatches, and
the explicit parameters. Positive native source/output hashes describe only
this sampled fixture. The opt-in visual pair collection is a separate
path documented in [visual-evidence.md](visual-evidence.md).

The recorded structural bounds are named algorithmic loop maxima, **not
measured GPU work equivalents**: AO/diffuse kernel taps, up to three
diffuse visibility probes per tap; SSR one ray + up to five refinements,
contact one ray + up to four; water at most two rays with up to five
refinements each; fog at most two medium intervals; cloud-shadow one ray.
Temporal effects use a nine-neighbor clamp at most. Fixed arithmetic and
memory costs are not quantified by these counts. There is no addition of
these heterogeneous work units into a fake time or budget. Actual GPU
timing/FPS fields remain null; profile matrix is WARP/software only, no
physical adapter, game, Vanilla or ENB performance claim.

The pure profile policy test and Windows cross-compilation do not execute
the actual fixture. Full native Windows SDK FXC / WARP execution, actual
matched physical-adapter and GTA V Legacy quality/performance comparisons,
production profile design/admission, and complete P07.1 acceptance remain
separate required gates.
