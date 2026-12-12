# Воспроизведение

Из корня `/Users/danilaorehov/DatsEscape`. Результаты поступят в новый каталог. Имя каталога должно быть свободно.

```sh
R=escape-bench/results/sol-selection-100
shasum -c "$R/binary.sha256"
shasum -c "$R/protocol.sha256"
python3 "$R/run.py" --out "$R/replay"
```

Команда запускает заново 100 полных матчей. В каждом сыром JSON записан массив `args` для индивидуального запуска `"$R/bin/population"`. Воспроизводятся карта, порядок команд, ротация и правило отбора. Настенные тайминги зависят от загрузки машины.

Снимок источников находится в `source/`. Бинарник собран для arm64 macOS на rustc 1.87.0. Сборка и тесты используют сохранённые библиотеки serde/serde_json с исходной release-сборки escape-bench. Штатный offline Cargo на этой машине не нашёл закреплённый itoa для escape-bench и rayon для полного пакета escape-engine. Тесты матчевого ядра собраны напрямую из тех же Rust-модулей. Интеграционный тест теневого воспроизведения через runner, которому нужны зависимости для ввода-вывода, пропущен.

```sh
shasum -c "$R/build-inputs.sha256"
bash "$R/build.sh" bin-rebuilt test
cargo test --locked --offline --manifest-path "$R/source/escape-strategy/Cargo.toml" --target-dir /private/tmp/datsescape-sol-replay-strategy
```

Для зачётного повтора используется исходный замороженный бинарник. Сборочный скрипт пишет новый файл рядом и позволяет отдельно проверить исходники и тесты.
