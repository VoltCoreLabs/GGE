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
