# Проверка сборки 2.9

Для пересчёта по готовым таблицам из каталога v29 в PowerShell

```powershell
python -B review.py control stress
python -B audit.py control stress
```

Первая команда сводит таблицы, проверяет парность по карте и старту и перебирает знаки разностей. Вторая независимо выводит баллы из мест и сверяет среднюю разницу и p свёрткой сумм. Под нулём понимается место ниже 50-го.

Для нового прогона взять отдельную чистую копию исходников из [описи](../base.sha256) с сохранением путей относительно снимка keep28 и добавить лежащий здесь escape-bench/Cargo.lock. Он был взят из основной папки, поскольку в снимке его нет. В корень копии положить [патч](customs29.patch), [run.py](run.py), [review.py](review.py), [audit.py](audit.py) и [контрольные счётчики](check-base.json) чистой 2.8 на 29000. Папка должна быть отдельным корнем Git либо лежать вне Git. Зависимости берутся из локального кэша. Из корня новой копии

```powershell
git -c core.autocrlf=false apply --no-index --check customs29.patch
git -c core.autocrlf=false apply --no-index customs29.patch
python -B -c "import subprocess as s;exit(s.call('cargo test --manifest-path escape-bench/Cargo.toml --frozen --target-dir build -j 1 --lib --bin arena --quiet -- --test-threads=1'.split(),creationflags=s.BELOW_NORMAL_PRIORITY_CLASS))"
python -B -c "import subprocess as s;exit(s.call('cargo build --manifest-path escape-bench/Cargo.toml --release --frozen --target-dir build -j 1 --bin arena'.split(),creationflags=s.BELOW_NORMAL_PRIORITY_CLASS))"
python -B run.py control stress check
python -B review.py control stress
python -B audit.py control stress
```

Две параллельные симуляции BelowNormal, без сетевых обращений. Повторный запуск в той же папке пропускает готовые файлы после сверки отпечатка сборки. В другой сборке используйте отдельную папку для результатов. Экспериментальные варианты wide28 и early28 не требуются. Патч не подключает отправитель команд.
