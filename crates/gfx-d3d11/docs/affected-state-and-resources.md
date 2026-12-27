# P01.4: owned resources and affected-state restoration

This module set is the D3D11 implementation boundary for one explicitly owned, serialized immediate context, feature level 11.0/11.1. It is not a game hook, graphics adapter acquisition path, universal arbitrary pipeline-state block, or proof of GTA integration. `PassScope` and `OwnedResources` are deliberately render-thread affine. Existing narrowly scoped helpers (`RasterScope`, `PostScope`, `ColorSurfaceOwner`, `DeviceSession`) remain compatible; use `PassScope` for declared graphics/compute work rather than treating a raw-context region callback as a full-state guard.

## Typed passes

An admitted `Graphics` pass is a fullscreen `SV_VertexID` triangle with explicit compatible VS/PS and dynamic class bindings, bounded `Range` values for CB/SRV/sampler slots, single-mip/slice/sample Texture2D RTV/DSV outputs, blend/depth/stencil/rasterizer states and viewport/scissor lists. It intentionally does not implement arbitrary mesh/index drawing, pixel UAV writes or stream-output programming. Read-only DSVs, enabled blending on non-BLENDABLE actual formats, dual-source/logic-op blend states, and stencil-enabled state without a stencil-capable DSV refuse before mutation. The trusted shader output signature/linkage must still be compatible with the typed output views. A `Compute` pass declares the exact CS shader/class, CB/SRV/sampler and contiguous UAV intervals and actual dispatch group counts. `Range` empty leaves a group untouched; `None` within a declared interval explicitly binds null. Safe `Draw`/`Dispatch` witnesses can be consumed once or ignored; no raw context or setters escape to the HRTB callback.

Unsafe admission requires current owned resources (not stale externally cached views), compatible compiled shader/linkage and declared actual slot use, exclusive writable backing, and no interleaved context mutation. Whole-resource canonical COM identity is conservative within **ordinary owned native D3D11 allocations**. Independently opened shared/tiled/imported/wrapped objects may have distinct COM identities over the same backing, so they are excluded by contract; detectable nonordinary native descriptor flags are independently refused. Arbitrary code is not sandboxed. No native getter can prove shader semantics, shader slot declarations, producer initialization or game ownership.

| State group | Graphics changes / restore | Compute changes / restore |
| --- | --- | --- |
| IA | input layout, topology; existing VB/IB bindings are untouched and included in hazard admission | untouched |
| Native shaders/classes | exact VS/PS and class counts/objects; temporarily null GS/HS/DS and restore their true shader/class state | exact CS/class state |
| CB/SRV/sampler | exact declared VS/PS intervals, capture original COM objects and restore; D3D11.1 CB subrange offsets/counts retained where representable, otherwise reject | exact declared CS intervals with same CB range handling |
| UAV | OM UAV must be empty (actual FL11.0 8 / FL11.1 64-slot checks); no arbitrary PS UAV programming; nonconflicting CS UAV untouched | actual declared CS UAV interval, including nonzero/high slots; all initial counts KEEP (`UINT_MAX`) for temporary/restored bindings |
| OM | all effective RTV slots and DSV, original blend state and all blend-factor bits/sample mask, depth/stencil state and reference; old targets restored before original reads. D3D11 exposes effective RTV bindings, not an independent trailing-null `NumRTVs` history. | untouched |
| Raster | original RS object; exact viewport/scissor count and components. Reject incompatible extended forced-sample states. | untouched |
| SO | any active SO target refuses before all mutation (native getter cannot recover offsets). | untouched, but current SO aliases still refuse a conflicting declared read/write |
| Predication | exact previous predicate and boolean, temporarily disable and restore | same |

Admission happens before every first setter: native device/feature/type and removed-reason checks, object-device identity, bounded slot ranges, typed output descriptors/extents, exact shader class list, actual all-stage SRV/CB read scan (128/14 per stage, not just t0), IA vertex/index buffers and current OM/CS UAV/DSV/RTV/SO outputs. A declared write conflicts with any old relevant read/write binding, a declared read conflicts with an old writable binding, new read/write aliases and duplicate writes refuse. The entire native backing resource is treated as overlapping even if the views appear to reference different mips/slices. Unsupported shared/keyed/NT-handle/tiled/tile-pool/protected/displayable/GDI-compatible backing flags refuse. The fixed `PostScope` private-output variant now performs an actual all-stage backing-resource alias scan before binding its RTV as well. A disabled `PassScope` pass returns Bypassed without a validation getter, binding, allocation, callback, or draw/dispatch.

Snapshots retain native AddRef'd COM objects and fixed bounded arrays. Restoration first clears temporary read ranges, then temporary outputs, restores old outputs and reads in hazard-safe order, then original program/fixed states. Rust callback return, early callback error, or unwinding drops the same guard. No ClearState, buffer-counter reset, unrestricted raw callback, GPU stall, CPU readback or per-pass Rust vector allocation. Getter/COM overhead and native driver internal allocations have not been benchmarked. KEEP preserves old hidden UAV counters when rebinding; resource data and actual writes to caller-owned new UAV counters cannot be undone. Device removal/abort/external race cannot be treated as a successful restoration; actual removed-reason is checked before/after a normal operation.

## OwnedResources

`OwnedResources` configures a finite table of actual native device-local allocations, not views over imported or shared backing. The typed descriptor vocabulary includes color RTV/SRV textures (RGBA8/16F/32F and supported R/RG formats), typed storage UAV/SRV textures and combined color/storage, D32 and D24S8 depth families with compatible typeless backing and depth-readable SRV, bounded ordinary constant buffers and read-only/read-write/append/counter structured buffers. Single-mip/slice/sample; no staging/import/mipmap/MSAA/arbitrary bind flags. Format support is inspected; a shader needing additional format-specific sampling/UAV-load capability must qualify that separately. Every created resource/view is independently checked by native descriptor, canonical device/backing identity, distinct allocation ID and expected view shape/flags **before publication**. Native failure drops the unfinished table without exposing a partial generation.

The caller supplies a nonzero logical budget (maximum 2 GiB), up to 128 resources and 512 MiB per allocation. Checked byte arithmetic and descriptor bounds run before first native creation. Budgets/stats count logical texture/buffer bytes, actual owned resource/view references, never physical VRAM, driver padding or other owner's memory. Native creation only occurs during explicit setup/configure; `view(ticket)` is a borrowed generation-checked lookup. Identical configuration remains unchanged without reallocation. Changed, invalid or failed configuration first retires the old published set; zero resource list or explicit `suspend()` drops it. A new success advances generation without wrapping. To replace a same-size generation explicitly, suspend before reconfiguring. Foreign/stale set and slot tickets cannot reacquire views. A ticket is not a frame receipt, proof of initialized data, or permission to reuse a cloned old COM reference.

`check_health()` queries actual `GetDeviceRemovedReason` at the owning frame boundary, revokes the table on reported failure, and exposes the native error. `retire_device()` releases own views/resources/device references; explicit `rebind_device()` requires a new qualified owned device and successful configuration. `DeviceSession` remains the outer native-device epoch and recovery boundary. The owner initializes every new texture/buffer/append counter explicitly before use, fences actual frame contents/history separately, unbinds/releases any other retained COM refs, and never expects this arena to ClearState or Flush on its behalf. External references and queued GPU work may legitimately retain underlying objects. The checked P02.1 execution model must still establish exact frame bindings, lifetime/order and actual content/history receipts; this arena alone does not close P02.1, P02.2, or any game effect.

## Native validation gates

```powershell
cargo test --locked -p gge-gfx-d3d11 --test post_state
cargo test --locked -p gge-gfx-d3d11 --test pass_state
cargo test --locked -p gge-gfx-d3d11 --test resources
cargo test --locked -p gge-gfx-d3d11 --test device_epochs
```

The WARP test source uses actual native independent getters, real dynamic classes and GS/HS/DS objects, FL11.1 CB1 ranges, distinct shader/texture/buffer/view identities, actual FL11.0 last UAV slot 7 and slot-8 refusal, high FL11.1 OM/CS UAV slot 63 and SRV t127, SO, shared-flag, incompatible OM native state and foreign-device refusals, predication/blend/depth/raster/IA state, success/error/unwind/OFF, actual RGBA8 output and actual compute word/hidden counter readback (`CopyStructureCount`) **only in fixtures**. Test-only original HLSL in `tests/fixtures/pass-state/` compiles through native Windows D3DCompile47, with actual HRESULT and native shader creation required; no production runtime compiler or fake bytecode. Heterogeneous arena tests verify actual native formats/flags/identities, budget and stale ticket retirement, separate new WARP devices, and initialized arena-backed draw. Optional native destruction notifier fixture verifies external binding lifetime before actual destruction callbacks. `--ignored` explicitly requests physical hardware/debug layer/notifier witnesses; these are not silently replaced by WARP or a fake result. Hosted Windows native execution and optional hardware/debug/destruction evidence are separate requirements; cross-target type-check/lints are not execution, and no GTA/physical FPS/VRAM claim follows from these fixtures.

## Explicit owned hardware lifecycle receipt (P01.4)

The ordinary `owned_lifecycle` WARP stress retains the same entry and summary.
For later authorized Windows x64 physical execution, the thin ignored hardware
entry uses the **same** bounded native workload, not a second imitation of it:

```powershell
cargo test --locked -p gge-gfx-d3d11 --test owned_lifecycle stress::actual_owned_hardware_repeated_resize_recipe_switch_and_retirement_stress -- --ignored --exact
```

This developer qualification requires an available hardware D3D11 driver and
the existing fixture's D3DCompile47, with no hardware-to-WARP fallback. Each
of the four actual selected devices must report the matching DXGI
`IDXGIAdapter1::GetDesc1` software flag, a nonzero hardware PCI vendor/device
pair, and native FL11.0/11.1. Its receipt includes four actual
`owned_lifecycle_stress_adapter` rows (ordinal, FL, vendor/device IDs,
software flag), followed by an actual stress summary only after successful
shutdown. No adapter LUID, identity pointer, local path or machine ID is
published. Capture exact source and executable SHA-256, driver, UTC and raw
output separately; a failure or absent row never proves completion.

The fixed plan reuses each generation for five real owner submissions: 100
total (50 OFF, 50 ON), 20 actual positive `ResizeBuffers` calls including 12
same-extent, four separate zero-layout suspensions with no zero-size native
resize, 20 retired arenas and actual stale/foreign/replay refusals. Native
canonical exported texture/SRV identity pairs and arena accounting stay stable
within each route/generation. The existing independent actual output/original
pixels, hidden backbuffer and sentinel D3D11 bindings/state are checked on each
submission. Temporary diagnostic readback and native setup are not a performance
measurement. The actual owner retirement requires zero tracked native
references/allocations/logical bytes and stale tickets, not proof that no
external COM clone or pending GPU work holds a backing. The fixture never calls
Present or launches GTA. Its cooperative 120 s limit is not a watchdog for
a hung driver. No peak VRAM, FPS, physical destruction/leak or game claim.

Separate existing explicit hardware gates remain for broader graphics
state/hazards:
`cargo test --locked -p gge-gfx-d3d11 --test pass_state hardware_graphics_state_restoration -- --ignored --exact`
and
`cargo test --locked -p gge-gfx-d3d11 --test post_state hardware_fl11_1_state_and_high_uav_slot -- --ignored --exact`.
Optional debug-layer/destruction-notifier evidence is distinct. The standalone
`owned_resource_qualification --hardware` format/view matrix and owned DXGI
memory-budget observation likewise establish different, limited native
observations. P01.4 must not be marked complete from this source, ordinary
WARP, or prior P01.3 hardware evidence alone.

API references: [OM render targets/UAVs](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-omsetrendertargetsandunorderedaccessviews), [CS UAV initial counts](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-cssetunorderedaccessviews), [CB1 ranges](https://learn.microsoft.com/en-us/windows/win32/api/d3d11_1/nf-d3d11_1-id3d11devicecontext1-vssetconstantbuffers1), [shared resource identity boundary](https://learn.microsoft.com/en-us/windows/win32/api/d3d11_1/nf-d3d11_1-id3d11device1-opensharedresource1).
