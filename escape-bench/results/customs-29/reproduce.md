# Воспроизведение офлайн

Для пересчёта без симуляции из этой папки в PowerShell

```powershell
python -B review.py select control stress
python -B audit.py select control stress
```

Первая команда проверяет пары и пересчитывает таблицы по исходным итогам синтетических матчей. Вторая независимо пересчитывает баллы по местам, нули и двустороннее p методом свёртки распределения сумм. Для каждой карты обеим версиям меняется знак разности одновременно по всем её стартам. Вероятность считается по абсолютной величине, включая равенство. Доверять выводам о повторяемости по отдельным стартам как независимым нельзя.

## Сборка

Для полного повторения использовать новую изолированную папку, где лежат исходники из [перечня](base.sha256) с сохранением путей относительно снимка `keep28`. Добавить локальный `escape-bench/Cargo.lock` из этой папки (в самом снимке он отсутствовал), `run.py`, `review.py`, `audit.py`, `baseline.py` и `screening.patch`. Для проверки самого кандидата использовать ещё одну чистую копию в подпапке `candidate` и файл `wide28.patch`. Обе копии должны быть вне основного дерева Git либо использовать отдельный корень Git. Патчи альтернативные, каждый применяется к чистому снимку. Для Cargo нужны уже кэшированные зависимости. Сеть и игровые данные не используются.

```powershell
function Build-LocalArena([string]$Manifest, [string]$Output) {
    python -B -c "import subprocess as s,sys;exit(s.call(['cargo','build','--manifest-path',sys.argv[1],'--release','--frozen','--target-dir',sys.argv[2],'-j','1','--bin','arena'],creationflags=s.BELOW_NORMAL_PRIORITY_CLASS))" $Manifest $Output
    if ($LASTEXITCODE) { throw 'arena build' }
}
Build-LocalArena escape-bench/Cargo.toml build
python -B baseline.py
git apply --no-index --check screening.patch
git apply --no-index screening.patch
Build-LocalArena escape-bench/Cargo.toml build
python -B run.py select check
python -B review.py select
python -B run.py control stress
python -B review.py control stress
python -B audit.py select control stress
Push-Location candidate
git apply --no-index --check ../wide28.patch
git apply --no-index ../wide28.patch
python -B -c "import subprocess as s;exit(s.call('cargo test --manifest-path escape-bench/Cargo.toml --frozen --target-dir ../test-build -j 1 --lib --bin arena --quiet -- --test-threads=1'.split(),creationflags=s.BELOW_NORMAL_PRIORITY_CLASS))"
Build-LocalArena escape-bench/Cargo.toml ../test-build
Pop-Location
python -B audit.py candidate
```

Проверка `audit.py candidate` предполагает, что на отборе снова выбран `wide28`. Не смешивать CSV от разных сборок. Скрипт `run.py` пропускает готовые файлы только после сверки отпечатка локального бинарного файла. Перемещения внутри одного матча могут влиять на других игроков, поэтому одинаковые стартовые позиции не гарантируют одинаковое дальнейшее поведение окружения.
