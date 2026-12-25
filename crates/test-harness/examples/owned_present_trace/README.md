# Owned DXGI Present-call trace (P01.3 / Q01 precursor)

This explicit standalone Windows x64 example creates its **own** qualified
D3D11 device, immediate context and hidden nonactivating popup/flip-discard
swapchain. It opens no game or external window/process, never attaches to a
foreign device and writes only raw stdout. Exactly one driver choice, no
hardware→software fallback. Actual selected DXGI software flag and FL11.0/11.1
must match the choice. This is diagnostic code, **not displayed frame timing,
FPS, 1% Low, an optimization or Legacy/game benchmark**.

```powershell
cargo run --release --locked -p gge-test-harness --example owned_present_trace -- --warp
cargo run --release --locked -p gge-test-harness --example owned_present_trace -- --hardware
cargo test --locked -p gge-test-harness --example owned_present_trace
```

The fixed bounded sequence plans 12 actual `Present(0,0)` calls in three
four-frame blocks: initial 37×19; actual same-size resize creating a new trace
generation; then an actual zero client/no-layout suspension (skip Present and
ResizeBuffers, which would auto-size at zero), and actual positive 83×41
resize/new generation. Every attempted Present is preceded by native clear and
full independent RGBA8 backbuffer readback verifying its color and independent
real IA topology/RS viewport state. All temporary staging/backbuffer/view refs
are released before Present/ResizeBuffers. Separate actual device health/state
is checked after accepted/occluded calls. Native readback is diagnostic only,
not a runtime render path or a performance test. The cooperative 60 s deadline
is checked between calls; an external watchdog remains necessary for a hung
native driver.

The exact current extent/owner/generation/event reservation is admitted before
any native preparation; failed preparation retires without inventing a Present
call. Resize/suspend likewise pre-admit current native extent and stopped state.
The reservation is completed only with the
**actual raw DXGI HRESULT** and two `Instant` samples immediately before/after
the actual call. `S_OK` means the API accepted that call, not that a physical
frame was displayed. `DXGI_STATUS_OCCLUDED` is a real legitimate hidden-window
result, not an accepted call or fabricated timing success. Negative native
HRESULT or an unrecognized positive status is recorded with its actual code,
then stops. A bad monotonic sample likewise retains the actual status but
cannot yield a duration or adjacency interval. CPU `cpu_present_call_ns` is
only the measured synchronous call interval, not GPU duration/completion. The
optional `adjacent_accepted_call_start_interval_ns` is only the difference
between immediately consecutive actual accepted **call start** timestamps in
the same trace generation, with valid clock samples. Occlusion, failed or
unexpected status, suspended or resized surface, invalid clock and incomplete
run break that continuity; preceding valid adjacencies remain raw evidence,
never interpolated across missing calls. No synthetic zero or cross-gap interpolation.
Readback/native preparation between calls influences this diagnostic interval.
It is not a displayed/presented frametime metric. No FPS/percentile aggregation.

Each ordered event row preserves actual attempt/extent/generation, status,
validity/timestamps or blanks; resize uses the real raw native HRESULT (not
`Result<()>`'s positive-status collapse) and separately observed actual chain
extent, advances generation only on S_OK and exact requested positive extent.
Failed/unexpected/mismatched resize stops without relabelling old generation.
Zero suspend has no native Present/resize HRESULT. The planned and actual
attempt counts are retained for incomplete runs; no invented calls. A setup
failure before trace creation exits nonzero; an incomplete actual trace emits
available rows then exits nonzero. A complete run accepts a mixture of S_OK
and occluded without pretending every call was displayed. Raw output contains
no paths, LUID, user data or guessed adapter memory. Record actual source and
build SHA, driver/host separately if retaining a receipt.

The portable tests are synthetic ledger/clock contract checks only. Two
ordinary Windows WARP tests use actual native calls: the full sequence can
legitimately be wholly occluded (no adjacent interval required), and an
actual held backbuffer reference causes native `ResizeBuffers` refusal,
preserving the old extent and stopping future Present admission. Actual raw
rows are printed via locked stdout in CI, with independent status/timestamp
arithmetic assertions. Windows cross-target lint/compile alone does not prove
these tests ran. Physical/display timing and authorized game Q01 acceptance
remain separate.
