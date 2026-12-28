# P02.5 owned runtime graph qualification (not a game effect)

This separate opt-in Windows x64 example connects the existing validated v2
RuntimeOwner and same-user/session local named pipe to the exact P02.2 owned
lifecycle and P02.1 sealed native graph receipt. The accepted
gge-test-harness --ipc-owned --warp entry, protocol and Manager adapter do not
change. The example uses its own private native immediate context and a finite
verified **reference copy demo**, not G01, GTA, production effect support or an
in-game hook.

```powershell
cargo test --locked -p gge-test-harness --example owned_runtime_graph
cargo run --release --locked -p gge-test-harness --example owned_runtime_graph -- --warp
# Optional explicit actual hardware driver; no automatic fallback:
cargo run --release --locked -p gge-test-harness --example owned_runtime_graph -- --hardware
```

The example requires exactly one backend argument, with either of the two
separate explicit cycle modes below as mutually exclusive optional modifiers. No user-supplied path,
arbitrary endpoint, game location, global input, file writes, cloud service or
network listener. It starts the existing fixed local named pipe only after its
first genuine own frame submission, refuses an already occupied endpoint,
exposes the same bounded protocol and stops with Ctrl+C. Do not start it at the
same time as the existing owned IPC test peer. It does not launch GTA.

## Explicit bounded owned layout cycle (P02.2)

```powershell
cargo run --release --locked -p gge-test-harness --example owned_runtime_graph -- --warp --layout-cycle 120
```

The optional `--layout-cycle <frames-per-layout>` accepts 1–240 actual
native submissions per positive layout. The fixed standalone sequence is
64×48, same-extent recreation at 64×48, no-layout suspension for an
authored three-second pause, odd 83×41, then back to 64×48. The default
single-layout entry above is unchanged. The mode uses one actual owned
D3D11 device and one RuntimeOwner/fixed local server for the whole
sequence, starts the endpoint only after its first real native consumer
submission, and keeps the adopted config and monotonic frame/revision
timeline across the checked resource generations. Each old generation's
graph/consumer lease ends before the actual getter-only checked retirement;
the next positive extent is admitted only after zero tracked arena
allocations/references/bytes. Same-size recreation also requires a new
resource generation. No cached old resource is retagged.

There is no native frame or RuntimeOwner submission during no-layout, so
no fabricated ACK/revision or native timing is produced. Existing bounded
request semantics still apply (for example a request can expire before
the next real submission). Ctrl+C cancels the remaining authored steps;
a native failure refuses later submissions, stops the endpoint and
shuts down the owner without retry or device fallback. The pause checks
cancellation and server health in bounded waits. Actual CPU pacing is
after native submission, not measured FPS. Per-layout retirement and
pause receipts report observed counts only; a partially cancelled layout
is not counted as complete. This is actual native **offscreen resource
layout rotation**, not DXGI ResizeBuffers, a visible presentation, physical
GPU performance or GTA integration. The existing named native fixture
reuses these checked handoff/suspension helpers and verifies same-extent
recreation, the odd extent, old stale generations, real pixel/ACK lineage
and no-layout request expiry without a new test suite.

## Explicit bounded owned device cycle (P02.2)

```powershell
cargo run --release --locked -p gge-test-harness --example owned_runtime_graph -- --warp --device-cycle 120
```

The separate optional --device-cycle <frames-per-device> accepts 1–240 actual
native submissions per device. It creates three actual private D3D11 devices
on the same render thread: 64×48, fresh device at the same 64×48, then a fresh
device at odd 83×41. There are two authored three-second **no-device** pauses.
The selected explicit driver never changes and native creation never falls
back or retries. The default and --layout-cycle entries are unchanged.

Each completed graph scope returns only scalar receipts. The exact old layout
must pass actual getter-only checked retirement, giving the current next state,
no configured generation and zero tracked owner allocations/references/bytes.
The old actual native device must then report healthy before the explicit
planned suspend_device. There is no live owned device/state/generation in either
pause. A later explicit fresh D3D11CreateDevice must create the next device
generation of that same lifecycle owner. State revisions reset to 1 at fresh
start, and resource generation can restart in a fresh arena; the composite
GraphEpoch fences the native work. Old state/generation requests refuse.
Production keeps no old COM clone across replacement and does not compare
freed pointer addresses to infer uniqueness or claim physical object destruction.

The one RuntimeOwner session, server, submitted-frame counter and authoritative
configuration revision persist across the devices. The server starts only
after the first actual native consumer. No real frame, GPU producer, owner
pump or ACK occurs during the no-device pause. A known expired/cancelled
candidate cannot be adopted on the new device. A request arriving late in a
pause may still legitimately be adopted on the next actual successful native
consumer frame; no guarantee that every pause request expires. The actual
original/ON copy demo, CopyResource, Flush, native health and exact RuntimeOwner
ACK contract below are unchanged. Ctrl+C cancels remaining phases, and any
actual native/owner/retirement/start failure stops the endpoint without retry
or automatic recovery. Intermediate healthy suspension intentionally keeps the
server idle; terminal/cancel shutdown stops the endpoint before explicit
device shutdown. A 60-second cooperative boundary deadline and the fixed
submission/pause counts bound the scripted run, not the duration of a blocked
native API. No timer/virtual frame, DXGI Present, induced removal/TDR, physical
GPU speed, FPS, driver-wide COM destruction or GTA integration claim.

The existing named WARP fixture additionally uses these same healthy
replacement helpers after its prior 100 actual config transitions. It
preserves the exact final config/revision, synchronously observes no-device
Timeout/Uncertain with no adoption, proves distinct live native device
identities using an independent old test-only IUnknown reference (released
before new frame work), refuses old state/generation, and observes exact new
native ON and then OFF consumer pixels/state/ACK on the same RuntimeOwner.
The existing fresh-RuntimeOwner session mismatch verification remains
separate. No extra named test or wire/effect capability changes.

## Owned frame/intent contract

* On the single native owner thread, the existing RuntimeOwner stages at most
  one typed verified v2 candidate and passes that candidate (or the current
  immutable preset) into the owner callback. The master request alone chooses
  the two finite demo graph routes. All other effect intents are data only; the
  existing capability rows remain unavailable/unapplied, including G01, even
  when a requested setting is true. No synthetic effect application status or
  FPS/GPU/VRAM claim.
* The current graph generation owns the full original color texture and a
  separate retained reference-copy target. A deterministic private original
  full-write is stamped using the exact next successful RuntimeOwner frame
  index. OFF selects the actual original resource through a one-input checked
  bypass; no optional draw, dispatch, frame allocation or mutation of original
  bytes by the graph. ON issues one trusted existing verified fullscreen
  reference-copy draw to a distinct current arena backing; identical color is
  intentional, not a visual enhancement.
* Immutable logical/native export receipts identify the exact graph epoch,
  producer submission, selected plan and original/declared-write origin; the
  actual selected whole COM identity/descriptor is checked independently. The
  same fixed private offscreen consumer receives the selected native texture
  through one full CopyResource in either mode. This is baseline owner work,
  not an optional effect pass. The actual owner submits that work with an
  explicit native Flush and observes GetDeviceRemovedReason. Only a genuine
  successful native owner callback allows the existing RuntimeOwner to adopt
  the candidate and issue its exact frame/revision ACK. A graph receipt alone
  is **not** a native owner ACK, Present or GPU completion. No CPU readback,
  disk/pipe wait, frame-time allocation or hidden timer-based frame count in
  the callback; the diagnostic example makes no performance comparison.
* Stale/replayed/conflicting requests receive existing closed refusals; they do
  not become accepted config. A failed candidate cannot advance the submitted
  frame count or revision. Never retry a consumed/failed graph producer stamp:
  end that generation and explicitly recreate the resource generation before
  another real frame. If native device health fails, retire the actual session.
  A resource-layout change may preserve the authoritative validated runtime
  intent/session, but must retire the old native graph generation; no owner
  frame submission or success ACK while no layout is admitted. Explicit new
  RuntimeOwner/server starts a fresh epoch/baseline and refuses old session
  requests. Do not infer success or automatically retry an uncertain/lost
  transport response; the existing protocol's uncertainty semantics still
  apply once actual owner work may have been admitted.
* This actual owner uses the explicit checked lifecycle handoff after its
  generation callback has ended. The exact old arena and same actual canonical
  immediate context must be unbound in every relevant native read/output slot
  before the owner can publish a no-layout next state. Unrelated native bindings
  are preserved. A healthy bound/unqualified retirement refusal discards the
  callback result, suspends this private device session and requires an explicit
  fresh device start; actual device removal is reported separately. No implicit
  unbind, ClearState, Flush, wait, data readback or physical COM/leak claim is added
  at this boundary. Earlier genuinely acknowledged native submissions are not
  fabricated or rolled back by retirement; no subsequent success can derive
  from that refused generation. The CLI's existing stopped receipt follows
  successful checked handoff, rather than preceding its qualification.
* SavePreset remains capture-only at an actual submitted frame, not durable
  preset persistence; the accepted Manager's separate managed catalog CAS
  contract is unchanged. ResetEffect updates exact requested v2 config, not an
  actual game effect. Existing capabilities, status and metrics deliberately
  identify this as an owned harness and keep applied false.

## Evidence

The mandatory isolated native WARP fixture starts its own actual fixed local
pipe and uses actual transport requests, never a fake dispatch peer. It
correlates exact frame/revision/session ACKs to observed real graph frames;
reads original and actual consumer RGBA8 bytes outside RuntimeOwner callbacks
(test-only readback), independently verifies old native state, confirms actual
OFF original/no draw and ON distinct reference copy, requested capabilities
remain unavailable, conflict/replay, reset and capture, injected candidate
failure after genuine work but before explicit owner submission (no successful
ACK or revision adoption), no-layout transport deadline and actual new sized
arena generation, explicit same-session prior intent and fresh-runtime stale
epoch refusal. The injected failure is not proof GPU commands were never
executed; it proves no actual acknowledged owner boundary. This standalone
fixture is not a game, actual visible presentation, physical GPU measurement,
new card completion or a production effect capability.

The same existing WARP test exercises checked clean layout retirement before
resize/restart with zero tracked owner references. The existing
`owned_lifecycle` resize/unwind fixture separately leaves a real original SRV
bound, verifies typed refusal without clearing that actual binding through
fixture-owned external references, and explicitly starts a fresh device after
release. This is native owner/session accounting and actual state verification,
not physical destruction or game evidence.

Native CI remains required. Windows target check/Clippy or portable tests
cannot substitute for actual WARP/Win32 pipe execution.

## Q04 bounded runtime configuration stress (owned fixture only)

The same ordinary single fixed-endpoint WARP test also performs exactly
100 additional validated v2 profile-derived config transitions after its
first successful resized graph ACK. It uses actual built-in preset data,
unique request IDs and alternating master intent, **not** profile catalogue
writes or desktop UI inputs. Every real submitted frame pumped during the
schedule receives the existing independent original/consumer pixel readback
outside the callback and exact native state verification. Every successful
transition is correlated to the precise native frame/session/graph epoch,
full returned config and consecutive runtime CAS revision; before that
frame all observations retain the preceding revision/route. Exactly 50
accepted ON reference-copy routes and 50 exact OFF routes, distinct from
extra baseline frames required to pump the actual local transport.

At every tenth transition an actual replay and separately identified stale
CAS refuse without adopting the candidate; subsequent actual GetConfig
matches exact last accepted intent. The final genuine capabilities still
mark every effect unavailable/unapplied even when requested. After all assertions,
the bounded receipt of actual counters is emitted through locked stdout in
ordinary CI (no raw configuration, peer IDs or implied FPS). Existing
native candidate-failure/no-layout/restart witnesses remain, now stale
restart request references the actual last prior revision. The additional
schedule has a cooperative 120-second deadline plus each existing bounded
transport pump; this is not a guarantee of duration of individual native
calls and not a performance result. Actual WARP execution remains pending.
No claim of 100 real game profile changes, user-facing UI parity, GPU/FPS,
physical display, full Q04 or two-hour GTA stability acceptance.
