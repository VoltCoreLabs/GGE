# One owned shared native geometry producer

`PassRecipe::SharedSurfaceGeometry(GraphicsRecipe)` is an additive,
explicit current fullscreen surface producer for the existing G02 AO,
G05 SSR and G03/G04 joint diffuse readers. It does not import, infer or
relabel any previously produced surface or game resource. A legitimate
serialized native owner must attest the actual trusted full-write shader,
forward perspective depth, fixed world/view convention and explicit material
and albedo meaning, just as for the existing owned geometry recipes.

Exactly five ordered native write ports and no read ports:

1. RTV0 RGBA32F world normal + validity.
2. RTV1 RGBA32F current UV motion/status.
3. RTV2 RGBA32F explicit reflection material (the existing reflection domain).
4. RTV3 RGBA32F explicit diffuse albedo (the existing diffuse domain).
5. DSV conventional forward D32 (typeless backing, actual R32_FLOAT SRV).

Single-sample, equal nonzero extent, maximum 4096 per side/262144 pixels.
Normal, reflection material, albedo and D32 use their exact distinct
`NextHistory` roles, each with a unique matching previous-history pair;
motion is retained/transient. No vertex SRV/CB reads, shader class instances
or samplers. The owner supplies the explicitly trusted pixel shader and
declared controls on the same legitimate device/context. This structural
recipe is not verification of arbitrary shader bytecode or inferred material
semantics. Existing native device, texture/view descriptor, canonical backing
and alias admission, short state-restoring fullscreen lease and full-write
contract remain authoritative.

Old AO, SSR and joint diffuse readers accept this exact shared producer as
an additional current writer without changing any of their old recipe ABI,
same-writer/source checks, resolve/composite contracts or history lineage.
An actual shared family uses the same logical and native current D32/normal
objects rather than separately rasterizing, copying or retagging them.
Old geometry recipes remain exactly valid as before. Existing warm-history
checks still apply; this companion qualifies only the current shared producer
and original gathers/traces, not new mixed warm history. The shared producer
is aggregate graph work, not attributed to an individual effect by assumption.

Private WARP fixture authored on the same known analytic floor/wall/sky chart:
one native fullscreen draw writes all five exact outputs, then the original
qualified AO gather, SSR trace and joint diffuse gather each read the same
current shared surface. The actual original HDR/direct/explicit sky source
textures are separate. Verify all native D32/MRT pixels, original reader
outputs and nonvacuous AO/reflection/bounce/sky/blocked samples, fail closed on
swapped material/albedo roles or even same-format aliased native backings,
preserve original source and actual OM/shader state, OFF no work. The
qualification graph exports **only the exact original input**, with three
independent internal reader results; no synthetic radiance composition,
retagging, IPC effect admission or applied-game claim.

The authored analytic pixel shader is test-only, with actual native signature
reflection. No new release shader ABI, runtime compiler, download or game
authority. This is a prerequisite for a future one-chain shared depth
hierarchy and combined owner; that integration still needs independent
typed all-effect controls, accepted source/quality combinations and actual
consumer boundaries. No new GPU timing, FPS, physical-memory or game claim.
