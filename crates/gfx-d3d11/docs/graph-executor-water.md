# G09 checked owned water/wetness graph (provisional)

This separate developer-owned graph path registers the **exact original**
approved shader source from G09 b4e22c52c9096e22b48236e5e5f4067198ddc847,
shaders/water/water_wetness_cs.hlsl. It is not game input acquisition, a
claim that GTA exposes these semantics, or a full P06.4 acceptance. Actual
Legacy admission, verified material masks, real visual/physical GPU timing,
and ordinary Windows CI are still separate. No previous shader programs,
graph recipes or portable domain constraints are weakened.

The closed WaterWetness recipe has fixed 8x8 groups and exact ordered ports:
t0 same current original linear scene, t1 explicit owned water/land surface
D32, t2 its normal, t3 material, t4 known diffuse, t5 independently qualified
native opaque background D32, t6 background normal, t7 background radiance.
u0 original-alpha linear scene output, u1 actual reflected hit diagnostics,
u2 actual transmitted hit diagnostics, u3 lane/factor/sample diagnostics.
Surface depth/normal and opaque background depth/normal/color have distinct
graph domains; all seven material/background/surface lanes are explicit
current owned input-only, diagnostics internal scratch/retained only, cannot
be exported, relabeled as history, or written/read through generic compute or
fullscreen recipes. The core plan rejects wrong type/samples/extent and
ambiguous backing; native graph admission additionally checks actual COM
device, texture/view descriptor and canonical identities. Exact semantic
producer provenance remains the trusted local owner obligation; a native
resource descriptor or COM shader is not bytecode authentication.

WaterConstants owns a private exact 96-byte DEFAULT b0 (no public raw CB
handle), actual canonical context/device, fixed graph epoch and extent. The
owner uploads the approved current Work constants between serialized graph
executions. Raw finite nonnegative/normal-or-zero guards, 16/32/64 plus fixed
five refinement, projection/unit sun/metric bounds, exact extent and reserved
bits mirror the source shader; both effective controls zero is the OFF plan.
Every failed/foreign/stale attempt invalidates prior uploaded proof. Exact
current submission/epoch upload and device health are required before the
native executor even admits any current resource bindings. This prevents
malformed extent or stale b0 from yielding an unwritten output falsely
attributed to a complete current pass. OFF-only registration and execution
requires no optional shader, control buffer or output arena. In a mixed
registered graph, setup may already hold preallocated control/arena state;
OFF submissions do not update/allocate/dispatch optional water work and export
the actual original identity. Explicit water/wetness software-lab dry-only
parameter anchor remains an upstream owner decision, not a GPU receipt.

Portable domain tests: cargo test -p gge-core --test water_plan.
Windows-only actual test: cargo test -p gge-gfx-d3d11 --test water_graph.
The latter compiles original HLSL using native strict D3DCompile/FXC and reflects
actual b0/vector fields/slots/group size. Creates distinct real D32-family
surface/background textures with typed SRV/DSV from an explicit authored
front-water plane and a separately known metric opaque plane (not game or
rasterization claim). Exact native source readback and independent analytic
plane-ray/Schlick/Snell/Beer-Lambert and wettable-component oracle across
16/32/64 verifies actual dual-hit coordinates and metric path bracket,
independent f64 bounded trace classifies **all 160** water receivers before
reading the shader diagnostic (54 hit /106 miss at 16/32, 58 hit /102 miss
at 64; zero near-boundary ambiguity for this declared chart), positive real
dual-hit and off-screen miss original, same-source rain
vs dry and wet-only matched lanes, malformed/unknown/raw inactive and alpha,
real stale/alias/foreign-view/invalid control refusal. Actual short native
PassScope state restored including touched high SRV/UAV slots, exact cold
and active OFF identity, retained scratch unchanged, expired arena ticket.
Readback is evidence outside dispatch, not GPU completion by CPU receipt.
Native execution remains pending Windows CI, no physical hardware or game
performance claim.

## Explicit detail/foam v2

The separate WaterDetailFoam recipe has the same private exact current 96B
upload and original eight source/four output roles, plus a ninth current owned
Rgba32Float input `WaterDetailFoam` (world optical normal and foam coverage).
It cannot coexist with an original WaterWetness recipe in one execution plan,
and the existing G09 profile schedule refuses this unregistered variant rather
than retagging it. Generic compute/fullscreen cannot access the input-only
detail role. OFF still exports only the actual original and performs no
optional work. The native graph fixture additionally verifies the real t8
binding/alias/stale refusal, raw-zero parity with the previous native shader,
actual qualified wave and foam responses and exact neutral invalid fallback.
