# canals-engine: black-box report

The rules are in `RULES.md`, with a source for each rule. The commands are in `README.md`. Raw results are in `results/`.

## Journal replay

The test: take the same initial state, apply the accepted commands from the journal (`http_accept`/`logical_accept`), and compare points, charge and relay count for every player on every tick. A tick counts as matched only when all players match on all fields. Outcomes are compared by final places. One parameter set (`params/fitted.json`) is used for all seeds.

### Journals with a start state (`start.terrain`): stack, manifests, e2e

| Seed | Journals | Ticks matched | % | Journals at 100 % | Outcomes matched |
|---|---:|---:|---:|---:|---:|
| 1001 | 30 | 1140/1140 | 100.0 | 30 | 30 |
| 2471 | 6 | 180/180 | 100.0 | 6 | 6 |
| 2501 | 24 | 2400/2400 | 100.0 | 24 | 24 |
| 2502 | 24 | 2400/2400 | 100.0 | 24 | 24 |
| 2503 | 24 | 2200/2400 | 91.7 | 16 | 24 |
| 2504 | 24 | 2400/2400 | 100.0 | 24 | 24 |
| 2505 | 24 | 2308/2400 | 96.2 | 22 | 24 |
| 2506 | 24 | 2400/2400 | 100.0 | 24 | 24 |
| 2507 | 24 | 2400/2400 | 100.0 | 24 | 24 |
| 2508 | 24 | 2400/2400 | 100.0 | 24 | 24 |
| 2511 | 12 | 504/504 | 100.0 | 12 | 12 |
| 2512 | 12 | 288/504 | 57.1 | 6 | 12 |
| 4201 | 12 | 180/456 | 39.5 | 0 | 0 |
| **total** | **264** | **21200/21984** | **96.43** | **236** | **252** |

Before durability was fitted, the same engine matched 94.43 % of ticks. Every mismatch then was a relay dying under disrupt or wear.

### datssol series (`seed-101…110`): the start is reconstructed

These journals have no board. I rebuilt it from the players' own settlements: when a link raised the relay count by one, the income delta gives the type of that cell. A cell's `a` cannot be recovered from these journals, so `a = 5` is used for every cell.

| Seed | Series | Ticks matched | % | Outcomes |
|---|---|---:|---:|---|
| 101 | series-final / absolute-clock / steady / smoke | 10/180, 10/180, 10/60, 4/52 | 5.6 / 5.6 / 16.7 / 7.7 | no |
| 102 | final / absolute | 26/180, 26/180 | 14.4 | no |
| 103 | final / absolute | 9/180, 9/180 | 5.0 | no |
| 104 | final / absolute | 20/180, 20/180 | 11.1 | no |
| 105 | final / absolute / steady | 180/180, 48/180, 60/60 | 100 / 26.7 / 100 | yes / no / yes |
| 106 | final / absolute | 28/180, 28/180 | 15.6 | no |
| 107 | final / absolute | 15/180, 15/180 | 8.3 | yes / no |
| 108 | final / absolute | 15/180, 15/180 | 8.3 | yes / no |
| 109 | final / absolute | 10/180, 10/180 | 5.6 | no |
| 110 | final / absolute / steady | 180/180, 49/180, 60/60 | 100 / 27.2 / 100 | yes / no / yes |
| **total** | 24 journals | **857/3832** | **22.36** | 6/24 |

Once the first relay dies on a different tick, the journal plans no longer suit the engine's state, so the percentage of ticks drops sharply. The final standings are a more robust measure. On seed 101, 7 of 11 players finish with exactly the journal's points. Only the four players caught in the disrupt exchanges differ (table below).

### Mismatches: which assumption was wrong and what the journal showed

| Where | First mismatch | Assumption | What the journal showed |
|---|---|---|---|
| 2505 frontier-income adaptive (real and logical) | t54, `study`: engine 9 relays, journal 8, income −1 | Wear is not modelled (it is off in the fit) | Clay relay (8,17), `a=3`, dies with no disrupt 9 ticks after its last repair. Earlier it had survived 14 ticks without repair. No idle-time or `b`-phase wear model explains this together with the 3,457 surviving relays |
| 2503 pressure (8 journals) | t75 instead of t77 | Constant heal and damage (+3/−4, so −1 per pair) | (17,14) survives 1 disrupt + 7 pairs and dies on the 8th disrupt. The model kills it 2 pairs earlier |
| 2512 pressure-stack (6 journals) | t6 | A fresh relay has `hp = 4 + a` | (18,16) with `a=6` and (19,16) with `a=5` die from **two** disrupts on t5–6, i.e. hp ≤ 8. That contradicts the 2503 episode with the same `a=5` under a constant-damage model |
| 4201 manifests (12 journals) | t15 | The same | Tuner's (5,15), `a=5`, dies after 1 disrupt + 4 pairs. The model survives 5 |
| datssol, 17 of 20 mismatched journals | t8–t28, at a disrupt tick | `a` unknown, `a=5` assumed; the same durability model | Example: seed 103, (17,8) is built on t6 and dies from two disrupts on t7–8. Under the model it survives at `a=5` |
| datssol 105 and 110 absolute-clock | t48, t49, no disrupt | Wear not modelled | One relay is lost with no attack (on 110 another two drop off when the network is cut) |
| datssol smoke-window 101 | t4 | Cell types reconstructed from settlements | The income shift happens on t4, while links are still being built. The types of 9 cells could not be determined |

All rules other than durability — income, charge, link, contested cells, link refusal, network cut, schedule, ledger, scoring — never once produced the first mismatch in 284 journals. I did not tune any rule to a particular seed. Durability was fitted with a single global search (11,088 candidates) whose criterion is the sum over all journals.

### Repeating a seed on the 24×18 board: final table

Seed 105 (`series-final`, 11 players, start reconstructed): engine and journal match on all 180 ticks. Every player has the same points and place: canals-orchard 6337 / 1, canals-tuner 5871 / 2, eight players at 5658 / 3, canals-sentry 5633 / 11.

Seed 101 (`series-final`): it diverges from t10 because of the disrupt exchanges, but the final table is close:

| Player | Journal points / place | Engine points / place |
|---|---:|---:|
| meta-fixed | 6135 / 1 | 6135 / 1 |
| canals-orchard | 6132 / 2 | 6132 / 2 |
| meta-luna | 5954 / 3 | 5839 / 5 |
| canals-ledger | 5946 / 4 | 5946 / 4 |
| meta-rust | 5893 / 5 | 5947 / 3 |
| canals-survey | 5721 / 6 | 5721 / 6 |
| canals-tuner | 5721 / 6 | 5721 / 6 |
| canals-raider | 5716 / 8 | 5716 / 8 |
| meta-terra | 5540 / 9 | 5596 / 10 |
| meta-sol | 5298 / 10 | 5660 / 9 |
| canals-sentry | 4897 / 11 | 4897 / 11 |

Seeds 2501–2508 with an exact start: each seed has 24 journals (2 rosters × 2 scenarios × 3 variants × HTTP/logical). All of them match 100 %, including the final table, except 8 journals of 2503-pressure and 2 of 2505-frontier-adaptive (above).

## Unverified assumptions

1. How durability really works: the dependence on `a`, the meaning of `b`, the heal and damage amounts, and wear. The journals contradict any constant arithmetic, so there is hidden state. The engine uses the global fit, and the fields are left in `Durability`.
2. What happens to a link above the 9-relay limit (no player ever tried one), and whether charge is spent on an invalid link target.
3. The exact HTTP shape of Canals (`POST` body, `/api/arena` fields). The journals contain only `plan`; the shape follows the DatsSol pattern.
4. A home cannot die and cannot be disrupted (no counterexamples, but no examples either).
5. The order of services and disrupts within a tick: in the engine, all actions are paid for first, then applied together.
6. The 378×378 generator is our own. Holes, types and `a`/`b` follow the proportions of the 24×18 boards, not the original algorithm.

## Measurements

Cloud container: 2 vCPU, release build.

| Run | Result |
|---|---|
| Replay of 264 journals (21,984 ticks) | 0.84 s total |
| 378×378, 11 players, 180 ticks, limit 9 | world creation 0.1 ms; peak memory 14 MB (3.5 MB after creation; the rest is the in-memory journal); world heap ≈7 KB; tick p50 0.10 ms, **p95 0.13 ms**, max 0.21 ms (11 bots plus engine); engine alone p95 0.07 ms |
| 378×378, 11 players, stress with limit 4000 (1,441 relays by the end) | creation 0.1 ms; peak 15.6 MB; tick p95 0.81 ms; engine p95 0.27 ms |
| 24×18, 11 players, 180 ticks | tick p95 0.25 ms |
| **Live HTTP match**, 24×18, 11 HTTP clients, 180 ticks, 600 ms window | 108.05 s; **1980/1980** plans accepted; 0 rejections; 0 missed ticks; all 11 plans present in all 180 ticks; window-close lateness p95 0.20 ms, max 0.46 ms; POST p95 ≈1 ms |

The bots in the live match are our own four styles (harvest, sentry, raider, survey). The series' black-box bots were not available. The live match and the logical match on the same seed produced identical final tables. The engine's own journal from the live match replays at 100 %.

During debugging there was one HTTP problem. Clients built their first connection after the tick-0 window had already started, and on the first `GET` some of them hit the 250 ms timeout. Now tick 0 is published only once the timer starts, after the clients have warmed up their connections.

## What carries over to DatsEscape

* **Order of work:** reproduce the arithmetic first (income, cost, regeneration), then structural rules (connectivity, contested cells), and only then the hidden state. In Canals the first two layers took an hour and give 94 % of ticks. Durability took most of the time and remained unresolved.
* **Record in the journal everything that lets a replay start:** the full start (board including cell attributes), the hidden schedule, and accepted plans in acceptance order. The datssol series has no board, and that alone limited it to 22 % with no chance to separate an error in the rules from the missing `a`. For DatsEscape: on day one, save the full `/api/arena` response of every tick, not just the counters.
* **Replay as a test:** `canals replay` reads both the old journals and the new ones. Once the DatsEscape rules arrive, write the engine on the same pattern (`Rules` trait plus scenario data) and check every hypothesis against the full journal immediately. A global fit across all journals, not per seed, catches overfitting.
* **Swagger plus traces:** the DatsSol response format (`code: 0` with non-empty `errors`, `X-Auth-Token`, one command per turn) is the same in the original and in our arena. Expect the same in DatsEscape: check `errors` even when `code == 0`.
* **The timer:** open the tick window by monotonic clock at publication, warm up connections before tick 0, and keep the client HTTP timeout well below the window (250 ms against 600 ms). Then a failed request can be retried inside the same tick.
* **Sparse board:** a procedural board hashed from `(seed, x, y)` plus a hash map of objects gives 0.1 ms to create a 378×378 world and a few kilobytes of state. This scales directly to a large DatsEscape board.

## Process notes

* The worktree was created in `.worktrees/game-bot-canals` (branch `rust-canals`), not in `../game-bot-canals`. Only the `DatsEscape` folder is connected to this session, and the parent folder is out of reach. The location matches the existing `.worktrees/game-bot-research` and is in `.git/info/exclude`.
* `cargo` is not installed on the Mac, and `static.rust-lang.org` is blocked in its network, so the build and all runs happened in the cloud container. On the Mac, build with `cargo build --release` inside `canals-engine/` once a Rust toolchain is installed.
* I did not open any of the forbidden paths or archives.
