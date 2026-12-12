# Воспроизведение и перенос

Все команды выполняются из корня проекта в отдельном терминале PowerShell. Нужны Rust, Python 3.10+ без внешних модулей и зависимости Cargo в кэше. Стенд собран отдельно от рабочих программ. Скрипты заново записывают одноимённые CSV в этом каталоге.

## Настройка Таможни 2.2

С актуальным кодом достаточно указать `--policy customs22`. При необходимости к этой опции можно добавить `--strategy-file escape-bench/results/customs-genome/balance-7x8/experiment-50.json`. Обе формы используют встроенный геном и поддержку союзников. Вторая форма сверяет все значения с файлом и отклоняет несовпадения. Через `--policy customs21` тот же файл включает только геном.

## Rust и симуляция

```powershell
$dir = "escape-bench/results/customs-22"
$target = "escape-bench/target/customs22"
cargo build --manifest-path escape-bench/Cargo.toml --release --offline --locked --bin arena --target-dir $target
python "$dir/study.py" regression
python "$dir/study.py" select --jobs 6
python "$dir/study.py" control --jobs 6
python "$dir/study.py" factorial --jobs 6
python "$dir/compare.py"
```

Бинарник проверяется по SHA-256 в начале и конце каждого блока. Для других сборок хэш файла может отличаться. Проверка regression сравнивает исходные поля JSON, кроме измерений времени, с эталоном Windows. Исходная проверка была выполнена на неизменённой 2.1 из 705ac56 до добавления тактик и повторена после них. Параметры фиксированной карты 22000, мира 22000, соперников 32000, одна копия customs21, ротация 0. Получено 116 игровых, 58 турнирных, 161 убийство, 79 смертей, 26 отозванных и 45 штрафа. Одинаковый SHA-256 нормализованного результата до и после — `6b3c2c63394dc5416b5fb2f7575c81b17c5951a10fc1483cf68877dc970894c0`.

| Сборка Windows release | SHA-256 arena.exe |
|---|---|
| До правок | `0d6ade7fc0619d23f7c5093837890cbeebf9063abe068e4e5300f9b32eac0da5` |
| Отбор | `656e803ef624cbeed4cc3257d500ec1845ae56471720dc6e455d82072d0619cf` |
| Контроль | `6aac79b36039bbd1d191b12b42409e33da115e1e7ccd7c75dcfa4b0e59170cb3` |

Использован rustc 1.95.0-nightly c7f5f3e0d. Между блоками добавлены тесты и окончательно задан конструктор customs22. Все имена и параметры отборочных вариантов сохранены. Повторный запуск отбора использует финальную сборку. На Mac подойдут те же аргументы Cargo и Python с путями от корня проекта, без переменных PowerShell. Для сравнения готовых данных достаточно запустить compare.py.

## Журналы и тесты

```powershell
$dir = "escape-bench/results/customs-22"
$target = "escape-bench/target/customs22"
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --lib --bins --target-dir $target
cargo test --manifest-path escape-bench/Cargo.toml --release --offline --locked --lib --test balance --test rules --target-dir $target
$env:ESCAPE_JOURNAL = (Resolve-Path .game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl).Path
$env:ESCAPE_STOP_BEFORE_ROUND = "18555-f8f418"
python "$dir/audit.py" $env:ESCAPE_JOURNAL $env:ESCAPE_STOP_BEFORE_ROUND
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --test customs_replay customs2 -- --ignored --nocapture --test-threads=1
$env:ESCAPE_START_ROUND = "18553-cf4bde"
$env:ESCAPE_CUSTOMS_STRATEGY = (Resolve-Path escape-bench/results/customs-genome/balance-7x8/experiment-50.json).Path
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --test customs_replay customs2 -- --ignored --nocapture --test-threads=1
```

Первый повтор нужен только для сверки старых решений, его общая контрольная сумма FNV-1a по 5 299 кадрам 2.1 до и после совпала — `6ea78f2d06c9c9ce`. Оценка показателей 7×8 выполняется вторым повтором. Переменные используются только офлайн-тестами текущего терминала. Журналы для аудита должны лежать рядом с суффиксами .jsonl и .raw.jsonl, содержать указанные идентификаторы и одну серию процесса. Сырые журналы не входят в комплект.

## Табло

`python escape-bench/results/customs-22/site.py` повторяет публичный GET статистики без авторизации и проверяет нужные раунды. Вместо запроса можно передать путь к выгрузке с раундами 39, 44 и 45 как первый аргумент. Старый снимок из server-v2/site содержит только первые 40 раундов. Внешний источник может меняться.

## Перенос исходников

[Патч](customs22.patch) содержит девять файлов относительно 705ac56. Прямая проверка на копиях файлов этой ревизии и обратная проверка в рабочем дереве прошли. На Mac с чужими правками сначала выполнить `git apply --check /путь/customs22.patch` из корня DatsEscape. Если проверка покажет расхождение, объединить изменения вручную, сохранив местные правки. Патч не включает конфигурацию запуска, готовые бинарники, журналы и данные исследования.

* Для политики нужны `bot/src/main.rs`, `bot/src/surveyor.rs`, `escape-bench/src/{lib,customs_v2,customs_v22,pack,lineup}.rs`.
* Для счётчиков стенда и офлайн-проверок добавлены `escape-bench/src/bin/arena.rs` и `bot/tests/customs_replay.rs`. Тест генома читает уже существующий `escape-bench/results/customs-genome/balance-7x8/experiment-50.json`.
* Для воспроизведения нужны каталог `escape-bench/results/customs-22/` и совместимые исходники репозитория, включая `escape-engine` с test-server-7x8, `rivals` с server-v2, customs_v21, customs_genome, hunt и зависимости обоих Cargo.toml. На совместимой 2.1 самостоятельный experiment-50 доступен через её существующее поле genome. У customs22 уже встроен experiment-50. После обновления можно по желанию передать тот же JSON для проверки параметров. Другие наборы отклоняются. Исторический патч не содержит это обновление.
