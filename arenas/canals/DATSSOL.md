# Эксперимент DatsSol / Canals

`game_bot.datssol` содержит исторический адаптер и оригинальную арену Canals. Эксперимент использует копию исходного game-bot. Существующие точки входа 3D-арены сохранены.

## Воспроизведение

Нужны Python 3.12+, Rust, uv и доступ к локальному TCP. Фоновые вызовы моделей используют авторизованный `codex exec`. При отсутствии моделей можно запустить локальную функциональную проверку с пустым `--enable-models`. Такой прогон держит три варианта моделей на стартовом JSON.

```sh
uv sync --locked
cargo build --locked --release --manifest-path rust-analyst/Cargo.toml
uv run python -m game_bot.datssol.experiment archive \
  --archive /path/to/datssol-api-research --out .game-bot/datssol/archive
uv run python -m game_bot.datssol.experiment smoke \
  --rust rust-analyst/target/release/game-bot-rust-analyst \
  --out .game-bot/datssol/smoke --turns 52 --tick-ms 600
uv run python -m game_bot.datssol.analyze --kind smoke \
  --suite .game-bot/datssol/smoke --out .game-bot/datssol/smoke-audit.json
uv run python -m game_bot.datssol.experiment series \
  --rust rust-analyst/target/release/game-bot-rust-analyst \
  --out .game-bot/datssol/series --turns 180 --tick-ms 600
uv run python -m game_bot.datssol.analyze --kind series \
  --suite .game-bot/datssol/series --out .game-bot/datssol/series-audit.json
```

Команда `steady` использует те же исходные правила Canals на протяжении всего матча. `--seeds` задаёт набор сидов запуска. Финальная сверка `--kind series` требует всех десяти сидов. Стартовый JSON лежит в `examples/datssol-strategy.json`.

## Источники измерений

- `archive-contract.json` хранит статистику реплея заголовков и HTTP-трассу тестового контракта. Полное состояние для одного предложения дополнено вручную по правилам. Файлы `turns.csv` и `archive-text.txt` берутся из исходного архива.
- `seed-*.json` содержит настройки, фактическое расписание, результаты каждого тика и каждого игрока, принятые HTTP-команды, запросы и ответы фоновых аналитиков и историю ревизий. Ответы моделей помечены именем провайдера.
- `shadow_settled` рядом хранит прогноз Rust и очки, рассчитанные в независимой копии арены при подстановке альтернативы. `actual_one` и `actual_three` — разницы с ожиданием при тех же начальных условиях. На первом тике ветки используются команды остальных игроков из матча. На следующих двух команды отсутствуют.
- `analyze` повторно рассчитывает игру по принятому журналу. Проверка охватывает очки, заряд, число реле, версии контракта и стратегии, один принятый план за тик и исходы игроков. Арена и HTTP-исполнитель доступны только по loopback. План принимается в течение 600 мс от публикации тика. Задержка процесса не сокращает следующее окно.
