# Optional owned current depth-aware defocus (G01 lab)

This is a distinct default-OFF developer-only optical approximation on an
explicitly owner-qualified `DisplayLinearRec709` source: post-tone-map,
before transfer and HUD by the owner's declared stage. It does not infer a
game render stage or certify actual HUD ordering. The original source is
returned directly on OFF or exact zero aperture-proxy scale, before optional
depth, constant-buffer or output work.

The actual current owner provides the calibrated conventional forward
perspective, true native `R32_TYPELESS` physical D32 depth with a matching
`R32_FLOAT` SRV, and independent display-linear RGBA32F. Both exact current
native texture/view identities are pinned together in the private 48-byte
controls holder and checked against the actual admitted graph bindings,
epoch, submission and extent. No stale loan, caller retag, alias, previous
frame, generic copy or old G01 marker can stand in for the actual pair.

The bounded signed inverse-metric-depth CoC proxy is
`scale_px_m * (1/z - 1/focus_m)`, clamped to the explicit radius of at
most six pixels. This is a manual aperture proxy, not a physical sensor or
HDR bokeh simulation. Sky, missing/invalid current depth, in-focus pixels
and zero-alpha valid source preserve exact original color. Invalid active
source writes finite diagnostic zero, which is not an accepted color claim.
Each unique in-range disk tap comes from at most two eight-direction rings,
with no clamped/duplicate-weight taps. Both current receiver and sample
CoC must cover the offset, with same defocus side, symmetric metric/CoC
continuity and exact alpha. Conservative actual sampled axial/diagonal
supercover checks also refuse intervening depth discontinuities; this is
not proof about unobserved between-pixel or hidden geometry. Positive
normalized convex current color retains raw alpha and unchanged channels;
no qualified neighbor preserves the exact original.

Offline separate developer bundle (no runtime compiler):
```powershell
cargo run --locked -p gge-shader-pack -- build-dof-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/post --out target/dof-owned-new
cargo run --locked -p gge-shader-pack -- verify-dof-owned-lab --bundle target/dof-owned-new
```

The existing native AO checked-graph fixture uses its live actual owned
D32 producer at the same submission, authors an explicit display-linear
color chart and exercises the distinct actual compiled/reflected route.
Independent f64 per-pixel checks cover genuine near/far defocus, focused
geometry, sky, sampled depth boundaries, malformed color, raw alpha and
exact OFF, and refusal of a different physical depth/replayed current
proof. A malformed-depth CPU-only diagnostic does not alter native depth.
These are authored checks, not a claim they passed, nor measured GPU/FPS,
physical optics, a game input, or gameplay visual acceptance.
