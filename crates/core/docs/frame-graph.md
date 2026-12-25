# Logical frame-graph compiler

`gge_core::frame_graph::compile` validates and schedules declarations **on the CPU**. Call it when constructing/changing a graph, not in every native draw. It creates no D3D11 resources or bindings, executes no shaders and does not prove a supported game stage or an FPS/VRAM benefit.

- Every read/write names an exact extent, sample count, typed storage family and semantic domain. There is no implicit resize, MSAA resolve or transfer conversion. Forward depth and reversed depth are distinct. Depth's D32_FLOAT DSV/R32_FLOAT SRV share the R32_TYPELESS storage family. Motion uses previous UV minus current UV (positive Y downward); it is not a colour resource.
- `Input` and `PreviousHistory` mean *already initialized and verified* by the native owner for this device, frame/submission, generation and extent; `ExternalOutput` is not initialized. Native views sharing a resource must use the same nonzero backing key; two distinct imported logical IDs with one key are conservatively rejected even for disjoint mips. Keys are not COM identity proofs. Allocation alone is not evidence that data are readable. The caller must separately validate topology, binding slots/subresources, device support and stage, and revalidate history after resize, mode changes, cuts or loss.
- Each selected write has one producer. No pass may read and write a resource in place. All selected reads/exports must be produced or imported. Data edges plus explicit dependencies determine the order. The smallest pass ID breaks ties. Reordered input slices produce the same successful plan. Structural typos also fail in inactive passes; producer coverage and cycles are checked for the **selected variant**. Validate every intended quality preset/variant before exposing it.
- Lifetimes are inclusive, with the index after the last pass reserved for export. A transient storage slot is only a **logical hint**; identical shape and strictly nonoverlapping intervals are required. No same-pass reuse; no reuse for external, retained, or history data. Physical reuse needs a backend proof, correct device/format/usage flags, synchronization/unbinding and a content-write covering all pixels to be read. Merely exporting a result does not transfer ownership or prove it is on screen.
- Limits: 128 resources, 64 passes, 32 combined ports/pass, 64 explicit dependencies/pass, 32 variant indices. Geometry or effect quality, lifetime budgets, backend memory usage and timing are separate deliverables.

`cargo run --locked -p gge-core --example plan_owned_preview -- --post` prints one scheduled pass for the owned linear-float to display-UNORM contract; `--off` exports the same linear scene input without a draw or a claim that it is encoded for display. This is a declaration example, not automated reflection or execution of the graphics preview. `cargo test --locked -p gge-core --test frame_graph` exercises ordering, alternatives, cycles, aliases, incompatible descriptors, exported values, transients, and bounds.

### Exact luminance meter resource domains (owned G01 precursor)

`LuminanceHistogram` is **not a texture**: the exact `R32Uint, 256×1,
1 sample` declaration identifies the 256-element typed R32_UINT buffer used by
our existing verified exposure DXBC. It is an internal, dedicated retained
resource overwritten each admitted frame, never a transient texture slot,
external backing, history link or export. `ExposureMeter` is the exact
R32G32B32A32 float4 1×1 texture carrying adapted EV, target EV, mean log
luminance and actual population; only explicit previous/next history roles can represent it, never generic
input, external output, transient scratch or retained texture. Width/height are not an implicit compute dispatch extent
for the histogram. Native guarded clear/dispatch is restricted to the explicitly qualified
G01 recipe; generic texture-only recipes refuse the histogram shape. No game inputs or timing claims. Separate `G01SceneDisplay` and
`G01HudDisplay` types are exact single-sample RGBA8 UNORM up to 4096 per side.
The current scene preview is retained/transient only (explicit diagnostic
export permitted); the HUD is current input only and cannot be exported or
become history. Native dedicated preview and HUD recipes additionally enforce
actual current histogram/meter ancestry and same HDR stream identity;
generic shader routes cannot consume the dedicated domains or meter. No
inference of game HUD, unknown source or product renderer authority.

`DiffuseAmbient`, `AmbientOcclusionFactor`, `MetricViewPosition` and
`AmbientOcclusionDiagnostic` are separate exact R32G32B32A32 float4 domains,
1 sample, at most 4096 per side/262144 total pixels. Ambient is an explicit
owned input (not inferred from scene color), metric/diagnostic are internal
transient or retained, and visibility is internal transient/retained or paired
history. Generic HDR and these domains cannot substitute for each other.
None may be exported as a display output or attached as an external output.
The pure compiler cannot prove that a color is valid ambient or that native
geometry was real; the exact guarded G02 recipe and trusted owner supply that
separate evidence. No game authority or actual timing is introduced.

The qualified SSR domain adds exact single-sample RGBA32F material, reflected
signal, discrete hit, and diagnostic shapes with at most 4096 per side and
262144 pixels. Material and hit are paired-history only, reflected signal is
internal scratch or paired history, and diagnostics are internal scratch only.
None may be exported, substituted for ordinary color or supplied as arbitrary
external input/output. This is a typed logical contract; it does not prove a
shader or the real scene/material meaning of its bytes.

The owned diffuse G03/G04 vocabulary keeps direct-only radiance and known sky
aperture as explicit input-only float4, albedo as paired history, and bounce
and skylight as **distinct** internal float4 scratch/history domains with
integer support counts. Gather and temporal diagnostic domains are mutually
distinct internal scratch. All these single-sample RGBA32F shapes are bounded
to at most 4096 per side/262144 pixels and are not exports, inferred scene
color, arbitrary external input/output or mutually interchangeable lanes.

The owned directional G06 contact-shadow vocabulary uses explicit known direct
component (W=0) input-only, receiver/caster mask and discrete blocker paired
history only, internal visibility/path scratch or history, and separate trace
and temporal diagnostic scratch-only. Exact single-sample RGBA32F shape bounds
are 4096 per side/262144 total. All are distinct from generic color and other
lighting/diagnostic formats and none can be exported or externally overwritten.

G10 owned material lighting uses distinct explicit forward-depth (R32 depth
family) and normal/class/albedo/old direct/ambient/skin (RGBA32F) input-only
semantic domains. The direct/ambient target contributions and diagnostic are
separate internal scratch-only float4 domains, never exports or arbitrary
external writes. Exact single sample and bounded 4096 per side/262144 total
are required. The original/composed color remains ordinary scene-linear.

The P06.1 owned cloud temporal domain uses explicit unit world ray + metric
first opaque distance as input-only RGBA32F; internal scatter/transmittance
is scratch or paired history, optical centroid/entry/exit/opaque geometry is
paired history only, fresh march color and temporal diagnostics are internal
scratch-only. Exact single sample, 4096 per side/262144 total, no generic
color retag, arbitrary external output or export of these internal domains.
