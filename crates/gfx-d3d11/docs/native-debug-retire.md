# Optional debug WARP repeated resource retirement (Q04 lab)

This is an additional opt-in native witness, not a change to ordinary test
acceptance:

```powershell
cargo test --locked -p gge-gfx-d3d11 --test debug_retire -- --ignored --nocapture
```

It requires actual Windows Graphics Tools (D3D11 debug layer) and
`ID3DDestructionNotifier` support on every monitored native object. It does
not fall back to a non-debug device or count unsupported registration as
success. Six genuine FL11.0 WARP generations allocate a small typed
RGBA32F color/storage texture with SRV/RTV/UAV, D32 depth texture with SRV/DSV,
and a constant buffer. They issue real private native clears and CB uploads.

Each generation registers eight separate callbacks before work; every
callback has its own process-lifetime atomic counter (48 registrations total).
The arena suspends, old tickets refuse, and its own allocation/reference/byte
counts become zero. An intentionally retained SRV and actual bound native
view independently demonstrate that the backing resource is **not** destroyed
while other legitimate references remain. The test removes that exact owned
binding and clone and requires each native callback exactly once, with bounded
fixture-only Flush/poll between generations. Actual debug InfoQueue warning,
error, corruption or message-limit discard refuses. Unrelated IA topology
remains unchanged. The deadline bounds cooperation, not duration of individual
driver calls.

This is optional because the debug layer/notifier is not guaranteed in ordinary
Windows CI. No native execution is implied by cross-compilation, and the
test proves only lifetime observations of the specific registered objects on
that runtime, not absence of all driver leaks, physical VRAM usage, hardware
performance or GTA compatibility. Production retirement remains nonblocking
and does not clear unrelated bindings.
