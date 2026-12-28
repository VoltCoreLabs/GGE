# Owned overlay runtime action bridge (provisional)

`cargo test --locked -p gge-test-harness --test owned_overlay_runtime` is an
ordinary Windows x64 native fixture. It reuses the independent checked G01
native test helper, not a substitute runtime or a release shader compiler.
The tested bridge is fixture-only: no changes to the accepted Manager,
`--ipc-owned`, reference-copy example, pure policy or native renderer.

The runtime worker exclusively owns a private WARP DeviceSession and its
actual checked HDR histogram/Auto exposure/SDR preview/separate display HUD
consumer. Its fixed same-user/current-session pipe starts only after the
initial genuine OFF consumer submission. Bounded explicit test ticks run
real frames, without GPU waits in `RuntimeOwner`'s native callback. Each
actual receipt is independently checked against the shared fixture's
histogram/EV/SDR/HUD/pixel/state oracle after the callback. A separate client
worker owns native transport; the overlay never accesses the peer's device.
The fixture fails if the exclusive fixed endpoint was already occupied. Cargo
executes integration test binaries separately; no concurrent fixed-endpoint
peer in this binary and no arbitrary endpoint, external launch or path.

The main thread owns only its own foreground top-level/child HWNDs, private
WARP SDR composition targets and swapchain. Local posted down/up messages
exercise the actual owned policy; no global keyboard/mouse hook or input
injection outside these test windows. Each visible binding is accepted only
after real native renderer output, exact S_OK Present, and matching
`finish_frame`. Original pixels/alpha/outside-ROI and native sentinel state
are checked. The exact native master label suffix ROI covers the three
full glyph cells after the common `MASTER REQ: ` prefix (base x164..200,
y68..82, scaled by the actual DPI). Every stroke and blank is checked
against independent N/A, OFF and ON bitmaps and all three are distinct. Live
status/config/capabilities are same-epoch, same-revision typed receipts;
a current displayed ActionBinding and matching full validated source are
required before a master-only intent is admitted. ACK is accepted only for
its exact request/session/revision/frame and actual peer consumer receipt;
G01 requested/effective capability on the owned Auto path still remains
`unavailable`/`applied=false` for production. The fixed source is synthetic.

The same mandatory fixture additionally decodes signed client coordinates
from actual locally posted primary down/up/move/leave messages sent only
to its own top-level HOST HWND (not the small focus-sink child). Fresh
native extent/DPI, actual renderer Submitted and exact S_OK Presented,
shared scaled row bounds and genuine held input routes authorize a focused
Master mouse activation into the existing real same-user G01 configuration
ACK. A stale presented view, gap/outside coordinates, drag away and back,
duplicate down, local leave, focus away/back ABA, or pending state produces
no mutation. Unfocused Close first selects focus; only a new genuinely
Presented close view allows the exact owned native focus restoration, even
with the runtime unavailable. Existing keyboard paths and actual pixel,
alpha and state witnesses are retained; no global mouse capture/hook,
unobserved out-of-window motion guarantee or real game integration.

The independent native negative sequence covers superseded displayed action
(no command), a real competing CAS revision (Conflict, no optimistic view),
real owner-paused pipe settlement (timeout/uncertain, next actual query proves
unchanged revision) and a real late ACK after peer stop/disconnect (stale,
no retarget). Native focus release restores only our actual previous child,
closed/OFF presents the original, reopened disconnected overlay has no
current action/ACK. All waits and loops are bounded at fixture/protocol
boundaries; no claims about OS-driver call latency. A genuine S_OK Present
is not a display scanout or physical FPS measurement. No GTA/physical GPU,
production overlay IPC wiring, performance, or card-closure claim. Native
execution pending actual Windows CI; cross-compilation is not native proof.
