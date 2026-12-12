# Local Terra decision bridge (experiment)

This is a local-only, one-team smoke experiment, independent of the league. `terra_player` generates seed 41, exposes only `observe(&world, team)` as a JSON line on stdout, accepts a JSON `Command` line on stdin, and applies the accepted command through `World::step`. It supports at most five turns. The Rust bridge itself does not call a model or a network. The optional Python Codex mode can call a user-specified model. The existing Responses and Codex strategy-review adapters in `src/game_bot/analyst.py` were inspected and remain unchanged; neither is an authenticated Terra decision transport.

The executable waits at most `deadline_ms` per turn, then applies the existing v2 navigator (`[4,1,10,3,0,6]`, variant 2). A malformed, unsupported, or invalid command also falls back immediately. A stale round/turn is discarded while time remains. Accepted responses must include every current mouse exactly once, with a path of adjacent visible non-wall squares of at most its speed; unsupported actions are rejected. The engine is still the ultimate referee. `source: terra` denotes a response arriving over the bridge, not proof of its provenance or an automatic model call. `wait_ms` measures wall time from writing the request until decision/fallback; it includes bridge and scheduling time and is not isolated model inference latency.

## Run

From the repository root:

```sh
cargo build --manifest-path escape-bench/Cargo.toml --bin terra_player
cargo test --manifest-path escape-bench/Cargo.toml --bin terra_player
python3 escape-bench/terra_player_provider.py --deadline-ms 1000
python3 escape-bench/terra_player_provider.py --deadline-ms 20 --delay-ms 100
python3 -m unittest discover -s escape-bench -p terra_player_test.py
# Only with an explicitly authorized Terra model identifier and working Codex installation:
python3 escape-bench/terra_player_provider.py --mode codex --model YOUR_AUTHORIZED_MODEL --deadline-ms 30000
```

In its default replay mode the Python provider is **not an LLM**: it sends one fixed response authored by the Terra agent after inspecting seed 41's partial observation. It is reproducible and does not invent model calls or inference latency. The delayed replay command deliberately delays replay past the deadline and should report `source: v2`, `reason: deadline`. For a fresh decision, run `escape-bench/target/debug/terra_player 120000 1` interactively, read its request, then supply one JSON command line before the deadline. The response must echo `roundId` and `turnNo`; supply `mice` entries with `id` and `path` for every observed own mouse. Paths may be empty. Subsequent requests are distinct turns. Standard input closing causes immediate fallback.

## Observed locally

On turn 0 the agent saw ten mice, 12 visible cells, no visible resources or enemies, and boundary walls. It chose to move mouse `57501e1c-8059-578c-445f-322b2cba7e83` from `[5,46]` to visible `[6,46]`, leaving the other nine stationary. This cautious exploratory action was entered manually over the actual stdin bridge and accepted: the engine reported `action: move`, `completed: true`, `steps: 1`, final `[6,46]`, `source: terra`, `wait_ms: 3692`. This is a manually mediated agent decision; the 3.692 seconds includes reading, reasoning, and tool interaction, and is not automatic transport or a model service benchmark. The replay produced `wait_ms: 0` locally; that is replay latency, not inference. A deliberately late replay with a 20 ms deadline selected v2 at approximately 23–24 ms. Unit tests cover stale turns, unknown mice, illegal paths, and an accepted path. No full match, live API, secrets, or league games were used. The optional `--mode codex` invokes the Codex CLI using the same structured output pattern as the existing adapter, with an explicit `--model`, a subprocess timeout, suppressed CLI output, and only the local observation in the prompt. Rust validates the returned decision and applies v2 on invalid, late, or absent output. CLI errors and timeouts result in fallback. The provider does not assert that any identifier is Terra; the operator must supply an authorized one. Offline mock tests cover successful response, malformed output, error and timeout. `codex` was not on PATH, but the provider now falls back to the executable in `CODEX_APP_RUNTIME_CLI_PATH`. One local attempt using `gpt-6.1-terra` started that CLI but exited before inference: its in-process app-server initialization returned “Operation not permitted”; logs also reported a read-only database. The bridge selected v2 after 158 ms. Authentication, model availability, inference, and model latency therefore remain unverified. A CLI environment that permits initialization and has authorized model access is required.
