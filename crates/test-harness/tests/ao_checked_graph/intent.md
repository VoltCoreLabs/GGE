# Owned validated AO intent boundary (P04.1 / G02)

`cargo test --locked -p gge-test-harness --test ao_intent_policy --test ao_checked_graph`
(on Windows x64, with the actual SDK D3DCompiler) verifies the existing checked
AO graph with requested schema-v2 preset values. This is a private WARP fixture,
not a runtime/game adapter or an effect-availability receipt. The portable
`ao_intent_policy` target checks the same finite intent mapping independently.

- Master-off, AO-off and either signed zero select the exact original input,
  with no AO constants upload, geometry draw or compute dispatch. A positive
  `[0,1]` f64 request must have a positive normal binary32 representation; a
  request that rounds to zero or a binary32 subnormal refuses instead of
  pretending to execute a nonzero shader effect. Malformed or legacy documents
  are not accepted as v2 intent.
- The current native owner separately attests its explicit owned chart and
  projection, 1.4m radius, 0.04 angular bias and balanced 8x2 kernel. These are
  not inferred from global quality tier, other requests or GTA. The actual
  checked producer renders D32/normal/motion. We do not fabricate a native
  depth/input receipt before that producer executes. Current epoch, submission,
  actual device/context and original/ambient backing/view identity are checked.
- The existing typed 48-byte `ao::Frame::march_constants` encodes the exact
  selected strength. Each accepted active intent uses a cold native graph so
  previous-strength history cannot obscure the response. The existing independent
  all-pixel f64 geometry/gather/resolve/ambient oracle is parameterized by
  strength; the old native fixtures still use their original 0.9 value.
- Actual 0.25/0.75/1.0 strengths produce ordered, non-neutral ambient attenuation
  with unchanged alpha/support/diagnostics; equal strength under a different
  global tier gives identical raw output. Current stamped geometry is required;
  legacy, unrepresentable, missing, stale, invalid and foreign attempts refuse
  before optional work. OFF preserves the prior optional bytes and native state.
- A separate actual same-device consumer texture receives the sealed graph
  export via `CopyResource`, `Flush` and device-health check before local owner
  requested-config adoption. An injected pre-consumer failure after real optional
  output leaves the preceding consumer/config/revision intact and retires this
  fixture's ability to accept new work. These are not IPC or display ACKs.

No physical GPU, native game camera/geometry, timing, global quality tuning,
GTA availability or full-card acceptance is asserted by this fixture.
