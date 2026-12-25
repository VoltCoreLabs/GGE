# ADR 0003 — Native Rust GPUI desktop and single-file Manager-only Setup

**Status:** owner-directed desktop technology replacement; verification is the
normal Windows workspace workflow and independent QA/controller acceptance, not
this document. The 35 active task IDs, actual game/adapter gates and public release
criteria remain unchanged.

## Decision

The active Manager and Manager-only Setup are Rust 1.100.1 programs using official
GPUI 0.3.0 and the direct official Windows platform backend with explicit `d3d11`. The native
Windows workflow uses the SDK FXC compiler; precompiled shader overrides and
empty cross-target placeholders are not accepted as release evidence. There is no separate
web frontend runtime/toolchain or embedded browser. The owned D3D11 test harness,
closed local IPC, catalogue schema/migration, durable local preset CAS, capability
refusal and frame-boundary ACK contracts remain independent of desktop rendering.
The existing local Manager application identity is retained so migration cannot
silently reset presets or adopt foreign storage. Native accessible controls,
RU/EN and state/revision/error handling are part of parity; the game overlay is a
separate future native surface, not a desktop window pretending to be in-game.

The native Setup is a separate per-user Manager-only application. It embeds the
actual already-built x64 Manager PE bytes after checking version, product identity
and SHA-256; a release Setup without that exact payload is refused. `Setup.exe`
is the exact alias of the built native Setup artifact, not a wrapper or downloader.
Setup fixture installation owns only its fixed Manager/maintenance, shortcut,
registry and receipt state; the game installer transaction engine and user-local
preset storage remain separate. Existing profiles and unrelated files may not be
silently overwritten or deleted. This development Setup is unsigned and does not
establish clean consumer Windows compatibility, public release signature, real
GTA installation, in-game runtime/overlay, or P03.3/P03.4 completion by itself.

## Evidence continuity

The existing required Windows workflow is migrated by semantic gate, not by
removing acceptance:

| Prior gate | Native replacement/equivalent |
| --- | --- |
| Pinned frontend toolchain and frozen dependency build | Pinned Rust 1.100.1 and locked native GPUI Windows/D3D11 package/source graph, real Windows SDK FXC gate, rejecting retired active desktop artifacts/dependencies |
| Frontend type/lint/state tests and build | Workspace Rust fmt, strict Clippy and tests (native Manager and Setup UI features included), actual native release Manager |
| Windows Rust tests, `xtask status`, QA frametime witness and WARP | Unchanged workspace/native fixtures, status command and conditional QA fixture, Windows-only CI |
| Embedded desktop binary build | Locked separate native x64 Manager release build once, consumed unchanged by Setup build |
| Unsigned Manager-only package construction and checksum | Real single-file native Setup with exact embedded Manager SHA-256/version; verify exact PE version/product identity, extract Setup manifest to prove `asInvoker`/`uiAccess=false`, and verify built Manager, original Setup executable and exact `Setup.exe` alias checksums |
| Native offline version + disconnected state | Actual **installed** Manager (same built SHA), native same-window accessibility and RU/EN language action, no fake live game |
| Actual live UI frame ACK | Actual installed Manager connects to owned WARP harness, performs typed Reset G01 and proves exact session/revision/frame ACK, disconnects; no effect/FPS or game claim |
| Previously no package installation | Additional hosted-only native Setup install/repair/uninstall and exact user-data preservation, cleanup of only the owned fixture after Manager UI gates |

Native UIA uses fixed owned executable identity, HWND/accessibility tree and named
Invoke actions; no global mouse/keyboard injection, no optional passing skip. Setup
and Manager native UI gates have bounded per-step deadlines. No Linux CI is added;
local portable tests, cross-target type/lint checks and script parsing are not
native execution receipts. Historical evidence files for earlier builds are not
rewritten to pretend they describe this backend.
