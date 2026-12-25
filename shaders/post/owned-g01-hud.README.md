# Owned G01 stage-isolation laboratory (provisional P02.3)

This is a development-only **synthetic** D3D11 test, not a discovered GTA
render stage, retail G01 shader bundle, production graph executor or a game
performance/visual comparison. It adds two original SM5 pixel shaders and
native/pure tests without modifying the accepted `PreviewSdr` (#25),
`AutoExposure` (#35) or finite-highlight (#40) shader programs or manifests.

## Explicit stage/identity contract

The owned fullscreen GPU producer `PSOwnedG01Scene` writes a private
`R32G32B32A32_FLOAT` linear Rec.709 image. Its deterministic 8×3 chart moves
colored, dark, black and bright radiance strips using bounded lighting and
motion settings; straight alpha varies independently. It uses no HUD or
backbuffer input. Its 32-byte b0 contains a `uint4` (extent xy, strip shift,
reserved zero) and `float4` (intensity, three reserved zeros). Private producer
loans bind the exact current successful native submission, generation, frame,
resource, view format/base mip, authoritative synthetic camera clock/cut and stage;
old proof cannot borrow or retime a newer
render on the same live texture. Separate authored immutable HUD layers
contain explicit already-sRGB `R8G8B8A8_UNORM` UI codes with straight alpha.
They are stamped for the same frame and native submission by their own
producer, not sampled from or reconstructed out of an HDR image.

1. Existing verified `AutoExposure` consumes **only** the qualified pre-HUD
   HDR SRV, clears/reads its own histogram and resolves GPU exposure, then
   writes the existing neutral shoulder + single sRGB transfer into a distinct
   `R8G8B8A8_UNORM` scene-only target. Old state remains GPU-resident.
2. `PSOwnedHudComposite` receives t0 already-encoded scene-only SDR, t1
   already-encoded HUD, t2 actual current resolved exposure state (1×1 float4)
   and t3 current same-frame HDR. **t2/t3 are validity guards only**: a zero or
   invalid meter, malformed current HDR or mismatched dimensions cannot
   present stale scene pixels that the exposure PS discarded. They do not
   drive any HUD color calculation. All roles are distinct; actual canonical
   `IUnknown` identities, native view backing/format/mip/extent/device are
   checked before work, with actual mispaired native backing rejection.
3. For nontrivial HUD coverage, decode the two stored sRGB RGB colors into
   linear display light, composite straight-alpha source-over and encode the
   resulting display RGB once to a distinct non-sRGB `R8G8B8A8_UNORM` RTV.
   No hardware sRGB view or blend, no adaptation, grading or scene tone curve
   touches HUD color. Let `A = Ah + As(1−Ah)` and
   `C = (Ah·decode(HUD) + As(1−Ah)·decode(Scene))/A`; encode `C` and quantize
   alpha separately. Fully transparent HUD returns **exact scene bytes**
   including hidden scene RGB; opaque HUD returns **exact HUD bytes**;
   nonzero HUD over zero-alpha scene returns exact HUD RGB/alpha. Example:
   white at alpha128 over opaque black yields approximately code188, not the
   gamma-incorrect code128. Partial RGB tolerance ≤1 code; alpha exact.

The native owned session reserves strictly increasing submission IDs; duplicate,
retired generation and stale/overwritten source loans are refused before
metering or changing accepted scratch. Unknown/post-HUD HDR (even actual
synthetic bright UI pixels burned into a float texture), inconsistent HUD
proof, invalid backing/format/extent/alias and missing evidence never upgrade
stage trust. A newer unqualified attempt clears the previous exposure pairing
without GPU submission, so a valid recovery starts fresh. Master-off returns
actual upstream resource without allocating optional exposure/HUD targets or
submitting any post work. Proven already-display-referred content also returns
its exact original resource, ignoring stale optional HUD evidence: no second
transfer or re-composition. Existing upstream producer rendering/readback is
separate from the G01 work count.

## Actual Windows native regression entry point

```powershell
cargo test --locked -p gge-shader-pack --test g01_hud_policy
cargo test --locked -p gge-shader-pack --test d3d11_g01_hud -- --nocapture
```

The native test requires a genuine x64 Windows SDK FXC (explicit absolute
`GGE_FXC` override supported), compiles both new original programs twice with
`/Ges /WX /O3`, compares exact bytes and reflects resource bindings, stage,
constant sizes/field offsets/types. It launches an actual private WARP D3D11
context using the existing checked release-reference `AutoExposure` and
fullscreen VS. No new release DXBC is shipped and no runtime SDK use is
required by prior bundles. The shader sources/checked developer test are not
an authenticated release package. Every measured synthetic pixel is verified
against independent CPU f64 scene-only histogram/EV/SDR and source-over color,
with exact native endpoint codes and alpha. Paired same-camera/time/HDR
submissions change HUD pixels but require identical real HDR, histogram,
resolved state and scene-only SDR bytes, with a different actual final image.
The moving dark/bright scene exercises asymmetric exposure adaptation and cut
reset, stale proof and original bypass. Direct malformed GPU state/current HDR
witnesses use untouched-output sentinels. CPU staging maps are diagnostic
only; their values never feed exposure history or a render command.

**No GPU timing claimed.** P01.3 physical/query reporting and P02.1/P01.4 full
native graph/state prerequisites are still separate; no new profiler edge in
this lab. Full P02.3 remains unaccepted until actual Windows evidence, eligible
Legacy pre-UI/HUD source composition, measured hardware GPU cost and independent
matched visual comparisons meet the plan. No GTA installation or attached game
process is accessed by these tests.
