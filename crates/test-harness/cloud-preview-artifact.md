# GGE — owned cloud preview / Облачный стенд

**Development artifact / Отладочный артефакт. Not a game mod or release.**
No installation, external window hook, GTA/ENB modification or multiplayer access.
Это отдельное окно синтетической сцены; не устанавливает мод и не изменяет GTA/ENB.

## Run / Запуск

Extract the ZIP into a new local directory (outside any game directory), keep
`bundle` beside the executable and open PowerShell in that directory.

Распакуйте ZIP в новую локальную папку вне папки игры. Оставьте
`bundle` рядом с EXE и откройте PowerShell в распакованной папке.

```powershell
./gge-test-harness.exe --cloud-lab --cloud-bundle ./bundle --preview-cloud-light-cycle --cloud-quality balanced
```

Left click / левая кнопка: clouds ON. Right click / правая: Original (OFF).
Close the caption / закройте окно, чтобы остановить. The scene has 1800
scripted weather/solar/camera ticks at an authored 30 Hz; actual wall time
may be longer. This is not a measured FPS result.

Windows x64 (Windows 10/11), an available D3D11 feature-level 11.0/11.1
device and current display driver are required. Hardware is the default;
append `--warp` only for an explicitly selected software renderer. There is
no automatic fallback. Rust, FXC, Windows SDK and the shader pack builder
are not needed at runtime; the normal Microsoft Windows/VC++ x64 runtime
components may be required. This unsigned developer-only executable has not
been qualified on a clean consumer Windows machine. Do not disable security
software or copy it into a game directory to run it.

The preview mode does not export captures, query GPU timing or read back
pixels. CI's existing hidden WARP two-frame fixture does not establish a
full 1800-frame visible run, physical GPU performance or GTA compatibility.
The three temporal bundle files are verified at startup; hashes provide
integrity, not publisher authentication. No other executables or user data
are included.

The existing 25 mandatory ordinary Windows CI steps stay unchanged. Only a
successful push to main runs the two additional prepare/upload steps after
uninstall; pull-request CI skips both. The artifact is eligible only when
these steps and ordinary gates actually succeed. It is not a standalone
workflow, public release, or retroactive change to accepted receipts.

The source commit, relative SHA-256 inventory and license notices follow.
