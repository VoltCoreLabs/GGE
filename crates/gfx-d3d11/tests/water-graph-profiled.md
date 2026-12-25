# G09 checked graph native profile companion (owned Windows x64 WARP)

The existing unprofiled water graph regression remains unchanged. The new
`actual_owned_profiled_water_graph_preserves_pixels_and_exact_single_marker`
test uses the exact same original compiled/reflected water shader, real separate
D32 surfaces/background and full independent f64 dual-ray and wetness oracle.
It checks each actual full image plus all hit/diagnostic layers at 16/32/64
steps. Expected hit classification covers every 160 known receivers. Actual
same-device distinct output and consumer textures are required. The consumer
CopyResource, Flush, native health check and raw readbacks are strictly outside
the graph pass and query interval; they prove the offscreen copied output, not
Present/real display or an owner runtime effect ACK.

The single exact marker key is G09 ordinal 0, on a private one-slot ring sealed
to the graph and context. Foreign graph/zero/stale submission, missing current
constants, wrong actual view and stale source refuse before query or dispatch;
sentinel pixels, state and pending slots remain exact. The first active frame
records an interval; the second really executes with the ring deliberately
full, without a new timing sample. After nonblocking bounded poll, the third
records its own interval. Actual calibrated results must match the captured
owner/frame and closed key, ordered aggregate/pass containment, one positive
frequency and independent integer nanosecond arithmetic. Invalid raw frame
calibration is discarded, never numeric. OFF returns the actual original
identity, no optional dispatch/query and no scratch mutation; the separate
consumer copy verifies original raw bits.

The normal test output prints actual checked raw marker rows with process-local
ring owner, submission, common frequency/ticks/nanoseconds or explicit
unavailable fields. Full and OFF never manufacture timing. At least one real
calibrated WARP bracket is required. This is native software-adapter test
evidence only, not hardware GPU cost/FPS, production effect or GTA V evidence.
No new shader, runtime mapping, shared dependencies, lock or workflow.
