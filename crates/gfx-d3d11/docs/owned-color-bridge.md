# Explicit owned final-color bridge (H0, not H1)

This reusable renderer-side helper has **no game constructor, loader, process
discovery, hook, proxy, swapchain acquisition, game-file access or device
creation**. It accepts only an explicitly owned synthetic/local renderer
(`Subject::OwnedSyntheticHost`), not an unverified source. This declaration
and the unsafe caller contract are not evidence of another application's
identity, mode, permissions, source stage or current pixels. P01.5 H1–H3 and
the empty reviewed game-adapter catalogue are unchanged.

The actual caller already owns and serializes the live D3D11 device and its
canonical immediate context on one render thread. A frame's explicit
`OwnedFinalDisplayEncodedSrgb` meaning denotes an already produced,
display-encoded RGBA8 final LDR color, never inferred from its format.
Only ordinary same-device, single-sample, one-layer, one-mip
`R8G8B8A8_UNORM` texture and matching native SRV/extent are admitted.
No automatic SRGB view conversion, BGRA, HDR, multisample resolve, depth,
PreUI/HUD assumptions, capture, or fallback format.

- `with_generation` binds a bounded owner-supplied extent (maximum 4096 per
  axis) and a unique opaque monotonically numbered generation. No earlier
  generation revives, even after same-size reconfiguration or a failed
  setup. Zero extent returns an explicit suspended refusal without a native
  call or the generation callback. The bridge never retains the host chain
  or any native handle outside this synchronous generation closure.
- Original-only setup creates no optional program or resource arena. Setup
  with reference-copy support uses exactly the checked-in reference
  fullscreen VS/copy PS and one distinct preallocated private RGBA8 arena
  output (maximum 64 MiB **logical** bytes, not a physical residency
  estimate). No unverified user shader or runtime compiler. The existing
  checked graph and short `PassScope` enforce logical/native same-device
  identity, descriptors, bindings and affected-state restoration.
- Each actual current frame is separately loaned by its owner, with exact
  generation, monotonically increasing nonzero submission and explicitly
  attested source semantics. OFF selects a one-input zero-pass graph and
  returns the exact original native texture. ReferenceCopy performs only
  the original point-load identity draw to the distinct private same-format
  target, no effect or re-encoding. An OFF frame never performs optional
  draw/dispatch/allocation (a copy-enabled generation may retain its setup
  allocation). Unknown source, stale frame/generation, foreign or mismatched
  views, aliases and unqualified native state do not authorize a draw.
- The result is a scoped, immutable graph receipt loan to a synchronous
  caller consumer after the actual native guard has ended. The host owns
  its actual CopyResource/submission/Present and meaning of the returned
  native HRESULT. The bridge does not wait, Flush, read back, acquire, copy
  to a backbuffer, acknowledge an IPC config or present. It queries actual
  device health after the owner consumer. The callback value is the
  owner's return value, not independent submission or display evidence.
- Failure before the consumer returns no optional result loan; the bridge
  has never written the original. The owner can follow its qualified
  original path if the device remains healthy, or stop. On native graph or
  consumer error, unverified production or caught callback unwind, the
  generation is retired and further work refused. A consumer which has
  already written its own destination may have partially changed it; no
  automatic retry or assertion that the original was displayed. Return
  from the generation closure before the owner's real ResizeBuffers,
  device/context replacement or teardown. Only the bridge's own resources
  and native references are released, no reset/ClearState of the host.

The ordinary native fixture in `owned_lifecycle` reuses a hidden actual WARP
owner device and DXGI swapchain. The owner supplies actual independent
RGBA8 source, real separate backbuffer CopyResource, pixel readback and
actual Present/health outside the bridge. It checks exact original identity
and pixels, distinct identity-copy output, independent sentinel state,
foreign/stale/repeated/aliased source refusal, explicit zero suspension,
actual same-size native resize before a fresh generation, original-only
setup and consumer failure retirement. Hidden Present may return S_OK or
OCCLUDED; neither proves display scanout. Old lifecycle tests and shader
ABI are unchanged. Cross-compilation does not prove a native run.

## Before the first actual Legacy rendered-frame smoke

The separate H1 route must first supply a permitted, versioned and
independently reviewed host integration and actual source authority.
Edition/build/storefront, permitted story-only runtime identity, H2
selected-installation preflight and owner-approved reversible plan are
still required. Start OFF with the real original resource and independently
observe the actual native owner submission, affected-state preservation,
resize/teardown and agreed file preservation. A single opt-in identity
copy can qualify only that precise proven LDR input and lifecycle; it is
not an HDR, depth, PreUI, lighting or game-effect witness. Reject unknown
versions, modes, provenance, unsafe native layouts and any unapproved
component coexistence. No automatic activation, installation or support
catalogue entry follows from this owned bridge.

## Optional trusted-development final-LDR gain

`LdrGain::new` accepts only finite binary32 values 0.5 through 2.0. The value
is immutable for its whole generation; to change it, end the old generation
first. `with_gain_generation` with gain exactly 1 uses the original-only
setup: `Choice::LdrGain` is the same exact zero-pass OFF receipt and no
optional shader, constant buffer or target is created. No bundle is needed.
For another gain, this opt-in setup requires the sealed verified
`VerifiedLdrGainProgram`, creates one immutable 16-byte b0 and one qualified
pixel shader, and registers a separate checked fullscreen plan sharing the
same single preallocated private RGBA8 output with the original identity
plan. Each submitted choice executes at most one draw; OFF always returns
original. The frame path never updates a CB, allocates a native resource or
compiles a shader. Prior generation/stale/foreign/private-output input
refusals and synchronous owner-consumer health/retirement apply unchanged.

The original shader is `shaders/post/owned_ldr_gain_ps.hlsl`: point load t0
from explicit current `R8G8B8A8_UNORM` encoded color, piecewise IEC sRGB
RGB decode, scalar multiply in display-linear light, clamp to [0,1],
piecewise sRGB encode once into ordinary UNORM; alpha passes through. No
implicit hardware sRGB view transfer, HDR tone mapping or lighting, and no
assumption that this final image excludes UI. This is intentionally a bounded
whole-owned-image color adjustment, not a game-effect capability.

Build the fixed one-program bundle offline using the trusted pinned Windows
SDK x64 FXC (strict SM5, warnings as errors), outside any renderer:

```powershell
cargo run --locked -p gge-shader-pack -- build-ldr-gain-owned-lab --fxc <absolute SDK fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-ldr-gain-owned-lab --bundle <directory>
```

Only an explicitly trusted developer supplies the returned fixed-layout
bundle; a matching self-supplied manifest/hash and native ABI do **not**
authenticate the producer or prove shader arithmetic. Before creating the
actual optional pixel shader the bridge lazily opens the exact OS system
`d3dcompiler_47.dll` with the already-qualified SYSTEM32-only loader, verifies
the module path and exact `D3DReflect` symbol, and checks PS 5.0, single
SV_Position input and SV_Target0 output, t0 Texture2D<float>, b0 16-byte
float4, no other bindings. This reflection-only dependency is used only for
nonidentity gain setup (and the existing explicitly trusted AO setup); it is
not a runtime compiler or a Windows SDK install. The original copy/identity
paths do not open it. No arbitrary shader-file path is accepted by the bridge.

The same hidden owned WARP fixture now authors a strict test-only compiled
bundle and exercises actual gain 0.5 and 2.0, independent f64 transfer math
across both transfer knees, clipping, raw alpha, separate exact consumer
backbuffer bytes/actual Present, OFF after each active gain in the same
generation, and identity 1 without setup resources. A self-consistent bundle
with the wrong actual copy-PS ABI, missing program, invalid gain and actual
foreign source fail before optional draw. Existing native observations and
named test count are unchanged; cross-compilation is not native execution.

## Own-host RTV-only presentation loan

The optional `owned_color_bridge::presentation` path is a developer-owned
D3D11 host fixture, not a game adapter. Its closed 40-byte `HostOfferV1`
requires the exact owned-source and final display-encoded sRGB / no-HUD
tags, extent, generation and nonzero submission. The separate opaque
generation token establishes membership in this actual owner scope; tags
and texture descriptors never prove another application's identity,
currentness, color transfer or stage. No wire parser, exported ABI, loader,
interception, platform discovery, GTA access or adapter approval is added.

The owner lends one exact ordinary single-sample, one-layer, one-mip
`RGBA8_UNORM` RTV-only texture and its exact native RTV for the generation.
The device, view backing and shape are actually checked against the owner.
Unrelated, stale, shared or replacement resources do not qualify. An active
generation allocates one distinct private SRV-only normalization texture up
front. Its bytes, the existing gain result and the immutable gain CB are
bounded together by 64 MiB. Only a selected nonidentity gain checks actual
whole-resource read/output bindings and issues a same-format `CopyResource`
to that private texture, checks device health, then invokes the existing
verified gain draw. The actual original is never written. If a later
operation fails, already-issued private copying is not an accepted frame
or a completion claim.

OFF and gain 1 lend the actual original directly to the synchronous owner
consumption callback. They issue no normalization copy, no optional draw
and no fabricated graph receipt. The owner consumes into a separate
destination; the last accepted serial advances only after returned
success and actual health. The scope retires on a failed or unwound
qualified attempt. Leave the generation before replacing its source,
resizing or resetting the owner device. This path does not clear pipeline
state, wait, map, compile, allocate in the frame path or present on behalf
of the owner.

The existing owned WARP fixture now authors a real RTV-only source, an
OFF / gain / OFF sequence with actual owner backbuffer copy and Present,
exact original/alpha checks, a still-bound refusal, and a real owner
resize before a distinct no-optional-work generation. This does not claim
physical display, timing, a GTA renderer route or P01.5 H1 acceptance.


## Explicit own-host PreUI world and separate HUD

The additive `with_pre_hud_gain_generation` route binds the same exact
ordinary RTV-only world source and one distinct ordinary SRV-only encoded
RGBA8, straight-alpha HUD source from this cooperating developer host.
Its closed 48-byte `HostPreHudOfferV1` has explicit own-source, PreUI-world
and HUD semantics, exact extent/generation/submission and zero reserved
field. The independent `HudFrame` has the same opaque owner generation and
nonzero submission; it is not guessed from pixels, a title, an HWND, DXGI
format, an external provider or a game. The unsafe owner contract attests
that both layers were actually produced for that submission. Setup verifies
the exact same-device native texture and view identities, extent, format,
mip and binding domain; neither layer may alias the other or private gain
resources.

The joint generation only exposes its paired submit route. The existing
monotonic attempt, actual device-health and retirement latch validate both
fixed native sources and their exact current offers before any optional
copy/draw. Actual getter-only overlap admission also includes the HUD on
OFF and ON; no rebind, ClearState, Flush, wait, allocation or readback is
introduced in the GGE frame path. Stale/foreign or malformed joint offers
cannot consume a later layer or authorize an optional effect; the last
accepted submission advances only after the actual paired callback and
device health succeed. No GGE operation writes, grades, resamples or
reconstructs the HUD.

The synchronous consumer receives the exact selected world and the exact
authored HUD loan, and the cooperating owner remains responsible for its
separate actual composition and native submission/Present. The bridge
does not claim the callback composed/displayed either layer. OFF and
identity retain the exact original world with zero optional GGE
copies/draws; active gain changes only world color in the existing distinct
private output. The original owner composition still runs on both paths.
It is not the optional GGE gain operation and its work is counted separately.
A distinct owner compositor's own staging/target lifetimes end before
native ResizeBuffers or teardown.

The existing actual owned WARP fixture now additionally produces independent
current LDR world and HUD textures, and uses its preallocated owner
world-SRV staging and separate output to execute a real guarded fullscreen
two-input HUD draw. Its test-only strict SM5 entry reuses the original
`owned_hud_composite_ps.hlsl` sRGB transfer functions with the same
display-linear straight-alpha source-over and exact transparent/opaque
endpoints, but it is a separate **own-host LDR** entry. The original G01
four-input shader, actual HDR/current meter, validity checks and checked
recipe lineage remain unchanged; no dummy HDR/meter or re-tagged G01
receipt is supplied. The actual host then copies its composed output into
the separately owned swapchain buffer and calls Present. OFF/ON/OFF
preserves the original HUD bytes and opaque HUD output exactly, transparent
pixels use the selected world exactly, partial alpha is checked against an
independent f64 oracle, and OFF restores the original world+HUD composite.
The fixture also rejects a different native HUD or a stale HUD submission,
observes actual state and actual owner resize to a fresh identity
generation, and keeps mandatory host copies/draws distinct from optional
gain counts. This remains developer-owned H0 evidence only; it is not H1
adapter/source authority, an actual GTA PreUI identification, physical
display or game effect evidence.

## Explicit owned post-UI preparation and post-Present notification

The separate `presentation::events` route simulates an event-driven **own
developer renderer**, not an external adapter/provider, DLL, hook, proxy,
window discovery or game integration. Its distinct `POST_UI_DISPLAY_SRGB`
closed `HostOfferV1` meaning is explicitly attested by that owner only:
the current ordinary final encoded RGBA8 world **already includes its UI**.
It does not accept or relabel the no-HUD or paired PreHUD offers. The
existing gain therefore changes the whole post-UI image (including UI
color); this is not the previous HUD-preserving route or a G01/HDR proof.

An explicit scope binds the exact actual owned ordinary two-buffer
flip-discard chain, same-device canonical immediate context, extent, and
its separate fixed RTV-only source. Native chain identity, actual
device and descriptor, and a short current backbuffer getter verify the
exact ordinary same-device destination. All references obtained by the
getter end before returning its scalar identity for the same synchronous
getter-only unbound/alias scan. The source and destination must be
distinct; the source is never written by the bridge. No backbuffer
reference is retained across the actual owner operation or resize.
Neither a chain's format nor its HWND supplies source meaning.

The `before_present` callback consumes the exact selected image into the
separate actual owner destination, never calls native Present itself, and
returns one opaque prepared stamp after actual consumer success and
device health. OFF (including identity gain) does no optional GGE
normalization copy/draw; selected nonidentity gain uses the existing
one-copy/one-draw private route. These counts are separate from the
original host's own composition/copy/Present work.

Preparation is not native submission. Only one prepared stamp may be
pending in the generation, and it is not presentation evidence. The
cooperating owner explicitly invokes its actual native Present outside the
color callback and passes that call's actual raw HRESULT to
`after_present`. The latter matches exact generation/submission/chain
and consumes the pending stamp once. Duplicate, stale or foreign
notifications cannot replace a valid pending stamp. The post receipt
labels the HRESULT as **owner-reported**; the actual device removal
reason is separately queried, not inferred from that reported value.
S_OK and OCCLUDED do not prove display, GPU completion or frame timing;
other positive statuses, failure or native health failure retire the
scope. Cancellation of an uncalled Present, or leaving a scope with an
outstanding preparation, retires without inventing a notification.
No automatic retry, implicit fallback, native Present by GGE or frame
submission authority is derived from these notifications. The older
metadata-only HostObserver and independent native Present trace remain
unchanged.

The existing owned WARP fixture now additionally uses two real separate
same-device swapchains, and an actual separate opaque UI source copied
into the host's final RTV before the post-UI offer. It verifies active
gain changes the actual final post-UI pixels (including that UI code),
OFF exact original, actual backbuffer copies, actual owner Present
outside the color callback followed by the distinct matching notification,
no optional work on duplicate preparation, duplicate/stale/foreign
notifications and wrong chain/source meaning/format/context refusal.
It ends the exact scope before actual ResizeBuffers, admits the new
identity generation, and cancels a real prepared owner copy without a
native call/post receipt. Actual owner composition and backbuffer-copy
counts and actual owner Present statuses are separate from the optional
GGE counts. This native host simulation is still owned H0 only: no H1
adapter/source-stage authorization, external provider compatibility,
physical display, GTA Legacy or game-effect claim.

## Direct current-backbuffer gain backend

`presentation::backbuffer` is the GGE-native preparation path when a
cooperating renderer fully produces **its actual current** backbuffer
instead of lending a separate final-color RTV. It is not a loader, hook,
external ABI or GTA adapter. Only the existing explicitly owned subject is
admitted; the Story Mode/source authority and reviewed catalogue remain
unchanged. This is post-UI display-encoded sRGB: gain can affect the UI, not
the separately verified pre-HUD route, HDR or other inputs.

The owner lends its exact ordinary two-buffer D3D11 FLIP_DISCARD chain and
canonical immediate context for one fixed-size, fixed-gain generation.
Both the actual chain and current GetBuffer(0) texture are inspected. The
initial implementation accepts only ordinary RGBA8 UNORM, sample count 1,
one mip/layer, DEFAULT native texture, RTV or RTV+SRV, no CPU access or
miscellaneous backing flags and no unqualified chain flags. These native
descriptors do not prove transfer, stage, game mode or source ownership;
the explicit legitimate local owner supplies the current stage offer.
Other actual swap effects/layouts are refused until independently qualified.

Identity setup creates no optional shader/target. OFF (including identity)
leaves the actual backbuffer untouched, with no optional copies, draws or
private per-frame work. An active generation retains one private SRV
snapshot and the existing distinct graph output plus immutable gain CB,
bounded before allocation by `2 * width * height * 4 + 16 <= 64 MiB`.
The actual current backbuffer, private snapshot and graph output are distinct.
Before snapshot the getter-only binding scan/health check must qualify all
three resources; no implicit unbinding. Then one CopyResource to the snapshot,
one existing checked SM5 gain draw with scoped native state restoration,
and one CopyResource back to the exact same current owner buffer after
reacquiring/requalifying its identity, selected native output, all three
bindings and actual health. No frame allocation, readback, wait, Flush,
Present, guessed buffer index or global reset by this route. Temporary
backbuffer references end within preparation; none is cached across Present.

The returned scalar `BackbufferSubmission` distinguishes untouched original
and gain copyback issued, with current generation/submission and actual
snapshot/draw/copyback counts. It is **not** GPU completion, a Present result,
a successful display or a runtime/configuration ACK. The owner performs
its own actual native Present separately, after all temporary buffer
references drop; it must end this generation on non-S_OK/health failure.
An admitted error before copyback did not write the actual backbuffer;
`BackbufferError::CopybackIssued` explicitly allows mutation after an issued
copyback and never reports rollback/success or permits retry. No fabricated
Present notification is produced. End the scoped generation before any
ResizeBuffers/device replacement or teardown, even when extent is unchanged.

The existing native owned lifecycle fixture directly authors the actual
backbuffer, checks raw OFF/identity, independent f64 gain RGB and preserved
alpha plus actual native state, bound/foreign/stale refusal, actual separate
owner S_OK calls and same-chain same-size ResizeBuffers/new generation.
These are own-host WARP checks, not a game admission, physical benchmark or
GTA result. No new standalone executable, provider dependency or external
renderer-loading authority is introduced.
