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
unchanged. No file is written until an explicit new path is chosen; reuse the
existing native no-clobber exact pin/readback writer. Clipboard copy is also
explicit, and re-exports only the checked canonical standalone envelope.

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
owned native modal class `#32770`, exact native GW_OWNER, file name
ValuePattern/affirmative Invoke, all eleven
summary/actual four raw sample controls, explicit canonical clipboard copy
and new-file save, malformed/private/duplicate replacement refusal and no live
or game authority. No global input or arbitrary process termination. The
private fresh hosted fixture files are retained as evidence, not deleted based
on potentially replaced paths. The actual dialog accessibility and Windows
execution remain to be verified on hosted CI; no claim that the witness ran.
The ordinary native recorder test also feeds its actual produced bytes into
the importer; the Manager native fixture verifies safe selected read, actual
hardlink and ADS refusal, oversize/malformed refusal and unchanged originals.
Cross-compilation does not establish native/UIA or game acceptance.
