# Owned D3D11 resource and state helpers (P01.4)

See [typed affected-state restoration and owned resource generations](docs/affected-state-and-resources.md) for `PassScope`, `OwnedResources`, native hazard admission, precise limits and Windows evidence gates. The earlier raster-region helper below remains a separate narrowly bounded operation, not the general pass API.

## Raster regions (P01.4a)

This crate provides one piece of a renderer state guard for an explicitly owned,
single-render-thread D3D11 immediate context at feature level 11.0 or above.
The region helper has no game discovery, adapter loader or graphics hook.

Attach a `RasterScope` to the controlled context once. For each pass, supply only
the viewport and/or scissor-rectangle lists the pass needs to replace. `None`
means leave that entire group alone, including any changes the callback makes;
`Some(&[])` means temporarily clear it. On return (including a callback error
or ordinary Rust unwinding), both counts and component values of the requested
groups are restored. The scope validates the full input before touching either
group. It uses bounded stack storage and no GPU wait/readback, heap allocation or
D3D multithread protection on its per-pass path; no speedup is claimed.

This does **not** save rasterizer state (including ScissorEnable) or IA, bindings,
OM, shaders or resources. It cannot undo process termination, device loss, or
writes from another thread. This is not a full pipeline guard or an in-game test.

From the workspace:

```powershell
cargo test --locked -p gge-gfx-d3d11 --test raster_restore
cargo test --locked -p gge-gfx-d3d11 --test raster_restore hardware_restores -- --ignored
```

The first command exercises a real WARP immediate context. The second explicitly
requires a physical GPU. The fixture checks actual D3D11 getter results using an
independent count-first read and exact component bits. No window is created.

See [generation-checked owned color surfaces](docs/owned-color.md) for the separate resource-lifecycle increment.

See [the fixed fullscreen post-state guard](docs/post-state.md) for a separate, bounded binding footprint and its native tests.

See [owned physical scratch slots](docs/transient-pool.md) for the separate
P02.1c laboratory pool and its Windows WARP identity/reuse/refusal tests.

See [the explicit owned final-color bridge](docs/owned-color-bridge.md) for the H0 borrowed-source OFF/reference-copy boundary, not a Legacy adapter.
