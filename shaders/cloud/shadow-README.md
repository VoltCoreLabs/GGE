# G08 owned direct-light cloud shadow lab (P06.3, provisional)

This original add-on consumes the exact existing P06.1 weather-shaped world
cloud density, not a separately invented screen mask or approximate second
noise field. No actual GTA V Legacy sky/lighting stage, ground classification,
physical performance, screenshots/gameplay or full P06.3 acceptance is claimed.
P06.2 real game admission remains blocked, and P06.1 physical capture/timing
remains independent. No modifications to existing cloud source programs,
128-/144-byte ABI, temporal resolve, or previously accepted bundles.

The shader cloud_shadow_cs.hlsl includes the exact existing cloud_volume_cs.hlsl
with GGE_CLOUD_WEATHER_REFERENCE. CSCloudShadow reuses its extinction() function,
including the exact wrapping lattice hash, macro coverage, feather, vertical
shape, detail variation, advected world wind/time and seed; no reseed or history
image. Build only CSCloudShadow cs_5_0. The previously declared march entry and
t0/t1,u0/u1 are unreachable for the shadow entry; native reflection verifies
that they are not bound. This avoids silently rewriting the older density ABI.

CloudShadowLab gge.d3d11.cloud-shadow-lab.v1. b0 is **identical 144-byte
CloudWeatherReference** with nine rows from the exact accepted owned temporal
Frame. b1 separate 32-byte receiver projection (near, far, tan half-FOV x/y) and
effect strength (reserved raw zeros). Exact same geometry stamp/generation,
camera and fixed-axis basis, projection/extent, explicit clock and cloud
parameters (including quality/seed/wind/sun) are required. No retagging stale
world density or direct source. Host admission uses the actual temporal cloud
parameter validation and precision-empty bypass. OFF, effective-zero strength,
empty coverage/peak or non-upward sun returns the same qualified original
resource with **zero optional allocation/dispatch**. Read-only native source
qualification and upstream source production are not optional shadow work.

SRV slots t2 OwnedOriginal F4, t3 OwnedSunDirect F4, t4 NativeDepth R32_FLOAT
(native D32), t5 NativeNormal F4, t6 ReceiverMask F4. Distinct actual backing,
single mip/sample/slice, max side4096/262144 pixels, 8x8 groups. Ground mask
exact [1,0,1,0], explicit native metric receiver below cloud box with unit
normal facing actual known sun. Native sky clear not classified as ground.
Direct component finite nonnegative normal/zero RGB exactly within base raw
magnitude, reserved zero. No direct source, inferred geometry outside known
receiver, malformed view/optical mask or surface above volume -> exact original.
Invalid original diagnostic zero; mismatched extents no writes.

Reconstruct native D32 world position with camera-origin plus fixed-axis
perspective; clip finite upward ray to exact cloud box and max-distance
100km (existing lab bound). Same 16/32/64 fixed midpoint density integration
as cloud appearance, Beer–Lambert T, and stable opacity for small tau. Attenuate
only exact known direct component by opacity times explicit strength; no
ambient, emissive, HUD, unclassified lighting or alpha adjustment. Unknown/no-hit
or effectively unmodified channels preserve raw original bits. Outputs u2
ShadowColor F4, u3 ShadowOptical entry/exit/T/actual steps (neutral no hit
[0,0,1,0]), u4 ShadowDiagnostic receiver-qualified/ray-hit/changed/reserved.
Counts are actual algorithm work semantics, never GPU milliseconds/FPS.

Offline developer build:
cargo run -p gge-shader-pack -- build-cloud-shadow-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/cloud --out <new-directory>
and verify-cloud-shadow-lab --bundle <directory>. Manifest describes exact ABI
and byte identity, not trusted release signature or substitute for native
reflection. Independent portable oracle reuses existing weather::reference
f64 field on actual explicit ground-to-sun ray; cargo test -p gge-shader-pack
--test cloud_shadow_policy. Windows-only native fixture (cargo test -p
gge-shader-pack --test d3d11_cloud_shadow_owned) builds twice with actual SDK FXC
and exact reflected two cbuffers/sparse bindings, runs actual WARP and verifies
every D32 ground pixel against independent f64, weather control/wind/known tilted
sun/strength, raw alpha and direct-only fallback, actual dual device/stale
geometry+cloud owner and malformed positive-conditioned wires/source. It also
builds the real unchanged P06.1 temporal program and executes its actual march
on multiple matching native ground-to-sun rays, comparing transmittance and
interval, rather than inventing matching density. Native execution is pending
Windows CI; software adapter results are not physical performance or GTA
acceptance.
