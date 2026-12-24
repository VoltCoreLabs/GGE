# Owned D3D11 query ring (P01.3a)

The profiler records a calibrated **GPU** interval, not CPU wall time, present
frametime, FPS, shader speedup or an in-game baseline. Call it with a genuinely
owned, serialized immediate context. Create a fixed ring of 1–32 slots (three
COM queries per slot) on setup; sample at most once per host frame. The render
closure runs exactly once even when profiling skips a full ring or repeated/
older frame. Its error or unwind does not turn a partial pass into a valid time.

`poll_oldest()` tries one slot with at most three GetData(DONOTFLUSH) calls;
Pending gives no numbers and consumes no slot. No loop, flush, sleep, map,
CPU/GPU wait, per-frame allocation or hidden software fallback is in that path.
S_FALSE is not S_OK. A disjoint clock, zero frequency or reversed interval has
no duration. A driver failure quarantines the ring and reports how many
outstanding intervals were abandoned; recreate after a verified device change.
An application's render thread must not spin on Pending. Equal timestamps mean
below the clock's resolution and are retained as a zero tick interval.

The included **windowless test producer** clears its own RGBA8 512×512 target
16 times per frame. Its control path flushes explicitly *after* completing each
batch to submit the standalone workload, then drains with a bounded timeout. It
prints raw ticks, calibration and elapsed nanoseconds only for valid samples
(CSV; skipped/invalid rows have empty time fields; delivery order, key by frame).
It does not benchmark game work or subtract an Off/Vanilla baseline.

```powershell
cargo test --locked -p gge-profiler
cargo run --release --locked -p gge-profiler --example gpu_query_fixture -- --hardware
cargo run --release --locked -p gge-profiler --example gpu_query_fixture -- --warp
```

[GetData return codes](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-getdata),
[timestamp/disjoint semantics](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_query),
[DONOTFLUSH submission caveat](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_async_getdata_flag).
