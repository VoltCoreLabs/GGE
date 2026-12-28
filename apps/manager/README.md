# GGE Manager — native Rust / GPUI

The Windows x64 desktop Manager for GTA V Legacy runs as a native Win32 application
using the official GPUI 0.3.0 and Windows D3D11/DirectWrite platform backend.
There is no browser frontend or preview, JavaScript runtime, frontend build
toolchain, or WebView dependency. The app retains the existing Rust preset storage
and authenticated, bounded owned-lab IPC adapters. It is not the in-game overlay,
a working commercial game integration, or a release authorization.

## Build and run

Use the repository-pinned Rust 1.100.1, MSVC x64 build tools, Windows SDK (including
`fxc.exe` for GPUI's release HLSL shaders), and a D3D11-capable driver. From the
repository root:

```powershell
cargo fmt --all -- --check
cargo clippy --locked -p gge-manager --all-targets -- -D warnings
cargo test --locked -p gge-manager --all-targets
cargo build --locked --release -p gge-manager --target x86_64-pc-windows-msvc
.\target\x86_64-pc-windows-msvc\release\gge-manager.exe
```

The native PE contains the GGE Manager product/file version and preserved project
icon. The release executable does not need the Rust compiler, Windows SDK or a
separate frontend runtime on the target PC. Native Windows release build uses
the genuine SDK shader compiler, not a Linux cross-compiled or substituted shader.

The separate native Setup program packages the built manager, not a GTA payload;
see [Setup](../setup/README.md) for its own installation/maintenance scope.
The historical P00.3 wireframes are design references, not shipped UI code.

## What the UI actually does

- A local native status shows the real Manager version and a **disconnected game**
  receipt. Explicit discovery reads bounded local launcher sources or one
  manually selected folder using the installer library; the candidate labels
  are hints, not edition/build/licence confirmation. Explicit inspection reports
  observed build/edition shape, available space, expected files, foreign mod
  markers, bounded process-name snapshot, and blockers. No game files are
  written, no game is attached, and the game installation action is disabled.
- Preserve the original storage location: Windows Known Folder LocalAppData
  and the fixed `io.voltcorelabs.gge.manager` managed child. Startup never
  initializes or accesses a preset store; open/initialize is explicit. Catalogue
  selection, create/duplicate/rename/import/save/reset/reset-effect/migrate, and
  restore as a separate newer revision retain the exact store identity and CAS
  expected revision. Built-ins remain immutable; copy them before editing.
  Explicit read-only review and separate confirmation can remove one inactive
  custom from the current catalogue as a new immutable local revision. The
  actual native root/current record and exact inactive profile identity/name
  are retained and requalified; selection, other profile records, history,
  and the unsaved draft remain intact. Select another profile first to remove
  the selected one. No file deletion, runtime change or external remove command.
  To rename an inactive custom saved profile, enter its new name in the
  existing name editor and use that profile's separate **Rename inactive**
  action; selection is not required. The exact current confirmed catalogue,
  inactive row and name input qualify one existing local revision CAS. A
  stale, failed, busy, built-in, already selected or unchanged-name target
  cannot use this action. Only the target's saved display name changes;
  original presets, all other saved content, active selection and dirty draft
  remain unchanged (the draft retains its prior revision). No implicit
  Save, Select, runtime application or physical-root continuity claim.
  Read-only recovery preserves last-good data, current/original export and
  explicit profile selection. JSON import/export remains bounded plain text
  (paste/copy) and the original local preset files/format are unchanged.
- The **GGE native lab** connects only to an explicitly launched, separately
  owned D3D11 peer. It uses the same fixed seven typed IPC methods and the
  actual authenticated native transport. Query, Apply, Reset G01–G11, Capture,
  and Disconnect preserve epoch/request/revision/frame correlation. A local
  save uses the acknowledged runtime snapshot, not an editor draft; runtime
  ACK and durable local CAS receipt are separate. No automatic retry.
- Replacing an unsaved local or owned-lab intent draft from the currently
  confirmed saved profile, current runtime JSON, or saved local v2 profile
  first opens a separate Review / Confirm / Cancel action. Review retains
  even invalid and stale exact editor bytes; the proof binds current source,
  draft origin, generations and operation leases. Any change retires it;
  Cancel does not replace the draft. Only the exact Confirm can perform the
  existing in-memory load, never Save, Send or a file/revision change. Clean
  drafts retain the existing one-click load. The local v2→runtime load is
  still unsent intent and must use the separate explicit Send.
- Editor state retains dirty local store/revision/profile and runtime
  epoch/revision provenance even when selection, conflict, timeout or disconnect
  invalidates the current authority. New worker actions remain locked until
  actual native settlement, not merely the UI deadline; stale completions are
  discarded. No user-data reset or silent draft retarget.
- Requested vs master-effective intent is separate from availability and
  application. All eleven game effects remain unavailable and not applied.
  Actual owned-lab frame submissions, CPU submit nanoseconds, and frame ACK
  are shown without guessing GPU/FPS/VRAM or game performance.
- Russian/English labels, native editable multiline JSON, bounded UTF-8/UTF-16
  text handling and clipboard, keyboard navigation, focus indication and
  AccessKit roles, stable AutomationIds, disabled/read-only properties and
  actions. The native section navigation stays available in a wide side rail
  or a compact wrapping row on narrow layouts. Home/game, GGE lab, Presets,
  Diagnostics and Release artifact jump and focus the corresponding section
  of the same scrollable workspace. Existing controls, pending receipts,
  drafts and confirmations remain present; navigation is view-only and does
  not connect, apply, open, save, install or start an operation.
- Native text editors support the usual Ctrl+A/C/X/V/Z/Y and expanded
  keyboard-only caret and selection navigation: Ctrl+Left/Right goes to the
  beginning of a preceding/current or next word run; Shift adds selection.
  Word runs are grapheme clusters containing a Unicode letter, number or
  underscore (other clusters are separators, not a locale-specific word
  algorithm). Shift+Home/End selects to the actual line boundary;
  Ctrl+Home/End goes to the start/end of the document and
  Ctrl+Shift+Home/End extends selection there. These additional shortcuts
  act only in the current focused native editor, do not move an active IME
  composition, and never edit, save, send or change draft authority.

## Verification

Run the no-peer native UIA smoke on the actual built executable in an
interactive Windows desktop session:

```powershell
pwsh -File apps/manager/tests/native-smoke.ps1 -Exe target/x86_64-pc-windows-msvc/release/gge-manager.exe -ExerciseLanguage
```

It verifies native PE product identity, same launched PID and HWND, a single
GPUI workspace, exact version/disconnected/empty local store status and disabled
game installation, then actual native language Invoke RU→EN→RU and
English Home→Diagnostics→Home section navigation, verifying the actual
viewport transition, destination focus and unchanged disconnected receipt on
the same window. It does not
read, initialize or write local presets, and closes only its own launched child.
The same hosted gate also exercises the explicit `-ExerciseConflicts` option:
a fresh inert fixture folder, same owned native folder dialog, exact grouped
Unknown report and every fixed marker row, changed Recheck observation and
actual canceled chooser retirement. It never searches for a game or changes
a selected source; the script alone creates and removes its private marker
files, after verifying inventory and hashes. Failure preserves the fixture.

The separate required hosted-Windows native live smoke starts the exact built
WARP harness, observes readiness, invokes native Connect, proves initial epoch
and revision 0, invokes Reset G01 exactly once and proves same-epoch genuine
frame ACK request/revision 1 with effects applied=false, then invokes Disconnect.
It requires the owned window identity and uniquely named controls/AutomationIds;
there is no global input or synthetic success fallback. The test can also run
against the exact Setup-installed Manager using `-InstalledManager` (fixed
per-user path and exact release hash checked). It does not click local preset
or game actions.

The Rust regression suite exercises actual native preset and fixed owned WARP
IPC adapters, plus pure UI state tests for exact receipts, provenance, all
effect gates, late completion/timeout settlement, lease, partial capture/local
failure and native accessibility disabled/read-only semantics. Historical
browser-preview-only behavior is retired; the initial native state never
contacts a runtime or storage. The UIA/native Windows CI gate must pass on the
actual executable; cross-typechecks alone do not prove GUI runtime or visual
quality. Physical GTA performance, real game installation, and user hardware
regression remain unverified.

### Расширенная диагностика (прототип P04.4)

Явное чтение запрашивает status, capabilities и metrics у проверенного
собственного стенда, одно поколение и ревизия. Наблюдаемые счётчики и CPU submit
показаны в исходных единицах; игровые эффекты, FPS, VRAM и отдельные GPU-измерения
остаются недоступны. После смены runtime, конфликта или disconnect требуется
новое чтение. Просроченный запрос не освобождает нативную операцию до завершения.

Копирование очищенного JSON и сохранение в новый явно выбранный .json — отдельные
действия. Экспорт исключает идентификаторы сессии/запросов, конфигурацию, профили,
пути и произвольный текст. Не собирает данные компьютера и не отправляет их в сеть.
Файл создаётся без замены, через проверенный существующий родительский каталог;
ссылки, псевдонимы, ADS и коллизии отклоняются. Не создаёт каталоги. После сбоя
записи возможен неполный новый файл, который не удаляется автоматически.
Отдельный подлинный GPU-отчёт ещё не подключён к интерфейсу. Не доказательство GTA.

**График заявленных интервалов отдельного стенда.** После импорта
проверенного по структуре, но неподтверждённого отчёта Manager показывает
точки только выбранных существующих эффекта и прохода (не более 512 исходных
строк на отчёт). Горизонтальная ось пропорциональна фактическим индексам
кадров стенда, а вертикальная — точно вычисленным целым наносекундам от
нуля до наибольшего валидного интервала выбранной серии. Нулевая длительность
остаётся точкой на оси; при отсутствии числовых интервалов числовой шкалы нет.
Отброшенные, пропущенные, ожидающие и недоступные интервалы находятся в
отдельной полосе без времени, а незаявленные кадры не заполняются. Точки
не соединяются и не интерполируются; точные исходные тики, частота, длительность
или причина недоступности остаются доступны через UIA и список строк.
Выбор серии связан с текущим импортом; начало замены удаляет график и выбор
даже при отказе или отмене. График не является доказательством производительности,
игровых FPS, суммарной стоимости эффекта, VRAM или текущего runtime. Контекст
WARP или заявленного аппаратного адаптера сохраняется. Экспорт JSON/CSV
не зависит от выбранной серии и не меняется.

**Отдельный отчёт бюджета видеопамяти.** Явно открыть один обычный локальный
JSON, полученный отдельной командой собственного стенда
`owned_diagnostics --hardware --video-memory` или `--warp --video-memory`.
Manager проверяет только точную каноническую структуру
`owned_video_memory_v1` (≤4096 байт), не удостоверяет происхождение и не
запрашивает GPU. При заявленном аппаратном наблюдении отдельно показаны
четыре исходных поля процесса DXGI для LOCAL и NON_LOCAL node 0 в байтах;
нулевой бюджет, отказ нативного запроса и программный WARP показываются
как недоступные, а действительные нули других полей остаются числами.
Не суммировать сегменты, не интерпретировать их как общий/выделенный VRAM,
физическую резидентность, измерения игры или текущий runtime. Начало
нового выбора удаляет только предыдущий отчёт памяти; отмена и отказ его
не возвращают. Выбор/чтение делят существующую очередь с импортом таймингов
и записью отчёта, но не изменяют ранее принятый тайминг/CSV/JSON. Нет
экспорта, копирования, записи, сетевого запроса или управления памятью.

**Saved-vs-original comparison.** Open the existing “Saved JSON / original JSON”
view to see a typed read-only comparison for the current confirmed local
revision. The immutable original is on the left, the saved value on the right;
only differences are listed. All existing schema/common fields, eleven effect
requests and seven v2 effect parameters are covered. Fields missing from v1
are explicitly unavailable (not “off”); schema-presence changes are separately
counted. Budget/VRAM numbers are requested values, not measurements. An
unconfirmed, busy, invalid or failed latest local receipt hides the comparison.
Unsaved editor text, runtime intent and applied/game state are never substituted.
The existing JSON view, reset, restore, Save and other actions are unchanged.

**Draft changes before Save / Intent changes before Send.** The separate native
read-only panels show typed field changes from the current confirmed saved
custom profile or the current validated owned-lab snapshot/ACK to the exact
bound editor draft. They use the same 26 fields, numeric bits and v1 absence
semantics as saved-vs-original without comparing JSON formatting. Invalid,
stale, busy, failed or uncertain receipts expose no draft rows; a current
valid draft refreshes the projection on render, and a successful Save or
Send rebases on its actual new receipt. This does not save, send, initiate a
worker, change game state, claim applied effects or display measured metrics.
The existing explicitly qualified Save/Send intent actions are unchanged.

### Read-only graphics conflict hints

Select a folder/candidate with the existing native discovery controls. The
separate accessible **Graphics mod conflicts (read only)** panel reuses those
exact current P03.1 observations: 11 fixed-name rows, grouped proxy, ENB,
ReShade and other loader naming hints, explicit absent/unknown counts, and the
unproven `gge` namespace. Recheck conflicts is enabled only on the selected
candidate and reopens its previously pinned identity through the same bounded
inspection worker. While another selection/query is outstanding, old rows are
retired, and only the exact current operation ticket and candidate may publish
the replacement. No compatibility/active-mod/vendor attribution, installation
or remediation is authorized; the game Install action remains disabled.
RU/EN labels are native accessible controls. Actual hosted UIA execution of
this new panel is still pending; existing native installer fixtures exercise
the real selected-root markers, aliases, locks, unknown namespace and absence
without modifying observed inputs. No GTA installation is needed for these
owned fixtures, nor do they establish actual game behavior.

### Typed requested settings (v2)

The local and owned-runtime draft editors also expose Master, the four existing
quality tiers, each G01–G11 request, and the actual per-effect schema fields
(tone mapping, AO intensity, SSGI/reflection quality, cloud coverage, day phase and
weather). Fractions are unitless 0–1 with quick values, bounded fine adjustments
and the existing JSON editor for arbitrary valid precision. These controls do not
infer cost, availability, game application or quality-profile realization.
Changing the tier does not rewrite other fields. The existing Natural /
Cinematic / Performance look, Adaptive / Manual budget mode, requested extra GPU
target (>0 through 1000 ms, finite), and integral VRAM limit (1–4294967295 MiB)
are separate typed fields. Adaptive/Manual are stored requests, not evidence that
an adaptive quality controller is active. Numeric inputs accept bounded exact
text (decimal point/exponent for milliseconds, digits for MiB); only **Set
draft value** changes the JSON draft. Uncommitted numeric input is not part of
the JSON, reloads on a changed/invalid/stale bound draft or worker lock, and
cannot be written or sent to a different profile or lab revision. The field
reset restores its validated baseline value, not measured performance.

Only a valid current custom v2 local draft can be edited; built-in values are
read-only and old schema, stale/invalid input and unsettled workers are refused.
Reset a typed field from the validated original profile (the existing safe v1
baseline rules apply) or the current exact owned lab revision. Existing JSON
Save/Send, revision CAS and acknowledged runtime receipts remain the only
persistence/application paths. Typed edits alone neither write nor send.

### Explicit preset JSON files

Choose one ordinary local lowercase `.json` file (at most 16 KiB). The native
read-only pin rejects aliases/reparse points, named streams and unsafe names.
The existing v1/v2 parser validates it and presents a canonical preview without
changing the editor or the selected profile. **Import file as new profile**
explicitly consumes that preview through the existing catalogue store/revision
CAS, preserving schema and original/current intent in a separate custom ID.
A changed catalogue, failed/canceled replacement or unsettled operation cannot
retarget a previous preview.

For a saved selected profile, choose **Save current JSON to new file** or
**Save original JSON to new file** independently of an unsaved draft. The
filename must be directly in the actual current-user Documents Known Folder;
the retained native parent and create-new writer refuse an existing name,
alias, reparse point or unsafe path. A redirected Documents folder at or below
an explicitly selected game root, or an ancestor with a fixed GTA executable
or archive marker (including ambiguous/inaccessible checks), is refused before
creation. No game content is read by this conservative path check. The file is the exact validated saved
preset schema including its display name, not a store ID, path or runtime
receipt. Unconfirmed publication leaves any possible file in place, never
overwrites or retries automatically. A catalogue change before write admission
refuses the export; a write already admitted retains its exact selected bytes
and reports an earlier selected copy if the current selection has changed.
No network, game file changes, runtime requests or automatic Save/Send.

### Explicit standalone timing CSV file

The separate imported lab panel labels its checked report as unauthenticated
historical standalone data, not current game/FPS/VRAM or a benchmark. **Copy
reported timing CSV** uses the closed exact raw/derived decimal rows. To save
the same CSV bytes as a new file, enter a lowercase `.csv` name (1–64 ASCII
letters/digits, `-` or `_`, no path/device alias) and explicitly choose
**Save new timing CSV in Documents**. A `.json` name only admits the existing
JSON action. The actual current-user Documents root, selected game identity and
ancestor-marker guard are retained and checked by the existing native
create-new writer, with exact post-write identity/hash/stream validation.
Existing files are never replaced; uncertain output is preserved without retry.
No network, live runtime measurement or game operation is performed.

### Offline redacted support summary

The **Copy redacted support JSON** action uses only the completed selected-root
Legacy-shaped observation and a currently confirmed local store receipt, with
no confirmed lab connection. It refuses an unavailable, ambiguous, stale or
busy observation, unknown marker states, or an unproven namespace. The JSON
contains only the existing fixed marker names/categories/counts and unverified
edition/build/compatibility status, plus the store mode/revision/persistence
and observed durability. No path, profile label, store/session/host identifier,
raw build, user setting, game/driver metric or imported report is included.
The exact rendered action binding guards rechecks, selection, receipt changes
and connection changes; the report is reconstructed on click rather than
cached. Copy affects only the local clipboard on that explicit action; no file,
network, runtime, installation or support submission is initiated.

**Preview redacted support JSON (read only)** explicitly opens the exact current
bounded canonical bytes produced by that same support projection (at most
4096 bytes). The native read-only text and accessible description contain those
bytes only. It binds the actual selected candidate and existing diagnostics,
local/runtime, imported-report and preset-file receipts and the exact bytes.
Recheck, source replacement, a busy or changed receipt, lab connection or
changed bytes retire the preview; a later equal observation cannot reopen it.
Close is explicit; opening the preview performs no clipboard, file, network
or game action. Copy and Save retain their independent fresh qualification.

**Optional support JSON file.** The offline support panel also offers a separate
explicit **Save new support JSON** chooser. It uses precisely the same closed
redacted projection as Copy, at most 4 KiB; the report contains no path, user,
profile/store/session identifier or runtime/measurement data. This never shares
or sends a report. A current completed selected-root observation and successful
local receipt are required; the exact candidate, observation and receipt
binding and bytes are rechecked when the chooser returns. Stale, busy,
unknown or connected scope is refused. The new file must be directly in the
actual current-user Documents Known Folder, under the ordinary root retained
through the chooser and rechecked immediately before publication, with the same no-clobber, game-ancestor/selected-root and post-write native
checks as preset-file export. No new directory, existing file replacement,
retry, game file change, network or protocol action is made. If current state
changes after an already-admitted native write, the receipt identifies it as
an earlier confirmed snapshot, never current or applied game evidence. An
uncertain write preserves any possible output rather than deleting it.

**Historical revision preview.** Enter an earlier revision in the existing
restore field and choose **Preview revision (read only)**. This is separate
from Restore: it opens only the existing healthy managed store, checks the
exact current store and revision plus the displayed receipt before and after
reading the validated historical record, and never initializes or writes a
catalogue. The preview shows the historical active preset, its saved/original
JSON and profile membership, including which currently listed profiles are
absent from that earlier record. A changed input or current receipt makes the
preview stale; the worker does not overwrite the current draft or selection.
The existing Restore action remains a distinct explicit CAS that appends the
entire earlier record as a new revision; old revisions are preserved. No
runtime apply, game write, download, clipboard or export is triggered by
previewing.

### Explicit local safety profile

**Create and select local safety profile**, followed by its exact catalogue-bound
confirmation, creates a new custom v2 `GGE Local Safe Mode` preset from the
verified bundled Natural template. Master and all eleven effect requests are OFF.
Creation and selection happen in the same in-process catalogue operation and
one native store/revision CAS; existing originals and saved profiles remain
unchanged. The Rust-only operation is not accepted by the existing external JSON
command decoder. Capacity, stale confirmation or a refused/uncertain receipt
never authorizes a partial or automatic replacement. An unsaved prior draft is
retained under its old binding rather than silently loaded or sent.

The displayed OFF status describes the last confirmed saved local selection,
not game application, module unload, or a live runtime ACK. Nothing changes in
a connected runtime or in the game from this operation alone. To leave the
local safety profile, explicitly select a previous profile or use the existing
recovery flow; no automatic deletion, restore, Send or foreign-file change.

### Remember language locally

The existing Russian/English toggle remains transient. Only the separate
**Remember language locally** action saves the current selection. Startup reads
only a dedicated ordinary current-user LocalAppData sibling
`io.voltcorelabs.gge.manager.settings-v1`, defaults to Russian if no valid
receipt is available, and never creates that directory or a preset catalogue.
A user toggle made while the read is pending wins for the current session.

Each remembered change is one bounded canonical local v1 record (at most
128 bytes, immutable contiguous revisions 1–128). The first explicit
publication winner alone may create the dedicated directory. Existing files
are never overwritten, adopted, or deleted. The exact observed record identities
and bytes are revalidated before an exclusive fixed stage is flushed, checked and
published by same-parent native no-clobber rename, then re-opened and verified.
The held stage's stream inventory is checked immediately before rename and the
published file is checked again; this is not an atomic per-stream lock.
Unexpected, invalid, aliased, locked or incomplete settings refuse rather than
silently replace; an uncertain artifact is preserved and there is no automatic
retry. At capacity, old records remain intact. This is a flushed and observed
local namespace publication, not a power-loss durability guarantee. No paths or
owner identifiers are displayed or exported, and no profile, game, runtime,
network or system language setting is changed.

The explicit owned exposure GPU read keeps a local-only, bounded history (32 distinct calibrated native sample frames and 32 read outcomes) for the current runtime session and revision. Repeated raw samples are not new points; contradictory identities fail closed. Separate WARP/hardware and Cold/Warm plots use exact sample frames and calibrated nanoseconds, not read frames or FPS. Non-numeric reads are listed separately, missing frames are not filled, and a real zero interval is retained. The collection is not saved or polled; same-target refresh retains it, while target change, disconnection or expired runtime request retires it. This is owned-lab observation, not GTA or physical performance evidence.

A retained dirty local draft is never automatically rebound after a catalogue change. If one successful adjacent local revision leaves the exact same selected custom profile, row/schema, saved JSON and immutable original JSON unchanged, the bound editor can explicitly **Keep draft on unchanged profile**. This changes only the in-memory draft origin/generation and retains the exact dirty bytes; it does not save, apply or infer physical store continuity. A new request, failed receipt, recovery/capture, editor change, mismatched source or later revision retires the offer. The existing separate Save performs its normal current-revision CAS.

A saved non-selected built-in or custom profile can be duplicated directly from its catalogue row, using the existing name field. The action requalifies the current confirmed catalogue, exact source row and name editor before the existing one-revision Duplicate CAS. The new custom receives the actual saved source as its new original/current under the requested name, not the active draft; active selection and dirty editor bytes remain untouched. No overwrite, automatic selection, Save or runtime action is performed.

A validated preset-file preview can compare the selected saved profile (not the editor) to the exact bound file using the same 26 typed fields. V1 field absence is not an OFF state, and import never migrates automatically. The exact case-sensitive display-name match count is informational: names may repeat; the existing Import CAS creates a separate ID and never overwrites or selects a profile. Known custom-profile/revision capacity is shown before import. Without the same confirmed current catalogue receipt, or when capacity is exhausted, Import is unavailable; a refused admission does not consume the read-only preview. File bytes are not reread or interpreted as game compatibility or measured performance.

A non-selected saved profile can be reviewed and exported without selecting it. The shared preset-file lease reads an existing qualified logical catalogue twice, with a bounded exact ordered canonical current/original receipt for every row retained privately. The requested row's own current and immutable original JSON are shown read only; original name or schema can differ. Explicit Save of either reviewed copy requalifies the same current receipt, row/source and selected game-root binding, then reopens the exact logical catalogue before the unchanged native Documents writer. Only a new file can be created, with no overwrite, implicit selection, store mutation or game action. Stale or canceled review/chooser does not retarget, and unrelated raw records are never displayed or exported. This is a reviewed saved revision, not a physical store continuity or atomic latest-completion assertion.

The selectable catalogue list has a view-only name search and category (All, Built-in, Custom, v1, v2). Search is bounded to 96 UTF-8 bytes and uses deterministic Unicode lowercasing and literal substring on display names, not locale-aware full case folding, accent normalization, IDs or JSON. Category and query both must match. The exact match count excludes the selected-profile exception: the active row remains visible once in its original order, marked outside filter when necessary. Clearing the view does not select, save, apply or persist anything; existing removal/history and confirmation panels remain unfiltered. A delayed selection must still match the exact current filter and confirmed catalogue receipt.
