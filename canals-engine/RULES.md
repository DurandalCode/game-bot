# Canals rules reconstructed without reading the implementation

Sources:

* **[O]** description: `datssol-report.md` («Как устроен эксперимент»), `canals-full-stack-report.md`, `canals-manifest-report.md`, `docs/canals-training-strategy.md`, `arenas/canals/DATSSOL.md` («Источники измерений»).
* **[S]** Swagger of the original DatsSol (`games-test.datsteam.dev/static/datssol/openapi/openapi.yml`).
* **[J]** inferred from journals: `datssol-evidence.zip`, `canals-full-stack-evidence.zip`, `canals-manifest-evidence.zip`. Where possible a rule was checked by replay (`canals replay`). The number of observations is given in brackets.
* **[A]** assumption: could not be established from the sources.

I did not open the forbidden paths (`arenas/canals/src|tests|rust-analyst`, `src/`, `rust-analyst/`, `*-code.zip`, `datssol-game-bot.zip`), and I did not come across source code by accident. I listed the evidence archives without unpacking anything except the journals. None of them contain `.py`, `.rs` or `.toml` files.

## Map

| Rule | Source |
| --- | --- |
| Board 24×18, a 180-tick match in the series, 100 in the stack series, 42 and 38 in the short checks | [O], [J] `turns` |
| A cell is a `start.terrain` row `[x, y, kind, a, b]`, where `kind ∈ {clay, chalk}`, `a ∈ 3..6`, `b ∈ 0..11`. Cells missing from the list (about 11 %, 46–51 of 432) are canals where nothing can be built | [J] 264 starts |
| Clay is about 54 % of cells and chalk about 46 % | [J] |
| A home is clay with `a = 6, b = 0`. Its overrides are appended to the end of the `terrain` list, and the last row wins | [J] |
| Starting places are on the lattice x ∈ {2, 8, 15, 21}, y ∈ {2, 8, 15} (12 slots, 11 players), shifted cyclically by seed | [O], [J] `spawns` |
| Meaning of `a`: affects durability (see below). Meaning of `b`: not established | [A] |
| The original DatsSol board is 378×378 | [J] `archive-contract.json` `positive_geometry` |
| The 378×378 generator is our own; the original Canals generator was not available | [A] |

## Ticks and the 600 ms window

| Rule | Source |
| --- | --- |
| The server publishes a tick and opens a 600 ms window from publication, measured on monotonic clocks | [O] |
| After the window closes, the tick is resolved and the next tick is published with a full window, even if the loop was late | [O]; [J] `since_start_ms ≈ 600·t + lateness`, `close_lateness_ms` |
| One effective plan per player per tick. A repeat is rejected (`reject_duplicate`), and so is a plan for someone else's tick (`stale_tick`) | [O], [J] `http_rejection` |
| Rule changes from the schedule take effect from their own tick, including that tick's settlement | [J] replay: 100 % on the shift ticks |
| In logical mode there is one move per tick and no network deadline. The final scores match the HTTP results (108/108) | [O] |

## Command and HTTP contract

| Rule | Source |
| --- | --- |
| Plan `{"action": "link"\|"service"\|"disrupt"\|"hold", "at": [x, y]}` | [J] `http_accept.plan`, `shadow_settled` (hold) |
| The response is `gamesdk.PublicError {code, errors[]}`. Game errors arrive with `code: 0` and a non-empty `errors`. The token goes in the `X-Auth-Token` header. `GET /api/arena`, `POST /api/command`, `GET /api/logs` | [S], [J] `archive-contract.json` `local_http_trace` |
| Error texts `empty command…`, `invalid path`, `command already submitted this turn` | [J] `local_http_trace` |
| The list of own relays in the response is named `sites` and becomes `relays` at the contract shift. The client knows both names | [O] |
| The exact body of a Canals `POST` and the response fields of `/api/arena` | [A] My own shape after the DatsSol pattern: `{"tick", "action", "at"}`. The journals contain only `plan` |

## Relays and the link to the base

| Rule | Source |
| --- | --- |
| At the start each player has one relay, the home, plus 10 charge and 0 points | [J] `start` |
| `link` builds a relay only on a buildable cell 4-adjacent to one of the player's own relays | [J] 3891/3891 accepted links |
| A relay that has lost its 4-adjacent path to its owner's home disappears in the same tick. Rebuilding the link node does not bring it back | [J] 2512: the count falls by 2–3, and the cut-off relay is built again |
| A home does not die | [A] (no case of home loss) |
| No more than 9 relays per player. A link over the limit is not executed | [O] «максимальное число реле»; [J] nobody ever exceeded 9; [A] what happens to the charge for a link over the limit |
| Two players linking the same cell in one tick: nobody builds and no charge is spent (`contested`) | [J] datssol: 80 cases, the charge change equals regeneration |

## Income, charge, settlement

| Rule | Source |
| --- | --- |
| After the tick's actions, each relay connected to its base yields the current value of its kind: clay 5, chalk 2 | [O], [J] exact match over 100+ matches |
| Charge regeneration: `+2 + ⌊relays/4⌋`, using the relay count after the tick (including deaths and breaks). Ceiling 18 | [J] all 108 HTTP stack matches |
| `link` costs `link_cost` (4, then 7 from the shift). If charge < cost, the result is `refused` and no charge is spent | [J] 167 refusals, all with charge < cost |
| `service` costs 2, `disrupt` costs 3. `disrupt` only works on an enemy relay 4-adjacent to one of your own | [J] tables of charge changes, adjacency in every case |
| Score = accumulated points. The final standings sort by points | [J] `final_scores` = last frame |
| The player's statement (`visible_ledger`) lists its own debits and credits for tick t−1: `link_cost` when a link was paid for, then `chalk_yield`, then `clay_yield` with values per relay. Rule values are never shown directly | [O], [J] |

## Durability, repair, disrupt, wear

This is the only area where the journals do not pin down the rule.

| Fact | Source |
| --- | --- |
| A fresh relay (1–3 ticks after being built) dies from **two** consecutive `disrupt` with no repair, for `a = 3, 5, 6` | [J] 2512 (5 episodes), datssol (3) |
| A relay that has gone unserviced for 12–20 ticks dies from **one** `disrupt` | [J] datssol 12 episodes, 4201 (2), 2512 (1) |
| When `service` and `disrupt` land in the same tick ("pair"), the relay survives 2–9 such pairs, then dies. The number of pairs differs a lot even for the same `a` and idle time | [J] 60+ episodes |
| Wear without attack exists but is rare: 2 deaths among about 3,500 relays. (8,17) with `a=3` dies on tick 54, 9 ticks after its last repair, although it had earlier survived 14 ticks without one. (22,16) with `a=4` dies 16 ticks after being built, never repaired | [O] «реле изнашиваются»; [J] 2505-adaptive, 2512 |
| The longest idle time survived without repair grows with `a`: 14 / 15 / 19 / 22 ticks for `a = 3 / 4 / 5 / 6` | [J] 3,458 relay histories |

Model in the engine (`Durability`, parameters in `params/fitted.json`): a fresh relay has `hp = 4 + a`, and that is also the repair ceiling. `service` gives +3, `disrupt` −4, wear is switched off. These parameters were chosen by a global search over 11,088 variants against 43 journals with deaths and controls (`canals fit`). It is one set for every seed. On that subset the model gives 74.6 % of ticks. Variants with idle-time wear (`idle_wear`, `idle_grace_*`) and phase wear on `b` (`phase_*`) give the same percentage of ticks, so I did not switch them on. The parameters are in the code and can be changed without touching the engine core.

**[A] unverified:** that durability depends only on `a` and on the history of repairs and attacks. The journals contradict any constant arithmetic. A fresh relay with `a = 6` dies from two hits, while a relay with `a = 5` survives a hit plus 7 pairs. So there is hidden state, for example a random draw, a dependence on neighbours or on the attacker, or wear keyed to `b`.

## Hidden shift schedule

| Rule | Source |
| --- | --- |
| Income 5/2 → 1/7 → 8/2, link cost 4 → 7, `sites` → `relays` (contract 1 → 2), at ticks drawn per seed. Series: about 29–35 / 75–81 / 98–102 / 125–131 | [O] table in datssol-report, [J] `schedule` |
| The stack series: income at ticks 8–12, cost at 5, contract at 17. Manifests: `effective_tick` 6 or 24 | [O], [J] |
| The schedule is known only to the server. The player learns of a change only through its own statement on the next tick | [O], [J] `visible_ledger` |

In the engine the schedule is scenario data (`Scenario.schedule`), held only by the arbiter. It is written to the arbiter journal and reaches the player only through the statement.
