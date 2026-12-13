# Отбор 2.8 на базе 2.6

Проверяем три независимых изменения. Маска `m28-N` равна сумме их номеров. Выключенные флаги оставляют исходные решения 2.6. Из 2.7 повторно взято только сближение, без задержки отзыва или дополнительной оценки неподвижной цели.

- **1.** На свободном патруле без уязвимого противника ближе 33 клеток повернуть по кольцу к ближайшему союзнику в радиусе 48, если рядом с ним есть соперник в радиусе 17. [Разбор](patrol/report.md).
- **2.** При трёх и более активных мышах временно вычитать 90 из оценки удара, если у цели останется больше 50 HP, а у атакующего не более 20 HP или до 50 HP без союзников в радиусе 9 от конца рывка. Совместное добивание компенсирует вычет. [Разбор](landing/report.md).
- **4.** На свободном патруле идти к видимой цели на дистанции 18–31 при базовой скорости 8. Остальные изменения 2.7, включая варианты отзыва, выключены. [Предыдущие испытания](../customs-27/report.md).

## План до контроля

Движок Rust `test-server-7x8-speed8`, население `server-v2`, 250 участников, 823×823, 900 ходов. Номер карты задаёт карту и мир, сид соперников больше на 10 000. Копии каждой политики являются отдельными игроками.

Факторный отбор проверяет все восемь комбинаций, включая базу. На 28101–28103 по две копии каждой версии проходят все 16 стартов за восемь перестановок. Сравнение средних между половинами таблицы при включении каждого флага описывает его вклад при разных сочетаниях. К контролю допускаются версии без недопустимых команд с ростом среднего турнирного результата, сохранением среднего игрового результата и нижнего квартиля турнирных баллов. Выбираем наибольшее среднее турнирных баллов, при равенстве — игровых очков и затем частоты топ-10. Маска сохраняется до запуска контроля.

Основной контроль проходит на 28301–28310 со сменой 12 стартов между шестью экземплярами каждой версии. Одиночный контроль на 28401–28410 меняет только участника на старте 0, плюс шесть копий каждого из 2.4, 2.5 и m26-4 в обоих составах. Для рекомендации на ПК нужны рост среднего турнирного результата в обоих контролях, сохранение Q1 основного контроля и отсутствие ошибок приказов. Отбор в контроль не входит. На ПК действует ранее выбранная ротация.

```powershell
cargo build --manifest-path escape-bench/Cargo.toml --release --offline --locked --target-dir escape-bench/target/customs22 --bin arena
foreach ($phase in "select","control","stress") {
    python -B -X utf8 escape-bench/results/customs-28/study28.py $phase --jobs 8
    if ($LASTEXITCODE -ne 0) { throw $phase }
}
```

Чтобы пересчитать таблицы из сохранённых данных без запуска матчей, добавить `--compare`. Скрипт проверяет выбор по `frozen.txt`, состав, параметры баланса и совпадение отпечатка сборки. Нужны скрипты экспериментов 2.2, 2.5 и 2.6.

## Дополнительные проверки

Вызов `paired28.py` требует обе таблицы контроля. Публичный GET выполняют `field28.py` и `live28.py`. Для назначения политики и проверки команд используется локальная запись на ПК. В замерах времени доступен отдельный [разбор](timing/report.md).

```powershell
$dir = "escape-bench/results/customs-28"
$target = "escape-bench/target/customs22"
python -B -X utf8 "$dir/paired28.py"
python -B -X utf8 "$dir/field28.py" 54
python -B -X utf8 "$dir/live28.py" 54
python -B -X utf8 "$dir/timing/timing.py"
cargo test --manifest-path escape-bench/Cargo.toml --release --offline --locked --target-dir $target --lib --bin arena
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --lib --bins
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --lib --bins --features early-observe
$env:ESCAPE_JOURNAL = (Resolve-Path .game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl).Path
$env:ESCAPE_START_ROUND = "18558-993201"
$env:ESCAPE_STOP_BEFORE_ROUND = "18559-03e935"
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --test customs_replay customs2 -- --ignored --nocapture --test-threads=1
$env:ESCAPE_STOP_BEFORE_ROUND = "18563-faebf2"
foreach ($policy in "customs26","customs28") {
    cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --test customs_replay $policy -- --ignored --nocapture --test-threads=1
}
cargo test --manifest-path bot/Cargo.toml --release --offline --locked --target-dir $target --lib customs28_matches_selected -- --ignored --nocapture
```

Контроль использовал исполняемый файл до добавления имени `customs28`. Псевдоним регистрируется после отбора, потому отпечаток пересобранного файла может отличаться. Повторный запуск серии с симуляцией обновляет таблицы. Для полного перезапуска на другой сборке все три серии требуется провести с одним и тем же бинарным файлом.
