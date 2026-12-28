# P02.6: provisional owned D3D11 overlay adapter

This is a native Rust laboratory adapter for an explicitly owned Windows host,
not a GTA integration or an application that injects into another process.
`gge_core::overlay` owns the bounded input routes, capture/frame/revision tickets,
and request/acknowledgement state; `overlay_renderer` owns only native focus
handoff and rendering of a supplied current plan.

## Owner contract

* Create the host top-level HWND and dedicated input-focus child on the same
  current process/thread. Attach `OwnedFocus` with that exact host epoch.
  Observe native foreground/focus and client extent/DPI. Deliver only events
  from the owned host/children to the policy, honor its paired down/up routes,
  and apply only its typed capture actions. Feed actual acquisition/refusal and
  loss back to the policy. Release only the exact lease; restore its prior owned
  focus only if the host remains foreground and the sink still owns focus.
  No global hook, input injection, cross-process focus or foreground-stealing
  operation exists in this adapter. On destroy/recreate/device reset, retire the
  old epoch, focus adapter and renderer; HWND arithmetic alone is not identity.
* Build `OverlayRenderer` during explicit setup, with the current ordinary owned
  D3D11 device and bounded client layout. A changed layout explicitly reallocates
  the private panel, but only after the actual canonical immediate context's
  getter-only whole-resource binding scan permits retiring the old arena set.
  A still-bound or unqualified layout is refused without replacing its panel,
  CPU pixels/visual cache, resource tickets or frame serial. Reported device
  removal separately revokes the arena and panel metadata. Once the unbound
  old set is retired, unsupported size/DPI or allocation failure leaves no
  panel, as before. The owner serializes the context through this setup step;
  there is no implicit ClearState, unbind, Flush or wait. Emergency suspend
  remains unchanged. Never run setup allocation on the normal frame path.
* When `plan_frame` returns no plan, bypass the renderer and present the original
  host resource. When it returns a current plan and real capture remains
  authorized, pass the immutable associated policy to the renderer. It validates
  the full current issued view before any native getter, frame consumption,
  upload, draw or timing; superseded (even never submitted) or altered plans
  refuse. Prepare a **distinct initialized and unbound** SDR RGBA8 UNORM
  composition texture containing the original host frame. The adapter
  alpha-composites its bounded native panel into the top-left ROI through the
  P01.4 typed pass guard. The original host texture is not a render target for
  this pass. It preserves destination alpha and restores affected D3D11 state;
  it does not restore arbitrary GPU memory modified by a caller.
* `render` returns `Submitted` only after a real guarded draw submission.
  **Submission is not presentation.** The owner selects the actual presented
  texture and only calls `finish_frame(Presented)` after independently confirming
  its actual DXGI Present success; mark skipped/error/occluded work as skipped.
  The trusted owner runs render → Present → finish serially on the owning thread;
  no policy mutation or new frame issue between those operations.
  A replayed capture/frame, wrong epoch/layout/device/target or lost native focus
  cannot authorize a new pass.
* Owned host mouse hit testing shares the actual raster row bounds (half-open
  base pixels x12..348, y66+20r..84+20r) and actual bounded panel DPI scale;
  gaps, negative/outside coordinates and different rows are not actionable.
  For every event the trusted owner supplies freshly native-observed client
  extent/DPI (actual GetClientRect/GetDpiForWindow), signed coordinates from
  its exact top-level HOST client message, not the dedicated focus-sink
  child's coordinates. The renderer independently checks actual current
  foreground top-level/capture, client extent, current device health, exact
  layout and its last truly successful native Submitted ticket against the
  policy's exact actual Presented view. Attempted draws, cached pixels,
  skipped/failed/unsubmitted views and stale semantic generations confer no
  hit. This getter-only operation performs no GPU submission or allocation.
  The owner's local down/up/motion/leave/cancel events preserve initial
  routes; no claim about unobserved motion outside the window, global OS
  pointer capture or input hook. Focus-first selection requires another
  actual Presented frame before activation. Focused Master uses the existing
  exact typed action binding; focused Close uses the exact owned release,
  and other rows remain inert. Pending/observation refuses pointer actions.
* Runtime display is sourced only from the typed observation/ack in the policy
  plan. An unavailable runtime stays unavailable, and a requested intent is not
  an applied effect. Actions require the policy's exact displayed/presented
  binding and real worker settlement; this adapter neither starts IPC requests
  nor persists presets. The only measured number supplied by the renderer is CPU
  preparation/upload/submission elapsed nanoseconds for this owned overlay pass.
  GPU execution, FPS, physical VRAM, present latency and GTA visuals are not
  measured. No new runtime HLSL compiler or shader-pack effect is introduced.
* The pass accepts a same-thread immediate context and qualified ordinary native
  resources under its documented unsafe caller contract. Geometry is one
  bounded fullscreen triangle over the panel ROI using existing owned reference
  SM5 bytecode. No shared, wrapped, imported or externally aliased backing.

## Windows evidence

`cargo test --locked -p gge-gfx-d3d11 --test overlay_renderer` is the isolated native
fixture entry point on an interactive Windows x64 hosted desktop. It creates and
destroys only its own HWNDs; its locally posted key/pointer messages are
synthetic test messages, not global OS input or native global mouse capture.
The fixture requires actual foreground/child focus, WARP FL11.0, a native
flip-model swapchain and literal `S_OK` presentation. It does not disguise
unavailable foreground or presentation as PASS. It checks actual owned focus
handoff and paired local key/button/drag routing across open/close, old capture
and frame replays, actual loss to another same-host child via the adapter
reconcile path, and loss to a second owned window without stealing its focus.
It also checks native resize and exact new extent/DPI, superseded never-submitted,
tampered and focus-stale views with untouched frame and binding state, OFF/no-plan,
independent old binding sentinels, original pixels unchanged, changed composed ROI and destination alpha
preserved. Texture CPU readback exists only in this test. Present success is not
proof of physical scan-out or human-visible performance.

The code and portable policy fixtures can be checked ahead of the Windows gate;
Windows cross-compilation is not native execution and this document claims
neither successful hosted-window validation nor full P02.6/game acceptance.

### Q04 repeated owned foreground loss (provisional)

The same mandatory single native interactive fixture additionally cycles 30
genuine foreground losses of its own host to its own other top-level HWND
(60 observed switches between those two windows only). Before each switch,
the current foreground is checked to be the expected owned window; no
reclaim from a foreign application. This is **not** global Alt+Tab, injected
global keyboard/mouse input, OS pointer capture, or GTA. It uses only local
posted owned-window fixture events and actual Win32 foreground/child focus.

Every cycle confirms increasing capture token, delayed acquire/release and
stale completion refusal, actual native focus loss before logical notification,
then alternates native reconcile vs owner-driven release (15 each), neither
stealing the other child's focus. It checks logical held key/pointer reset and
late matching releases after regain, exact closed bypass and no mutation from
old plans, independent original/composed pixels and existing native state.
Three additional voluntary foreground closes restore the exact prior owned
child and reacquire a fresh token. On seven representative cycles the actual
foreground original OFF and separately composed overlay ON are submitted
through the existing real DXGI S_OK Present witness; full ROI/alpha/untouched
pixels checked, and policy receives only the exact real successful receipt.
Every loss checks actual full pixels/state preserved. The cooperative
150-second bound is not a bound for individual driver calls. An actual bounded
counter receipt is written to locked stdout only after verification.

No change to the native renderer or policy, no skipped desktop fallback.
Actual native Windows execution remains required, and this scoped owned
fixture does not certify external/global Alt+Tab, real game/menu, physical
display timing, two-hour stability or complete Q04 acceptance.


The immutable MasterOnly standalone mode keeps the existing panel geometry,
but shows PRESET/EFFECTS/COMPARE as unavailable and never arms their hits.
Only Master and local Close remain interactive. The exact policy render plan,
actual Presented native ticket and mode qualify every hit; the private raster
cache includes the mode and real read-pending state. The default Prototype
pixels and original owned renderer fixture are unchanged. An explicit actual
read shows READING RUNTIME and no prior actionable observation. A real
standalone compositor may consume these contracts; no game surface, user-input
automation or peer pixels are implied by this renderer.
