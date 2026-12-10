# Постматчевый анализатор 3D-змейки

Анализатор читает завершённые запуски локальной арены. Он сравнивает фактически начисленные очки двух матчей, сверяет условия пары и показывает итоговую разницу и разницы по фазам для каждого сида. Для каждого сравнения есть своё число пар. Один и тот же запуск можно использовать в разных сравнениях.

## Запуск

Python 3.10+ без сторонних библиотек. Команды запускаются из каталога `run-analyzer`.

```sh
python3 analyze.py series /path/to/verification.json --strict --format markdown
python3 analyze.py series /path/to/experiment.jsonl --strict --output report.json
python3 analyze.py arena /path/to/pairs.jsonl --strict --output report.json
python3 analyze.py history /path/to/meta-benchmark.json --format markdown
python3 -m unittest -v
```

По умолчанию выводится JSON. Отчёт включает отсутствующие и отклонённые пары с причиной. С `--strict` после записи отчёта код выхода будет 2, если хотя бы один запуск или пара были исключены.

## Экспериментальные записи

В режиме `series` первая строка JSONL описывает эксперимент. Далее идёт строка на каждый отдельный запуск. Поддерживаются файлы `.jsonl.gz` и JSON с ключами `experiment` и `runs`. Прямой импорт исходного `verification.json` использует его собственный формат.

```jsonl
{"event":"experiment","schema_version":1,"series":"background-detector-1","turns":240,"seeds":[301],"target":"player","roster":{"safe":"safe-v1","greedy":"greedy-v1","balanced":"balanced-v1"},"profiles":{"low":"fixed","high":"fixed","detector":"adaptive","instant":"oracle"},"scenarios":{"AB":{"phases":[{"start_tick":0,"mode":"A","expected_profile":"low","rules":{"premium_reward":2}},{"start_tick":120,"mode":"B","expected_profile":"high","rules":{"premium_reward":12},"rule_change":{"visibility":"hidden","changes":{"premium_reward":12}}}],"comparisons":[{"kind":"adaptation_matched_start","candidate":"detector","control":"low"}]}}}
{"event":"run","match_id":"detector-301-AB","scenario":"AB","seed":301,"profile":"detector","initial_profile":"low","spawn":[13,2,2],"start_fingerprint":"same-pre-move-world-id","roster":{"safe":"safe-v1","greedy":"greedy-v1","balanced":"balanced-v1"},"change_ticks":[120],"points":195,"phase_points":[81,114],"premium_events":[{"tick":134,"reward":12,"clean":true}],"detector_evidence":[{"observed_tick":135,"detected_tick":136,"reward":12,"old_estimate":2}],"profile_transitions":[{"tick":139,"profile":"high","evidence_tick":135,"revision":2}],"operations":{"missed":3,"rejected_late":1,"planning_ms":{"n":214,"p50":0.4,"p95":2.1}},"phase_operations":[{"missed":1},{"missed":2}]}
{"event":"run","match_id":"low-301-AB","scenario":"AB","seed":301,"profile":"low","initial_profile":"low","spawn":[13,2,2],"start_fingerprint":"same-pre-move-world-id","roster":{"safe":"safe-v1","greedy":"greedy-v1","balanced":"balanced-v1"},"change_ticks":[120],"points":170,"phase_points":[81,89],"premium_events":[{"tick":134,"reward":12,"clean":true}],"profile_transitions":[]}
```

- `roster` описывает слоты соперников и их версии или настройки. `start_fingerprint` нужно вычислять на стороне арены по полному состоянию перед первым ходом, включая карту, еду и все стартовые позиции. Конфигурация исследуемой политики в отпечаток не входит. Каждому запуску нужен собственный `match_id`.
- Пара собирается по `(scenario, seed)` и двум именам из плана. Проверяются одинаковые стартовая позиция, отпечаток, состав и фактические `change_ticks`. Дубликат `(scenario, seed, profile)` исключает оба экземпляра. Для группировки и поиска пропусков в отчёте используются запланированные сиды.
- Окно фазы включает `start_tick` и заканчивается перед началом следующей фазы или перед `turns`. `phase_points` содержит чистое изменение счёта за каждое окно. Сумма фаз и `start_points` (по умолчанию 0) должна совпадать с `points`.
- `premium_events` содержит фактические сборы из исходов ходов. Укажите `clean: false`, если награду нельзя однозначно отнести к сбору. При отсутствии `clean` событие считается чистым. Сбор на ходу `t` даёт наблюдение на `t+1`. На последнем ходу фазы свидетельство для этой фазы уже недоступно.
- `detector_evidence` содержит сигналы детектора. `observed_tick` относится к наблюдению, на которое опирался детектор. `detected_tick` обозначает тик публикации, а при его отсутствии используется `observed_tick`. Событие засчитывается для смены, если награда совпала с действующей, отличается от старой оценки и подтверждается журналом сборов, когда он доступен.
- `profile_transitions` содержит применённые профили и тики их первого действия. Запись совета храните отдельно от этого списка. Переключение без смены правил, в неверный профиль или повторное применение уже активного профиля учитывается как ложное.
- В телеметрии пустой список обозначает наблюдаемое отсутствие событий. Пропущенное поле или `null` обозначает отсутствие данных. `operations` и `phase_operations` могут содержать `active_ticks`, `accepted`, `missed`, `rejected_late`, `collisions`, `planning_ms`, `accepted_after_open_ms`. Временные показатели задаются объектом с `n`, `p50`, `p95` в миллисекундах.

Поддерживаемые типы сравнений

| Тип | Кандидат и контроль |
| --- | --- |
| `fixed_profiles` | Два фиксированных профиля |
| `adaptation_matched_start` | Адаптация и фиксированный профиль с одинаковым начальным профилем |
| `adaptation_other_fixed` | Адаптация и второй фиксированный профиль |
| `adaptation_vs_oracle` | Адаптация и диагностический `instant` |
| `oracle_vs_fixed` | Диагностический `instant` и фиксированный профиль |

Для AB укажите `low` как стартовый контроль, для BA — `high`. Сравнения с обоими фиксированными профилями и `instant` задаются отдельными строками в плане сравнения сценария. Для проверки ложных срабатываний детектора включите AA и BB со стабильными правилами. В исходном калибровочном экспорте AA и BB также имеют границу фаз на тике 120, хотя оба окна проходят в одном режиме.

## Журналы арены

В режиме `arena` каждая строка плана ссылается на два отдельных журнала арбитра `match.jsonl` или `match.jsonl.gz`. Относительные пути считаются от каталога плана. `scenario` совпадает с `rule_scenario` арены. Поле `phases` необязательно и задаёт метки на фактических тиках открытия фаз.

```jsonl
{"pair_id":"AB/301","series":"local-smoke","scenario":"AB","seed":301,"target":"player","kind":"adaptation_matched_start","candidate":{"profile":"detector","log":"301/adaptive/match.jsonl.gz","telemetry":"301/adaptive/player.json"},"control":{"profile":"low","log":"301/control/match.jsonl.gz"},"phases":[{"start_tick":0,"mode":"A","expected_profile":"low"},{"start_tick":120,"mode":"B","expected_profile":"high"}]}
```

В журнале проверяются идентификаторы матчей, сид, состояние и порядок мест на первом тике, параметры арены, профили соперников, тики и параметры смен, непрерывность начисления очков и завершение матча. При наличии `worker_exit` у всех процессов должен быть нулевой код. Для сравнения с одинаковым стартом сверяются также настройки исходной политики. Для диагностического прогона `instant` добавьте `profile_role: "oracle"` к метаданным целевого профиля в `match_started`.

Дополнительный JSON можно задать в `telemetry`. По умолчанию ищется `<target>.json` рядом с журналом. Поддерживаются `meta_reviews`, `strategy_updates`, `initial_profile`, `profile_transitions`, `detector_evidence`. Арбитражный журнал также читает `active_profile` из принятой команды, если задан исходный `initial_profile`. Переключение оценщика и смена ревизии стратегии сохраняются как отдельные события. Пропуски считаются по активным тикам из арбитражного журнала. Поздние отклонения относятся к запрошенному тику. Поле `accepted_after_open_ms` вычисляется от планового открытия тика до приёма команды.

## Проверочная серия

В [отчёте по 240 раздельным матчам](verification.md) приведены очки по фазам, число пар, фактические очки и индивидуальные разницы для сидов 301–324. Исходный экспорт хранит стартовую позицию. Состав известен из общего запускателя. Полный отпечаток состояния, пропуски команд и время планирования отсутствуют в этом формате.

[Старая серия](historical-benchmark.md) содержит десять матчей на общей карте и даёт ноль независимых пар. Детальные события и метрики старой серии доступны через JSON-отчёт `history`. Результаты режима `instant` измеряют диагностическое переключение по сигналу симулятора. Реальный выигрыш фонового детектора требует собственного профиля и отдельной серии матчей. Правила DatsEscape в анализаторе не зашиты.
