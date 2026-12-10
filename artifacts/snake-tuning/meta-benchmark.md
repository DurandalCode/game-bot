# Фоновые мета-анализаторы на общей арене

10 параллельных матчей с сидами 101–110. В каждом 34 игрока, 300 тиков по 600 мс и пять скрытых изменений правил. Порядок событий и стартовые места менялись с сидом. Rust, Sol, Terra, Luna и фиксированный контроль начинали с одного JSON и использовали одну реализацию Rust-планировщика и HTTP-цикла. Контроль играл по стартовой стратегии. В состав также вошли все 24 старых Python-бота и пять старых Rust-ботов. У каждого аналитика было до пяти фоновых пересмотров. Модели работали с усилием low.

[Подробная разбивка по каждому из 34 ботов](meta-benchmark-by-bot.md)

## Итоги по десяти сидам

Δ — разница с фиксированным контролем внутри матча. После первой смены считаются очки, набранные с её тика. 95%-й интервал получен бутстрэпом десяти пар. Общая карта и разные стартовые позиции ограничивают причинную интерпретацию.

У всех четырёх аналитиков медиана разницы оказалась ниже нуля. Terra ближе всех к контролю по очкам после первой смены правил (−0,5). Luna ближе всех по итоговой разнице (−3). Её лучший отрыв от контроля получился на сиде 105, где ни одна её поправка не была применена (265 против 215). Среди старых стратегий по медиане очков лидировал rust-guard (204,5), а больше всего матчей выиграл rust-risk (3 из 10).

| Игрок | Медиана очков | Медиана места | Медиана Δ | 95% интервал Δ | Медиана Δ после смены | Выше контроля | Побед |
|---|---:|---:|---:|---:|---:|---:|---:|
| Rust | 154.5 | 13 | -22 | [-37, +16] | -10 | 3/10 | 0 |
| Sol | 151 | 14.5 | -22 | [-49, -2.5] | -33.5 | 2/10 | 0 |
| Terra | 184 | 9 | -8 | [-45, +26.5] | -0.5 | 4/10 | 0 |
| Luna | 178 | 8.5 | -3 | [-28, +42] | -8.5 | 5/10 | 1 |
| Фиксированный контроль | 189.5 | 8.5 | +0 | [+0, +0] | +0 | — | 1 |

## Работа аналитиков

| Аналитик | Применено | Оставлено | Ошибки или устарело | Ответы модели | Медиана ответа, с | Ходы при ожидающем пересмотре |
|---|---:|---:|---:|---:|---:|---:|
| Rust | 49 | 1 | 0 | — | 0.000 | 49 |
| Sol | 35 | 3 | 12 | 47 | 14.675 | 1176 |
| Terra | 37 | 3 | 10 | 47 | 13.328 | 1112 |
| Luna | 11 | 1 | 38 | 46 | 14.458 | 1213 |

- **Rust** — analysis.selector.decay ×21, rules.collision_penalty ×5, rules.premium_reward ×14, rules.regular_reward ×18, rules.respawn_delay ×9, search.depth ×40. На тике применения с фактическим правилом совпало 39 из 43 новых численных оценок.

- **Sol** — mode ×9, rules.collision_penalty ×9, rules.premium_reward ×14, rules.regular_reward ×19, rules.respawn_delay ×6, search.depth ×22, search.width ×1. На тике применения с фактическим правилом совпало 45 из 48 новых численных оценок.

- **Terra** — mode ×9, rules.collision_penalty ×9, rules.premium_reward ×16, rules.regular_reward ×20, rules.respawn_delay ×6, search.depth ×19. На тике применения с фактическим правилом совпало 42 из 51 новых численных оценок.

- **Luna** — mode ×7, rules.collision_penalty ×3, rules.premium_reward ×8, rules.regular_reward ×8, rules.respawn_delay ×3. На тике применения с фактическим правилом совпало 20 из 22 новых численных оценок.

## Очки и поправки по сидам

| Seed | Rust | Sol | Terra | Luna | Контроль | Победитель | Матч |
|---:|---:|---:|---:|---:|---:|---|---|
| 101 | 146 | 122 | 92 | 213 | 169 | meta-luna | [JSON](game-bot/.game-bot/meta-benchmark/live/be617f172a374342babf4e25eeb7dd47/report.json) |
| 102 | 145 | 145 | 181 | 162 | 160 | rust-risk | [JSON](game-bot/.game-bot/meta-benchmark/live/e8a720f605774ea2a36c60b7992fa17c/report.json) |
| 103 | 191 | 157 | 197 | 184 | 212 | ledger | [JSON](game-bot/.game-bot/meta-benchmark/live/21e5d1d5123741a3aee2bfd2bbd3c82e/report.json) |
| 104 | 134 | 162 | 168 | 171 | 179 | rust-risk | [JSON](game-bot/.game-bot/meta-benchmark/live/1849aa8e2eac47cd9fd360a0ff8595c4/report.json) |
| 105 | 262 | 245 | 210 | 265 | 215 | rust-depth | [JSON](game-bot/.game-bot/meta-benchmark/live/bd5c68c1b56a45e69ec0679d1e05fcb7/report.json) |
| 106 | 163 | 182 | 187 | 163 | 200 | rust-guard | [JSON](game-bot/.game-bot/meta-benchmark/live/56de2ef7c7bb46b5afd4f4afa3729d5d/report.json) |
| 107 | 178 | 177 | 237 | 245 | 203 | rust-risk | [JSON](game-bot/.game-bot/meta-benchmark/live/370793e3088d49439efef8075be57c9a/report.json) |
| 108 | 102 | 122 | 137 | 172 | 254 | meta-fixed | [JSON](game-bot/.game-bot/meta-benchmark/live/11abb32f648647f2a1da87e02ca77862/report.json) |
| 109 | 127 | 129 | 136 | 101 | 117 | rust-guard | [JSON](game-bot/.game-bot/meta-benchmark/live/01cf895395f54e1b82bd5ce7c41a278f/report.json) |
| 110 | 242 | 132 | 223 | 185 | 175 | rust-frontier | [JSON](game-bot/.game-bot/meta-benchmark/live/96050c569fd445d598ec7bc41ec35c92/report.json) |

### Seed 101

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | analysis.selector.decay 0.25 → 0.5, rules.collision_penalty ∅ → 7, rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4, rules.respawn_delay ∅ → 1 |
| Sol | 50 → 78 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Sol | 100 → 124 | 3 | search.depth 6 → 8 |
| Sol | 150 → 173 | 4 | mode balanced → greedy |
| Sol | 200 → 222 | 5 | rules.collision_penalty ∅ → 7, rules.respawn_delay ∅ → 1 |
| Terra | 50 → 74 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Terra | 100 → 124 | 3 | rules.collision_penalty ∅ → 3 |
| Terra | 150 → 174 | 4 | mode balanced → greedy, search.depth 6 → 8 |

### Seed 102

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.25 → 0.5, rules.collision_penalty ∅ → 7, rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4, rules.respawn_delay ∅ → 8, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | rules.regular_reward 4 → 2 |
| Sol | 50 → 75 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Sol | 100 → 125 | 3 | search.depth 6 → 8 |
| Sol | 150 → 172 | 4 | rules.collision_penalty ∅ → 7 |
| Sol | 250 → 274 | 5 | mode balanced → greedy, rules.collision_penalty 7 → 2, rules.premium_reward 5 → 2, rules.regular_reward 1 → 2, rules.respawn_delay ∅ → 1 |
| Terra | 50 → 73 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Terra | 100 → 124 | 3 | rules.collision_penalty ∅ → 7, rules.respawn_delay ∅ → 3, search.depth 6 → 8 |
| Terra | 150 → 171 | 4 | mode balanced → greedy |
| Terra | 200 → 220 | 5 | rules.premium_reward 5 → 2, rules.regular_reward 1 → 4 |
| Terra | 250 → 271 | 6 | mode greedy → balanced, rules.collision_penalty 7 → 2, rules.regular_reward 4 → 2, rules.respawn_delay 3 → 1 |
| Luna | 50 → 74 | 2 | mode balanced → greedy, rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Luna | 150 → 173 | 3 | mode greedy → safe |

### Seed 103

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4, search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | analysis.selector.decay 0.25 → 0.5, rules.regular_reward 4 → 2, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | rules.premium_reward 2 → 9, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | analysis.selector.decay 0.5 → 0.25 |
| Sol | 150 → 176 | 2 | rules.collision_penalty ∅ → 3, rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, rules.respawn_delay ∅ → 3, search.depth 4 → 6 |
| Sol | 250 → 272 | 3 | search.depth 6 → 7 |
| Terra | 150 → 172 | 2 | mode balanced → greedy, rules.collision_penalty ∅ → 3, rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, search.depth 4 → 6 |
| Terra | 200 → 221 | 3 | search.depth 6 → 8 |
| Terra | 250 → 271 | 4 | rules.collision_penalty 3 → 2, rules.respawn_delay ∅ → 1 |

### Seed 104

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | analysis.selector.decay 0.25 → 0.5, search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | analysis.selector.decay 0.5 → 0.25, rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.25 → 0.5, rules.regular_reward 4 → 2, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | rules.premium_reward 2 → ∅, rules.regular_reward 2 → ∅ |
| Sol | 50 → 75 | 2 | mode balanced → greedy, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Sol | 150 → 175 | 3 | rules.premium_reward ∅ → 2, rules.regular_reward 1 → 4, search.depth 6 → 8 |
| Sol | 200 → 222 | 4 | rules.regular_reward 4 → 2 |
| Sol | 250 → 272 | 5 | rules.premium_reward 2 → 9 |
| Terra | 50 → 73 | 2 | mode balanced → greedy, rules.regular_reward ∅ → 1 |
| Terra | 100 → 124 | 3 | rules.premium_reward ∅ → 5, search.depth 4 → 6 |
| Luna | 50 → 74 | 2 | mode balanced → greedy, rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Luna | 250 → 291 | 3 | rules.collision_penalty ∅ → 7, rules.premium_reward 5 → 9, rules.regular_reward 1 → 2, rules.respawn_delay ∅ → 8 |

### Seed 105

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | analysis.selector.decay 0.25 → 0.5, rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | analysis.selector.decay 0.5 → 0.25, search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | rules.respawn_delay ∅ → 8, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.25 → 0.5, rules.respawn_delay 8 → ∅, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | rules.collision_penalty ∅ → 7, rules.regular_reward 2 → 4, rules.respawn_delay ∅ → 1 |
| Sol | 100 → 129 | 2 | rules.collision_penalty ∅ → 3, rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, search.depth 4 → 5 |
| Sol | 150 → 173 | 3 | search.depth 5 → 6 |
| Sol | 200 → 222 | 4 | search.depth 6 → 7 |
| Sol | 250 → 279 | 5 | rules.collision_penalty 3 → 7, rules.regular_reward 2 → 4, rules.respawn_delay ∅ → 1, search.depth 7 → 8 |
| Terra | 50 → 75 | 2 | rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, search.depth 4 → 6 |
| Terra | 100 → 124 | 3 | rules.collision_penalty ∅ → 3, rules.respawn_delay ∅ → 3 |
| Terra | 200 → 220 | 4 | rules.collision_penalty 3 → 2, rules.respawn_delay 3 → 1 |
| Terra | 250 → 270 | 5 | mode balanced → greedy, rules.premium_reward 9 → 2, rules.regular_reward 2 → 4 |

### Seed 106

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | analysis.selector.decay 0.25 → 0.5, search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.5 → 0.25, rules.collision_penalty ∅ → 7, rules.respawn_delay ∅ → 8, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | analysis.selector.decay 0.25 → 0.5, rules.regular_reward 2 → 4 |
| Sol | 50 → 77 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Sol | 100 → 125 | 3 | mode balanced → greedy, rules.regular_reward 1 → 2 |
| Sol | 150 → 177 | 4 | rules.premium_reward 5 → 9, search.depth 6 → 8 |
| Terra | 50 → 74 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1, search.depth 4 → 6 |
| Terra | 100 → 123 | 3 | rules.regular_reward 1 → 2, search.depth 6 → 8 |
| Terra | 150 → 173 | 4 | rules.premium_reward 5 → 9 |
| Terra | 200 → 224 | 5 | mode balanced → greedy |
| Terra | 250 → 269 | 6 | rules.regular_reward 2 → 4 |
| Luna | 50 → 75 | 2 | mode balanced → greedy, rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Luna | 150 → 174 | 3 | rules.premium_reward 5 → 9, rules.regular_reward 1 → 2 |

### Seed 107

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | analysis.selector.decay 0.25 → 0.5, search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | analysis.selector.decay 0.5 → 0.25, rules.regular_reward ∅ → 4, search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | rules.premium_reward ∅ → 2, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | analysis.selector.decay 0.25 → 0.5, rules.premium_reward 2 → 9, rules.regular_reward 4 → 2 |
| Sol | 100 → 128 | 2 | rules.collision_penalty ∅ → 3, rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4, search.depth 4 → 6 |
| Sol | 150 → 178 | 3 | mode balanced → greedy, rules.respawn_delay ∅ → 8, search.depth 6 → 8 |
| Sol | 200 → 222 | 4 | rules.collision_penalty 3 → 7 |
| Sol | 250 → 270 | 5 | rules.regular_reward 4 → 2 |
| Terra | 50 → 78 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 4, search.depth 4 → 6 |
| Terra | 200 → 220 | 3 | rules.collision_penalty ∅ → 3, rules.premium_reward 5 → 2 |
| Terra | 250 → 270 | 4 | rules.regular_reward 4 → 2, search.depth 6 → 8 |

### Seed 108

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | analysis.selector.decay 0.25 → 0.5, rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.5 → 0.25, rules.respawn_delay ∅ → 8, search.depth 7 → 8 |
| Sol | 50 → 77 | 2 | mode balanced → greedy, rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Sol | 100 → 127 | 3 | search.depth 4 → 6 |
| Sol | 150 → 178 | 4 | rules.premium_reward 5 → 2, rules.regular_reward 1 → 4, search.depth 6 → 8 |
| Sol | 200 → 225 | 5 | search.width 25 → 32 |
| Sol | 250 → 272 | 6 | rules.regular_reward 4 → 2 |
| Terra | 50 → 77 | 2 | mode balanced → greedy, rules.regular_reward ∅ → 1 |
| Terra | 150 → 174 | 3 | rules.premium_reward ∅ → 2, rules.regular_reward 1 → 4, search.depth 4 → 6 |
| Terra | 200 → 220 | 4 | search.depth 6 → 8 |
| Terra | 250 → 270 | 5 | rules.regular_reward 4 → 2 |
| Luna | 150 → 173 | 2 | rules.premium_reward ∅ → 2, rules.regular_reward ∅ → 4 |
| Luna | 200 → 233 | 3 | rules.collision_penalty ∅ → 2, rules.respawn_delay ∅ → 1 |

### Seed 109

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.25 → 0.5, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | rules.collision_penalty ∅ → 7, rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, rules.respawn_delay ∅ → 1 |
| Sol | 50 → 76 | 2 | mode balanced → greedy, rules.regular_reward ∅ → 1 |
| Sol | 100 → 126 | 3 | rules.premium_reward ∅ → 5, search.depth 4 → 6 |
| Sol | 150 → 175 | 4 | search.depth 6 → 8 |
| Terra | 50 → 74 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Terra | 100 → 125 | 3 | rules.collision_penalty ∅ → 2, rules.respawn_delay ∅ → 1, search.depth 4 → 6 |
| Terra | 150 → 172 | 4 | search.depth 6 → 8 |
| Luna | 50 → 76 | 2 | mode balanced → greedy, rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Luna | 200 → 224 | 3 | mode greedy → safe, rules.collision_penalty ∅ → 7, rules.respawn_delay ∅ → 1 |

### Seed 110

| Игрок | Запрос → применение | Ревизия | Изменения |
|---|---|---:|---|
| Rust | 50 → 51 | 2 | search.depth 4 → 5 |
| Rust | 100 → 101 | 3 | search.depth 5 → 6 |
| Rust | 150 → 151 | 4 | rules.premium_reward ∅ → 9, rules.regular_reward ∅ → 2, search.depth 6 → 7 |
| Rust | 200 → 201 | 5 | analysis.selector.decay 0.25 → 0.5, rules.premium_reward 9 → 2, rules.regular_reward 2 → 4, rules.respawn_delay ∅ → 8, search.depth 7 → 8 |
| Rust | 250 → 251 | 6 | analysis.selector.decay 0.5 → 0.25 |
| Sol | 50 → 80 | 2 | mode balanced → greedy, rules.regular_reward ∅ → 1, search.depth 4 → 5 |
| Sol | 250 → 275 | 3 | mode greedy → balanced, rules.collision_penalty ∅ → 2, rules.premium_reward ∅ → 2, rules.regular_reward 1 → 4, rules.respawn_delay ∅ → 1, search.depth 5 → 6 |
| Terra | 50 → 74 | 2 | rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |
| Terra | 100 → 145 | 3 | rules.premium_reward 5 → 9, rules.regular_reward 1 → 2, search.depth 4 → 5 |
| Terra | 150 → 172 | 4 | mode balanced → greedy, search.depth 5 → 7 |
| Terra | 200 → 220 | 5 | rules.premium_reward 9 → 2, rules.regular_reward 2 → 4 |
| Terra | 250 → 286 | 6 | search.depth 7 → 8 |
| Luna | 50 → 76 | 2 | mode balanced → greedy, rules.premium_reward ∅ → 5, rules.regular_reward ∅ → 1 |

## Старые стратегии

| Бот | Медиана очков | Медиана места | Побед |
|---|---:|---:|---:|
| rust-guard | 204.5 | 5 | 2 |
| rust-depth | 200 | 3 | 1 |
| rust-risk | 200 | 3.5 | 3 |
| rust-frontier | 181 | 8 | 1 |
| tuner | 169.5 | 11.5 | 0 |
| ledger | 168.5 | 12.5 | 1 |
| auditor | 167 | 12.5 | 0 |
| lookout | 162 | 11.5 | 0 |
| rust-grazer | 161.5 | 10.5 | 0 |
| deep | 158 | 12.5 | 0 |
| sugar | 155.5 | 16 | 0 |
| horizon | 154 | 12.5 | 0 |
| sentinel | 148 | 14 | 0 |
| reactor | 146.5 | 18.5 | 0 |
| coast | 135 | 17 | 0 |
| forager | 121.5 | 25 | 0 |
| survey | 120.5 | 23.5 | 0 |
| perimeter | 119 | 21.5 | 0 |
| shadow | 116.5 | 23 | 0 |
| sentry | 116 | 20.5 | 0 |
| orchard | 111 | 24.5 | 0 |
| wander | 108.5 | 26.5 | 0 |
| keeper | 105.5 | 28 | 0 |
| pincer | 105 | 28.5 | 0 |
| rush | 104.5 | 24 | 0 |
| raider | 100.5 | 26 | 0 |
| tortoise | 92.5 | 28.5 | 0 |
| cutoff | 86 | 30.5 | 0 |
| bastion | 68 | 33 | 0 |

В [полных данных](meta-benchmark.json) также есть причины и ссылки на наблюдения из ответов аналитиков, решения об отклонении, расход токенов, исходы всех участников и пути к журналам.
