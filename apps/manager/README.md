# GGE Manager (P00.1b)

This is the Windows x64 **desktop manager shell** for GTA V Legacy story mode. It is not the in-game overlay, a mod package or a working installer for GTA. There is deliberately no game directory picker or action to install a mod in this slice.

The React screen asks one narrowly scoped, local Tauri command for the manager build version, target and actual manager-to-runtime link state. There is no runtime transport yet: the native answer is explicitly disconnected, UI has no live FPS, installation is disabled. Browser preview, pending native response, native failure/timeout and a valid disconnected response are distinct. No filesystem/shell/network plugin or remote window origin is enabled. No settings are sent to a game. Russian/English selection is session-local.

## Run or inspect

From `apps/manager`, with Bun 1.4.4 and the Windows MSVC/Tauri build prerequisites installed:

```text
bun install --frozen-lockfile
bun run typecheck
bun run lint
bun run test
bun run build
bun run tauri dev
```

- `bun run dev` is the loopback frontend **preview**. `bun run tauri dev` is the desktop application. The preview intentionally never pretends that the native command succeeded.
- The normal Windows build, `bun run tauri build`, creates the manager and its test installer. `bun run tauri build --no-bundle` builds just the embedded production frontend and native EXE. The production app does not need the Vite server, Bun, Rust or Windows SDK. The Microsoft WebView2 Runtime must already be installed.
- `bun run tauri bundle --bundles nsis --no-binary-patching` wraps the already-built binary. Local packages are unsigned manager-only development artifacts. A generated setup is **not** evidence of clean-Windows installation, game installation, repair, rollback, update or removal.
- Optional browser integration test: `python tests/browser_smoke.py "path/to/chromium"` with Python Playwright, after the frontend build. It serves only the production dist on ephemeral loopback and uses a fresh browser profile.
- Optional native smoke in a signed-in Windows session: `pwsh -File tests/native-smoke.ps1 -Exe "path/to/gge-manager.exe"`. It starts the supplied EXE with a dedicated temporary WebView2 profile, reads the actual manager version and disconnected bridge receipt through Windows UI Automation, and closes only its own process. Optional -ExerciseLanguage asks UIA to invoke the language button: some hidden/noninteractive WebView sessions do not deliver that action. The production frontend browser smoke independently exercises switching RU/EN through actual DOM controls. It never runs Setup or GTA.

The small aperture mark and CSS are original project assets. The Windows Segoe UI font is requested by name and not redistributed. The two P00.3 wireframes are design references: they intentionally contain illustrative states not presented here as real product functionality.
