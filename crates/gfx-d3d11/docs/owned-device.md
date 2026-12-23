# Owned device epochs (P01.4d)

`device_session::DeviceSession<R>` owns a D3D11 device it creates, its immediate
context and one renderer-owned resource set `R`. Create the empty session
without GPU work. On its render thread call `start_with(Driver::Hardware, ...)`
or explicitly choose WARP; the two are never silently substituted.

Every successful initialization returns an opaque process-local owner and
generation. Retain the ticket in queued renderer work and check it with
`with_current`. An old draw, resize/retire notification, or removal report cannot
touch a newly created device. If resources have their own surface generations
or frame/submission serials, keep checking those as well. A device epoch alone
does not say that a texture was written or a frame was presented.

| Situation | Result |
| --- | --- |
| New owner / explicit start | Uninitialized → Active only on successful native creation and resource initialization |
| Controlled retirement | Active → Suspended, drop owned renderer resources, immediate context and device; no global clear/flush |
| DXGI returns a device-family error | Compare the originating ticket, query GetDeviceRemovedReason, retire to Faulted; keep both reports separate |
| Ordinary HRESULT / positive occlusion status | Forward verbatim; do not retire |
| Resource initialization error or Rust panic | No new ticket; callback error is propagated; a panic still unwinds |
| Renderer work panics | Retire before resuming the unwind |
| Explicit recovery | Build an entirely new device and resource set; no automatic retry |
| Shutdown | Terminal and idempotent; all future starts refused |

`check_health` explicitly queries the owned device. Checking on a healthy
device is not a simulation of a driver reset. This scope does not make an
unowned cloned COM interface unusable, block on GPU work, or guarantee immediate
driver deallocation. A caller that clones objects must release its references;
an external binding may legitimately keep them alive.

Run `cargo test --locked -p gge-gfx-d3d11 --test device_epochs` for WARP state
and actual pixel checks. On a local Windows FL11 machine, `-- --include-ignored
--test-threads=1 --nocapture` also exercises hardware and native
`ID3DDestructionNotifier` where available. Fixtures use only their own devices:
they check content across three generations and actual old-device/texture
destruction after releasing an external reference. A deliberately supplied
loss HRESULT exercises forwarding and retirement on a healthy device; it is
**not** a real TDR, device-hung event, GTA capture or injected device removal.
No game files, windows or adapters are attached by this component.
