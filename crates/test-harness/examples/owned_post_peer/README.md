# Owned G01 post peer (development)

On Windows x64 with the pinned Rust toolchain, choose exactly one driver:

```powershell
cargo run --locked -p gge-test-harness --example owned_post_peer -- --warp
# or, explicitly, for an actual owned hardware device:
cargo run --locked -p gge-test-harness --example owned_post_peer -- --hardware
```

This separate opt-in example starts one private D3D11 device and verifies the
actual adapter class without fallback. It starts the existing exclusive
same-user owned-harness endpoint only after a real Original consumer completes
the accepted submission. Connect the Manager to that endpoint. Send a v2
preset with Master and G01 enabled, then select Auto or Neutral; disable Master
or G01 to select Original. Other requested effects do not gain capabilities.
All existing capability replies remain unavailable/unapplied.

* Original publishes the exact synthetic scene-linear HDR source to its private
  HDR consumer, with no optional dispatch/draw.
* Auto is the existing two-dispatch, one-draw histogram/exposure/SDR path.
* Neutral uses the verified, independently prepared fixed SDR pass and one
  distinct private RGBA8_UNORM render target. It receives the exact finite
  scene-linear Rec.709 source, applies the neutral curve and sRGB encode once,
  then copies the resulting bytes into the existing separate SDR consumer.
  No histogram, meter, prior loan, query or second transfer is used. It retires
  actual Auto history; returning to Auto begins Cold before Warm. No attached
  Auto owner, optional GPU-profile slot or old Auto receipt is exposed.

The existing same-session RuntimeOwner acknowledges accepted requests only
after actual consumer submission and device health checks. These are native
command-submission boundaries, not completed GPU time or scanout. No live
readback, presentation, FPS, game inputs, injection, HUD or GTA compatibility
is demonstrated. The explicit diagnostic readback API is separate from the
live loop.

The peer stops on Ctrl+C, after at most 1800 attempts or a 60-second cooperative
deadline; a blocking native call is not a hard-timeout promise. Only a
pre-native typed intent refusal can retain the previous accepted owner. Native
or protocol failure is terminal, even if a command was already issued. The
endpoint is stopped before private renderer/device release. The existing
Auto-only peer, its Neutral refusal and profiling remain unchanged.
