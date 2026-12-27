# GGE owned-lab IPC (P02.5)

This crate implements a **local owned D3D11 test-peer** configuration contract; it
is not an adapter for GTA, a launcher, injection method, remote service, game
configuration authority, installer or hardware performance result.

## Closed protocol

Each frame is a little-endian u32 length followed by one bounded UTF-8 compact
object envelope (at most 65,536 body bytes, no framing-edge/trailing content).
The v1 envelope contains `protocol_version`, nonzero `request_id`, `session`
(opaque nonzero canonical 32-lowercase-hex runtime epoch, null only for initial
`get_status`) and one closed command. The original methods are `get_status`,
`get_capabilities`, `get_metrics`, `get_config`, `apply_config`, `save_preset`,
and `reset_effect`. There is also the explicitly requested, separately closed
`get_owned_exposure_gpu_metrics_v1` observation below; none of the original
method or reply schemas changed. Unknown/missing/duplicate/wrong-type fields, wrong version,
frame length/truncation, unsupported effects, wrong session/request correlation and
stale revision fail closed. Config is the independently validated bounded v2
preset codec, not arbitrary JSON or source code. No implicit v1 upgrade.

`apply_config`/`reset_effect`/`save_preset` require the expected runtime revision;
all subsequent queries/mutations bind the observed epoch. The exact accepted
configuration and frame/revision ACK are returned only after actual successful
owner submission. Apply/reset increment revision once; reset affects only the
specified effect relative to the verified Natural baseline. Save captures the
exact runtime v2 config at a frame boundary without changing runtime revision.
A capture is not durable storage; Manager alone owns local preset identity/CAS.
Errors never contain an ACK. No implicit retry of a mutation with uncertain
outcome. No generic command, path, process name, shell/network operation, raw
handle or frontend-supplied transport endpoint.

`RuntimeOwner` is non-Send/non-Sync and the only adoption boundary. The local
transport worker submits to a bounded 16-slot queue; the owner consumes at most
one command per actual successful submission boundary and does not wait on I/O.
At most 65,536 admitted request IDs per epoch are retained (no replay eviction);
a new explicitly started peer has a new epoch. Query and reply consistency is
checked at native and Manager boundaries; the Manager seeds a per-process
nonzero native request sequence so independent restarts do not reuse 1..n.

The original `get_metrics` returns only actual owned lab frame submissions and
measured CPU submit duration; before evidence, fields are unavailable. These
are not completed GPU timings, FPS or measurements of a physical GPU/GTA.
Capabilities report
G01–G11 raw requested/master-effective intent independently; always unavailable
and applied false in this card. No unsupported effect is claimed to run.

## Optional settled owned-exposure GPU observation

Only an explicit known-session `get_owned_exposure_gpu_metrics_v1` command
requests the separate `owned_exposure_gpu_metrics_v1` reply. A non-Send
RuntimeOwner has one bounded owner-only Copy slot, initially absent. The
actual explicitly owned exposure Lab receives a nonforgeable single-use
local owner stamp upon successful native callback/commit, and can publish
a validated snapshot only after its existing accepted receipt and query
settlement/poll. The stamp binds the exact session, frame, revision and route.
The slot is consumed at the next attempted native submission; failure or
invalid publication clears it. No worker/wire command changes the slot or
activates a capture, samples GPU state, polls, waits or confers authority.

The separate reply gives the next successful read frame and, when available,
the exact prior settled snapshot (snapshot frame + 1 equals read frame,
revision matches the reply). A missing or mismatched prior snapshot is an
explicit unavailable reason without numeric values. The snapshot describes
actual owned backend and latest attempt outcome, including pending, skipped,
discarded and unavailable. A calibrated aggregate is separately labelled
by the actual accepted frame/revision/Cold|Warm route, ticks/frequency and
freshness relative to the settled snapshot, not the later read frame.
Integer nanoseconds are derived from the exact raw interval, including
measured zero; invalid intervals refuse. Disabled/retired/historical states
never become current invented GPU metrics. No generic aggregate across
arbitrary effects, Present/FPS/VRAM, physical benchmark or GTA claim.

Older strict v1 peers may not recognize the optional command; ordinary reads
and connecting still use the original methods/bytes. Explicit correlated
unavailable/refusal is nonnumeric, and ambiguous transport/decode loss is
not an accepted observation. No automatic probe, retry, version fallback or
capture activation is implied by the optional method. The existing final
diagnostic JSON/export contracts remain separate and unchanged.

## Windows local transport

A fixed local pipe is derived natively from current user SID/session, with
restricted same-user ACL, first-instance startup refusal and remote-client
rejection. Both connected endpoints verify actual process token user/session
before exchange. A hostile process already running as the same user/session is
outside this trust boundary; an epoch is not an authentication credential.
One bounded connection per command, no arbitrary names, bounded overlapped I/O
and cancellation, fixed read/owner/write deadlines; no automatic reconnect or
command replay. The local pipe uses message mode: a single complete bounded
message must match the declared frame length exactly before request admission or
response acceptance, including refusal of `ERROR_MORE_DATA`, coalesced frames
and same-message suffixes. The separate exact one-byte delivery receipt only
ends the connection; no second command is dispatched on that connection. A
valid complete first message is a request even if a later separate message is
invalid. Wire replies are correlated before acceptance. No public fixture/test
trust override or alternate endpoint is exposed.

## Explicit owned peer / Manager use

On Windows x64, with a built project, the user may explicitly start the owned
standalone peer (hardware is the default, `--warp` selects WARP):

```text
cargo run --locked -p gge-test-harness -- --ipc-owned --warp
```

This is a non-game owned offscreen D3D11 submission loop. Ctrl+C stops it. The
Manager never starts it, attaches to GTA or scans processes automatically. In the
native Manager choose Connect to lab; read state/capabilities/metrics/config;
load/edit v2 intent and explicitly apply/reset/capture. Keep local saved intent,
runtime config ACK and unavailable game effects separate. Disconnect only forgets
the Manager's authority/view; it does not stop another process.

Windows CI exercises actual local named pipes and the real two-process owned WARP
harness plus Manager's native worker over a fixed endpoint with actual test-owned
WARP submissions, stale/late/error/restart, frame ACK and local durable CAS.
Protocol pure fixtures check closed schema, bounds, IDs, revisions and correlation.
A passing test is not GTA, physical GPU/FPS, release or gameplay acceptance.

## P04.4 provisional allowlist-only diagnostic JSON

`diagnostics::RuntimeReport::from_owned_reads` projects only a coherent set of
three exact correlated status/capability/metrics request/reply pairs from the
existing owned-harness protocol. Distinct request IDs, same ephemeral epoch and
revision, plausible frame progression/count and master/effective intent are
checked; the raw epoch/IDs, config or preset/profile/path never enter the export.
A report-local scope marker replaces the session ID. CPU-submit duration in
nanoseconds and submitted frames are reported only from the typed reply,
not as game Present count, physical GPU timings, applied effects or FPS. An
unavailable value is explicitly labelled, distinct from a measured zero.

`diagnostics::LabReport::reported` is a separate **reported owned laboratory**
raw-query DTO, not verified by the pure exporter and not linked to the IPC
runtime epoch. It accepts only a typed hardware/WARP backend, matching software
flag, feature level and optional numeric PCI model-class identifiers. No adapter
name, subsystem/LUID/serial, machine/user identifier, driver text or free-form
fields are accepted. At most 512 strictly ordered unique effect/frame/pass
receipts (pass ordinal 0–15). Raw valid ticks/frequency and derived floored
integer elapsed nanoseconds preserve exact precision; invalid, skipped, pending
and unavailable rows contain only typed reasons, not fake zero times. Native
query initialization/failure, abandoned pending intervals and teardown timeout
remain distinct row-level unavailable reasons, with actual negative HRESULT on
only the variants whose native source supplies it. Mixed valid and unavailable
receipts retain earlier valid rows and independent counts. Per-effect counts
and not-measured/no-valid-interval versus available raw intervals are explicit.
Nothing here establishes a performance benchmark or proves GTA integration.
The future actual native recorder/adapter must supply verified provenance.

`diagnostics::export_json` returns deterministic bounded compact schema-v1 JSON
bytes only; counters/ticks/durations use decimal strings, optional supplied
Git/build-artifact hashes are fixed-length typed bytes, and game FPS/applied
effects remain explicitly unavailable. No filesystem, network, automatic upload,
profile names, config, raw logs, unknown fields or path arguments. The actual
localized UI, explicit user export action/safe destination, real per-effect
recorder and P04.2/P02.6 dependencies remain future work; this is not completed
P04.4 or native/physical/game evidence.

### Explicit standalone diagnostic import (reported source, not verification of execution)

`diagnostics::ImportedLabReport::parse_stdout` accepts only the v1 compact
canonical envelope emitted by normal `owned_diagnostics --warp` or
`--hardware`, optionally terminated with a single LF or CRLF. Maximum JSON
size 256 KiB; up to 512 ordered unique typed rows/pass ordinals. Only the closed
reported lab or explicit unavailable projection is imported. It recomputes
exact integer tick/Hz interval nanoseconds, per-effect counts/states and the
entire allowlist serializer output and requires **byte equality**. Duplicate
object keys, unknown fields, forged timing/counts, noncanonical numbers, any
live session or build claim, invalid adapter/failure/row and private additions
are refused. This is structural validation, never authentication or proof that
any reported native measurement occurred. The optional `--common-bracket`
wrapper is a different aggregate-scope receipt and is refused, not silently
unwrapped or treated as a per-effect estimate. Runtime, game, FPS, GPU memory
and actual game effects are not inferred. No path or I/O belongs to this codec.
