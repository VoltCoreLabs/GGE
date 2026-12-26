# Explicit standalone G10 material owner

Windows x64 only, separate from the ordinary harness and IPC peers.
The example consumes a complete validated **v2** preset JSON argument
(maximum existing codec bound, 16 KiB). Only the stored master and material
enable flags gate this real owned graph. The chart and light are explicit
owner constants: a 7×3 scene-linear chart, native D32 at a fixed metric
plane, actual normals, known material class/albedo, original direct/ambient
components and explicit thin-skin coefficients. Unknown and intentionally
invalid components must preserve the original. No class, strength, weather,
light or game input is inferred from a preset.

Build the existing one-program trusted development bundle offline using the
existing [material shader instructions](../../../../shaders/material/README.md).
The example only verifies the selected bundle and exact native SM5 reflection
(binding names/slots, 80-byte constant layout, thread shape); it never invokes
FXC or authenticates a publisher. On a Windows operator shell, with an existing
validated v2 document and trusted absolute material bundle:

```powershell
$preset = Get-Content -Raw -LiteralPath 'C:\owned\preset-v2.json'
cargo run --locked -p gge-test-harness --example owned_material_lighting -- --warp --preset-json "$preset" --material-bundle 'C:\owned\material-bundle' --inspect
```

Choose exactly one explicit `--warp` or `--hardware`. The real adapter's
software class must match; there is no silent fallback. The active path
qualifies actual distinct current native inputs, submits the existing checked
one-pass G10 graph with the exact current private MaterialConstants, and copies
the actual graph export into a separate same-format consumer before native
device health and the local accepted-work record. This is not GPU completion,
display or game/runtime ACK. OFF (master or material flag off) does not open
the optional bundle or create optional input/constant/shader/scratch resources:
the graph exports the exact original native texture to the distinct consumer,
zero optional dispatches/draws. No files are created.

Only explicit `--inspect` maps native staging readbacks after the consumer.
It checks exact authored current native sources and depth, the four actual
active output lanes against the existing independent f64 material oracle
including exact alpha/unqualified-original raw bits and positive dielectric,
metal and skin class witnesses; OFF requires exact original/consumer bytes.
The bounded diagnostic prints exactly 21 RGBA32F little-endian consumer
pixels (336 bytes) plus source/output hashes and positive class counts.
The final receipt reports actual adapter class, route, dispatch count and
verified shader digest, not FPS, physical performance, game capability or
production authority. The ordinary submission without `--inspect` does not
perform diagnostic staging/Map/readback.
