# P07.2: imported presentation-boundary arithmetic (provisional)

This pure Rust contract implements the numerical portion of Q01 in
[`docs/qa/acceptance.md`](../../../docs/qa/acceptance.md). It is **not a
recorder, evidence authentication, game benchmark or release qualification**.
There is no file I/O, automatic capture, renderer, game/ENB/loader access, or
new preset/catalogue policy.

The current owned native DXGI Present-call trace measures API-call boundaries,
not presentation/display boundaries. Its rows (including S_OK), WARP, owned
hardware lab and unknown sources are expressly **ineligible** for this
analyser's FPS/frametime metrics. Do not relabel them as Legacy presentations.
An external future qualified source must explicitly report Legacy presentation
boundaries with one monotonic clock and a complete capture. The type checks
necessary arithmetic conditions; it cannot establish that the source's claims
or a supplied cohort/receipt digest are authentic.

* Supply a caller-reported header with exact first anchor, final tick,
  interval count, clock identity/frequency (1..=1 GHz) and unique attempt
  receipt; raw consecutive sequence/tick/state rows in capture order. The
  report-local clock ID is not a persistent machine ID. The first anchor is
  **not** a frame. Exactly one more boundary than intervals is required, with
  every row presented in the same clock, increasing sequence by one and tick
  strictly, no missing/failed/occluded/unclassified boundary. Warmup 30–60s
  and continuous useful window 120–600s including exact bounds; max 10M
  intervals as in the provisional matched-profile contract. Reject before
  sort allocation for malformed/oversized input; no trimming, interpolation
  or discarding long frames. Failed/unsupported attempts have a typed reason
  and no numeric metrics. Raw input remains caller-owned.
* Every metric is a reduced exact nonnegative rational: duration/median/
  p95/p99/worst in nanoseconds, FPS in intervals/second, counts unitless.
  Median averages the middle pair for even counts; p95/p99 use nearest rank;
  1% Low FPS is inverse mean of the slowest `ceil(N/100)` intervals, not
  inverse p99 or mean instantaneous FPS. Counts >33ms and >50ms are strict
  integer cross-domain comparisons. No floating point or display rounding
  is used. Absolute ticks near u64::MAX and fractional nanoseconds do not
  lose precision.
* The complete report stores SHA-256 of a canonical typed sequence of clock
  frequency, interval count, sequence and tick values, after every row
  passes validation. A caller receipt/digest or this computed digest is
  **not** a file digest or authentication of an external recorder. Retagging
  exact boundaries with another report/clock label cannot form another
  independent complete run.
* Summarise only one declared matched condition/mode cohort, not pooled
  intervals across runs. Ordered attempts (max 16) must use distinct receipt
  and complete boundary digests. Preserve every failed attempt's identity
  and reason. Fewer than five independent complete reports yields no
  ranges. Otherwise provide min/median/max **of each metric across runs**,
  exactly, including even-run medians. No cross-mode ratio or ENB advantage
  is calculated here. No deletion/replacement of failed attempts.

The existing strict reported-profile comparison and the independent actual
owned benchmark/Present-call receipts are unchanged; any future collector
must supply real qualified input and bind it to a reviewed artifact, scene,
matched environment and complete Q01/Q02/Q03/Q04 evidence. All tests are
synthetic arithmetic/admission fixtures, not measured FPS or game results.
