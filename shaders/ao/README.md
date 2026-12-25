# GGE metric AO — owned D3D11 reference lab
This is original SM5 code for a bounded, synthetic camera and explicitly known diffuse
ambient input. It is not a GTA V adapter, a shader injection route, or a claim that G02
is supported in a retail build. Neither world depth nor normals, motion, ambient lighting,
or pre-UI ownership can be inferred from an unknown intercepted texture.

## ABI and inputs
`gge.d3d11.ao-owned-lab.v1` is a distinct additive laboratory bundle with exactly three
compute programs (`cs_5_0`, 8×8 groups). Existing shader-pack layouts remain unchanged.
The private lab supports conventional D3D forward perspective, LESS testing and D32 depth
cleared to one, an R32_FLOAT SRV of that exact native backing, valid world normal XYZ
with alpha one, fixed shared world/view axes, static world geometry, and camera translation.
Reversed-Z, unknown projection, rotation, missing metric information, MSAA, unknown
view identity, and unknown ambient decomposition are not supported. Extent is bounded
by 4096 per side/262144 total pixels.

- `CSAoReconstruct`: b0 48 bytes = projection (near, far, tan half-FOV X/Y), metric
  radius (m), angular bias, strength, reserved zero, and extent/kernel uint4.
  Input depth t0, world normal t1; fresh visibility/support/valid/reserved u0 and
  reconstructed metric view XYZ/valid u1. The deterministic projected disk has
  4×2/8×2/8×4 taps (Low/Balanced/High; 8/16/32 fixed upper bounds). The normal-oriented
  angular weight and metric quadratic distance falloff are normalized by all taps, even
  where data is unavailable. Invalid samples/sky/backfaces, offscreen positions,
  same-pixel rounded taps, and large axial/depth discontinuities contribute nothing.
  Visibility is clamped to [0.35,1]. There is no random per-frame jitter, fabricated
  missing geometry or inference from nonlinear hardware depth differences.
- `CSAoTemporal`: b0 64 bytes = previous projection, current world origin + 0.75
  history weight, previous world origin + reserved zero, extent/history/reserved uint4.
  t0–t2 fresh factor, metric view position and current world normal; t3–t6 optional
  current previous-minus-current UV motion/status (valid=1, reason=4), previous resolved
  AO, actual previous D32 SRV and previous world normal. u0 resolution and u1
  diagnostic [history weight, prior pixel X, prior pixel Y, reason]. Reproject the
  actual reconstructed point, independently validate previous motion to within
  1/8 physical pixel and the same nearest prior pixel, compare metric depth
  (max(0.025m,2%)), normal cosine (>=0.92) and visibility disagreement (<=0.25),
  then clamp to the current same-surface 3×3 visibility neighborhood. No history
  from an unverified/missing/cut/gap/resize/stale/settings-changed/clock-jumped frame.
  Diagnostics 0–3 indicate no history/admission rejection; 4 is admitted history.
  Optional SRVs are unbound when history is unavailable. Sky is neutral. Only AO
  visibility is accumulated, never the scene color. Stored discrete binary32 admission
  gates use ordered arithmetic; the independent CPU metric/radiometric reference is f64.
- `CSAoAmbientComposite`: t0 actual original linear HDR, t1 *explicit* owned
  diffuse ambient contribution (RGB nonnegative no greater than original, W zero),
  t2 resolved factor, u0 distinct output. Subtract only ambient × (1−visibility).
  Preserve direct/emissive/other lighting and exact original alpha; invalid AO or
  ambient decomposition returns the original. Nonfinite/invalid original color is
  diagnostic zero, not a valid rendering result. Unknown inputs cannot be silently
  replaced with derived ambient.

The private host validates exact typed native resource/view identities, format, dimensions,
mips, sample count, current generation/frame/submission, and actual prior producer loan.
The last accepted AO predecessor retains canonical D32/normal COM references; equal frame
metadata from a different actual producer cannot authorize history. Different roles cannot alias. A stale/older callback refuses before optional work.
Master off/zero strength returns the original **actual native texture**, without allocating
or dispatching AO (existing upstream scene generation is independent). Invalid newer
settings refuse and invalidate previous AO; optional resources are retained, not used as
a valid current output. All rendering is on a serialized owned immediate context. No
claim is made about shared-game context restoration or game stage ownership.

## Verification
Build and verify in a Windows SDK environment (choose a new output directory):
```powershell
cargo run --locked -p gge-shader-pack -- build-ao-owned-lab --fxc 'C:\absolute\SDK\fxc.exe' --shaders shaders/ao --out target/ao-owned-new
cargo run --locked -p gge-shader-pack -- verify-ao-owned-lab --bundle target/ao-owned-new
cargo test --locked -p gge-shader-pack --test ao_policy --test ao_scene_policy
cargo test --locked -p gge-shader-pack --test d3d11_ao_owned -- --nocapture
```

The Windows fixture compiles the original DXBC twice with the actual SDK FXC using
strict SM5, validates exact manifest/files and D3DReflect variables/types/slot/group
metadata, and uses an actual WARP device. The previously accepted SurfaceMotion
programs rasterize four finite static metric world planes into actual D32 depth and
normal/motion MRTs. Independent ray-plane geometry verifies every observed pixel.
The three AO passes are genuine dispatches; every result pixel is compared to the
independent f64 reference, including contact darkening, far disconnected silhouette
and sky neutrality, translated history/rejection/disocclusion, stationary replay,
ambient-only composition and alpha. Additional direct malformed native inputs/wires,
prior rejects, dimension sentinel, view-backing mismatch and old/malformed callback
guards witness the fail-closed behavior. Direct shader dispatches under hostile inputs
are diagnostic evidence only; they are not accepted frames. Manifest hashes verify
the tested developer bytes, not a release signature or external authenticity.

This deterministic reference uses fixed tap counts, not measured frame-time budgets.
Native execution must be verified by Windows CI; physical GPU measurements, temporal
visual comparison, qualified real-game inputs/stage, actual render-graph/state integration
and end-user visual/FPS/quality validation remain separate prerequisites. No screenshots,
hardware measurements, gameplay or release bytecode are fabricated or shipped here.
