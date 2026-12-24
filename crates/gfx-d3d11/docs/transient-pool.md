# P02.1c: physical color scratch slots for the owned graph laboratory

This is a separate **owned D3D11 laboratory** increment, not a game hook,
general native scheduler, history allocator, production memory budget or FPS
claim.

## Setup admission

`CheckedTransientPlan` re-runs the pure compiler on the original declarations
and selected variant and compares the entire public `Compiled`. The latter
alone is not a trusted proof of a schedule. Unknown/forged passes, shapes,
lifetimes, slots and slot counts are refused. Only a selected
`Storage::Transient` assignment gets a scratch slot. Imports, previous/next
history, external outputs and retained resources are exclusively the caller's
separate resource owners; the pool does not accept or identify their native
backings. Exporting a scratch lease beyond the last pass is explicitly not
supported in this slice. Export to a dedicated non-transient resource instead.

At setup the native pool verifies the owned immediate FL11.0/11.1 context and
its exact device identity, checks the requested slot shapes and total logical
texel-byte budget before allocation, then creates **one** texture + SRV + RTV
per distinct compiled slot. Supported shapes here are single-sampled typed
RGBA8_UNORM, RGBA16_FLOAT and RGBA32_FLOAT, one mip and array slice, with no
UAV, CPU-access or sharing flags. Extent/format/domain come from the checked
plan and reuse requires the complete shape and strictly disjoint **inclusive**
lifetimes. Device format support and the actual created texture/view
descriptors and COM identities are checked. Depth, integer UAV, MSAA, implicit
resolves and transient exports are not implemented. Construction errors publish
no partial pool. Logical bytes are not driver allocation size or physical VRAM.

## Frame/pass loan

1. The serialized owner creates a pool for its current generation and keeps
   its ticket. Re-create on resize/change; explicitly retire on device fault.
   Off or a variant with no scratch slots does not admit a pool frame.
2. Admission requires that exact ticket, the caller's current generation, a
   fresh monotonically increasing submission and the same immediate context.
   It checks native device removal status. On successful admission/execution
   the pool creates no per-frame heap containers or GPU resources. It performs
   no bindings, draws, staging copies or readbacks; COM/getter costs are not measured.
3. For each pass, present its exact ID in compiled order and all declared
   scratch requests (read ports, then write ports) with their exact shapes.
   Refusal calls no callback and advances nothing. Read only the current
   initialized logical occupant; a new writer may use a dead slot but must
   overwrite it. A reader and a writer touching in the same pass never
   share the backing.
4. The callback receives borrowed, thread-affine views for that pass only.
   It must fully initialize every writer before returning success and must
   restore/unbind its own state (also on error or unwind). This is an
   explicitly unsafe owner contract: Rust references cannot prevent an
   independent COM clone or inspect actual writes. Old slot contents and
   caller-supplied evidence are not proof of new pixels. Neither the pool nor
   an accepted writer provides a general pipeline or alias guard.
5. Completion advances initialization for the declared writers. A callback
   error, unwind or abandoned/incomplete frame poisons this pool until the
   owner re-creates it; reusing the partially written generation is refused.
   Admission latches an unfinished frame until a successful full finish:
   forgetting the frame with safe Rust `mem::forget` cannot evade refusal,
   even when every pass callback has returned success. Completing a frame
   never exports a scratch view. Retirement releases only
   the pool's references, not external references or pending native commands;
   it never clears or flushes a host context.

## Independent tests

From the repository on Windows x64:

```powershell
cargo test --locked -p gge-core --test transient_plan
cargo test --locked -p gge-gfx-d3d11 --test transient_pool
```

The portable tests reject forged public compiler results, same-pass lifetime
aliasing, shape changes, import slots and scratch export, and check the empty
variant. The native tests use a fresh WARP device and two submissions. Four
logical color scratches use three actual native textures: A and C have the same
descriptor and dead/non-overlapping intervals, B overlaps, D has incompatible
extent. Exact canonical COM identity is read independently; separate native
imports/history/external/retained test resources never equal a pool slot.
The fixture overwrites different old poison colors with actual clears/copies
and independently reads each observable output, including row pitch. Wrong
pass/port/shape, foreign/stale admission, Off, budget/unsupported shape,
callback error, unwind, ordinary abandonment, forgotten frame loans and retirement are tested. The unrelated
OM binding and sentinel pixels are checked; the pool does not bind or draw.
Blocking staging copies in these tests are diagnostics only.

One small WARP fixture establishes neither physical GPU performance nor
complete R04/P02.1. No game, production scheduler, runtime history pool, resize
adapter, global resource residency allocation or physical memory claim follows
from these checks.
