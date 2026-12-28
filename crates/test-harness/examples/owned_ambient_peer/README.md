# Explicit owned G04 hemisphere ambient peer (development)

On Windows x64, prepare the **existing trusted** G04 development bundle with
the actual Windows SDK FXC outside the native owner:

```powershell
cargo run --locked -p gge-shader-pack -- build-hemisphere-ambient-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/gi --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-hemisphere-ambient-owned-lab --bundle <directory>
cargo run --locked -p gge-test-harness --example owned_ambient_peer -- --warp --ambient-bundle <absolute-directory>
# Or explicitly choose --hardware, without automatic fallback.
```

This separate opt-in peer internally verifies the existing bundle layout and
byte integrity before native setup. Use only a trusted actual SDK build of the
unchanged reviewed shader; a self-authored manifest does not prove its issuer.
No runtime FXC, game directory, HWND or imported scene is used.

Connect the Manager to the existing exclusive same-user owned-harness
endpoint. It opens only after a real Original consumer submission. A v2 preset
with Master and G04 Skylight enabled selects the analytical hemisphere ambient
replacement; disable either gate for exact Original. G03/SSGI, AO, material
lighting, other effects and quality settings cannot select this route or
supply any source authority. This is a separate G04 approach, not the existing
joint G03/G04 gather and not a composition on top of it.

The private fixed 5×3 HDR scene includes an explicitly authored nonambient
residual and its actual prior additive ambient component. The original is
their exact sum, not an observed image whose ambient contribution is guessed.
The owner really clears a current D32 plane and writes distinct current color,
normal (three facing receiver classes), albedo, prior component and explicitly
authored normal-specific upper/lower cosine-weighted irradiance visibility.
Visibility does not come from reconstructed depth or prior AO. The existing
planner and 80-byte constant upload bind the exact current six canonical
native input identities. One checked native compute dispatch replaces only
the proven ambient component with the fixed upper/lower Lambert contribution
at strength 0.75. No previous history or second effect is used.

After the actual selected output is copied to the distinct same-format HDR
consumer, Flush/health precede planner commit and RuntimeOwner acknowledgement.
OFF retires the committed work and copies the exact current Original, without
optional source uploads, native depth clear, CB, dispatch or diagnostic writes.
Optional allocations exist at setup because the peer can toggle later.
Explicit diagnostic readback may block and never happens in the live loop.

The peer stops on Ctrl+C, after at most 1800 attempts or a 60-second cooperative
deadline; a blocking native call is not a hard-timeout promise. Only a
pre-native typed intent refusal retains prior accepted state. Native or owner
error is terminal. Endpoint shutdown precedes release; clean success checks
actual getter-only private arena retirement. These are command-submission
boundaries, not completed GPU time, physical memory, FPS or scanout. All 11
game capability rows remain unavailable/unapplied; no game or GTA claim.
