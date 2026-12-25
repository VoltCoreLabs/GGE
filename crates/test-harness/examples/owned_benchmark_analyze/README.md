# Offline paired receipt audit (P07.2 precursor)

The analyzer reads **one imported, unauthenticated** `owned_benchmark` v1 CSV
from standard input. It never acquires a device, launches a process, opens a
user path, connects to a network, or calls the game. It validates whether the
bytes are consistent with the owned laboratory report contract; this does not
establish that they came from the tested executable or even real measurements.
Keep the original report, stderr, source/build hashes, host/driver and UTC
separately. Do not mix multiple runs or overwrite source files. The analyzer
output is a secondary qualification worksheet, not the original raw data.

Windows x64, for an explicitly collected report (use raw ASCII bytes, not a
UTF-16 PowerShell 5 `>` transform; `cmd /d /c` can redirect a native executable):

```powershell
cargo build --release --locked -p gge-test-harness --example owned_benchmark --example owned_benchmark_analyze
cmd /d /c "target\release\examples\owned_benchmark.exe --warp --pairs 4 > run.csv"
# Retain the producer exit code and its stderr independently.
cmd /d /c "target\release\examples\owned_benchmark_analyze.exe < run.csv > paired.csv"
cargo test --locked -p gge-test-harness --example owned_benchmark_analyze
```

Use a new private output location for each run. The parser accepts the exact
closed ASCII v1 header, uniform LF or CRLF and final newline, ≤256 KiB,
≤128 measured rows, ≤1024 bytes/line, 36 bounded fields, and no unknown fields,
quotes, mixed metadata, duplicate/missing/reordered rows or partial schedules.
It checks the independent AB/BA sequence, same exact scene/patch and optional
draw count, canonical numbers, submitted-prefix/stop/postflight consistency,
raw query statuses/retired suffix and complete denominator. For normal
after-each polling, a full ring requires at least the requested slots in
reported Pending observations, and a retired outstanding suffix requires at
least its row count; the deliberate drain-only fixture is exempt. These are
necessary structural bounds, not reconstruction or authentication of polls. Every valid
calibrated interval is recomputed using integer
`floor((end_ticks - start_ticks) * 1_000_000_000 / frequency)`; any calibrated
payload on a nonnumeric/unacknowledged row refuses. A failed parse writes no
partial qualified rows.

Every planned pair remains in the output, including missing/invalid/unattempted
rows and both mode-specific raw timestamps/frequency, CPU-submit values and
reasons. Only a source **declaring** a complete acknowledged run, positive
postflight, standard eight-slot per-submission poll schedule, and **both** valid
calibrated intervals in that pair has a signed `reference_minus_off_gpu_ns`
(arithmetic difference of the two integer-calibrated intervals). Missing rows
remain blank rather than zero. Incomplete runs and deliberate drain-only
saturation fixtures emit all paired rows but no arithmetic delta, even when
some intervals were valid. WARP results are labeled software-lab arithmetic;
`hardware_labelled_arithmetic` is explicitly an unverified source label, not a
verified physical adapter. Declared raw valid-pair count is independently
checked, denominator and eligible count are printed and repeated alongside
every row. No trimming, reordering to cherry-pick, mean, speedup ratio, FPS,
1% Low, game effect cost, benchmark PASS, or ENB/Legacy extrapolation. A raw
paired GPU difference includes workload/clock/scheduling variation and is not
proof of improvement or isolated effect cost.

Exit 0: structurally valid with ≥1 eligible arithmetic pair; exit 2: valid
report without eligible arithmetic (including incomplete or diagnostic fixture);
exit 1: malformed input or I/O error. Neither exit 0 nor synthetic tests prove
actual native or game measurements. The portable tests intentionally use
fabricated schema/calibration inputs, not performance results. The two existing
real WARP producer regression tests additionally pass their actual emitted raw
CSV bytes through this independent analyzer (normal and deliberate saturation),
without replacing pixel/state/clock checks or raw stdout evidence; those native
test results still require actual Windows execution. Q01 actual
matched game acceptance remains separate.
