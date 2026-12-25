# Verify an existing owned profile snapshot matrix (Windows x64)

The optional native profile fixtures in [profile-capture.md](profile-capture.md)
write one new fixed 13-file directory under the explicitly supplied
`GGE_PROFILE_CAPTURE_PARENT`. The verifier never initiates capture and does not
write, repair, move or remove files. Run it against an **existing private**
matrix and the independently trusted exact development FXC bundle for that
effect (not a bundle selected by untrusted metadata):

```powershell
cargo run --locked -p gge-shader-pack --example profile_matrix_verify -- `
    --matrix C:\PrivateEvidence\g09-water-profile-matrix `
    --bundle C:\PrivateEvidence\ExactWaterDevelopmentBundle
```
Both directories must be absolute, existing and distinct ordinary local
directories. The shared native evidence reader pins the exact path/ancestor
and file handles, rejects reparse paths, alternative named streams, multiple
hard links, noncanonical names, and any extra/missing file. It bounds receipt,
manifest, raw images, BMPs, source packet and actual shader bytecode before
reading. The trusted bundle is verified by the original shader-pack loader;
all verified bytes must match its pinned files, and the captured manifest must
match the independently provided manifest exactly.

The strict recursive duplicate-refusing JSON parser validates the original
closed receipt. It compares all five supplied raw RGBA32F images and BMPs to
the original deterministic encoder, requires positive changed RGB for each
active final image and exact raw alpha, and recomputes all 12 payload hashes and
lengths. The final source packet has a fixed ordered role inventory derived
from each actual fixture: exact frame/camera header, lane widths, extent,
finite values and the actual effect-original bytes. Where the source is
literally the geometry original, both roles must match. Unknown, extra,
truncated or reordered roles are refused. Per-frame profile policies, exact
current/preceding geometry, every actual wire word against the fixed authored fixture settings (including
nonprofile radius/light/medium controls, exact reserved bits, effective fog and
wetness, temporal weight/lanes, quality and seed), dispatch bounds and
source/output hashes are compared
across the four modes. Equal controls must have identical reported results
(and actual saved final bytes); Natural contrast and fixed-mode semantics are
checked independently. The final chosen fixture frame/clock are fixed.

Earlier active frames are hashes and declared metadata only; earlier image
or source arrays are not available and not reconstructed. Nonrepresented
camera/clock fields are owner fixture declarations, not inferred from output.
This is strict **internal consistency** against one explicitly trusted source
bundle, not signed proof of GPU execution, provenance or truthful historical
metadata. The recorded executable hash and software adapter are declarations;
the verifier never launches a shader or consumes actual performance data.
It cannot establish physical GPU, FPS, game, production preset, video or
release acceptance. Use the existing native fixture and physical/game gates
for those outcomes. Input is expected to be private offline evidence, not a
hostile concurrently mutating namespace.

Portable tests exercise only in-memory synthetic format data for all nine
effects and adversarial rehashed packets/receipts, including equal-across-mode
impossible wire values. An independent pure host planner/encoder parity test
checks all 92 active frame wires; it uses only abstract test view IDs, not
native resources or execution receipts. Tests create no capture
files and make no native or visual claim. Actual native capture/verifier
execution on a supplied group remains a Windows operation.
