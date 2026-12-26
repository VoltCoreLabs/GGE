# G01 explicit owned 3D color LUT (provisional)

A bounded first-party, optional **display-linear Rec709** stage. The
caller must explicitly attest both the current post-tone-map, pre-transfer,
pre-HUD source and that the selected LUT was authored for this same
display-linear unit domain. A numeric .cube file does not establish a
transfer function, primaries, publisher trust or game source. No sRGB
decode/encode, scene tone mapping, exposure, grade parameters, game stage,
HUD or preset/UI fields are added by this stage. Existing G01 and grade
programs/ABI are unchanged; output remains explicitly linear, a later
display consumer must apply its one transfer.

## Strict bounded .cube subset
The parser consumes caller-provided bytes or an explicitly supplied bounded
reader, not paths, subprocesses or network locations. Maximum 4 MiB,
256 bytes per line, at most 36961 lines; ASCII printable, tabs and LF/CRLF.
Blank and full-line `#` comments allowed. Before any numeric grid data:
one canonical decimal `LUT_3D_SIZE N` (2–33), optional one bounded quoted
`TITLE` (label ignored, no escapes), optional exactly paired
`DOMAIN_MIN 0 0 0` and `DOMAIN_MAX 1 1 1` (implicit unit domain otherwise).
Header order among these is immaterial. Unknown/duplicate directives,
1D LUTs, mixed transforms, nonunit domains, inline comments, non-ASCII,
truncated/extra data and extra columns refuse.

Exactly N³ records of three ordinary finite decimal/scientific RGB values,
each token at most 32 bytes, explicit exponent in [-128,128]. Exact lexical
unit range is checked **before** binary32 rounding: tiny negative nonzero
and above-one text cannot round into a valid domain. Exact signed zeros
are canonical +0. GPU coefficients are the parsed binary32 representation
(very small positive values may underflow to +0 in that representation).
Domain directives require exact zero/one, not rounded near endpoints.
Red varies fastest, then green, then blue. Identity compares every
represented grid node's raw RGB bits to its corresponding normalized
coordinate, not a tolerance. OFF or exact identity (in explicitly
declared LUT space) returns the actual original without optional shader,
atlas, CB, sampler, scratch or dispatch.

## Real native atlas and shader
The closed development bundle `gge.d3d11.color-lut-owned-lab.v1` has one
SM5 8×8 program, t0 DisplayLinear, t1 LutAtlas, u0 LutLinear. No CB or
sampler. All F4, one mip/slice/sample. The native `ColorLutAtlas` validates
every actual canonical grid node, constructs private **immutable SRV-only**
D3D11 storage from that exact data, and refuses identity before allocation.
Atlas width N², height N, x=r+g*N, y=b, W reserved +0. The checked
DisplayLutAtlas role is input-only, never an export, renderer scratch or
generic source. Recipe registers the exact native texture and SRV,
actual device and graph epoch; another same-shaped atlas (even
identical numeric data) or stale loan refuses before frame admission.
The source is exact current `DisplayLinearRec709`; result is a separate
private current linear output, no in-place blend. Source/output dimensions
are 1–4096 and at most 262144 pixels.

Eight explicit indexed Loads and trilinear interpolation in R→G→B order
provide continuous interpolation within the bounded cube, with no atlas
cross-row sampling or unbounded loops; final numeric saturation protects
roundoff. Straight alpha is carried raw, not looked up. A malformed source
pixel is defensively copied unchanged (not declared valid). Wrong native
dimensions return without writes; checked atlas and recipe admission
guarantee the normal active full overwrite. No existing G01 timing marker
is assigned to this new recipe.

Offline Windows development:
```powershell
cargo run --locked -p gge-shader-pack -- build-color-lut-owned-lab --fxc <absolute SDK x64 fxc.exe> --shaders shaders/post --out <new-directory>
cargo run --locked -p gge-shader-pack -- verify-color-lut-owned-lab --bundle <directory>
```
The fixed manifest/hash verifies byte identity only. Existing native graph
test target reuses strict test-only SM5 compile, named bundle verification,
native exact reflection and the same owned chart, independent f64 eight-
corner interpolation of an asymmetric nonlinear authored LUT, distinct native
consumer CopyResource/Flush/health and all pixels/alpha plus wrong/stale
actual atlas and true original routes. No game, publisher, physical
performance/FPS or GPU-completion claim.
