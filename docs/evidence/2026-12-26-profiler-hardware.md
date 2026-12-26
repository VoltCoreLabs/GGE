# P01.3 — физическая проверка bounded GPU profiler

**26.12.2026, P01.3 verified.** Узкий критерий [оригинала ТЗ](../GTA_Graphics_Engine_TZ.md), §13: query correctness, no stall, raw report; [контракт профайлера](../../crates/profiler/README.md). Не проверка игрового FPS, физической производительности GGE/ENB, P01.4 или Q01.

## Код и ранее принятый native результат

- [PR #58](https://github.com/VoltCoreLabs/GGE/pull/58), реализация `4fb054ae7e65a8a616e09eccb121fb11fe1537b2`, проверенный head `db0b64a77975c4c6784baa94d1331481dc959712`, tree `b3cc932125d120a34bc8b10600fb15f44e49f9a7`. [Windows x64 SDK FXC / WARP run 51802014364](https://github.com/VoltCoreLabs/GGE/actions/runs/51802014364/job/160147159552) SUCCESS. Actual WARP fixture 12 rows, bounded ring full/pending/disjoint/error/unwind и calibration; source/contract проверены: poll oldest, ограниченные GetData(DONOTFLUSH), без wait/Flush/Map или per-frame allocation в render/poll path. Explicit fixture-only Flush/drain вне measured scope.
- Физическая проверка на принятом [#59](https://github.com/VoltCoreLabs/GGE/pull/59), exact clean detached source `e6112242cc9a652e26d815e041a6a41e25271a77`, tree `22beeddaacff629f16ac9d23e48367a61b34e9c3`. Независимое сравнение: между #58 и #59 все profiler paths, `crates/core`, `crates/gfx-d3d11`, Cargo.toml и Cargo.lock неизменны. [#59 Windows x64 CI](https://github.com/VoltCoreLabs/GGE/actions/runs/51930681880/job/160558749384) SUCCESS.

## Отдельное фактическое исполнение на физическом GPU

- Выполнено по разрешению владельца только на самостоятельном windowless test producer, не в игре; Windows x64, pinned Rust 1.100.1 MSVC.
- `cargo run --offline --release --locked -p gge-profiler --bin gpu_query_fixture -- --hardware`.
- UTC build + run: 2026-12-26T11:16:16.2120017Z → 2026-12-26T11:16:19.9574999Z, exit 0.
- NVIDIA GeForce RTX 5070, driver 617.42, actual FL11.1, software=false (no WARP fallback).
- Actual executable SHA-256: `AF995D6BD6581BA0D650970D2AF290AC4BAFED88B0CB3B025FE0E8D19AFFDDA5`.
- SHA-256 исходного полного canonical CSV: `2940D96741FF3C016A6921A0DEEEDCDAB6304B69C8966E76D4194E131E6D4378`. Полный raw receipt и executable/source/time provenance независимо проверены Main, QA и Controller. Исходный CSV содержит служебные adapter descriptor fields; не публикуются лишние идентификаторы/пути. Ниже только техническая проекция фактических timestamp/status полей, а не файл с указанным хешем.
- Actual workload `rgba8_clear_512x512_x16`; terminal receipt: backend=hardware, feature_level=11_1, software=false, valid=8, discarded=0, skipped_full=4, pending_observations=8.

| frame id | status | start tick | end tick | frequency Hz | elapsed ns |
| --- | --- | --- | --- | --- | --- |
| 0 | valid | 1798283779242332256 | 1798283779242341856 | 1000000000 | 9600 |
| 1 | valid | 1798283779242341856 | 1798283779242351200 | 1000000000 | 9344 |
| 2 | skipped_full | — | — | — | — |
| 3 | valid | 1798283779243571488 | 1798283779243583840 | 1000000000 | 12352 |
| 4 | valid | 1798283779243583840 | 1798283779243592896 | 1000000000 | 9056 |
| 5 | skipped_full | — | — | — | — |
| 6 | valid | 1798283779245089600 | 1798283779245100896 | 1000000000 | 11296 |
| 7 | valid | 1798283779245100896 | 1798283779245111744 | 1000000000 | 10848 |
| 8 | skipped_full | — | — | — | — |
| 9 | valid | 1798283779246676064 | 1798283779246688544 | 1000000000 | 12480 |
| 10 | valid | 1798283779246688544 | 1798283779246698976 | 1000000000 | 10432 |
| 11 | skipped_full | — | — | — | — |

Все ID 0–11 присутствуют, 8 калиброванных интервалов с одним наблюдаемым frequency=1 GHz и точным целочисленным пересчётом, 4 skipped_full без числовых значений, 0 discarded; 8 реальных pending observations. Последовательность и арифметика независимо проверены. Отсутствие timing при full не означает нулевую стоимость: работа producer продолжается.

Отдельный actual baseline harness на том же физическом GPU и owned G01 diagnostic fixture также завершились успешно, но не используются для утверждения конкретной производительности/игрового baseline. Никаких сравнительных результатов, game inputs, display FPS, P01.4 full, Q01/Q03/Q04 full или игровых G01–G11 из этого отчёта не следует. Счёт [реестра](../status.md): **10/35 (28,6%)**, GTA 0/11.
