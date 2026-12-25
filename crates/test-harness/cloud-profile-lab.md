# Owned short cloud profile experiment (P07.1 / P06.1 precursor)

The existing P06.1 native temporal cloud fixture keeps its original
Windows SDK FXC / exact shader bundle verification, owned D3D11 test,
independent f64 integration/reprojection, raw query receipt, and the
separate explicit 1800-frame capture path. The short matched profile matrix
uses the same verified shader bytes and the same real owned WARP device
after the ordinary balanced fixture/query teardown. It does not alter or
run the 1800-frame export.

Run the existing native integration test on Windows x64:

```powershell
cargo test --locked -p gge-test-harness --test cloud_lab
```

The test builds and verifies the actual two FXC programs, executes the
normal low/balanced/high CLI fixture, and verifies the raw timing receipt
exactly as before. Only the ordinary explicitly WARP balanced (not export)
invocation additionally runs the short four-mode matrix:

| Owned fixture experiment | Quality | Explicit extinction scale |
|---|---|---:|
| Natural | Balanced, 32 steps | 0.625 |
| Performance | Low, 16 steps | 1.0 |
| Balanced | Balanced, 32 steps | 1.0 |
| Quality | High, 64 steps | 1.0 |

These are engineering experiment settings, not production preset defaults,
hardware budget claims or an invented actual game quality mode. Natural is
a softer appearance experiment, distinct from the three equal-density
sampling tiers. All four use the same fixed Overcast weather, world-space
seed, wind, box, lighting, camera, metric rays and opaque geometry. No
weather-profile or seed substitution is performed to obtain a difference.

Each mode gets a fresh private cloud lab and private query rings on that
same actual device: original OFF, two stationary active frames and one
translated active frame at 1/30 s. The actual original and ray D3D11 native
texture readbacks must match the admitted owner scene exactly and the same
source bytes must match across all four modes. Only the explicitly declared
extinction and sample-count constant fields may differ; all other march
bytes and the whole resolve constant wire must equal the corresponding
matched source frame. Actual dispatch count must be exactly two, previous
frame admission exact, alpha unchanged, and the existing all-pixel f64
reference evaluator must pass. Stationary replay must be stable; translated
history must have positive actual reused/shifted/changed/rejected/opaque/
revealed witnesses. Natural must produce a positive difference from the
matched Balanced native output.

After all four modes, native device health and the enclosing debug audit
(if explicitly enabled) pass, the CLI emits 12 pairs of bounded
`GGE_CLOUD_PROFILE` and `GGE_CLOUD_PROFILE_WIRE` rows. The independent
existing CLI integration test parses all rows: exact mode/frame, sample
count, extinction factor and raw current/prior geometry and seed/weather/
wind/extent fields, actual software adapter numeric identity and feature
level, native input/ray/output SHA256, exact verified FXC manifest hash,
full march and resolve wire bytes, and exact invariant-wire hash. Low/high
ordinary invocations must have no profile rows.

The short native experiment drains each original bounded timestamp ring to
verify the exact accepted frame inventory but deliberately does **not** use
or report those intervals as profile timing. Structural sample bounds and
actual dispatch counts are not GPU timing, measured FPS, hardware cost or
quality scores. No screenshots, videos, fake results, game input, physical
GPU or production capability is represented. The existing external
physical capture/visual/performance and GTA V Legacy acceptance gates
remain separate; this task authors the native test path, not proof it has
already executed successfully.
