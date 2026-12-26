# Standalone imported lab diagnostic scope (provisional)

The Manager's existing Advanced diagnostics live three-read report remains a
separate current owned-harness observation. The new **Separate imported lab**
section explicitly opens an existing ordinary local `.json` file chosen in the
native file dialog. It checks the source with the held `NativeRoot` file pin,
no named streams before and after the bounded read, and the IPC codec's exact
closed canonical standalone v1 validation. Input size is bounded to 256 KiB
plus one optional stdout line ending. No path or arbitrary strings appear in
the presentation/export. Failed or canceled replacement clears the old import;
ticketed chooser/read/write admission holds one operation at a time; current
peer selection, live action binding, configuration and game controls stay
unchanged. No file is written until an explicit new path is chosen or the separate
**Save new JSON in Documents** action is invoked with a valid new filename.
The latter accepts only a 1–64 ASCII letter/digit/hyphen/underscore stem
starting with a letter/digit and exact `.json`, not a path or device name.
It retains the actual ordinary current-user Documents Known Folder, rechecks
its native identity and fixed game-marker/selected-root ancestors before
anchored no-clobber creation, and preserves the existing pin/readback writer.
Unknown/redirected game overlap is refused. The existing visual Save dialog
remains separate and unchanged. Clipboard copy is also explicit, and
re-exports only the checked canonical standalone envelope.

Actual standalone producer:

```powershell
cargo build --locked --release -p gge-test-harness --example owned_diagnostics --target x86_64-pc-windows-msvc
# Capture exactly one stdout JSON line in UTF-8, no BOM or extra logs
./target/x86_64-pc-windows-msvc/release/examples/owned_diagnostics.exe --warp
```

The report is **imported and unauthenticated**: WARP is a reported software
adapter, hardware is a reported class, and intervals are per-effect/pass
receipts from a separate claimed lab. The UI shows all eleven effect counts,
and raw frame/pass ticks and exact elapsed ns for valid intervals, explicit
reason/status without timing for discarded/skipped/unavailable/pending rows.
No runtime association, benchmark result, FPS, VRAM, game application or
physical GPU verification is inferred. The separate optional `--common-bracket`
wrapper is intentionally refused pending its own aggregate-scope verifier.

Required hosted Windows witness on the future importer candidate (not executed yet):

```powershell
./apps/manager/tests/native-lab-import-smoke.ps1 -ManagerExe ./target/x86_64-pc-windows-msvc/release/gge-manager.exe -RecorderExe ./target/x86_64-pc-windows-msvc/release/examples/owned_diagnostics.exe
```

It requires actual normal WARP stdout from the exact selected built example,
checks valid and missing rows, one owned visible Manager HWND/PID and actual
owned native Open modal class `#32770`, exact native GW_OWNER, twice
positively identified actual native filename and affirmative controls with
ordinal private path readback, all eleven summary/actual four raw sample UIA
controls, exact canonical clipboard copy and fresh rendered Save controls.
The new export witness uses the real Manager accessible filename ValuePattern
and explicit Documents Save button, not an unidentified shell Save field.
It independently checks exact canonical bytes, new file identity/hash, actual
no-overwrite collision refusal, malformed/private/duplicate replacement
refusal, retired filename and no live/game authority. No global input or
arbitrary process termination. Private input files remain as evidence; only
the unique new Documents fixture is removed after its held native identity,
single-link/no-ADS and exact hash are reverified. Actual Open/import/rows/Copy
were previously observed on hosted Windows; the accessible Documents export
and revised full mandatory gate still require actual hosted execution. The
visual shell Save dialog is not claimed to be exercised by this route.
The ordinary native recorder test also feeds its actual produced bytes into
the importer; the Manager native fixture verifies safe selected read, actual
hardlink and ADS refusal, oversize/malformed refusal and unchanged originals.
Cross-compilation does not establish native/UIA or game acceptance.
