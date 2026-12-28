# P02.6 provisional owned native overlay control policy

This is a Pure Rust state machine in `gge_core::overlay`, not an actual overlay
window, D3D11 renderer, game adapter, OS input hook, performance measurement or
P02.6 acceptance. The future **owned** host adapter owns all native input/focus
calls and the verified current render-state guard. No injection/global key
hook, synthetic OS keyboard/mouse events, arbitrary window focus, or game
integration is available here. Exact design-specific physical key bindings are
explicit parameters, not a claimed default from the original specification.

## Ownership, focus and input

- A positive, increasing `HostEpoch` represents one actual owned host/device
  generation. Only its foreground events can be routed by the policy. Exact
  old/new host transitions invalidate the previous render/data state; stale,
  unbound or unfocused input is `Unowned`, never consumed. `Layout` carries the
  actual nonzero extent and DPI, never a fabricated DPI transform.
- Toggle uses only a configured initial key-down edge; repeated/unknown-down
  cannot toggle. Opening requests an exact `CaptureToken` and permits **no** draw
  or overlay interaction until the native adapter confirms that lease. Failure
  or late/stale success requires cleanup of only the exact old token; its strictly
  increasing serial lets the native adapter reject replayed acquisition actions
  even after release. No focus
  restoration into a replacement host. Confirmations are not OS operations.
- Each bounded key/button records its initial `Host`/`Overlay` route until its
  matching release, even across close or open. This prevents swallowing a
  host-down key-up or leaking an overlay-down up into the host. A host-started
  pointer drag keeps its route; an overlay-started drag remains consumed while
  held after close. The adapter must keep its own host logical input state
  consistent; no global release events. On real focus loss/capture loss/reset,
  missing key-up is possible, so exact old-epoch input reset is explicitly
  requested and routing latches are cleared. Capture release requests restore
  prior focus **only if** the adapter independently proves the same owned host
  is still foreground. Focus gain never reopens the overlay.
- Deterministic keyboard focus cycles Master/Preset/Effects/Comparison/Close.
  Activation is a typed UI control plus an optional exact displayed action
  binding, not a successful runtime mutation. The separate owned pointer
  route requires a fresh native hit for each observed event on an actual
  Presented panel, not coordinate-free routing or a merely prepared frame.
  A monotonic semantic/navigation serial fences capture, layout, focus,
  observation/current runtime view and pending request changes, including
  away/back ABA. Skipped/failed or superseded unsubmitted views, observed
  move outside/to a different row, missing hit, repeated/mixed/chord input,
  local leave/cancel and focus/capture loss retire a press, without changing
  its original paired down/up route. Unobserved out-of-window movement is
  not guaranteed: the owner supplies its real local leave/cancel events and
  never installs global capture/hooks. A newer actual successful Presented
  frame can finish a held press only with identical stable semantics and row.
  Release consumes the press before selecting an unfocused row (requires
  a fresh actual Presented view), activating an already focused Master
  through its unchanged exact ActionBinding, or closing an already focused
  Close with the existing capture release. Pending/observation blocks
  pointer authority. Inert rows do not invent mutation actions; other
  preset/effect inputs and localization remain future work.

## Runtime and frame evidence

Unavailable runtime is different from explicitly requested master-off. Only a
current local connection generation plus owned-runtime epoch/revision/frame
observation supplies display data. Stale connect/disconnect events and previously
retired opaque epochs refuse (bounded 64-epoch history per controller, fail
closed); the same-epoch observation high-water mark survives closed/unknown
views and reconnect. Positive revision needs an actual frame, revision cannot
exceed frame, and revision advances cannot exceed successful frame advances.
One exact observation ticket binds the current confirmed capture and local
runtime link to a monotonically increasing read serial. Close/reconcile retires
its adoption eligibility, but an outstanding worker remains busy until actual
settlement; delayed reads cannot refill a subsequent view, including a read issued after
reopen but before the preceding mutation worker actually settled.
no effect `applied` flag, GPU timing or FPS is invented. A bounded request ticket
binds the confirmed capture, exact runtime epoch, strictly increasing local
request ID, expected revision, previous frame, and explicit intent control.
The adapter maps it to the existing closed typed runtime protocol. Admission
requires an actual snapshot and no outstanding worker. A mutation requires the immutable action binding from the actual presented
view (capture, link, snapshot, view serial, layout and focus); a delayed action
from an older revision, unpresented/skipped frame, different focus or DPI cannot
be retargeted to a newer snapshot. Keyboard activation carries only the binding
of the actual displayed control; the typed adapter validates its concrete intent.
The exact correlated frame-boundary ACK advances the expected revision and prior
frame within the same plausibility constraints; observed
state and ACK remain different. Conflicts, uncertainty, invalid/stale ACKs and
reopen require an authoritative read. Close/disconnect/replacement does not
pretend cancellation or permit another command until the actual native worker
settles. A late outcome never retargets a different capture or runtime session.

Closed, unfocused or unconfirmed capture returns no `RenderPlan`. A plan binds
actual host frame/capture/layout plus the optional observed action binding;
resize/DPI changes and close retire it. Before any native upload or draw, the
owner adapter must check `is_current_render_plan` against the immutable current
controller: exact outstanding ticket, capture/layout, focus, runtime snapshot,
pending state, ACK, action binding and timing. A newer issued frame or edited
public field fails admission before GPU work. `Presented` and `Skipped` are distinct
actual host completions. Only actual presentation of that issued view enables
its action binding. A CPU sample is accepted only from actual presentation of
the exact issued frame and
is labelled **owned overlay CPU duration**, not render/GPU time or game FPS.
Missing completion/sample is unavailable; stale completions cannot create a
measurement. The eventual native render path must use the separately verified
P01.4 state/resource guard and must not wait on GPU/render thread or change
original host bindings outside the declared pass.

Tests exercise deterministic state transitions, held keys/buttons, repeated
keys, focus/handoff/retirement, stale capture and frame, DPI/layout, unavailable
vs off, exact runtime correlation/pending/late settlement/epoch, and no render
admission while closed. Portable policy evidence is not native host UI/input or
GTA proof. P02.6 full card still requires actual owned native rendering and input
restoration plus the approved guard and later applicable integration gates.


The explicitly selected `Overlay::new_master_only` mode is a standalone
real-control subset. Mode is immutable and checked in the exact issued and
Presented view; the original `Overlay::new` Prototype behavior remains
unchanged. Only Master and Close take focus/hits, and only Master can mint a
configuration binding. A separate actual read clears old displayed authority
while preserving the session watermark; reading and mutating requests cannot
overlap in this mode. A real owned cancel can close the exact capture and
reset the host-local held routes; actual focus loss still refuses restoration.
Nothing here discovers a peer, submits IPC, acquires native focus or claims
game input/application.
