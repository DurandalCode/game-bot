# Arena: интерфейс симулятора для оптимизатора стратегий

Бинарник `escape-bench/target/release/arena` (исходник `escape-bench/src/bin/arena.rs`).
Один запуск — один матч. Результат печатается в stdout одним JSON-объектом.

```bash
cd escape-bench && cargo build --release --offline --bin arena
./target/release/arena --lineup customs2,customs21 --copies 2 --map-seed 7 --rival-seed 3 --teams 250 --population server-v2
./target/release/arena --config match.json
```

## Входы

| Ключ CLI | Поле JSON (`--config`) | По умолчанию | Смысл |
|---|---|---|---|
| `--engine` | `engine` | `test-server-v2` | профиль движка (`Params::profile`): `test-server-v2`, `test-server-v2-optimistic`, `test-server-v2-pessimistic`, `test-server`, `local-123`, `test-server-7x8`… |
| `--map-seed` | `map_seed` | 1 | зерно генерации карты |
| `--rival-seed` | `rival_seed` | = map_seed | зерно поведения соперников (архетипы, их сила, решения) |
| `--world-seed` | `world_seed` | = map_seed | зерно случайностей движка (выбор зон старта, телепорты) |
| `--size` | `size` | из профиля (823) | сторона квадратной карты (нечётная, ≥ 61); радиусы пересчитываются |
| `--teams` | `teams` | 250 | всего команд на карте (места стратегий + соперники) |
| `--population` | `population` | `server-v2` | профиль популяции: имя встроенного (`server-v2`, `hunters`, `pvp-heavy`, `passive`, `evac-meta`) или путь к JSON `rivals::Profile`; `crowd` — старая толпа из `server_profile` |
| `--lineup` | `lineup` | `customs2,customs21` | стратегии на ранжируемых местах (`lineup::NAMES`) |
| `--copies` | `copies` | 1 | сколько мест у каждой стратегии |
| `--rotation` | `rotation` | 0 | сдвиг состава по местам: места различаются зоной старта, перебор `rotation` меняет стартовые позиции |
| `--field` | `field` | — | неранжируемые стратегии-соперники, `name:count,...` |
| `--turns` | `turns` | 900 | число ходов |
| `--dump-field` | `dump_field` | false | добавить счётчики всех команд (`all_teams`) |
| `--seen-dump FILE` | `seen_dump` | — | записать, что видело место 0 за матч (для статистики карт) |

Стратегии из `lineup::NAMES`: `tide-cash tide-finale tide-weak tide-paid tide-bank atlas-raid atlas-rescue customs22 evade22 support22 immune22 experiment-50 all22 cartographer caravan economist economist-pvp convoy convoy-fast convoy-pulse convoy-raid convoy-wave convoy-switch courier courier2 customs2 core21 lead21 guard21 customs21 pursuit traffic pack ring split adaptive rush research burst customs hit-and-loot surveyor`.
Новая стратегия добавляется веткой в `lineup::Bot` (адаптер), сами стратегии не меняются.

Воспроизводимость: при одинаковых входах выход совпадает побайтно, за исключением `simulation_time`.

## Изоляция стратегий

Каждый ход стратегия получает только `obs::observe(&world, team)`, то есть ту же структуру `Arena`, что `GET /api/arena` на сервере.
Это её мыши, видимые клетки, стены и предметы, видимые враги.
Доступа к `World`, скрытым ловушкам, невидимой части карты и будущим событиям у стратегии нет.
Соперники популяции — код судьи. Они тоже пользуются только своим полем зрения и стенами карты, о скрытых ловушках не знают (см. `rivals.rs`).

## Выход

```json
{
  "config": {...}, "engine": "test-server-v2", "size": 823, "turns": 900, "spawn_zones": 458,
  "seats": [ {per-team}, ... ],          // ранжируемые места, в порядке мест
  "field": [ {per-team}, ... ],          // стратегии-соперники из --field
  "rivals": { "teams", "kills": {mean,q10..q97,max}, ..., "by_archetype": {...} },
  "view": {...},                          // что места видели о врагах (для калибровки)
  "unreliable": {...},                    // пояснения к ненадёжным метрикам
  "simulation_time": {"total_s", "map_s", "strategies_s"},
  "all_teams": [...]                      // только с --dump-field
}
```

Поля одной команды (`seats[i]`):

| Поле | Смысл | Надёжность |
|---|---|---|
| `strategy`, `seat` | имя стратегии, номер места | — |
| `initial_room` | номер комнаты первого появления команды для сверки ротаций | считается стендом |
| `first_delivery_turn` | ход первой эвакуации с монетами, считая с единицы, либо null | считается после матча |
| `cargo_by_expedition` | ключ — ход появления отряда, значение — список грузов эвакуированных мышей с монетами | считается после матча |
| `probes` | для адаптивных политик число начатых попыток (`attempts`), решений продолжать (`committed`) и вернуться (`returned`) | решение о возврате не гарантирует его успех |
| `score` | итоговый счёт после штрафов | механика CONFIRMED |
| `kills` | убийства с зачётом команде (при совместной атаке — команде с наибольшим уроном) | правило зачёта ASSUMED |
| `deaths` | погибшие мыши **без** отозванных (как на сайте) | CONFIRMED: журнал 60 смертей, сайт 61 |
| `recalled` | отозванные мыши | CONFIRMED |
| `lost` | `deaths + recalled` | — |
| `penalties` | сумма штрафов | CONFIRMED |
| `coins_delivered`, `evacuated` | вывезенные монеты и мыши | центр карты — СЦЕНАРИЙ |
| `distance` | пройденные клетки (ходы и рывки) | CONFIRMED |
| `attacks` | выполненные рывки с целью | — |
| `successful_hits` | удары, дошедшие до цели | — |
| `damage_dealt`, `damage_received` | урон от ударов (нанесённый и полученный) | — |
| `damage_other` | урон от ловушек, шаров и задержки в комнате старта | — |
| `trap_hits`, `ball_hits`, `ball_deaths` | срабатывания ловушек и шаров на своих мышах | определение `trapHits` на сайте не задокументировано |
| `expeditions` | число экспедиций (выходов отряда) | — |
| `invalid_commands` | ошибки валидации и `reason: invalid` | — |
| `active_turns` | ходы, когда у команды были мыши на карте | считается стендом |
| `encounters` | ходы, когда в поле зрения был хотя бы один враг | на сервере такого счётчика нет |
| `rank` | место среди всех команд матча по `score` | разрешение ничьих сервером неизвестно |
| `tournament_points` | баллы турнира по месту: 1:150, 2:114, 3:89, 4:69, 5:58, 6:50, 7–50: 51−место, далее 0 | CONFIRMED по 20 раундам |

## Рекомендации для оптимизатора

- Оценивайте стратегию на нескольких `map_seed` × `rival_seed` × `rotation`. Разброс счёта между картами 15–25%.
- Проверяйте устойчивость стратегии на других популяциях и сценариях центра:
  - популяции `pvp-heavy` и `passive`;
  - профили `test-server-v2-optimistic` и `test-server-v2-pessimistic`.
- Главная цель — `tournament_points`, а не `score`. Это нелинейная функция места, и при ~250 командах место определяется хвостом распределения.
- Одна партия на 250 команд и 900 ходов занимает около 11 с на одном ядре. Партии независимы, их можно запускать параллельно процессами.
