# GTA Graphics Engine

Проект графического мода для **GTA V Legacy, сюжетный режим, Windows x64, D3D11 (FL11_0+)**. Enhanced не поддерживается. Разработка идёт на собственном воспроизводимом D3D11-стенде, отдельно от будущей проверки разрешённых графических входов игры.

Сейчас в репозитории есть собственная синтетическая HDR-сцена с нативными входами и диагностическим экспортом PNG, оригинальные SM5/DXBC-пакеты (включая SDR preview и лабораторную автоэкспозицию), CPU-компилятор графа, bounded GPU query ring и отдельные механизмы владения D3D11-ресурсами и восстановления ограниченного состояния. Tauri/React Manager – desktop shell с реальным ответом о неподключённом runtime; есть локальный codec/хранилище пресетов и read-only discovery/preflight с явными метаданными.

**Это ещё не игровой продукт:** нет подтверждённой сборки GTA Legacy, работающего игрового runtime, игровых эффектов, native overlay, live FPS или установщика мода с доказанной установкой/откатом/удалением. CI собирает отдельный неподписанный Manager-only Setup, но не устанавливает игру. Не помещайте файлы проекта в каталог игры.

## Разработка

Требуется Rust 1.99.1; версия и компоненты указаны в `rust-toolchain.toml`. Из корня репозитория:

```text
cargo xtask status
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
```

Первая команда читает и проверяет реестр **всех 35 активных задач** действующего плана (только Legacy story mode), затем печатает реализованный и независимо подтверждённый процент. Не подменяет запуск игры или измерение FPS. CI запускается только на Windows: здесь выполняются переносимые unit-тесты, нативные проверки WARP, сборка release MSVC x64 и строгий native smoke Manager.

Для desktop shell в `apps/manager` нужны Bun 1.4.4, Windows MSVC и Tauri prerequisites:

```text
bun install --frozen-lockfile
bun run typecheck
bun run lint
bun run test
bun run build
bun run tauri dev
```

`bun run tauri dev` запускает Manager, а не игру; `bun run dev` – браузерный preview, не подтверждение native IPC. Подробнее: [Manager](apps/manager/README.md), [D3D11-стенд](crates/test-harness/README.md), [профайлер](crates/profiler/README.md).

- [План, владельцы и зависимости](docs/plan.md)
- [Текущий статус, критерии процентов и доказательства](docs/status.md)
- [Архитектура и границы работы модулей](docs/architecture/contracts.md)
- [ADR: стенд и доказательства совместимости](docs/adr/0001-evidence-before-integration.md)
- [Командный процесс](AGENTS.md)

MIT распространяется на собственные материалы этого репозитория; внешние компоненты сохраняют свои лицензии. Проект не поставляет GTA, ENB, их ресурсы или пресеты.
