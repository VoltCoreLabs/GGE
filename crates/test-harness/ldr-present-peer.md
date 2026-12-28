# Explicit owned LDR Present + configuration peer

Windows x64, D3D11, separate developer-owned laboratory window. Use an
explicitly trusted development bundle for the existing owned LDR gain shader
(the same bundle as the original --owned-ldr-smoke mode). This is not a game
adapter: it does not open a game, capture a screen, discover an external window,
load an external runtime, obtain game capabilities or provide HUD protection.

    gge-test-harness --owned-ldr-present-peer 1800 --ldr-bundle <TRUSTED_DEVELOPMENT_BUNDLE> --gain 1.5 --warp --visible

The frame limit is 1..1800; default hardware, no fallback, WARP only with
--warp. Default window hidden and never focus/foreground activated; --visible
shows the fixed owned client only. Ctrl+C or closing the own window stops it.
A cooperative 60-second run deadline is checked around frame preparation.
Native Present itself is not a hard-timeout promise. Only this specific mode
uses the existing same-user owned IPC endpoint; no parallel peer is allowed.
Run the Manager separately and explicitly connect its existing owned peer
control. The first actual accepted frame (default Master OFF) precedes
endpoint publication.

Master intent selects the local original/gain path; gain is fixed at startup.
The source is a freshly fully uploaded owned chart with an authored UI panel
already composed into display-encoded sRGB (not a pre-HUD image). ON can
modify that UI; other effect requests are configuration intent, not demonstrated
application. GGE game capability rows remain unavailable/unapplied.

Each callback prepares the exact current stage, validates and consumes the
short native loan into the same actual current backbuffer using one owner
copy, releases all temporary COM references, and invokes raw native Present
once. The exact raw HRESULT is then notified to the bridge. Only an exact
S_OK and matching healthy post-call receipt can let RuntimeOwner commit
the frame/config ACK. OFF does zero optional GGE copies/draws; ON issues
one normalization copy and one gain draw. Receipt counters count native
issuance, not GPU completion, scanout, display FPS, or GTA. The live path
performs no staging readback. A pre-call stop or qualification mismatch
cancels the exact prepared stamp if present; failure, occlusion, other
nonzero status, post-notification or protocol failure terminates the owner,
without retry. If an actual Present happened before a failure, it is not
rewritten as no call. A stop inside preparation may report a terminal
failure rather than a clean finished run. The server stops before the
native/event scope, chain or window is released. No resize/recreation in
this fixed generation.

The existing serial same-user WARP IPC test additionally exercises this
route after its other peers stop: actual OFF→ON→OFF, native selected and
backbuffer exact raw bytes plus independent f64 gain oracle, changed
authored UI, exact frame/revision ACK and optional-work deltas. Only that
test does staging readback. This is native laboratory evidence when the
ordinary Windows CI passes, not physical GPU timing or GTA acceptance.
