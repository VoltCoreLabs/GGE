# P02.2 provisional owned lifecycle

This coordinator is a finite **owned** D3D11 integration of the P01.4 resource
arena/device session and P02.1 checked native graph executor. It does not obtain
a GTA or other application's device, windows, resources, frame stage, install
authority or actual game input. P01.5 remains a prerequisite for any actual
Legacy integration. No physical loss/TDR, FPS, VRAM or hardware claim.

## Owner protocol

1. Start an explicitly owned actual hardware or WARP device; no fallback.
   Before renderer initialization the session qualifies the real D3D11
   FL11.0/11.1, immediate context type, canonical IUnknown equality of its
   actual device and of the device's actual immediate context, and the actual
   device's DXGI adapter SOFTWARE bit against the explicitly selected driver.
   No enumeration, adapter name, native pointer or persistent adapter ID is
   exposed. Actual GetDeviceRemovedReason is checked before and after the
   startup qualification and again after the initialization callback, even
   when it ordinarily refuses. A native removal is a separately typed actual
   DeviceReported fault; an unqualified pair/adapter/feature level is a typed
   startup qualification failure, not an invented HRESULT or native reset.
   Only a successfully initialized and healthy actual device is published.
   The empty state ticket is unique to this owner/device. Every layout
   operation requires the exact current state ticket (including no-layout
   states), never a bare extent or callback's stale device generation.
   The immutable startup qualification is accessible only through the exact
   current epoch/state ticket, not a later live health observation; no new
   per-frame getter is added. Healthy initialization refusal/unwind and
   renderer-before-context/device drop order retain their existing contract.
2. On setup/resize, configure an ordinary finite color layout and optional
   effect descriptors in one bounded resource arena. The **first** resource is
   the private original color texture, RTV and SRV; other slots are separate
   generation-checked arena resources. The previous layout is retired **before**
   the attempt and a new exact state revision is issued, even on a failed or
   same-size allocation. Failed setup leaves no current layout; query the new
   state and explicitly retry or suspend. Zero/minimized layout means
   suspend_layout rather than allocating a 0x0 texture. New device means a
   fresh native session/arena and device generation.
3. Enter the configured generation exactly once through with_generation.
   Its HRTB callback borrows the actual current device and arena; with_graph
   consumes the setup lease, borrows trusted recipes and creates one
   GraphExecutor at setup for the whole owned frame loop. The graph object
   remains local to the lease, not a self-referential/escaping COM owner.
   Independent COM clones are the native caller's separate lifetime
   responsibility and never become valid current tickets. A lease exit
   always revokes the old layout and retires the arena; an actual device
   health failure or unwinding callback retires the entire device session.
   The owner-local independent unwind latch covers graph setup/owner callback,
   producer, native graph and receipt-consumer boundaries. Catching a panic
   inside the outer generation does not restore authority: subsequent graph
   work and ticket admission refuse, and normal outer return still retires
   the actual device with WorkUnwound, not a fabricated removal reason.
   Trusted callers must cease raw native work after such loss; independently
   saved COM refs are not magically revoked.
4. For each strictly increasing owner submission, the trusted producer
   explicitly fully writes the dedicated original RTV, leaves it unbound, and
   returns success. The coordinator verifies actual device health before and
   after producer work and stamps only that exact original. The native
   producer contract is unsafe and must be fulfilled by the local owner; it
   is not a GPU fence or a proof of arbitrary shader's full-write semantics.
   Failure, supersession, stale submission, or loss must never substitute
   earlier content. Each attempted render consumes only its exact stamp.
5. The registered OFF plan must export exactly the original Input, one binding,
   zero passes. No externally supplied original texture or optional effect
   bindings can replace it. The original itself is read-only to the graph
   and also forbidden as another arena port. OFF uses the graph's checked
   bypass and actual original texture/SRV; no effect dispatch/draw, optional
   frame allocations or history adoption. An off-only setup may omit all
   effect allocations and shader recipes entirely. ON accepts only an Execute
   plan with the identical original declaration and exact current arena
   tickets for every other selected port; no extra import/external output
   loan, unsupported binding or raw context workaround. The returned native
   receipt is consumed synchronously after the short P01.4 guard, not a
   GPU-completion or Present receipt. The inherited logical and native export
   provenance labels are immutable, not retaggable caller fields; neither is an
   independent native ACK. The trusted owner must observe its actual submission/
   presentation operation separately.
6. Return from the generation loop to retire its arena and obtain the exact
   new no-layout state. Pause/resize/reconfigure/recreate only from that
   state. Native device health or owner-observed device-family DXGI HRESULT
   may conservatively retire the session; these are distinguished by existing
   DeviceSession fault categories. A host-reported code with native S_OK is
   not proof of actual device removal. No automated retry/reset/fallback,
   no hot-path readback/wait/Flush/ClearState in this coordinator and no
   destructor changes unrelated native context state. Explicit terminal
   shutdown permanently closes the owner.

## Native evidence

```powershell
cargo test --locked -p gge-gfx-d3d11 --test device_epochs --test owned_lifecycle
```

The existing native three-device epoch matrix independently checks the
actual feature level, SOFTWARE adapter flag, canonical own immediate/device
identities and health against each immutable published startup observation.
Stale, foreign, suspended, failed and shut-down observations refuse. The owned
lifecycle matrix also exercises exact state revision qualification across
layout and fresh device changes. No real GPU removal is induced and the old
explicit physical-driver matrix remains ignored by ordinary CI.

The ordinary Windows x64 tests create actual WARP devices and a hidden owned
DXGI swapchain. They verify real original red/blue RGBA8 bytes and a trusted
test-only fullscreen shader's distinct green output, checked actual original
identity in OFF, no extra issue count and restoration of independent old
OM/PS/RS/IA state. Real native CopyResource/readback of the owned backbuffer
before/after actual ResizeBuffers proves resource extent and pixels; hidden
buffer contents are not physical presentation. Same-device new arena
generation, stale effect ticket, preserved independent old COM clone,
failed resize, no-layout revision, failed/superseded producer, OFF-only
setup, actual new WARP device, conservative owner-reported loss (explicit
fixture on a healthy device), and unwind/terminal cleanup are exercised.
Actual nested caught producer/consumer panics, including real partial native
work and a genuine graph output, permanently latch the lease and force fresh
device state even when the outer owner callback returns normally.
The old arena's reported allocation/native-ref/logical-byte counts are
zero after retirement; this accounts for this owner's references, not
external COM clones, driver internals or physical GPU memory. Test-only
readback is outside render work and the test compiler is never in the
production path.

The optional ignored destruction-notifier test requires actual native
ID3DDestructionNotifier support and can be run explicitly; unsupported
native capability is not fabricated as a release notification.

Cross-check and portable compilation do not establish that Windows/WARP
or hardware tests ran. Actual Windows CI, physical/GTA validation and
complete P02.2 acceptance remain separate gates.

### Bounded Q04 repetition precursor

`actual_owned_warp_repeated_resize_recipe_switch_and_retirement_stress` in the
same ordinary Windows test target repeats the owned qualification over four
actual separate WARP devices and one hidden private HWND/swapchain per session.
It requires twenty real `ResizeBuffers` successes (twelve same-extent calls),
four actual zero-sized hidden client transitions and explicit no-layout
suspensions (no zero-size ResizeBuffers/auto-size), twenty exact arena retirements
and 100 real small owner submissions alternating 50 OFF and 50 ON. ON uses the
existing test-only channel-swizzle shader, not a game effect; all 50 distinct
actual native draws and zero optional OFF draws/dispatches are checked.
Every successful frame validates original and selected full native RGBA8
pixels, hidden backbuffer contents, independent retained IA/OM/PS/RS state,
exact sealed graph provenance, explicit local `Flush` and native device health.
All 100 consumed submission stamps, 16 same-device stale arena tickets and
three previous-device foreign tickets are refused before callback/optional
work; the negative fixture verifies original/backbuffer bytes and state.
Each generation retains a fixed arena count/size during frames and verifies
zero owner allocation/native-ref/logical-byte accounting after actual lease
retirement. A deliberately retained independent old COM object is distinct
from the next allocation; on the same device its previous bytes remain
readable without a valid current ticket. The previous witness is dropped,
not accumulated. Actual new WARP devices are explicit owner suspend/start,
not simulated driver removal. The finite cooperative deadline is checked
between native calls; a hung driver still requires an external test watchdog.
The ordinary test prints its actual validated counts directly to stdout.
This synthetic hidden-client repetition is **not** actual Present/display,
Alt+Tab/global input, GTA profile switches, sustained two-hour game stability,
TDR, total driver/live-object leak detection, physical VRAM, or any performance
result. Those Q04/game/hardware gates remain separate; cross-target tests and
lint alone do not prove this native test ran.
