# GGE · Product design studies

**P00.3 — for design review** (TZ §10 U01–U04; I01–I04). Open [wireframes.html](wireframes.html) directly in a modern browser. No install or server. It opens in Russian; **English** changes the entire study. The two links across the top switch between manager and in-game menu. **These are archived browser-viewable design wireframes, not the native Rust/GPUI Manager or an overlay running in GTA.** They are not an application runtime, a build input, or a required CI dependency.

## Two different jobs

- **Desktop:** the first question is “Can I install this on this copy?” The initial screen answers “not checked” and explains why installation is unavailable. The presets tab separates the photographic look (Natural) from the rendering budget (Balanced). Try changing both, or switch among the four explicitly labelled response scenarios. No choice persists or reaches an engine.
- **Overlay:** answer “What is actually active in this frame?” A compact instrument over a hatched neutral field, not a fictional game scene. With no valid snapshot, the master switch and active preset are unknown; there is no FPS counter. Expand the explanation with the keyboard. In the actual product this is native UI, never WebView. The proof switcher and return link belong to the review page, not the final overlay.

## Visual system and interaction

Six tokens: room `#161A20`, instrument surface `#252B34`, bright text `#F0F3F5`, secondary text `#B6BEC7`, rule `#566271`, focus / action `#9DC6EF`.
Segoe UI Variable / Segoe UI keeps labels familiar on Windows; the small aperture-stop mark and three-notched field guide refer to the camera. We replaced the initially considered metrics dashboard with one installation decision and a text reason: a live chart without a session would be misleading.
Left alignment; desktop rail / main workspace, overlay single-column; 4/8/16/24/32 px spacing family. Status is always in words. Native buttons, links, select and disclosure provide keyboard behavior. Outline and current-section text distinguish the active view. No motion, external typefaces, photos, CDN or telemetry.

## Handoff states (proposed, not an implemented protocol)

| Event | Manager / overlay meaning | Next action |
| --- | --- | --- |
| Missing connection or capability snapshot | Local editing only; not applied, not measured. Unknown differs from an explicitly disabled effect. | Read a new snapshot when a supported runtime connects. |
| Apply intent for revision R | Pending; retain previous confirmed values. | Await a response for this session and request, no blind resubmission. |
| Matching applied response | Promote acknowledged configuration/revision only. | Update local display; do not infer availability of other effects. |
| Conflict / stale revision | Nothing applied; retain draft and current known revision. | Read current config and offer comparison before explicit retry. |
| Late response, disconnect or device generation change | Do not apply a response belonging to another lifetime. Clear unconfirmed live data. | Re-establish current session and get a new snapshot. |
| Unknown build, protected mode or conflicting foreign file | Installation stays unavailable, give a specific reason. | Select supported Legacy story mode or resolve conflict externally. Never replace foreign files. |

Preset data contains a schema version and bounded declarative parameters, not executable paths or commands. Local saving and live applying are separate outcomes: only the store can report a durable save, only the runtime can report applied. Values, capability names, error/revision rules and fallback semantics must agree with Core before they are exposed as working controls. No fabricated numbers for unsupported GPU timings.

## Next implementation / approval boundaries

- P02.4: define and validate a bounded preset schema, source authenticity, atomic save/recovery and migration evidence. P02.5: wire a supported local protocol to a real desktop entry point; the current implementation target is native Rust/GPUI, with the same bounded IPC and frame ACK contracts. P02.6: native overlay input, focus release, DPI and frame-boundary application.
- Manager production navigation also includes Graphics, Performance, Installation, and Settings/diagnostics; these are **not implemented sections** in this focused wireframe. Installer and in-game acceptance require separate fixtures, native tests, and permission for actual game use. EN/RU and keyboard traversal must be re-tested on those surfaces.
- Design review: check the empty manager and unavailable overlay, local preset selection, English text and 200% zoom. This page neither applies settings nor changes the game directory.
- Optional browser smoke: with Python Playwright and a local Chromium executable installed, run `python docs/product/check_wireframes.py "C:/path/to/chrome.exe"`. It uses temporary browser data, serves no HTTP requests, and does not install dependencies.
