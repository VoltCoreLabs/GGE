# GGE Manager Setup (Windows x64)

Нативный пользовательский установщик **только GGE Manager** для разработки: Rust, GPUI 0.3.0 с официальным Windows/D3D11-бэкендом, интерфейс RU/EN. Он не устанавливает графический мод в GTA V, не запускает игру, не требует повышения привилегий и не использует Tauri, WebView или NSIS.

## Сборка и запуск

На настоящем Windows x64 с закреплённым Rust 1.100.1, MSVC и Windows SDK из корня репозитория:

```powershell
pwsh -File .\scripts\build-manager-setup.ps1
```

Скрипт собирает Manager, фиксирует SHA-256 и трёхкомпонентную Cargo-версию, затем собирает `gge-setup` с `bundle-manager` и проверяет точный бинарный alias `target\x86_64-pc-windows-msvc\release\Setup.exe`. Параметр `-ManagerAlreadyBuilt` требует предварительной сборки через `pwsh -File .\scripts\build-native-manager.ps1`: точный release `gge-manager.exe` и неизменяемая без перезаписи JSON-квитанция в его release-каталоге, привязанная к SHA-256 EXE, SDK FXC и наборам 16 DXBC из реальных Cargo build-script-executed событий. Обе сборки проверяют именно объявленные Cargo x64 release OUT_DIR (включая вложенную схему Cargo 1.100), а не произвольное сканирование каталогов; debug/пустые/предкомпилированные override-шейдеры не принимаются. Встраиваются только проверенные реальные байты Windows x64 PE; версия ресурсов обоих EXE имеет вид `major.minor.patch.0` (ARP использует `major.minor.patch`), манифест Setup — `asInvoker`, `uiAccess=false`. Release без настоящего Manager payload не предусмотрен. Скрипт выполняет только сборку и проверку артефактов, а не установку.

Для разработки UI без payload можно использовать `cargo run --locked -p gge-setup --target x86_64-pc-windows-msvc --features native-ui` в debug-профиле. Действия установки, обновления, восстановления и удаления без bundle недоступны; это не распространяемый Setup.

В собранном `Setup.exe` доступны явные действия Install, Repair, Update, Uninstall и запуск проверенного установленного Manager. Перед изменениями требуется подтверждение. `--uninstall` только открывает режим подтверждения удаления, а не выполняет скрытое удаление.

## Область изменений и сохранение данных

Используются реальные Known Folders текущего пользователя, а не произвольные пути или переменные окружения для выбора назначения:

- `LocalAppData\VoltCoreLabs.GGE.NativeSetup\Manager\gge-manager.exe` — активный Manager;
- `LocalAppData\VoltCoreLabs.GGE.NativeSetup\Maintenance\Setup.exe` — проверенная обслуживающая копия;
- `LocalAppData\VoltCoreLabs.GGE.NativeSetup\Control\` — собственные owner/lock, intent, prepared и append-only receipt записи;
- `Programs\GGE Manager.lnk` — собственный ярлык в меню «Пуск» текущего пользователя;
- `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\VoltCoreLabs.GGE.NativeManager` — точная собственная запись удаления. На чистом текущем аккаунте допускается отсутствие только конечного общего ключа `Uninstall` при уже существующей и проверенной цепочке до `CurrentVersion`. Чтение состояния, запрос Install и Cancel его не создают. Только явно подтверждённая Install после долговременной записи prepared может по относительному нативному пути создать именно отсутствующий `Uninstall` и затем свою запись. Чужой/перенаправленный ключ, отказ доступа и отсутствие более раннего родителя не считаются чистым состоянием; HKLM не используется.

Владелец и ревизии привязаны к идентичности локального NTFS-объекта, SHA-256 и точным ожидаемым байтам; действия сверяют текущую ревизию, работают под блокировкой и не принимают совпадение имени/содержимого за право перезаписать чужой файл. Неизвестные/изменённые артефакты, ссылки, обнаруженные legacy-установки и конфликты блокируют операцию. Repair восстанавливает отсутствующие собственные файлы того же проверенного пакета, Update использует другой проверенный пакет без понижения версии. В панели «Локальное обновление» показаны актуальная ожидаемая версия/SHA-256 активной ревизии, номер ревизии и версия/SHA-256 встроенного в запущенный Setup пакета, а также причина недоступности Update. Отдельно полученный и независимо проверенный локальный Setup пользователь запускает сам; интерфейс ничего не скачивает и не запускает автоматически. Совпадающие байты, более старая версия, отсутствие активной записи, необходимость Repair или резерв истории не допускают Update; другой пакет той же версии разрешается прежней политикой, но не выдаётся за более новую версию. При отдельном подтверждении Update повторно показываются точные текущая/предлагаемая идентичности и ревизия. Эти локальные версии и хеши не подтверждают публичную подпись или доверенного издателя. Отдельные данные Manager `LocalAppData\io.voltcorelabs.gge.manager` (пресеты и пользовательские настройки) и соседние файлы Setup не изменяет.

Uninstall удаляет только подтверждённый Manager, свой ярлык и свою запись HKCU. Общий ключ `Uninstall` и его чужие значения/записи не удаляются, даже если этот Setup создал отсутствовавший конечный ключ при Install; Repair/Update/Uninstall не создают отсутствующий общий ключ. Если проверенная обслуживающая копия `Setup.exe` сохранилась, она остаётся вместе со служебным состоянием и собственными пустыми каталогами; это не полное удаление без следов. После нулевой записи журнал допускает не более 32 ревизий; последняя зарезервирована исключительно для Uninstall, после исчерпания доступных ревизий повторная установка недоступна.

Если операция прервалась (`Interrupted` / `Incomplete`), собственные файлы могли быть изменены частично. Журнал и оставшиеся private staging/backup сохраняются; обычные изменения блокируются. Узкое исключение — явная проверка и отдельное подтверждение завершения уже полностью применённого Update, когда отсутствует только последняя квитанция. Setup сверяет точного владельца, непрерывную историю, канонические intent/prepared, встроенный пакет и исходный Setup, новые собственные Manager/Setup, ярлык и регистрацию. Не допускаются staging/backup, дополнительные записи, чужие или смешанные файлы. Подтверждение заново проверяет точный токен и публикует только отсутствующую квитанцию без перемещения/удаления файлов приложения или изменения Registry. При отмене записи нет; при отказе сохраняется незавершённое состояние. Это не откат или восстановление частично применённого Update. Не предусмотрены автоматический откат, удаление неизвестных файлов, гарантия атомарности между файловой системой и Registry или устойчивость к отключению питания. Произвольные конкурентные изменения Registry другим процессом того же пользователя не являются поддерживаемой границей изоляции. В окне Setup отдельная RU/EN панель «Проверка и восстановление» показывает фактический этап проверки и закрытый код отказа без путей, SID, содержимого журналов или персональных данных. `Incomplete` не доказывает, что состояние принадлежит Setup: оно может быть незавершённым либо неподтверждённым. Панель предлагает сохранить данные и выполнить повторную проверку либо обратиться в поддержку; для точного допустимого незавершённого Update доступна отдельная проверка завершения квитанции. Она не даёт разрешения на откат. Repair остаётся отдельным подтверждаемым действием только для валидной активной ревизии с отсутствующими собственными артефактами и подходящим пакетом/источником; при недоступности Repair или исчерпании истории интерфейс не обещает готовность к установке. Во время новой проверки прежняя рекомендация скрывается, а после успешного чтения обновляется. Пресеты и игровые файлы не затрагиваются.

## Проверки

Windows-тесты `cargo test --locked -p gge-setup --all-targets --features native-ui` проверяют нативные операции на изолированных временных каталогах и собственных fixture-ключах HKCU. `tests/native-setup-smoke.ps1` предназначен **только для disposable GitHub-hosted Windows CI**: реальный release Setup через UIA выполняет Install → Repair → Uninstall → Reinstall, проверяет установленный Manager и хеши, сохранность пользовательских/посторонних данных и удаление собственных регистраций. Фиксированная цепочка HKCU проверяется до запуска, на Ready, при запросе Install и после Cancel без создания ключей fixture-ом; только реальная подтверждённая установка должна создать отсутствовавший конечный ARP-ключ и собственную запись. На созданном Setup общем ключе отдельные точные тестовые значение/соседняя запись проверяются через Repair, Uninstall и Reinstall; ранее существовавший общий ключ наблюдается только для чтения. После удаления убираются исключительно собственные fixture-маркеры, общий ключ остаётся. Режим `-LeaveInstalledForManagerSmoke` оставляет проверенный Manager для отдельной UI-проверки; `-UninstallOnly` выполняет последующее подтверждаемое удаление. Эти сценарии являются обязательными gates, а не заявлением об уже пройденном Windows CI. Не проверены установка GTA, потребительская Windows без SDK, публичная подпись и коммерческий выпуск.

### Отдельная заготовка подписанного Legacy-пакета (P03.3, ограниченный scope)

Обычный Manager-only build и его нативные CI/UIA проверки не меняются. Явный Legacy flavour требует Manager, предварительно собранный через `scripts/build-native-manager.ps1` с точной renderer event receipt (`-ManagerAlreadyBuilt`), exact local source spelling, no links and disjoint source vs writable target/toolchain cache/absolute canonical effective TEMP, TMP (and TMPDIR if set) before Cargo or output creation. If Windows exposes a short TEMP alias, choose a separate exact local temporary directory for the build environment. The read-only Windows [SUBST](https://learn.microsoft.com/windows-server/administration/windows-commands/subst) listing and [mountvol /L](https://learn.microsoft.com/windows-server/administration/windows-commands/mountvol) volume identities refuse substituted drives and ambiguous alternate drive letters on one physical volume. These are finite preflight observations, not protection against a hostile same-user remount after the check.
Явный вариант `bundle-legacy-release` также требует реальный Manager PE и
дополнительный **уже подписанный** каталог release package. Он не загружает
пакет, не подписывает его, не извлекает игровые файлы на диск и не запускает игру.

```powershell
./scripts/build-manager-setup.ps1 -ManagerAlreadyBuilt `
  -LegacyReleaseRoot 'C:\absolute\signed-release' `
  -LegacyReleaseVersion '1.2.3' `
  -LegacyManifestSha256 '<64 lowercase hexadecimal SHA-256>'
```

Этот явный вариант проверяет ожидаемые version и SHA-256 аутентифицированного
канонического manifest, открывает точный Windows NativeRoot, удерживает и повторно
проверяет полный инвентарь, читает только подписанные байты, собирает bounded
`GGEEMBED` и повторно проверяет весь immutable envelope. Build.rs не создаёт
payload до прохождения production trust проверки; production signing catalogue
**пуст**, поэтому сейчас вариант отклоняет даже корректно подписанные тестовые
пакеты. Нет CLI для ключа, trust override, fixture feature или fallback в
Manager-only. Fixture signing key остаётся только в unit-test scope installer.
Неверный ожидаемый version/manifest, изменённый payload, extra/ADS/alias, чужой
ключ, неверная подпись и неподтверждённый каталог отклоняются.

Каждая явная попытка сборки создаёт **новый** каталог
`target/legacy-release/attempt-<unique-id>/x86_64-pc-windows-msvc/release/Setup.exe`.
Предыдущие Cargo cache/OUT_DIR, Setup или gge-setup.exe не переиспользуются и
не перезаписываются, неудачная попытка остаётся для проверки. Повторный запуск
raw Cargo с существующим target cache не является новым release qualification.
Максимум game envelope 256 MiB проверяется по аутентифицированным длинам до
резервирования/стрима, суммарные payload 384 MiB, готовый Setup PE 512 MiB
(существующий предел maintenance executable). Стандартный
Manager-only alias и установленные файлы этим сборочным вариантом не меняются.
При запуске потенциального Legacy flavour повторно проверяется точный
компилированный envelope/hash/версия/manifest SHA; окно показывает только
read-only подтверждённый package receipt и явное «установка игры недоступна».
Отказ embedded verifier блокирует Manager setup session, а не игнорируется.
Manager-only maintenance может хранить собственный точный Setup executable в
своём app-data, но нет нового writer в game directory. Авторизация реальной
установки, подключение проверенного P03.2 transaction engine, полный Setup release,
публичная подпись и clean consumer Windows остаются отдельными незакрытыми воротами.

После обычной Manager-only native сборки отдельный hosted-only проверочный сценарий
`./apps/setup/tests/legacy-package-refusal.ps1` строит отказ с canonical manifest,
неизвестным ключом и нулевой подписью, требует точный production `NoTrustedKey`,
отсутствие нового Legacy executable и неизменные source/Manager-only SHA-256.
Он также проверяет отказы для реальных перекрывающихся source/target, actual substituted drive и source/TEMP до Cargo с неизменным инвентарём. Он не запускает инсталлятор и не является проходом полноценной release сборки.
