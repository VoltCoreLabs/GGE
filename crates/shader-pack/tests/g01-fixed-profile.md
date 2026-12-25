# G01 owned fixed-path profile parity (P07.1 precursor)

G01 currently has one qualified owned-fixture AutoExposure → neutral
display-referred SDR → separately authored display HUD path. It does not
have sampling-quality variants or profile-specific controls exposed by
this fixture. Natural, Performance, Balanced and Quality are comparison
labels only here; the test does **not** create product presets, modify
default exposure, invent quality modes, assign runtime capabilities or
claim measured performance.

The existing Windows x64 `d3d11_g01_hud` native test verifies actual SDK
FXC scene and HUD programs, their deterministic bytes/reflection, and the
exact existing checked copy/exposure shader bundles. It retains all previous
positive/negative stage, stale/retimed/foreign source, malformed GPU
input, alpha and OFF witnesses. In addition it exercises four independent
fresh G01 Lab histories on the same actual software WARP device and exact
programs:

1. OFF returns the exact native upstream linear HDR texture; no optional
   exposure or HUD work allocated/submitted.
2. A dark scene starts actual AutoExposure reset.
3. The same producer camera/time/HDR with changed independently encoded
   HUD must leave HDR, histogram, exposure state and SDR **bit-identical**
   and change the final native display bytes.
4. A bright moved scene advances the actual 0.25 s adaptation path.
5. The next cut resets exposure from the actual current qualified scene.

Each active frame reads actual native HDR and HUD inputs, then checks the
current private source/stage and immutable HUD loan, distinct native
output texture, exact actual exposure/HUD submission counters, and all
pixels against the existing independent f64 meter/exposure/SDR and
display-linear straight-alpha composition references. Actual HDR, HUD,
histogram, EV state, SDR and final RGBA8 output bytes must match exactly
across all four comparison labels. Every frame has positive opaque,
transparent, partial and HUD-on-empty-source witnesses. This is a fixed
path invariance test, not a demonstration of four distinct effects or
product quality tiers.

Only once all four independent runs finish does the test emit 16
`GGE_OWNED_G01_FIXED_PROFILE` JSON receipts directly to actual test
stdout, with software adapter identity and feature level, exact checked
shader manifest/program hashes, frame/submission/clock/cut and explicit
scene metadata, fixed default exposure settings and actual reset/adapt
mode, actual native source/result and meter hashes and counters.
`profile_specific_controls_available` is false and timing/FPS fields
remain null. No visual artifact is generated or real game input accessed.

Run with the same required Windows SDK and existing native test command:

```powershell
cargo test --locked -p gge-shader-pack --test d3d11_g01_hud
```

Actual native execution, physical-adapter and GTA V Legacy quality,
performance and real pre-UI/HUD admission remain separate acceptance
gates. The portable policy test and Windows cross-compilation alone are
not proof that this native receipt has already been produced.
