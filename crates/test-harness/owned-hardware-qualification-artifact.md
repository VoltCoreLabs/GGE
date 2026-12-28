# Owned D3D11 physical hardware qualification candidate (P01.4)

This is an **unsigned developer laboratory ZIP**, not an installer or a game
mod. It contains four exact Windows x64 binaries built from the accepted
main-push source by the pinned Rust/Cargo toolchain, one explicitly invoked
PowerShell runner, this README (with dependency notices), and a closed
SHA-256 inventory. The ordinary main CI still uses its existing native WARP
gates; it never runs the hardware tests. Actual Workflow checks 1–25 are unchanged, as are the cloud preview
prepare/upload steps 26–27. The hardware preparation/upload are steps 28–29
and run only on a successful Windows main push; PR jobs skip 26–29. On main,
all 29 actual checks and ordinary post steps must succeed before the new
artifact is considered available. Artifact creation is not physical
evidence. The archive is not a signed release and its own manifest is an
integrity check, not publisher authentication. Check the trusted repository,
successful main run, artifact/source identity, and independently supplied
archive digest before extracting or running it.

## Manual run on your hardware

Use a normal x64 Windows desktop session on a local fixed drive, a real D3D11
hardware driver supporting feature level 11.1 for the two state checks, and
inbox Windows PowerShell 5.1 or later (x64). Native D3D11/Fxc runtime and MSVC
runtime must already be available; no Rust, Cargo or Windows SDK is required
to run these prebuilt files. No install or elevation. Close irrelevant GPU
work yourself if desired; the runner never changes other applications,
driver settings or game files. It does not open or modify GTA, ENB, profiles,
installer state or an external HWND. Do not copy the bundle into a game
directory.

Extract the exact seven-file inventory into a trusted new local directory;
do not add other files or allow concurrent edits. From that directory,
explicitly run:

    powershell.exe -NoProfile -File .\run-owned-hardware-qualification.ps1 -Hardware -OutputDirectory "C:\GGE-Lab\hardware-receipts"

Choose your own **new absolute directory** on a local fixed drive below an
existing ordinary parent; the example parent must already exist. The output
must be outside the physical bundle. The runner resolves held ordinary directory
handles to normalized volume-GUID paths and independent file IDs before creating
one new directory. Ambiguous/unsupported identity or alias resolution stops
without executing checks; no cleanup/deletion of a refused destination. No
reparse points, wildcard paths, overwrite or automatic upload. If the unsigned script is refused by your system policy,
stop; do not disable OS security policies. Review the four exact commands
below instead and run only if you choose to trust the artifact; manual
execution does not establish the runner's additional closed-receipt checks.

The runner independently verifies the exact bundle manifest, file sizes,
SHA-256 and executable PE32+ x64 identities before use, then serially invokes:

    owned_lifecycle.exe --ignored --exact stress::actual_owned_hardware_repeated_resize_recipe_switch_and_retirement_stress --nocapture --test-threads=1
    pass_state.exe --ignored --exact hardware_graphics_state_restoration --nocapture --test-threads=1
    post_state.exe --ignored --exact hardware_fl11_1_state_and_high_uav_slot --nocapture --test-threads=1
    owned_resource_qualification.exe --hardware

The first is the existing physical four-device / 20-actual-resize /
100-submission native stress workload. The next two are the actual existing
FL11.1 state restoration/hazard witnesses. The last is the existing
28-row typed resource allocation/descriptor/view/retirement matrix, not a
rendering workload. Optional unsupported formats remain explicit when their
reported native bits are absent, never relabelled verified creation. The
runner checks the raw ordered cases, actual independent native receipt/counts,
resource bytes and owner references, required baseline, hardware software
flag and adapter identity; no simulated data or replacement test logic.
Four stress adapter PCI rows and the matrix PCI identifiers must agree for
a completed local candidate. The separate state fixtures select real hardware
FL11.1 but do not emit independently identified adapter IDs: their test
success does not prove that the process used the same particular GPU.

The runner sets finite own-child watchdogs (150/120/120/60 seconds) and bounded
stdout/stderr collection. It stops on the first failure, invalid receipt,
timeout, unsupported required capability, source-bundle drift, or mismatched
hardware identities. No retry/fallback. Only its own child is terminated on a
watchdog, not unrelated processes. The native tests themselves have their
existing bounded/cooperative checks; an OS/driver call may hang. If a child
does not terminate, stop and inspect your own machine rather than retrying.
The native OS/driver can make normal system-level cache updates; the runner
itself only writes new local result files in the chosen output directory.

## Evidence boundary

On a successful local run, the selected raw test stdout files, exact resource
CSV, and summary.json are in the new output directory. Failed runs may retain
previous safe receipts plus a closed failure summary, never a positive
completion. Unknown stderr/panic text, paths, machine identifiers,
environment, account data and screenshots are not copied into the report.
No data is automatically uploaded. Review the files before sharing;
independently provide GPU/driver version if relevant. Keep the source,
archive and binary hashes with the report.

A completed local result is a **candidate physical owned-lab observation**,
subject to independent verification. It is not game integration, GPU timing,
FPS, DXGI Present/scanout, VRAM residency, driver-wide COM leak proof, or full
P01.4/P02 acceptance. Neither a CI ZIP nor a synthetic/self-authenticated
receipt closes P01.4. No GTA Story Mode/Legacy adapter authority follows.
