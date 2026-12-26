# Owned validated reflection and diffuse intent

`gge_test_harness::owned_effect_intent` is a reusable typed input preparation
seam for explicit standalone owners. It is not game integration or a native
submission receipt. The existing harness already depends on the validated
preset codec and shader pack on Windows x64; this small library uses those
same dependencies, with portable unit validation under `cfg(test)`. It avoids
adding presets to the low-level renderer or changing existing IPC capability
reports. No GTA camera/texture, physical adapter budget or global quality
policy is guessed.

V2 master and effect gates select original or existing typed shader controls.
Reflections Low/Medium/High select 16/32/64 coarse steps (5 refinements).
The owner supplies actual projection and reflection distance/thickness/gain.
Diffuse SSGI and skylight independently gate explicitly supplied bounce and
sky gains. Active bounce chooses the shared 4x2/8x2/8x4 SSGI kernel. Sky-only
uses a separately supplied owner kernel, since skylight has no quality field;
both terms share one native path and never imply two independently measured
intervals. Owner positive subnormal gain becomes effective zero before work;
negative nonzero/nonfinite/out-of-range gains refuse. No optional geometry
is needed when the effective result is original. Legacy schemas refuse.

The existing native SSR and joint-diffuse fixture setup is reused by one
additional native integration each. Their independent reference oracles are
parameterized by the exact coarse step or kernel counts; previous native
cases retain their original 32 and 8x2. The actual owner separately verifies
current device/context, epoch/submission and input texture/SRV backing and
shape, rejects missing/stale/foreign or invalid intent, then renders known
native D32/material/albedo/etc. before the existing checked passes. Each
accepted frame uses a cold history and a distinct actual F4 consumer via
`CopyResource`, `Flush` and device-health check, exact output bytes and
independent all-pixel f64 readback; only then requested local revision may
advance. OFF preserves the original and optional output with zero dispatches.
Unrelated global tier/disabled SSGI quality do not change the respective
explicit SSR or sky-only kernel/output. No game/effect capability/IPC ACK or
physical timing is inferred.

Portable: `cargo test --locked -p gge-test-harness --lib`.
Windows x64 SDK FXC: `cargo test --locked -p gge-test-harness --test ssr_checked_graph --test diffuse_checked_graph`.

The shared codec-level `gge_presets::owned_intent` also contains the already
qualified AO, owned Auto-exposure and fog requested gate rules. AO's positive
preset underflow is a refusal (distinct from these explicit owner gains).
The owned G01 runtime fixture consumes the exact Auto/original/refused route
and still chooses history and settles only on its native consumer. The fog
fixture consumes only the boolean permission to consider its independently
owned medium, and still validates that medium's actual raw density/steps and
native source. No harness dependency is introduced into gfx, and no existing
capability, runtime protocol, shader or owner observation changes.
