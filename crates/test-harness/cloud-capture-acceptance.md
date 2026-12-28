# Owned cloud light-cycle: verified WARP capture

This is an opt-in developer **harness capture**, not a game recording,
physical GPU benchmark, real-time FPS measurement, release installer or
certificate of visual acceptance. It assumes a trusted disposable hosted
runner, not a malicious concurrent same-user process or drive remapping. No GTA or other application's pixels
are acquired. The scene, 256 × 144 extent, 1800 scripted ticks and 30/1 Hz
content timeline are authored in GGE. The video contains 60 seconds of
scripted content; real capture wall time is different.

The separate manual main-only Windows workflow consumes the exact already
verified cloud-preview ZIP from the successful ordinary main Workspace run
of the same source revision. It never rebuilds the tested harness or shader
bundle. It builds only the existing read-only verifier and lossless preview
examples with the locked Rust 1.100.1 Windows x64 toolchain. A separate
PowerShell parser-only check runs before the script or API token step.
The exact ordinary pinned Rust wrapper verification prepares the fresh
runner; the script then independently requires the absolute versioned tools.
The capture is explicit WARP Balanced, using the existing light-cycle
export command. The workflow allows one attempt (no automatic retry),
bounds output and child timeouts, strips workflow command-file and token
environment variables from child processes, and checks at least 8 GiB
before tools build and 6 GiB free afterward. A live child is terminated
with its process tree on refusal; if an exited parent leaves a descendant
holding its pipes, the deadline still refuses the run with no upload and
hosted job cleanup remains responsible. This does not guarantee a tree
kill after parent exit. Individual phase maxima are subordinate to the
300-minute total job deadline, not additive time allowances. A hosted
WARP run may be slow or refused.
Actual native completion, full raw/PNG verification and independent AVI
readback all have to pass before upload. A deadline, error, inconsistent
inventory or partial capture produces no eligible artifact.

The lossless AVI 1.0 MPNG contains every actual original PNG packet
verbatim, including its alpha, without interpolation, external encoder,
sound or resampling. Use a player that supports PNG video in AVI; universal
player compatibility is not claimed. Independent visual review must still
look at the whole authored tour, camera cut, cloud movement, foreground
silhouettes, clear noon, cumulus, overcast, storm and sunset.

Exact closed artifact: cloud-light-cycle.avi, capture.csv, frames.csv,
gpu-queries.csv, complete.txt, manifest.json, provenance.json and this
README. The original complete receipt binds the three CSV hashes, and the
manifest is the captured verified bundle manifest. frames.csv retains
per-frame raw and PNG hashes and the authored/current native receipt data.
The full raw/PNG capture is checked twice in the private job, but the
duplicate 3600 frame files are not included here. This artifact permits
external packet/hash and raw timing receipt review, not external
re-verification of every discarded RGBA32F frame.

provenance.json binds the accepted source, exact ordinary artifact and
input member hashes, the separately built tool executables and every
published payload hash (excluding the provenance file itself). Its timing
summary uses only actual validated, integer-calibrated pass intervals
from this one WARP run: valid/unavailable/no-dispatch counts and per-pass
nearest-rank p50/p95/min/max. Missing measurements are never zero; no
cross-pass total, GPU speedup, physical hardware budget or FPS is inferred.
If either pass has no valid interval, the visual capture is still useful
but the timing criterion is not met. Human visual review and physical
quality/performance or Legacy integration requirements are separate.
