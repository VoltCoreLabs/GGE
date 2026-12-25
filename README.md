# GTA Graphics Engine

Проект графического мода для **GTA V Legacy, сюжетный режим, Windows x64, D3D11 (FL11_0+)**. Enhanced не поддерживается. Разработка идёт на собственном воспроизводимом D3D11-стенде, отдельно от будущей проверки разрешённых графических входов игры.

Сейчас в репозитории есть собственная синтетическая HDR-сцена с нативными входами и диагностическим экспортом PNG, оригинальные SM5/DXBC-пакеты (включая SDR preview и лабораторную автоэкспозицию), CPU-компилятор графа, bounded GPU query ring и отдельные механизмы владения D3D11-ресурсами и восстановления ограниченного состояния. Desktop Manager и Manager-only Setup используют чистый Rust/GPUI с нативным Windows backend, локальным codec/хранилищем пресетов, read-only discovery/preflight и закрытым IPC к собственному D3D11-стенду. Нативная accessibility и проверка установленного Manager входят в Windows acceptance. Старые доказательства desktop реализации остаются историческими.

**Это ещё не игровой продукт:** нет подтверждённой сборки GTA Legacy, работающего игрового runtime, игровых эффектов, native overlay, live FPS или авторизованного установщика мода для реальной игры. Неподписанный Manager-only Setup не устанавливает игру и не повышает статус P03.3/P03.4/релиза. Не помещайте файлы проекта в каталог игры.

## Разработка

Требуется Rust 1.100.1 (версия и компоненты в `rust-toolchain.toml`), Windows x64 MSVC, Visual Studio Build Tools с C++ и Windows SDK. Manager/Setup собираются штатным Cargo через официальный GPUI Windows backend с D3D11, без браузерного runtime и отдельного frontend toolchain. Из корня репозитория:

```text
cargo xtask status
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --features gge-setup/native-ui -- -D warnings
cargo test --locked --workspace --all-targets --features gge-setup/native-ui
cargo run --locked -p gge-manager
```

Первая команда читает и проверяет реестр **всех 35 активных задач** действующего плана (только Legacy story mode) и печатает реализованный и независимо подтверждённый процент. Не подменяет запуск игры или измерение FPS. CI запускается только на Windows: переносимые Rust-тесты, нативные WARP/IPC/installer fixtures, accessibility и актуальные release-артефакты MSVC x64. `cargo run -p gge-manager` запускает отдельный desktop Manager, а не игру. Локальный dev Setup UI без пакета не выдаётся за release Setup.

Собрать неподписанный Manager-only однофайловый `Setup.exe` (только сборка, не установка):

```powershell
./scripts/build-manager-setup.ps1
```

Скрипт собирает реальный `gge-manager.exe`, фиксирует его точный SHA-256 и версию, передаёт их нативному Setup build gate проверяет PE-версию обоих EXE, уровень запуска Setup `asInvoker` (`uiAccess=false`) из встроенного манифеста, все 16 фактических DXBC-объектов рендерера GPUI, собранных через Windows SDK FXC и байт-в-байт alias `target/x86_64-pc-windows-msvc/release/Setup.exe`. Release Setup без проверенного Manager payload не собирается. Никаких скачиваний пакетов в установленном продукте или автоматических запусков GTA. Hosted Windows CI проверяет реальную установку/repair/uninstall только Manager, точные хеши, установленный Manager UI (offline RU/EN и фактический IPC ACK к WARP); это не проверка чистой потребительской Windows без SDK и не публичная подпись.

Подробнее: [Manager](apps/manager/README.md), [Setup](apps/setup/README.md), [D3D11-стенд](crates/test-harness/README.md), [профайлер](crates/profiler/README.md).

- [План, владельцы и зависимости](docs/plan.md)
- [Текущий статус, критерии процентов и доказательства](docs/status.md)
- [Архитектура и границы работы модулей](docs/architecture/contracts.md)
- [ADR: стенд и доказательства совместимости](docs/adr/0001-evidence-before-integration.md)
- [ADR: нативный GPUI Manager и Setup](docs/adr/0003-native-gpui-desktop.md)
- [Командный процесс](AGENTS.md)

MIT распространяется на собственные материалы этого репозитория; внешние компоненты сохраняют свои лицензии. Проект не поставляет GTA, ENB, их ресурсы или пресеты.
