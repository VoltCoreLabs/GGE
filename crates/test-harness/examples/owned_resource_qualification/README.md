# Owned native adapter/resource qualification (P01.1 / P01.4 / Q04 precursor)

This explicit standalone Windows x64 tool creates only its **own** actual
selected D3D11 device. It opens no game, process, imported resource or foreign
context and writes only raw stdout. Exactly one `--warp` or `--hardware`
choice, no driver fallback, no arbitrary descriptor arguments. The real
selected DXGI adapter flags, software bit, FL11.0/11.1 and PCI descriptor
vendor/device IDs must be consistent. These are native resource capability
observations, **not game input/effect availability, physical VRAM, timing,
FPS, memory residency, GPU execution or driver-wide live-object/leak results**.

```powershell
cargo run --release --locked -p gge-test-harness --example owned_resource_qualification -- --warp
cargo run --release --locked -p gge-test-harness --example owned_resource_qualification -- --hardware
cargo test --locked -p gge-test-harness --example owned_resource_qualification
```

The fixed v1 matrix contains 28 small resource cases, independent of user/game
configuration: seven typed texture formats × three color/storage roles at
8×4, two explicit typeless-depth families, one 64-byte constant buffer and four
16×16-byte structured-buffer roles (read-only, read-write, append, counter).
It is a finite qualification matrix, not an assertion that all future arena
variants, other formats/MSAA/mips, sharing/tiled resources, or shaders work.
The required baseline in this lab is RGBA8 color, D32 depth, constants and a
read-write structured buffer. No rendering, dispatch, CPU/GPU data readback,
allocation pressure/residency manipulation or asynchronous queries occur.

Each texture/depth row independently observes actual native raw
`CheckFormatSupport` HRESULT and flags for its exact typed/backing/view
format(s), plus the required bits for the existing arena. `S_OK` alone admits
flags; negative or unexpected positive status is recorded but flags remain
blank/unreported. Actual `CheckFeatureSupport(D3D11_OPTIONS)` raw HRESULT and
three option flags use the same rule. A raw unreported required format probe
prevents that row's allocation attempt. Constant/structured buffer rows mark
format bits not applicable, not fake `DXGI_FORMAT_UNKNOWN` support. Advertised
bits are **separate** from actual qualification. If required advertised bits
are missing, the real arena still independently validates and can issue its
actual typed unsupported-format refusal (not a fabricated Create call).
An advertised-supported allocation can also actually fail; raw arena error or
native HRESULT is retained rather than optimistic success. No arbitrary
positive status is silently interpreted as success.

For each attempted eligible case the existing checked arena creates real
small native resources/view objects with its own bounded logical budget.
Independent native getters verify the actual resource descriptor, view
format/dimension/subresource/element range or append/counter flags, canonical
IUnknown backing/view and actual device identity. Native owner allocations,
explicit resource/view reference counts, and checked logical bytes are
reported **only when the actual creation/descriptor/view witness succeeds**.
After each case, explicit owner suspension must leave no active arena, zero
tracked owner allocation/reference/logical-byte counts and stale previous
resource tickets. This is owner accounting only, not a physical VRAM or leak
measurement. No actual shader execution or effects are inferred from creation.
Actual device-health observation can retire the device and stop; no induced
TDR or reconnection. Every planned row appears, including unreported/unsupported
and not attempted after failure or cooperative deadline. A hung native API
still needs an external watchdog.

The qualification exits zero only after the fixed bounded matrix completes,
its required baseline actually verifies, options were reported, optional
unsupported rows are explicit and consistent with missing advertised bits, and
no inconsistent/unreported/native failure, loss or unknown retirement remains.
An incomplete or inconsistent actual report is emitted with nonzero exit;
setup failure before a native device/arena receipt exits nonzero. The raw
observations remain useful even if a particular optional case fails. Keep
source and build hashes, actual driver/host and UTC separately; no adapter LUID,
user path, machine identifier or guessed memory size in CSV.

Portable tests use synthetic contract-only records, never native measurements.
The ordinary Windows WARP test requires actual native baseline creation/view
and owner retirement, checks all raw flags/status rows and independently
validates the reported count/shape arithmetic. Optional actual refusals remain
explicit (test success does not claim that every optional format qualified).
It emits actual raw CSV directly to CI. Native Windows execution and future
physical/hardware and authorized Legacy capability gates remain separate;
cross-target compilation alone is not native execution.
