# Explicit owned G01 Auto exposure peer (no HUD)

Windows x64, opt-in standalone offscreen development lab:

```
cargo run --locked -p gge-test-harness -- --ipc-owned-exposure --warp
```

Without `--warp` this explicitly selects hardware D3D11 with no fallback.
The actual adapter's software flag must match the request. Stop with Ctrl+C.
This mode is mutually exclusive with baseline `--ipc-owned`, cloud, export,
window/offscreen-only and debug options. It uses the same fixed local
same-user/session named-pipe endpoint and rejects another live instance;
it does not modify the existing Manager UIA/baseline peer or wire protocol.

The runtime first submits the original private synthetic HDR consumer before
starting the server. Existing checked v2 master/post gates select original or
Auto only. Active Neutral/legacy intent refuses before native work and gets
an actual Unavailable response without adopting its configuration/revision;
the unchanged prior accepted owner continues. All other effects remain
unavailable/unapplied to the game, including G01 in the protocol, which is not
a hardware or actual GTA capability receipt.

The reusable `owned_exposure` module verifies the existing embedded reference
and exposure DXBC (no runtime FXC), sets up fixed native shader/state/constants,
resources and checked COLD/WARM/OFF plans once. This no-HUD plan uses the
current original HDR -> 256-bin histogram -> next exposure meter -> ordinary
RGBA8 display-encoded export. The fixed synthetic adaptation step is not a
measured runtime delta. The existing actual separate-HUD test uses the same
immutable program and chart but still proves its own HUD composition and
lineage. Original bypass executes zero optional passes; configured optional
resources are retained for subsequent explicit requests, not allocated per frame.

Each successful owner submission verifies the sealed actual native graph epoch,
plan, submission, origin and current export identity. It copies into the distinct
same-format private F4 original consumer or RGBA8 active consumer, submits via
`Flush` and checks device health before runtime adoption. No view is retagged
across formats and no synchronous staging readback is done in the live loop.
Other native/consumer errors stop and retire the owner rather than reuse uncertain
history. Ctrl+C is observed between owner submissions and transport retains the existing bounded stop; no hard native-driver-call timeout is promised.
CPU submission timing is not display/GPU completion or FPS.

The existing serialized fixed-endpoint native harness test runs the new actual
WARP owner only after its baseline/restart children stop. It reuses the independent
G01 f64 oracle to check actual full consumer bytes outside the live callback,
exact COLD/WARM/OFF transitions, active Neutral refusal without revision/frame
adoption, previous config readback and successful cold restart. No extra competing
pipe fixture or new test scenarios are needed. Neither this lab nor the separate
HUD fixture establishes GTA, physical GPU timings, real PreUI/HUD admission or
production release readiness.
