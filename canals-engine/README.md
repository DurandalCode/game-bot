# canals-engine

A Rust engine for the local Canals arena, written as a black box. It is based only on the reports, the DatsSol Swagger and our own match journals. The existing implementation was not read, see `RULES.md` for sources. It is a standalone Cargo package: it does not depend on `engine/`, `bot/` or the Python code.

```
src/
  model.rs      types: cell, plan, rule values, relay
  terrain.rs    sparse board: `Explicit` (from a journal) and `Procedural` (hash of seed, x, y)
  scenario.rs   scenario as data: roster, start, static parameters, hidden shift schedule
  rules.rs      `Rules` trait + `CanalsRules` (stroika, remont, oslablenie, iznos, razryv, zachet)
  engine.rs     core: tick, schedule application, player observation, journals
  journal.rs    analysis journal (seed-*.json compatible), arbiter journal
  replay.rs     replay of accepted plans from journals and per-tick comparison
  server.rs     loopback HTTP: 600 ms window on a monotonic clock / logical time
  runner.rs     fast in-process logical series
  bots.rs       simple bots of our own
  bin/canals.rs CLI
```

## Build

```sh
cd canals-engine
cargo build --release
```

Rust ≥ 1.75. Dependencies: serde, serde_json, flate2, rayon, tiny_http, ureq.

## Commands

The examples assume the archives have been unpacked into `$EV`:

```sh
EV=/tmp/canals-ev
mkdir -p $EV/{datssol,canals-full-stack,canals-manifest}
unzip -q -o ../artifacts/canals/datssol-evidence.zip         -d $EV/datssol
unzip -q -o ../artifacts/canals/canals-full-stack-evidence.zip -d $EV/canals-full-stack
unzip -q -o ../artifacts/canals/canals-manifest-evidence.zip   -d $EV/canals-manifest
```

Replay the journals and compare per tick (points, charge, relay count, outcomes):

```sh
./target/release/canals replay --params params/fitted.json \
  $EV/canals-full-stack/stack-*/*.json.gz $EV/canals-manifest/canals-manifest-*/*.json.gz \
  --json results/replay-stack.json
./target/release/canals replay --params params/fitted.json $EV/datssol/*/seed-*.json \
  --json results/replay-datssol.json      # start reconstructed from settlements
```

Global fit of the durability model (one parameter set for all journals):

```sh
./target/release/canals fit $(sed "s|\$EV|$EV|" results/fitset.txt) --out params/fitted.json
```

A logical match on a generated map with simple bots. It writes `seed-*.json`, `arbiter-*.json` and `players/*.jsonl`:

```sh
./target/release/canals play --size 24x18 --players 11 --seed 101 --turns 180 --out runs/play-101
```

A live match over HTTP with the real 600 ms timer. The arena and 11 HTTP clients run in one process, over loopback:

```sh
./target/release/canals live --size 24x18 --players 11 --seed 101 --turns 180 --out runs/live-101
./target/release/canals live --logical ...   # the same contract, ticks close once all plans are in
```

The server on its own, for external bots. It prints the tokens:

```sh
./target/release/canals serve --port 8080 --seed 101 --turns 180 [--logical] [--out runs/serve]
```

Benchmark on a large board:

```sh
./target/release/canals bench --size 378x378 --players 11 --turns 180 --params params/fitted.json
./target/release/canals bench --size 378x378 --players 11 --turns 180 --relay-cap 4000   # stress test
```

`canals params` prints the default parameters. `--params file.json` replaces them. `--stable` turns off the shift schedule.

## HTTP contract

* `GET /api/arena` with the `X-Auth-Token` header returns `turnNo`, `turns`, `nextTurnIn` (seconds), `size`, `home`, `points`, `charge`, `contract`, `enemy`, `frontier` and `ledger`. Own relays come in `sites` (contract 1) or in `relays` (contract 2).
* `POST /api/command` takes `{"tick": t, "action": "link|service|disrupt|hold", "at": [x, y]}` and returns `{"code": 0, "errors": []}`. Game-rule errors are returned in `errors` with `code: 0`, as in DatsSol. Malformed JSON gives HTTP 400, an unknown token gives 401.
* One effective plan per tick. A second plan in the same tick gets `command already submitted this turn`. A plan for another tick gets `stale tick`. A plan after the window has closed gets `turn window closed`.
* `GET /api/logs` returns the player's own messages.

## Journals

* `seed-<seed>.json` is the analysis journal, field-compatible with the existing `seed-*.json` and `stack-*/*.json.gz` files: `seed, kind, tick_ms, turns, clock, names, spawns, schedule, start{terrain, players, home, rules, contract, charge, points}, frames[{tick, accepted, points, charge, relays, refused, contested, since_start_ms, close_lateness_ms}], final_scores, events[http_accept|logical_accept|http_rejection|visible_ledger]`. The engine's own `replay` reads it back.
* `arbiter-<seed>.json` holds hidden data: the shift schedule, rule changes, hp of every relay per tick, and deaths with their cause (disrupt, wear, disconnected).
* `players/<name>.jsonl` holds what each player received and what it answered.
