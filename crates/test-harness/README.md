# GGE D3D11 standalone harness

P01.1, standalone renderer increments: a process-owned Windows x64 feature-level 11.0+ device, immediate context and hidden HWND/DXGI swapchain. It opens no game, loads no mod and writes no files. The default exercise is a physical-driver request, **not** automatic fallback to software:

```powershell
cargo run --manifest-path crates/test-harness/Cargo.toml
cargo run --manifest-path crates/test-harness/Cargo.toml -- --warp
cargo test --manifest-path crates/test-harness/Cargo.toml
```

Each run renders two fixed 37×19 offscreen RGBA8 UNORM images using clears and a 5×3 GPU rectangle copy. The marker changes position, palette and alpha; the second reaches the lower right edge. All 1,406 pixels are read back and checked against the CPU fixture. Real row pitch is honored, padding is never read, and a mismatch, unsupported platform or device error exits nonzero. The receipt names the requested driver, observed adapter, software flag, selected feature level, debug-layer request and number of checked pixels. WARP is software correctness evidence only.

By default the second fixture creates a hidden nonactivating popup and a two-buffer flip-discard swapchain from the device's actual adapter. It validates every pixel of the initial backbuffer, issues Present, sets the real client area to 0×0, skips resize/render/present there and confirms the old DXGI extent. It restores to 83×41, drops previous views and output bindings before resizing, then checks every pixel of the newly acquired buffer against a different color. The two backbuffer readbacks cover 4,106 pixels in total. Present outcomes report accepted versus occluded; a hidden fixture cannot prove a frame was displayed. `--offscreen-only` explicitly skips this HWND test. A zero-sized hidden client is not an interactive minimize/Alt+Tab test.

Optional `--debug-layer` requires Windows Graphics Tools and requests a D3D11 debug device. Retained warning/error/corruption, any queue overflow, or a new storage-filter denial after the audit starts fails the run. The receipt separately reports messages denied during device creation, before the application could configure its own filter; their contents are unknown. Absence of the layer is not silently retried. The debug gate's negative test injects one warning into its own separate WARP queue: `cargo test -p gge-test-harness -- --ignored`. This is not a DXGI debug or live-object/leak audit. Readback uses a blocking staging map solely in this standalone fixture; don't use it in a runtime render loop.

The geometry/depth fixture draws a red near triangle **before** a green far quad, using the original embedded SM5 vertex/pixel pack. D3D11 tests LESS and writes D32; if depth testing fails, the farther quad overwrites the nearer triangle. Two 64×64 frames translate the synthetic camera on X from 0 to 0.375. Ground truth comes from independent pixel-centre rays intersecting the two world-space planes, not from reading the GPU projection back into the oracle. Both color and D32 must match for every checked interior pixel (a narrow silhouette band is excluded and the checked counts are printed). The output includes the actual color and depth read at (38,32): red near in the first frame, green far in the second. Equal global counts thus cannot hide a stale frame. Reversed Z is off, clip is 0.5–10, forward is +Z, UV +Y is down; first-frame camera history is absent. The mesh contains normals but no normal or motion *buffer* is exposed in this tier. No SDK, loose shader file, working-directory convention or runtime shader compiler is needed to run the binary.

This is not yet the full light/water/normal/motion scene, a GPU timing benchmark, or proof of GTA integration. The fixture and its colors are original to GGE; the Windows bindings are from Microsoft's `windows` crate (MIT/Apache-2.0).

D3D11 API contracts: [device](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-d3d11createdevice), [copy](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-copyresource), [mapping and row pitch](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ns-d3d11-d3d11_mapped_subresource).

## Separate synthetic normal/motion scene

A second fixture uses a real tilted triangle and far panel, two RGBA32F render targets and two distinct D32 surfaces. The uploaded normal is generated with the face cross product; the CPU reference uses its analytic plane gradient independently. Camera motion includes X **and** Y. The first draw uses a shader with no prior-depth resource at all; the second reads the previous native depth SRV, never the current DSV. Only a previous in-bounds surface with matching depth can give valid motion. The vector is previous UV minus current UV with +Y down. A revealed surface and an offscreen projection are explicitly distinguished from true zero motion (the invalid sentinel has validity zero). A negative test rejects wrong frame IDs, resource aliasing and corrupted previous depth.

The executable reports actual tilted normals, motion/status counts and a far-panel witness (12,30). The geometry-only fixture above still has no auxiliary buffers; this separate synthetic fixture does not establish that these inputs exist in GTA. No lighting, water, temporal accumulation quality or performance claim follows from it.

### Same-frame diagnostic lighting and water

The wet fixture draws a real finite horizontal water trapezoid alongside the tilted facet
and far panel. A single depth-tested geometry pass writes float normals, motion/status,
unclamped linear HDR and an unsigned integer visible-water mask, plus native D32. Three
draws qualify two camera poses: the second pose is drawn twice with different world-space
directional lights. Its normal, motion, mask and depth rows must match byte-for-byte, while
the observed lit water must change. The clear sky isn't invented geometry. Independent
ray/plane tests intentionally exclude silhouette / texel ambiguities and nearly coincident
surfaces. World-space materials here are opaque diagnostics, not finished water shading,
transparency, GTA lighting integration, timing or an FPS claim.

### Native frame-input adapter

The synthetic wet-scene producer exposes borrowed shader-resource views for linear Rec.709
HDR, regular LH/D3D depth, world normals, temporal status and visible-water tags. Software
validates each role against its actual owner texture/view/device, one base mip, dimensions,
frame/generation and producer submission before the five readback copies start. The adapter
rejects stale handles even if the same logical frame is redrawn with the same lamp. Motion
vectors and previous camera are absent on the first frame; the status texture still exists.
No gameplay buffer, transparent composition, broad material set or displayed color is implied.

The ordinary executable uses the adapter and the inverse of its uploaded camera transform to
reconstruct a known point from native D32. Scenario ticks 0 and 1 belong to a scripted 60 Hz
timeline; the independent relight replay stays on tick 1. This is neither measured time nor
an FPS figure. Nonzero resized outputs require matching regenerated inputs; this scene is
qualified at 64x64 and intentionally rejects rather than rescales other requested extents.

### Opt-in PNGs of the same native scene

On Windows x64, choose a **new folder inside an existing local directory you control**.
Use a private parent where no other process or person is renaming or replacing directories. No output is
written by the ordinary run, and the fixture never reads the desktop or starts GTA.

```powershell
$out = Join-Path $env:TEMP ('gge-native-scene-' + [guid]::NewGuid().ToString('N'))
cargo run --locked -p gge-test-harness -- --export-scene $out
```

Open `01-camera-a-key.png` and `02-camera-b-key.png` to compare two camera poses. Compare
the second image with `03-camera-b-raking.png` for the different light at the same pose and
scenario tick. These 64×64 diagnostic shapes are not game footage or a production visual
effect. Each PNG stores the native top-left scanlines, straight alpha (clear sky is transparent)
and an sRGB tag. Its Source text records the matching device generation, frame, submission,
camera, light and synthetic clock. Some viewers show a checkerboard behind transparent pixels.

The draw reads the producer-verified linear Rec.709 HDR SRV from that submission, runs the
shipped fullscreen VS and neutral SDR PS once into a distinct non-sRGB RGBA8 target, then
compares every measured pixel with the same bound HDR resource (RGB ≤1 code, alpha exact).
CPU readback is opt-in diagnostics, not a game-frame or profiling path. No new shaders, no
screen capture and no FXC install are needed. Add `--warp` to explicitly run the software
adapter, or `--debug-layer` when Windows Graphics Tools are installed.

The exporter requires an absolute local drive path and checks each opened directory for
reparse points. It rejects UNC/device path syntax, traversal, missing parents and an
existing output directory. In stable paths, directory handles remain pinned through the
writes. Creating the final directory and opening its handle are separate operations: this
is not an atomic directory-identity guarantee against another writer replacing it in that
interval. Do not select a shared or concurrently modified parent. All three images are
rendered, verified and encoded before writing files. Each fixed filename is opened for
exclusive creation, not replacement; an I/O failure can leave a new incomplete folder.
If that happens, choose another new folder for the retry.

### Owned graph preview (P02.1b)

The wet fixture compiles the two logical graph variants once for its fixed source
generation and extent. The disabled plan exports the original borrowed linear
HDR SRV; the enabled export plan executes the sole neutral SDR pass with PS t0
and a separate private RGBA8_UNORM RTV0, then reads it back for the existing PNG
oracle. The native bridge rejects a stale submission, unknown source backing,
foreign device/context, incompatible view/format/extent or nonempty OM before
drawing. The scoped pass restores the previously empty OM and affected bindings;
it does not clear the host pipeline. Off does not create any preview GPU objects
or submit additional draws or copies. The baseline scene still renders normally.

`cargo test --locked -p gge-test-harness` covers the portable variant compiler
dispatch and (on Windows x64) native admission and the exact CLI PNG oracle.
`cargo test --locked -p gge-gfx-d3d11 --test post_state` exercises the owned
empty-OM guard. The diagnostic readback is not a GPU benchmark. There is no
physical transient pool, general native graph scheduler, resize adapter, game
integration or supported game build implied by this one-pass fixture.

### Separate owned transient-pool fixture (P02.1c)

The one-pass SDR export above remains a separate dedicated target. The
[gge-gfx-d3d11 transient-pool laboratory](../gfx-d3d11/docs/transient-pool.md)
tests real scratch allocation/reuse on an owned WARP context using
`cargo test --locked -p gge-gfx-d3d11 --test transient_pool`. It is not
wired into ordinary scene execution or a game-frame render loop.


## Explicit owned runtime IPC peer (P02.5)

`gge-test-harness --ipc-owned [--warp]` runs a standalone owned offscreen D3D11
submission peer with the fixed same-user local IPC endpoint, no GTA access,
launch/attach, window injection or automatic Manager startup. It is mutually
exclusive with normal fixture/export/debug flags; Ctrl+C stops the peer. WARP
is explicit and never evidence about physical GPU or in-game performance. The
owner adopts typed v2 configuration only on successful actual submission
boundaries and captures a save snapshot without performing local preset writes.
See [`gge-ipc`](../ipc/README.md) for the closed contract and trust boundaries.
Windows tests run the actual two-process peer/transport and verify config ACK,
capture, conflict/replay, disconnect and new epoch; the Manager native worker
fixture separately exercises the same fixed endpoint and local durable CAS.

## Owned volumetric cloud lab (P06.1)

Use the separate [`cloud temporal lab`](../../shaders/cloud/README.md#temporal-owned-cloud-laboratory-p061-implementation)
entry point with an explicitly trusted development FXC bundle, not the ordinary
scene/IPC fixture. It runs actual owned D3D11 march and sky-only temporal resolve
on private textures, with an independent CPU oracle and typed metric ray/depth
producer. The fixture refuses malformed or foreign history and verifies original
source identity when disabled/empty. `--export-cloud` explicitly captures the
fixed 1800-frame (60 seconds at scripted 30 Hz) sequence and raw per-pass query
receipts in a new private local directory. No GTA access or physical-GPU/FPS
claim from WARP; see the linked capture contract and remaining acceptance gates.

### Opt-in analytic G02 AO owner

Use the separate trusted offline `build-ao-runtime-lab` four-program bundle
described in [AO shader README](../../shaders/ao/README.md), then start
`gge-test-harness --ipc-owned-ao --ao-bundle <TRUSTED_DEVELOPMENT_BUNDLE> [--warp]`.
The old three-program lab bundle is not accepted. The explicit current
native D32/normal/motion producer is the existing analytic chart, with
fixed independently owned scene/ambient inputs and checked cold
geometry/gather/resolve/ambient composition. Runtime v2 master/AO/strength
is the only requested effect consumed. Real distinct F4 consumer copy,
Flush and device health precede IPC frame/config adoption; only known
request refusal leaves the prior owner usable. Native/consumer uncertainty
stops the owner. Every OFF frame has zero optional draw/dispatch and exact
original color. No runtime compile, imported scene, GTA capability, HUD,
physical GPU timing or display/FPS claim. This development-only peer uses
the same exclusive endpoint: stop baseline or exposure peers first.

The explicit `--with-auto-exposure` modifier on the AO owner selects one
combined G02 → G01 checked graph. No other mode accepts the modifier or
changes its behavior. Both validated v2 AO and Auto gates are independently
checked before any native work. Active Neutral or a positive unrepresentable
AO strength refuses the entire candidate. Master/disabled/zero routes
select the actual original or exactly the requested available reference
passes; all game capability rows remain unavailable/unapplied.

The exclusive owned library caller can also use
`Lab::submit_frame_with_owned_offer` to omit the actual current ambient
producer, the current SDR display consumer, or both. The default CLI and
`submit_frame` still supply the complete offer. A missing current producer
or sink is represented by absence inside the private frame offer, not a
dummy texture or an assertion that the hardware/game lacks a capability.
Both existing intent gates still run first; malformed/unsupported requests
are still refusals. An otherwise active effect with an absent prerequisite
is skipped while the independently admitted peer uses its existing checked
variant and exact native consumer. The unavailable reason is exposed only
on the accepted owned submission; it does not change requested config or
game IPC capability rows. Old preallocated backing is not current producer
authority and is not rebound for the omitted effect. No recovery or retry
follows failed native work. Actual route changes reset meter lineage as
before, and an omitted display route has no current meter or encoded-display diagnostic.

Six immutable variants: OFF original F4; AO-only F4; original HDR Auto
cold/warm; actual AO-result HDR Auto cold/warm. The combined owner allocates
one checked graph storage family from those exact registered plans. Two
gather-only current intermediates are transient; the six retained IDs
include distinct original/AO histograms and the common SDR export. Three
explicit current AO history backings and four stream-local meter backings
are independent extras, not implicitly previous-history authority. The
actual arena has the same 15 allocations/101112 logical bytes as before;
no physical VRAM or savings claim. Current plan tickets bind the real
scratch/retained resources, never inactive roles, with no frame allocation.
The same complete history schema contains two independent meter keys and
distinct physical meter/histogram backings, because a meter from the
original HDR stream is never the meter for the AO-composed HDR stream. AO remains cold; exposure may
use the exact preceding accepted same-stream meter only with unchanged
active AO strength. Route/strength changes start cold. The fixed, explicitly
synthetic 33x25 chart cycles three known luminance palettes (not game time,
weather or hardware quality); current original pixels are submitted and
ambient updated only when AO is active. The combined histogram directly
reads the actual same-frame AO composition when both are enabled, and
its matching preview reads the same HDR source and current meter.
Exact distinct F4 or RGBA8 consumer copy + Flush + native device health
precedes the single RuntimeOwner frame/revision acceptance. Optional
readback is post-accept diagnostic only; no live waits, HUD, timing,
display or GTA/physical claim. No second IPC peer or intermediate ACK.
After an actual successful owner return, including IPC stop, the graph
lease ends before getter-only checked retirement of the exact arena on
the same canonical immediate context. Bound or unqualified retirement
refuses without clearing bindings, flushing or waiting. Successful
retirement checks zero tracked owner allocations/references/bytes, stale
old history ticket and terminal generation; it does not prove physical
driver destruction. A failed owner return never prints the clean
retirement receipt.

### Explicit standalone adaptive cloud owner (P04.2)

```powershell
cargo run --release --locked -p gge-test-harness -- --cloud-lab --cloud-bundle "$bundle" --cloud-quality high --cloud-adaptive adaptive 1500000 32 240
```

The four operands are `adaptive|manual|off`, an integral aggregate budget in
nanoseconds (1–1,000,000,000), an integral **logical owned allocation** cap in
MiB (1–2³²−1), and 1–512 actual owner frames. `--cloud-quality` chooses the
initial and maximum qualified sample tier: low/Performance=16,
balanced/Balanced=32, high/Quality=64; Ultra is not admitted. No preset is
written. This is separate from coverage/profile/capture and creates no
per-pass query rings. Use `--warp` for explicitly software-owned validation;
WARP and Manual never adopt automatic tier changes. OFF copies the exact
original to its distinct consumer with no cloud resources, queries or passes.

A fixed known source and camera at a fixed extent (24×16 WARP, 256×144 hardware)
are reused with an independent, explicitly paced 30 Hz producer schedule. The
first eight actual active frames are unmeasured warmup, with the same actual
owned resources. The single native `OwnedBudget` interval begins after
uploads and ends after the real march, resolve and distinct F4 consumer copy.
Every actual owner boundary submits/health-checks the consumer independently
of query readiness; no query wait or slot-driven Flush, no readback in the
interval. The oldest DONOTFLUSH result retains its exact frame, quality
revision, raw ticks/frequency and policy decision. Full, invalid, unavailable,
pending, discarded and retired evidence are not numeric substitutes. An
explicit control-path DXGI observation is process usage/budget only; texture
and CB descriptions give separate logical byte counts, not measured VRAM.
Since sample tiers do not resize these resources, memory-pressure proposals
are explicitly refused rather than reported as memory savings.

A genuine hardware timing proposal can only affect a later owner boundary:
render the selected native sample tier with the same verified program, reject
prior temporal history on a quality change, copy into the actual distinct
consumer, check device health, then settle the exact proposal with the actual
new revision. Refuse unchanged when inside one second of the last adopted
change; the existing Controller still enforces its streak/cooldown and
headroom rules. Failed or uncertain boundaries terminate the owner without
adopting a quality change. Final readback verifies the actual native producer,
consumer, and independent existing pixel oracle. Teardown drains diagnostics
for at most 100 ms; no proposal without a later owner boundary is adopted.

This is not a game controller, display-FPS or GPU performance comparison,
physical memory savings, or per-effect summed timing. No hardware quality
transition claim until observed in an explicitly authorized real lab run.
Full P04.2 per-effect priorities, spatial resolution/optional-effect
actuators, smoothing calibration and actual gameplay integration remain open.

## Explicit owned final-LDR smoke (not GTA)

This opt-in standalone mode uses the actual [H0 owned color bridge](../gfx-d3d11/docs/owned-color-bridge.md)
on its own D3D11 device, window and swapchain. It never acquires another
application's device, window, source or input. It renders a known synthetic
RGBA8 sRGB-encoded swatch chart, not game or desktop footage. A real user
can see OFF → linear brightness gain → OFF in the same generation. It is
not an installation or game-effect test.

First build the explicitly trusted development shader bundle **offline**
with the existing fixed-layout builder and a trusted Windows SDK x64 FXC:

```powershell
cargo run --locked -p gge-shader-pack -- build-ldr-gain-owned-lab --fxc <absolute SDK fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-ldr-gain-owned-lab --bundle <directory>
```

Then use the already built executable or Cargo, for example:

```powershell
cargo run --locked --release -p gge-test-harness -- --owned-ldr-smoke --ldr-bundle <trusted-directory> --gain 1.5 --visible
```

`--visible` is explicit: the owned non-resizable window is shown without
foreground activation, each phase is held for about two seconds using only
its own message pump, then the window closes. A close request or invalid
client extent stops the run, without another draw. Without `--visible` the
same three actual native submissions run on a hidden owned window without
any dwell. `--warp` explicitly selects software WARP; hardware is the default,
with no fallback. Gain defaults to 1.5 and accepts only finite binary32
0.5 through 2 excluding exactly 1 (the H0 identity-only case). A value so
close to 1 that the actual chart has no changed UNORM codes fails rather
than claim visible adjustment. No IPC/cloud/export/debug or unrelated mode
flags may be combined with this mode.

The runtime verifies the exact fixed-layout bundle before creating native
objects; no SDK or shader compiler is invoked at runtime. Active gain uses
the original shader's decode/linear multiply/clamp/encode once, no HDR or
semantic HUD inference. The owner makes a separate actual backbuffer copy,
checks selected and backbuffer pixels against the current source, calls
Present, and the bridge checks actual device health. Each `OWNED_LDR_SMOKE`
row reports the actual adapter, software flag, feature level, generation,
submission, requested/effective gain bits, device-owner Present status,
changed pixels and actual native source/selected/backbuffer byte SHA-256
plus verified program SHA-256. OFF rows require exact source/native identity;
active RGB comparison uses independent f64 transfer math and alpha is exact.
Only three successful receipts with one actual gain draw and a clean scoped
retirement produce `OWNED_LDR_SMOKE_OK`. An occlusion status is explicitly
reported, never inferred to mean visible scanout. Readback is intentionally
blocking evidence collection, not a timing/FPS/physical performance test.
No screenshots, recordings, reports or other files are written by this mode.


### Explicit standalone Master-only overlay preview (development)

In one Windows x64 terminal explicitly start the existing isolated local peer:

```powershell
cargo run --locked -p gge-test-harness --target x86_64-pc-windows-msvc -- --ipc-owned-exposure --warp
```

In another terminal explicitly open the independently owned visible WARP
compositor:

```powershell
cargo run --locked -p gge-test-harness --target x86_64-pc-windows-msvc --example owned_overlay_preview
```

No peer is started, discovered or contacted by opening the preview. Activate
its own window in the normal Windows way. F10 opens/closes the overlay; F9
while open explicitly reads the fixed same-user endpoint, then only the exact
known session/revision with typed status/config/capabilities may become current.
Up/Down move between Master and Close, Enter activates the focused control,
and the owned host's actual primary click selects/activates a current Presented
row. Escape/Close closes this local panel. Preset/Effects/Compare are N/A; no
fake buttons or automatic dispatch. Master sends only one exact bound
Master intent CAS to the explicitly started peer when the displayed authority
is valid; each preview process starts from a randomized nonzero half-range
request sequence so a surviving peer does not deterministically see replayed
IDs. IDs advance with checked arithmetic; collisions are still refused, not
authentication or a reason to retry. No optimistic update, polling, automatic reconnect, retry or other
configuration control. Refusal/uncertainty needs another explicit read. A
request from a retired capture cannot authorize the next capture; a Master
CAS already admitted to the transport may still settle after local close.
Successful
acknowledgement is local owned-runtime intent, not game or publisher proof.

The actual separate WARP compositor has a fixed own extent and DPI, with
separate initialized synthetic original and composed RGBA8 textures. It
never shows the IPC peer's pixels. A native focus/extent change or ambiguous
local input retires old authority, and drawing suspends while the fixed extent
or DPI is not current. A genuine S_OK Present and healthy device alone may
complete the exact submitted overlay frame as Presented; no occluded/failed
Present success and no measured FPS/GPU/game performance. Closed overlay
presents only the original. Close the preview using its own window chrome;
the bounded endpoint worker stops and joins before the native resources and
window are destroyed. Ctrl+C separately stops the explicit peer. There are no
global input hooks/capture, synthesized input, foreign focus, GTA access,
installation, screenshots or file writes. This is a developer example; native
interactive manual use and physical/game acceptance are not established by
source/static review or the pre-existing controlled native fixture.
