# Explicit standalone G11 owned weather-light owner (P04.3)

The existing one-program trusted development bundle is built offline with the
actual Windows SDK FXC (build-weather-light-lab / verify-weather-light-lab,
source shaders/weather). This example reflects the selected DXBC's exact
SM5 program, slots, 8×8 groups, 64-byte control layout and float/uint words
before creating its compute shader; no HLSL compilation is done by the owner.

    cargo run --locked --release -p gge-test-harness --example owned_weather_light -- --warp --weather-bundle "$bundle" --from-preset-json "$from" --to-preset-json "$to" --seconds 200 --samples 3 --inspect

Supply two bounded inline validated v2 preset documents. Only master/weather
enable and the six existing weather/solar choices are used; other settings
are not silently applied. No preset is written. Both enabled gates select a
forward cyclic phase-anchor arc over 1–600 **virtual** seconds, with explicit
2–32 samples, including the target-change frame at time zero. An arc requiring
more than 128× the synthetic owner clock is refused before device creation.
There is no wait for virtual seconds, no real-world clock, no inferred weather
or GTA stage. If either endpoint is disabled, that endpoint submits original;
activation after OFF starts a fresh target profile, not a purported transition
from unobserved light. An actual final original frame retires the anchor.
Both endpoints OFF require no bundle, optional source, shader, CB or arena.

Each owner uses its own immutable known 5×3 HDR component chart, distinct
native direct/ambient/sky/mask/depth sources and current canonical native
roles, one closed G11 graph and a distinct F4 consumer. No graph changes to
the user's preset, mechanics, fog, cloud, exposure or display/HUD. The actual
native frame/consumer copy, submission and device health precede the matching
planner commit; a failed owner boundary aborts without another attempt. The
optional inspection reads the bounded actual raw source/components/depth and
every native consumer/diagnostic pixel against the existing independent f64
light-component reference, with exact unchanged channels/valid alpha and
invalid component fallback. Invalid base follows the existing guarded zero
contract; OFF copies the exact original even for those source bits.

The output has bounded per-frame virtual clock, progress, actual dispatch
count and optional raw RGBA32F consumer/byte hashes. This is native owned
laboratory submission, not display FPS, actual game application, or a hardware
comparison. The existing release workspace tools gate invokes one actual WARP
transition and one all-OFF sequence using verified offline DXBC; no new
test binary, stage, duration cap or production capability.

## Explicit sky atmosphere v2

Use `--atmosphere-bundle <TRUSTED_ABSOLUTE_DEV_DIRECTORY>` **instead of**
`--weather-bundle`. The existing from/to validated v2 presets and synthetic
clock remain unchanged. The owner uses a distinct unscattered boundary
chart, current/native explicit world sky rays at horizon/zenith/different
azimuths and explicitly authored solar orbit, density, direct irradiance and
independent uniform ambient radiance. It does not infer a game's atmosphere.
Build/verify using the new separate commands in
[weather shader documentation](../../../../shaders/weather/README.md).

The route verifies the actual distinct SM5 reflection and new current 112B
owner wire, submits the actual checked graph and distinct consumer, rejects
invalid/geometry/downward sky inputs and leaves the original weather route
and receipt unchanged. `--inspect` verifies native t6 source bytes and
independent f64 sky/geometry results. The new receipts explicitly name
`GGE_WEATHER_ATMOSPHERE_...`; they are not the old G11 marker, physical GPU
performance or any GTA evidence. All-OFF never opens the optional bundle
or allocates any optional atmosphere source or effect resources.
