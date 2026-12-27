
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
