# Owned cloud light-cycle capture v2

Opt-in native 1800-frame (60 seconds of scripted 30 Hz content, 256×144)
simulation and readback. The original `--export-cloud` path and exact v1
metadata, frame rows, query rules and PNG conversion remain unchanged.
The new mode uses the same trusted SM5 temporal bundle and native owned
lab, never captures the desktop or game.

```powershell
cargo run --locked -p gge-test-harness -- --cloud-lab --cloud-bundle 'C:\private\verified-temporal-dxbc' --cloud-quality balanced --export-cloud-light-cycle 'C:\private\NEW-light-cycle-capture'
```

The same explicit hardware/optional WARP and debug-layer rules apply. This
mode is mutually exclusive with original cloud capture, coverage and adaptive
work; it creates a fresh directory only after existing path qualification.
Expect about 1.1 GB raw plus PNG/report data. Do not remove or overwrite
old captures. WARP and scripted timebase are not physical measurements.

The owned scene deliberately includes (1) truly clear noon, (2) cumulus,
(3) overcast, (4) storm, and (5) warm sunset. Exact time/solar/weather
plateaus allow the existing honest temporal reuse policy, while actual
light-direction/radiance/ambient changes reject prior settings. The camera
dollies, yaws, pitches and crosses an authored cut. Its opaque high-rise
front plate and actual metric ridge silhouette stop the real cloud rays.
The existing bounded solar profile and explicit weather coefficients
control the shared authored ray sky and the current cloud direct/ambient
constants; no game clock, depth, camera, or stage is inferred.

The leading clear segment is an actual current native source readback with
zero cloud dispatch and no optional cloud allocation. Both timing rows
are explicit `no_dispatch`, not fake valid timing. Active frames have
exactly two native passes. The tagged v2 metadata/rows record actual
authored solar clock, normalized light direction, cloud direct/ambient,
sky coefficients, and exact current history/dispatch admission.

The unchanged read-only verifier and lossless preview entry points now
strictly recognize either exact tagged schema. Verify before preview; the
3605-file inventory and exact original PNG/raw comparison remain the same.
For v2 the independent parser reconstructs current frame, clear/active
selection, solar/weather/camera inputs, and prior eligibility. Only actual
original rows may contain two `no_dispatch` receipts with blank timing,
and exact original pixels are independently verified. All actual report
hashes and raw per-pass statuses are still required.

```powershell
cargo run --locked -p gge-test-harness --example cloud_capture_verify -- --capture 'C:\private\NEW-light-cycle-capture' --bundle 'C:\private\verified-temporal-dxbc'
cargo run --locked -p gge-test-harness --example cloud_capture_preview -- --capture 'C:\private\NEW-light-cycle-capture' --bundle 'C:\private\verified-temporal-dxbc' --output-parent 'C:\private\previews' --name 'cloud-light-cycle.avi'
```

The existing native cloud fixture adds a short actual six-submission
Clear/Overcast/stable/explicit cut/lighting-change/sunset witness with the
independent f64 volume comparison and explicit raw query status; no full
sequence is manufactured by a test. Actual full capture, visual quality
review, comparable physical timing and Legacy integration are separate
acceptance tasks. No FPS or capability claim is made from the source.

## Optional owned visible tour (no export)

```powershell
cargo run --locked -p gge-test-harness -- --cloud-lab --cloud-bundle <TRUSTED_DEVELOPMENT_BUNDLE> --preview-cloud-light-cycle --cloud-quality balanced
```

This explicit mode opens only the fixed owned 256×144 window with the same authored 1800 weather/solar/camera ticks and actual native temporal shader pair. Left-click the client to enable clouds; right-click to select Original; close the caption to stop. True clear/explicit OFF removes optional cloud work; the ordinary baseline display copy/draw/Present remains separate. No capture directory, raw/PNG/video output, CPU readback staging, timestamp query stream, external window or actual FPS claim. The driver is explicitly hardware unless `--warp` is selected; authoring remains 30-Hz, paced without catch-up bursts, and slower computation may take longer in wall time. The existing original/light-cycle capture formats and CLI remain unchanged. The separate hidden native six-tick fixture verifies actual current Original and active selected native F4 pixels through the real neutral SDR draw and own hidden chain; accepted/occluded Present outcomes are reported honestly, not physical display measurement.

The fixed D3D11 two-buffer flip-discard surface creates its native
backbuffer-zero RTV once during setup, then explicitly rebinds it for each
neutral draw without adding a copy. [D3D11 implicitly rotates the native
backing behind the logical buffer-zero object](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-1-4-improvements).
Every submit still retrieves a scoped current buffer-zero witness and
requires its canonical identity, device, extent and format to match the
cached generation. The actual RTV backing and device health are checked;
the post scope restores state before Present. A mismatched identity,
extent, or native failure stops the owner; the fixed preview never resizes
or retargets the cached view. On teardown its RTV and backing drop before
the swapchain, HWND and window class. The same hidden two-Present fixture
also requires one actual setup RTV creation and zero further creations
during submissions. This is not a measured performance or FPS result.
