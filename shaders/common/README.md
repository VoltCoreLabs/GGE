# Shared current metric depth hierarchy (owned D3D11)

Original GGE SM5 reference prepass for R04/G02/G03/G05. This is a reusable typed **owned** graph stage, not a GTA frame-input acquisition path, effect implementation or a GPU performance result. Existing full-resolution AO/SSR/GI paths are unchanged. Their reduced-resolution/Hi-Z consumers are separate work and must validate the exact current root depth lineage and camera convention before use.

## Layout and data

- Exact current single-sample, single-mip D32 family (`R32_TYPELESS` texture, `R32_FLOAT` SRV), conventional forward perspective, explicitly qualified near/far metres. No reversed-Z, MSAA, arbitrary game imports or inferred sky. The source can be an exact current Input or a current graph D32 producer, never PreviousHistory.
- Level 1 is ceil(width/2) × ceil(height/2); level `k` covers up to `2^k × 2^k` original pixels. Odd right and bottom edges count only real inbounds pixels. The caller requests a bounded nonempty prefix, at most 12 levels, ≤4096 source pixels per axis. Repeated 1×1 reduction is refused.
- Each distinct single-mip `R32G32B32A32_FLOAT` level contains `(minMetricZ, maxMetricZ, validPixelCount, inboundsPixelCount)`. Device depth `0 ≤ d < 1` is valid only when finite (negative nonzero binary32 values are rejected even under FTZ); metric Z is `near / (1 - d*(1 - near/far))`. Clear depth `1`, NaN/Inf or malformed depth is invalid, **not a known sky classification**. An all-invalid cell has canonical zero min/max/count and the true inbounds count. A reduction checks actual child counts/footprints and finite ordered intervals; malformed prior data leaves an invalid parent, not an invented surface. Both counts are exactly representable in binary32 (maximum 4096² = 2²⁴).
- `gge-core::frame_graph::depth_hierarchy::DepthHierarchyLayout` is the canonical checked shape/level/payload-byte calculation. For a full 1920×1080 ladder, excluding the existing D32, exact F4 payload is 11,060,832 bytes (~10.55 MiB). This is **logical descriptor payload**, not VRAM residency or driver overhead.

## Native graph contract

`Domain::MetricDepthRange` is internal Retained/Transient only: no import, history, external output or export; generic Compute/Fullscreen cannot relabel it. Register one `DepthHierarchySeed` and the requested contiguous chain of `DepthHierarchyReduce` recipes in an active checked plan; each reduction reads the actual preceding writer with the same private controls, level and source extent. All level textures are distinct ordinary arena allocations prepared at configure/rebind, no mutable mip views, implicit resource transitions, driver queries, additional per-frame allocation or readback. The graph's existing whole-resource identity, descriptor, epoch and alias guards remain authoritative. OFF uses the original bypass and no hierarchy upload/dispatch.

The `DepthHierarchyConstants` object is private to the actual immediate owner/generation; it creates one b0 per requested level at setup (seed DEFAULT, reducers IMMUTABLE). `GraphExecutor::prepare_depth_hierarchy(plan, epoch, submission, projection)` uploads only the seed's current near/far on the serialized owner thread. Exact graph-session, plan, root source and submission stamp is required; a different executor cannot take an already-owned stamp. Native loans and CPU frame must be admitted before it is consumed; a pre-admission loan refusal may retry the rightful stamp, an admitted failure cannot resurrect it. The owner still attests that the actual D32 producer uses the supplied camera convention. This is no native completion fence or Present/IPC ACK. No standalone per-effect marker is invented: hierarchy work belongs only to an actual supported aggregate graph scope as unattributed shared overhead.

ABI: each SM5 program uses t0, u0, b0 size 32, no samplers/class instances, 8×8×1 group. Seed b0 is FLOAT4 near/far/zeros at offset 0 + UINT4 original width/height/level1/zero at 16; reduce b0 is four reserved zero words + original width/height/current level/zero. No runtime shader compile.

## Offline build and verification

Use the existing pinned Windows SDK x64 `fxc.exe` with the developer-only fixed layout. From the repository:

```powershell
cargo run --locked --release -p gge-shader-pack -- build-depth-hierarchy-owned-lab --fxc <absolute SDK fxc.exe> --shaders <absolute shaders/common> --out <new bundle directory>
cargo run --locked --release -p gge-shader-pack -- verify-depth-hierarchy-owned-lab --bundle <bundle directory>
```

The fixed two-program layout uses the existing checked schema, SM5 DXBC and exact manifest/SHA checks (`verify_depth_hierarchy_bundle`). Only an explicitly trusted development owner supplies reviewed programs; a self-provided hash/manifest proves integrity, not authorship/publisher or arbitrary shader semantics. The existing SSR SDK/FXC fixture additionally requires actual two-program independent reflection; the existing owned native graph fixture adds an odd-edge WARP chain, independent direct-original-pixel metric/count oracle, prefix-only update, exact original OFF, stale/foreign/generic/alias refusals, untouched host state and source, and arena descriptor bytes. Staging/Map are test-only, outside normal graph work. Native Windows CI, physical comparison, reduced AO/SSR/GI consumers and actual GTA remain separate acceptance work.
