# P07.1: contract for reported matched profile evidence (provisional)

The repository plan distinguishes a photographic look (Natural) from the rendering
tier (Performance/Balanced/Quality). The existing immutable Natural/Cinematic/
Performance templates/catalog and every stored preset ID/hash remain byte-identical.
`Intent` derives a canonical SHA-256 from an explicitly provided validated v2
preset; it never chooses new defaults, applies effects, or migrates storage.

This is a **pure evidence comparison contract**, not a recorder, benchmark or
game validation. A caller-reported identity/digest or scope does not authenticate
the source, build, driver, hardware, visual quality or actual application.
`ReportedReferenceComparison` is never a QA/release PASS. No code path adds
production trust or permits installation, and no WARP/harness result qualifies as
reference Legacy evidence.

Based only on `docs/qa/acceptance.md` Q01 and the profile card: use the actual reported
reference GPU (RTX 3060 12GB or RX 6600 8GB), D3D11 and explicit FL11+/known, release/no debug, GPU-bound matched
1920x1080 native render/output, repeatable camera/scene/settings/environment/build,
no frame generation, closed UI and exactly one GGE loader (zero for Vanilla).
Full-profile and matched-effects/quality are separate groups. If any requested
effect is unavailable, the full comparison is not qualified. The actual quality
digest refers to a normalized realized schedule; a raw independent complete
Present trace and metric evidence digests bind each attempt separately.

Minimum five independent complete balanced rounds, each containing exactly one
attempt for Vanilla, GGE Off, Performance, Balanced, Quality. A failed attempt
may lack native observations (not a fabricated zero); it retains its reason and
identity. A failed round is not silently replaced or pooled. The conservative
comparison uses only complete paired rounds and requires balanced actual position
counts for both attempted and complete rounds. Maximum 16 rounds; 30–60s warmup
and 120–600s fully continuous useful windows, ≤10M observed interval count each.
These are bounded input qualification limits, not games or hardware results.
No snapshot claim creates live experience. Optional Ultra/legally available ENB,
comparison across differently requested masks, full raw frame statistics, visual
matched gameplay and verified actual recorder authentication remain separate.

Only reported Legacy story windows may expose FPS fields; lab API Present-call
receipts and unknown scope retain raw interval counts, never derived FPS. Rates are
exact rational interval count / window seconds; comparisons use median
of independent per-run rates, not pooled samples or rounded display FPS.
Median extra GPU and CPU metrics use doubled integer nanoseconds (including half
nanoseconds), and missing/partial/disjoint query evidence remains unavailable.
The extra-GPU input must be a reported qualified aggregate query result, never
the sum of overlapping per-effect intervals. Peak GGE-owned bytes (not device
or process total) are compared to the documented Performance/Balanced orientation.

Requested targets from Q01: GPU Off ≤0.15ms, Performance ≤0.75ms, Balanced ≤1.5ms,
Quality ≤3ms; active FPS ≥90/80/70% of Vanilla respectively; CPU median ≤0.2ms,
p95 ≤0.5ms with closed UI; VRAM orientations ≤200/400MiB. Non-reference/unbalanced/
unavailable-effect groups do not receive numerical target claims. Test inputs
are arithmetic fixtures only; actual matched game, hardware and release evidence
remain BLOCKED/NOT RUN until separately available and reviewed.
