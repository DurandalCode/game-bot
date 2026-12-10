# Game Bot

Инструменты для подготовки игровых экспериментов, адаптации стратегии и восстановления бота.

## План хакатона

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
- [Большой прогон змейки](docs/datsescape-large-run-report.md)
- [Проверка способов расходовать тренировочный бюджет на Canals](docs/canals-training-strategy.md)

## Игровые исходники

- [Локальная 3D-змейка и Rust-планировщик](docs/snake-runtime.md) — исходники в `src/`, `rust-analyst/` и `tests/`.
- [Локальная арена Canals](arenas/canals/DATSSOL.md) — автономный стенд в `arenas/canals/`.
- [Фоновые компоненты](components/) — детектор, советник и постматчевый анализатор.
- [Артефакты и данные по чатам](artifacts/README.md) — пакеты прогонов, журналы, отчёты и исходники экспериментальных запускателей.
