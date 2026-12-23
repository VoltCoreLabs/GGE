# GGE D3D11 standalone harness

P01.1, standalone renderer increments: a process-owned Windows x64 feature-level 11.0+ device, immediate context and hidden HWND/DXGI swapchain. It opens no game, loads no mod and writes no files. The default exercise is a physical-driver request, **not** automatic fallback to software:

```powershell
cargo run --manifest-path crates/test-harness/Cargo.toml
cargo run --manifest-path crates/test-harness/Cargo.toml -- --warp
cargo test --manifest-path crates/test-harness/Cargo.toml
```

Each run renders two fixed 37×19 offscreen RGBA8 UNORM images using clears and a 5×3 GPU rectangle copy. The marker changes position, palette and alpha; the second reaches the lower right edge. All 1,406 pixels are read back and checked against the CPU fixture. Real row pitch is honored, padding is never read, and a mismatch, unsupported platform or device error exits nonzero. The receipt names the requested driver, observed adapter, software flag, selected feature level, debug-layer request and number of checked pixels. WARP is software correctness evidence only.

By default the second fixture creates a hidden nonactivating popup and a two-buffer flip-discard swapchain from the device's actual adapter. It validates every pixel of the initial backbuffer, issues Present, sets the real client area to 0×0, skips resize/render/present there and confirms the old DXGI extent. It restores to 83×41, drops previous views and output bindings before resizing, then checks every pixel of the newly acquired buffer against a different color. The two backbuffer readbacks cover 4,106 pixels in total. Present outcomes report accepted versus occluded; a hidden fixture cannot prove a frame was displayed. `--offscreen-only` explicitly skips this HWND test. A zero-sized hidden client is not an interactive minimize/Alt+Tab test.

Optional `--debug-layer` requires Windows Graphics Tools and requests a D3D11 debug device. Retained warning/error/corruption, any queue overflow, or a new storage-filter denial after the audit starts fails the run. The receipt separately reports messages denied during device creation, before the application could configure its own filter; their contents are unknown. Absence of the layer is not silently retried. The debug gate's negative test injects one warning into its own separate WARP queue: `cargo test -p gge-test-harness -- --ignored`. This is not a DXGI debug or live-object/leak audit. Readback uses a blocking staging map solely in this standalone fixture; don't use it in a runtime render loop.

There is not yet a geometric or animated scene, shader execution, frame-input capability report, benchmark, or proof of GTA integration. The fixture and its colors are original to GGE; the Windows bindings are from Microsoft's `windows` crate (MIT/Apache-2.0).

D3D11 API contracts: [device](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-d3d11createdevice), [copy](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-copyresource), [mapping and row pitch](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ns-d3d11-d3d11_mapped_subresource).
