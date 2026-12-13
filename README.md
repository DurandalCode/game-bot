# Game Bot

Инструменты для подготовки игровых экспериментов, адаптации стратегии и восстановления бота.

## DatsEscape

- [Интерактивный повтор финала, удачная партия Tide Flex и карты тренировок 54–57](escape-bench/results/datsescape-final/report.md)
- [Исследование эвакуации](escape-bench/results/pc-evac/report.md)
- [PvP «Таможня 2.8»](escape-bench/results/customs-28/report.md) и [эксперименты после 2.8](escape-bench/results/customs-29/report.md)

## План хакатона

- [Спецификация полигона, анализаторов и бота](docs/datsescape-training-spec.md)
- [Итоги вечерней репетиции 10 декабря и действия на старте](docs/datsescape-evening-2026-12-10.md)

- [Что ещё проверить и как провести репетицию на большой змейке](docs/datsescape-rehearsal.md)
- [Готовность и распределение задач](docs/datsescape-readiness.md)
- [Стартовый промпт для ведущего чата](docs/datsescape-start-prompt.md)
- [Памятка автономной тренировки](docs/datsescape-autopilot.md)

## Навыки и инструменты

- [Стенд по правилам игры](.agents/skills/game-testbed-from-rules/SKILL.md)
- [Руководитель тренировки](.agents/skills/game-training-lead/SKILL.md)
- [Генератор сценариев](tools/scenario-generator/README.md)
- [Проверка восстановления и пример запуска](docs/reliable-run.md)

## Эксперименты

- [Змейка со скрытой сменой награды](docs/snake-rule-switch.md)
- [Восстановление скрытой награды по ходу матча](docs/online-reward-model.md)
- [Большой прогон змейки](docs/datsescape-large-run-report.md)
- [Rust-арена, REST-боты и замер подбора стратегии](docs/rest-strategy-benchmark.md)
- [Проверка способов расходовать тренировочный бюджет на Canals](docs/canals-training-strategy.md)

## Игровые исходники

- [Локальная 3D-змейка и Rust-планировщик](docs/snake-runtime.md) — исходники в `src/`, `rust-analyst/` и `tests/`.
- [Rust-обвязка бота](docs/rust-harness.md) — игровой цикл, журнал и восстановление в `bot/`, управление из MCP через локальный интерфейс.
- [Rust-арена змейки](engine/README.md) и [Rust-арена Canals](canals-engine/README.md).
- [Локальная арена Canals](arenas/canals/DATSSOL.md) — автономный стенд в `arenas/canals/`.
- [Фоновые компоненты](components/) — детектор, советник и постматчевый анализатор.
- [Артефакты и данные по чатам](artifacts/README.md) — пакеты прогонов, журналы, отчёты и исходники экспериментальных запускателей.
