# Explicit owned G07 fog peer (development)

On Windows x64, prepare the **existing trusted** developer G07 SM5 bundle with
the actual Windows SDK FXC outside the native owner process:

```powershell
cargo run --locked -p gge-shader-pack -- build-fog-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/fog --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-fog-owned-lab --bundle <directory>
cargo run --locked -p gge-test-harness --example owned_fog_peer -- --warp --fog-bundle <absolute-directory>
# Or explicitly choose --hardware, without automatic fallback.
```

This separate opt-in peer verifies the existing pack layout and byte integrity,
not the issuer/authenticity of an arbitrary manifest. Use only a trusted
development bundle produced from the exact reviewed shader. No runtime FXC,
GTA directory, game process, HWND or external scene is loaded.

Connect the Manager to the existing exclusive same-user owned-harness
endpoint. It opens only after a genuine Original consumer submission. A v2
preset with Master and G07 enabled selects the real owned G07 pass; disable
either gate for exact Original. Preset weather, time and quality remain
requested settings, **not** this authored medium's source.

The fixed odd 5×3 HDR chart includes independent background and a front plane
with 0/0.5/1 coverage. The private owner writes current exact linear color and
mask data and really clears two distinct D32 depth-family DSVs to authored near
and far planes; the pass consumes their actual current native SRVs, not
inferred game depth. One existing checked G07 dispatch uses the actual typed
128-byte controls. Internal diagnostics are not exposed as game telemetry.
Only the exact selected linear HDR output is copied to a distinct same-format
consumer, with Flush and device health before accepted owner acknowledgement.

The independently authored virtual clock advances one second per accepted
frame (not elapsed wall time). Fixed midday solar, 32 steps, explicit density
scale 1 and light/projection never come from the requested preset. The first
two active frames use Clear. On the third, the existing planner starts a
four-virtual-second smooth transition toward Fog; midpoint and endpoint are
real shader inputs. OFF retires the committed medium, uses the current exact
Original with no optional producer uploads, depth clears, CB, dispatch or
diagnostic writes. Reactivation starts Clear again; the global virtual clock
never resets. Optional native allocations exist at setup because the peer can
toggle the effect later.

This is actual native command submission/consumer evidence only. No present,
physical FPS, game weather, HUD, GPU-memory residency or GTA compatibility is
claimed. The same 11 existing game capability rows remain unavailable/unapplied.
Explicit diagnostic readback may block and is never in the live loop.

The owner stops on Ctrl+C, after at most 1800 attempts or a 60-second cooperative
deadline; a blocking native call is not a hard-timeout promise. Only a
pre-native typed intent refusal retains prior accepted state. Native or owner
error is terminal. Endpoint shutdown precedes release; clean success checks
actual getter-only private arena retirement, not physical backing destruction.
