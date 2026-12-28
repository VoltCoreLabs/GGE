# Hosted native local preset actions (P02.4 / P02.5 parity evidence)
Provisional test-only evidence, not a game test, hardware benchmark, or acceptance claim.
Run on a disposable GitHub-hosted Windows x64 runner with the actual locked native
Manager release; never on an owner's installed profile. The fixed KnownFolder
LocalAppData app ID must be absent at entry (run before Setup creates its separate
profile sentinel, or after successful cleanup). Existing files and redirected app
data are refused, never moved or adopted. No peer, game action, global input,
synthetic success, or fallback to keyboard coordinates.
The separately compiled `gge-presets` fixture example uses existing-only store reopen,
strict contiguous canonical record decoding, exact observed fixture owner, bounded
profile/revision/output projection and no write/create/recovery authorizations. It also opens each exact existing fixture file read-only, verifies native volume/file ID, hardlink count, bounded SHA-256 and sole default stream while held, and rechecks the exact inventory. The accepted store retains its genuine managed owner stage/final hardlink pair and one stage/final hardlink pair per revision; each pair must represent a distinct two-link backing and the history owner marker must have exactly one link. Extra/foreign or substituted backing refuses, never gets adopted or deleted.
Build the fixture explicitly with the locked release target, then run:
```powershell
cargo build --locked --release -p gge-presets --example preset_ui_inspect --target x86_64-pc-windows-msvc
./apps/manager/tests/native-local-preset-smoke.ps1 -ManagerExe ./target/x86_64-pc-windows-msvc/release/gge-manager.exe -InspectorExe ./target/x86_64-pc-windows-msvc/release/examples/preset_ui_inspect.exe
```
The actual native UIA invokes the owned PID/HWND/Document and exact stable control
IDs, including native ValuePattern edits and actual Copy JSON clipboard actions.
Every displayed revision/status is correlated with the independent strict store
observer and immutable SHA-256 snapshots of all named raw records. The original
13-revision sequence exercises explicit initialize, create, select, rename, read-only
r4 name/category selection filtering (case-insensitive name, true zero matches,
active pinned, clear restores all with the same exact draft/raw/clipboard), a disabled
invalid save/import (no new record), save changed local-only parameters, copy
current vs original, reset G02 only, reset profile, duplicate, select, v1 import,
select, explicit migration to v2 and rollback. Rollback appends byte-identical
historical payload under a new revision; existing records/identity never change.
Recovery read, current/original copy, and reopening do not append. After that
entire sequence, revision 14 duplicates the non-selected saved Cinematic profile
without selecting it or saving the active editor. The copied saved source is
distinct from Natural/Create and the active saved/dirty draft; the new ID has
exact renamed original=current, all earlier profiles/records and the active
dirty editor are unchanged, and Save remains stale until a separate user action.
The final exact post-exit inventory contains 14 immutable revision pairs.
Actual effect intent remains local and master-off; game install is disabled and no runtime ACK
exists throughout. This does not claim native text keyboard/IME coverage or
actual game effects. On success stop only the exact owned process, re-check the
known full inventory, native identity and exact permitted two-link pairs, hashes/no foreign links or named streams, delete only individually
verified owned files and empty directories (no recursive deletion), restore
fixture clipboard text. On failure preserve unproven fixture data on the
disposable runner. No automatic workflow gate in this provisional shard.
