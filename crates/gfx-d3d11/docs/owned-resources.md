
### Dedicated typed G01 histogram

The additive `ResourceDesc::LuminanceHistogram` is exactly one ordinary 1 KiB
D3D11 buffer with SRV/UAV typed R32_UINT (256 elements, first element zero,
no structure stride, raw/shared flags or hidden counters). Its distinct borrowed
`NativeView::LuminanceHistogram` is not a structured buffer or texture. Setup
checks format support, exact native buffer/view descriptors, device and whole
COM identity before publishing the resource set. The normal precise generation
and logical byte cap still apply. The actual native WARP fixture independently
checks descriptor/identity, two real typed clear/readbacks and stale ticket
refusal; author cross-checks do not establish native execution. Graph stage
initialization/dispatch and actual owner submission remain independent gates.

### Checked ordinary layout retirement

The explicit `OwnedResources::retire_layout_unbound` path verifies the
exact current set and the retained actual device's canonical immediate
context, with actual device health before and after qualification. Read-only
native getters check whole resource identities at every applicable shader
SRV/CB stage, IA vertex/index buffers, OM RTV/DSV/UAV, CS UAV and SO slots.
Foreign/stale context/set, unqualified state or still-bound backing refuses
without changing the active layout, accounting or current tickets. Actual
native device removal alone follows the existing revocation path. On a
qualified unbound table, getter-held refs have dropped before retirement;
only this arena's own published allocation references are released. Other
native owners and unrelated current bindings remain untouched.

The original unconditional suspend/retire paths still exist for emergency
and device teardown. The checked operation does not clear or set pipeline
state, Flush, wait, allocate, read pixels, promise complete native
destruction, count external COM references or measure physical VRAM.
The existing heterogeneous WARP fixture checks actual live SRV, CB, RTV,
DSV and both UAV binding refusals, preserved current ticket/identity and
accounting, and a distinct unrelated arena checked retirement.

### Unified checked native storage family

`GraphStorageFamily` is an additive setup-time description for a finite
ordered family of exact checked, mutually-exclusive native graph variants.
It consumes precisely one writer kind per selected pass writing scratch
or retained resources, including a pass writing both. The existing
`GraphScratchLayout` and `GraphRetainedFamily` descriptor rules remain the
authorities for physical scratch views and dedicated retained typed storage.
The actual GraphExecutor still independently verifies the current plan,
registered recipes, native backing identity, inputs, lifetimes and complete
writes. This family adds no shader, producer or external/game authority.

Across variants, a compiler scratch slot may reuse the lowest matching
global physical slot only with the exact full Shape (including domain)
and ResourceDesc; two distinct slots of one active variant never collapse.
Intra-variant aliasing remains exactly the checked compiler's nonoverlapping
slot policy. Retained IDs have their own distinct region with the existing
same-ID/shape/pass/writer policy, including the typed histogram special
case. Any scratch/retained ID reused in a different storage role refuses.
Independent caller extras follow those regions and provide no history
or input/output permission. An OFF-only/no-storage family cannot allocate
extras. All descriptors, count and total checked logical bytes are qualified
against one cap before creating the one actual native arena.

The selected-plan ticket lookup requires full checked-plan equality and
an active exact scratch/retained ID in that variant. Switching actual
variant on a serialized owner reuses the already allocated physical slots,
not a previous frame's data or an implicit history receipt. No new native
allocation, aliasing between concurrent plans/contexts or arbitrary
retagging. Exact current layout retirement delegates to the existing
getter-only unbound check, including the retained and extras regions.
Healthy bound/unqualified refusal preserves the old layout and tickets;
real removal stays distinct. No implicit unbind/Flush/ClearState/wait.

The existing mixed native WARP fixture retains its old single-plan native
allocation/ticket/retirement witness, then drives its real fullscreen/D32
and compute graph through the unified family. The alternate checked variant
does not run the final compute and has no compute output export. Both active
variants use the same two distinct scratch slots and dedicated D32 resource
(three allocations, 540 logical bytes), with different current native
producers, exact sealed outputs and independent readback/state. OFF still
runs no optional work; the previous compute output is unchanged by the
alternate, and a partial failed subsequent frame is never an export receipt.
It also verifies actual bound scratch refusal and stale tickets after checked
owner retirement. These are native laboratory correctness and logical owner
accounting, not physical VRAM, FPS, destruction/leak or game evidence.
