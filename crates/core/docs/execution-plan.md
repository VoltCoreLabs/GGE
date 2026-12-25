# Checked all-port execution contract (P02.1 laboratory prerequisite)

`frame_graph::compile` and the existing `CheckedTransientPlan` remain the
sources of logical scheduling, inclusive lifetimes and transient slot shape
admission. `CheckedExecutionPlan` reuses their exact setup verification and
preserves every active read/write port, including Input, PreviousHistory,
ExternalOutput, Retained, NextHistory and Transient resources. No transient
resource exports a view. Only a selected immutable plan may be registered for
frame execution, and setup validates a stable one-to-one history schema across
variants. A warm plan that reads a previous slot must also write its next slot;
a cold plan may write only the next slot.

A native bridge **must independently verify** actual canonical COM backing
identities, descriptors, device/owner/generation, frame input authenticity and
pass state restoration, and retain every required native resource. The pure
`BackingId`, `GraphEpoch`, declared logical backing key and content marker are
caller assertions, never COM authority. This module has no native objects or
resource access. Every active per-frame binding is supplied in exact checked
plan resource order with matching shape, epoch, declared imported backing key
and initial logical content, with an opaque process-local session ticket. An old
binding cannot be replayed into a new session even if its epoch numbers match.
The session and scoped pass metadata are render-thread affine. The only legal
whole-backing alias is the exact
same checked physical scratch slot with disjoint inclusive lifetimes; all
other alias pairs refuse before any callback. This is intentionally conservative
(no subresource, implicit resolve or format conversion support).

A successful frame admits one monotonically increasing submission, exact pass
order and every declared port. The callback sees only bounded planned binding
metadata in read/write order. Its success is a **logical attestation** that the
trusted adapter actually completed all declared writes and restored its scoped
state; CPU code cannot prove pixels, GPU completion or a native state guard.
The model refuses reads without logical initialization, marks a reused slot's
prior occupant invalid, and refuses wrong-order requests without invoking the
callback or consuming a pass. A callback error, unwind (even if caught by the
caller), incomplete finish, dropped or forgotten frame cannot publish history;
the session is poisoned or remains latched and refuses subsequent admission.
Do not recreate the same corrupted native resource generation to evade refusal.

Frame/history/export receipt labels are immutable and can be inspected through
read-only getters. Copying an admission binding for inspection does not mutate
its exported receipt or confer another session's authority. These are CPU
logical attestations; actual native owner submission ACK, presentation, or GPU
completion remain separate evidence.

Only a full successful `finish` returns bounded export receipts and commits
next-history backing metadata. A warm read requires the exact backing produced
in the immediately preceding successful submission within the same epoch. A
skipped frame, camera/weather discontinuity, explicit history invalidation,
resource/device generation change or bypass requires cold history. Backing
identity remains a typed *logical* equality witness rather than a GPU fence.
The off plan has no passes and exports the exact original input binding, with no
scratch or history commit, and invalidates prior history. The caller must not
create unnecessary native resources in off mode; this pure policy does not
allocate them. Setup stores bounded Vecs, while admission/pass/finish use fixed
capacity arrays and borrowed bindings (no per-frame heap allocations or GPU
wait/readback in this CPU layer).

Run `cargo test --locked -p gge-core --test execution_plan` for the portable
all-port/slot, cold→warm→off, invalidation, alias, refusal, poison/forget and
setup-tamper fixtures. The existing logical/compiler and physical transient
pool tests remain unchanged. This is a dependency-explicit provisional CPU
contract; a genuine reusable native executor needs the accepted P01.4 state and
resource guard, actual WARP/hardware tests and a valid host adapter. It is not a
completed P02.1 card, actual effect, GTA integration, GPU timing or FPS proof.
