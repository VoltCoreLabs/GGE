# Q04 actual unsupported native input qualification (owned lab)

`cargo test --locked -p gge-gfx-d3d11 --test native_scope_admission`
is an ordinary authored Windows x64 WARP fixture, not a feature-level or
MSAA support extension.

* Actual private WARP FL10.0 immediate context refuses current PassScope,
  arena and checked GraphExecutor before mutation. Actual FL11.0 deferred
  context refuses PassScope/GraphExecutor independently; immediate context
  remains valid. Real OM/SRV/IA/viewport sentinel and independent pixels
  remain unchanged; rightful immediate exact original bypass is allowed on
  FL11.0, no draw/dispatch. No claim a resource arena depends on a deferred
  context (it is device-owned).
* Actual native 4× RGBA8 and D32 quality levels are queried and required for
  this fixture, not silently skipped. Actual distinct color and D32-family
  multisample texture/RTV/DSV/SRV descriptors and backing identity checked.
  Existing single-sample typed guard rejects actual MSAA color and depth
  targets before callbacks; exact native state and pixels/samples remain
  unchanged. A real compatible single-sample fullscreen draw using the
  same actual shaders proves a non-vacuous positive path.
* Exact logical four-sample graph plan refuses setup. Even a declared
  **single-sample** original with actual forged-in-metadata but real 4×
  Texture2DMS color/SRV refuses before frame admission; no work and rightful
  same submission actual single-sample original identity is admitted with
  zero optional dispatch/draw.
* Color ResolveSubresource/readback and explicit test-only actual 4-sample
  D32 SRV diagnostic compute shader observe exact fixture memory; this is
  independent native test evidence, not implicit production graph resolve,
  broad MSAA admission, physical GPU/VRAM or game support. No readback inside
  the active pass, no production changes. Native quality counts and bounded
  verified refusal summary reach ordinary CI stdout. No native run implied
  by cross-compilation, no physical performance or full Q04 acceptance.
