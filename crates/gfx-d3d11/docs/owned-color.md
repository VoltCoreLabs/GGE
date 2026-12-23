# Generation-checked offscreen color target (P01.4b)

`ColorSurfaceOwner` owns at most one texture and its matching RTV/SRV. The
supported profiles are one mip, single sample, RGBA8 UNORM or linear-capable
RGBA16F / RGBA32F. Formats describe storage only; the owner does not infer a
transfer function, pre-UI stage, history or game capability. The payload budget
limits logical bytes; it is not measured VRAM. A fixed per-instance nonce and
monotonic generation reject foreign or stale tickets, including resize A→B→A.

- Allocation passes no initial data to D3D11: pixel contents in each newly
  allocated generation are **undefined**. A ticket or view proves only resource
  identity, lifetime and declared format, never the validity of a rendered frame.
  Populate all pixels that will be read before shader reads or copies for readback.
  An unchanged configuration neither clears nor revalidates the old contents.
- The same active configuration is reused. Either zero dimension suspends.
  A changed descriptor first releases the owner's old views/texture. Oversize,
  budget, unsupported format, or device/COM allocation error leaves no active
  surface; previously published tickets cannot silently access a mismatched one.
- `invalidate_device` releases this owner's references; `rebind_device` explicitly
  starts again on an owned compatible device, without reusing handles. There is
  no polling for OS device loss, swapchain ownership, or automatic fallback.
- The owner does not take a device context, bind a view or clear anyone's state.
  Other users must unbind/release their own references. A retained external view
  correctly keeps its texture alive even after the owner's ticket is invalid.

Run the real owned-device WARP test and optionally an available hardware device:
```powershell
cargo test --locked -p gge-gfx-d3d11 --test owned_color
cargo test --locked -p gge-gfx-d3d11 --test owned_color hardware_resource -- --ignored
cargo test --locked -p gge-gfx-d3d11 --test owned_color actual_com_destructors -- --ignored
```

The tests inspect native descriptors, common resource identity and read back an
actual color texel in all three formats over 20 reconfigurations. The last,
optional test registers [destruction callbacks](https://learn.microsoft.com/en-us/windows/win32/api/d3dcommon/nn-d3dcommon-id3ddestructionotifier)
on an owned texture and both views and requires all three notifications after
the extra test reference is released and the host explicitly unbinds its own PS slot. It is not a two-hour leak test,
real device failure, or evidence about user game resources.
