# Explicit owned LDR Present + configuration peer

Windows x64, D3D11, separate developer-owned laboratory window. Use an
explicitly trusted development bundle for the existing owned LDR gain shader
(the same bundle as the original --owned-ldr-smoke mode). This is not a game
adapter: it does not open a game, capture a screen, discover an external window,
load an external runtime, obtain game capabilities or provide HUD protection.

    gge-test-harness --owned-ldr-present-peer 1800 --ldr-bundle <TRUSTED_DEVELOPMENT_BUNDLE> --gain 1.5 --warp --visible

The frame limit is 1..1800; default hardware, no fallback, WARP only with
--warp. Default window hidden and never focus/foreground activated; --visible
shows the fixed owned client only. Ctrl+C or closing the own window stops it.
A cooperative 60-second run deadline is checked around frame preparation.
Native Present itself is not a hard-timeout promise. Only this specific mode
uses the existing same-user owned IPC endpoint; no parallel peer is allowed.
Run the Manager separately and explicitly connect its existing owned peer
control. The first actual accepted frame (default Master OFF) precedes
endpoint publication.

Master intent selects the local original/gain path; gain is fixed at startup.
The owner freshly full-writes its authored chart directly into the actual
current backbuffer, with UI already composed in display-encoded sRGB (not
a pre-HUD image). There is no separate source texture, source RTV or
mandatory owner copy. ON can modify that UI; other effect requests are
configuration intent, not demonstrated application. GGE game capability
rows remain unavailable/unapplied.

Each typed RuntimeOwner callback qualifies the exact current native
backbuffer and fully produces it, then calls GGE's direct backbuffer
preparation backend. OFF leaves that actual buffer untouched (zero
optional snapshot copies, draws or copybacks). ON issues one private
snapshot copy, the existing checked gain draw, then one checked copyback
to the exact same actual current buffer. The owner checks the scalar
generation/submission/route and actual command deltas, reacquires the
current buffer to verify the same identity, releases every temporary
buffer reference and invokes raw native Present once. The owner observes
actual post-call device health even if Present fails. Only exact S_OK and
healthy post-call completion of this callback permit RuntimeOwner's
existing frame/config ACK. The preparation receipt alone is not an ACK,
GPU completion, scanout, display FPS or game result. The live path performs
no staging readback.

A pre-call stop or qualification error after preparation terminates the
owner without a new Present/ACK; the buffer may already have been written.
Failure, occlusion, other nonzero status, post-health or protocol failure
terminates the owner without retry or a rollback claim. An actual native
call is not rewritten as absent because of a later error. On final
outcome the server stops before native host release. The live peer uses a
fixed scoped generation and stops on an unexpected extent change; no
new CLI or external loading path is introduced.

The existing serial same-user WARP IPC test additionally exercises this
route after its other peers stop: actual OFF→ON, complete checked private
retirement, real same-chain same-size positive ResizeBuffers, new
generation and stale-generation refusal, fresh actual ON then IPC OFF.
The same RuntimeOwner/session/server survives this intentional resize
with no submission or ACK in the resize boundary. Only that test reads
the exact actual backbuffer before and after preparation with raw OFF
equality, independent f64 gain RGB and alpha, changed authored UI, actual
S_OK, exact frame/revision ACK, and separate snapshot/draw/copyback
counts. The normal live CLI remains fixed-extent. This is native
laboratory evidence when ordinary Windows CI passes, not physical GPU
timing, protected HUD or GTA acceptance. The independent original
separate-source event bridge and native fixture remain unchanged.
