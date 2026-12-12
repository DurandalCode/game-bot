"""Live-match acceptance run for the Rust bot against the Python arena.

    uv run python -m game_bot.harness_match --seed 1 --turns 600 --tick-ms 300 \
        --harness-bin bot/target/release/game-bot-harness \
        --rust-bin rust-analyst/target/release/game-bot-rust-analyst

Two seats join the usual 24 live bots on the same map and seed: `harness-rust` (the Rust bot, planner
linked as a library) and `harness-python` (the Python `Match` loop with `RustPlanner` over the JSON
pipe). Both use the same strategy and search settings. `--quiet-roster` leaves out the 24 bots.
The report counts accepted commands, server-side misses and rejections per seat, and compares the
move-selection time (one-step fallback plus search) from each bot's own journal.
"""

import argparse
import asyncio
import gzip
import json
import os
from pathlib import Path
from statistics import median, quantiles
import socket
import sys
from uuid import uuid4

import httpx
import uvicorn

from .arena import ArenaRules
from .domain import Strategy
from .engine import Match
from .live_bot import BotProfile, roster
from .live_match import LiveMatch, SharedArena, stop_workers
from .live_target import LiveAdapter
from .rust_planner import RustPlanner
from .storage import Store
from .strategy_config import SearchSettings


SEATS = ("harness-rust", "harness-python")
SEARCH = SearchSettings(depth=6, width=32, budget_ms=28)
STRATEGY = Strategy(reward_weight=1.3, search=SEARCH)


def percentile(values: list[float], q: int) -> float:
    if len(values) < 2:
        return values[0] if values else 0.0
    return quantiles(values, n=100, method="inclusive")[q - 1]


def timing(values: list[float]) -> dict:
    return {"samples": len(values), "p50_ms": round(median(values), 3) if values else 0.0,
            "p95_ms": round(percentile(values, 95), 3), "p99_ms": round(percentile(values, 99), 3),
            "max_ms": round(max(values, default=0.0), 3)}


async def python_bot(url: str, data: Path, rust_bin: Path) -> None:
    planner = RustPlanner(rust_bin, SEARCH.depth, SEARCH.width, SEARCH.budget_ms)
    store = Store(data)
    store.create("harness-python", 0, 0, STRATEGY)
    try:
        async with httpx.AsyncClient(base_url=url, timeout=None, trust_env=False,
                                     headers={"Authorization": f"Bearer {os.environ['GAME_BOT_LIVE_TOKEN']}"}) as client:
            match = Match("harness-python", LiveAdapter(client, lambda: 0.0), ArenaRules(), store, None,
                          planner=planner, interval=0)
            await match.run()
    finally:
        planner.close()
        store.close()


def journal_timings(path: Path) -> list[float]:
    values = []
    with path.open(encoding="utf-8") as file:
        for line in file:
            row = json.loads(line)
            if row.get("event") == "turn" and row["observation"].get("body"):
                values.append(row["planning_ms"])
    return values


def seat_report(log: Path) -> dict:
    seats = {name: {"alive_ticks": 0, "commands": 0, "missed": 0, "missed_ticks": [], "rejected": {},
                    "receipt_margin_ms": []} for name in SEATS}
    with gzip.open(log, "rt", encoding="utf-8") as file:
        for line in file:
            row = json.loads(line)
            if row["event"] == "tick":
                for name, seat in seats.items():
                    if row["observations"][name]["body"]:
                        seat["alive_ticks"] += 1
                    if name in row["commands"]:
                        seat["commands"] += 1
                        seat["receipt_margin_ms"].append(row["commands"][name]["remaining_ms_at_receipt"])
                    if name in row["missed"]:
                        seat["missed"] += 1
                        seat["missed_ticks"].append(row["tick"])
            elif row["event"] == "move_rejected" and row["bot"] in seats:
                rejected = seats[row["bot"]]["rejected"]
                rejected[row["reason"]] = rejected.get(row["reason"], 0) + 1
            elif row["event"] == "match_finished":
                final = row["world"]["snakes"]
    for name, seat in seats.items():
        margins = sorted(seat.pop("receipt_margin_ms"))
        seat["min_receipt_margin_ms"] = margins[0] if margins else None
        seat["p05_receipt_margin_ms"] = round(percentile(margins, 5), 3) if margins else None
        seat["points"] = final[name]["points"]
        seat["collisions"] = final[name]["collisions"]
    return seats


async def run(args) -> dict:
    bots = {} if args.quiet_roster else roster(False)
    for name in SEATS:
        bots[name] = BotProfile(name, "harness", STRATEGY, 0, depth=SEARCH.depth, width=SEARCH.width,
                                search_ms=SEARCH.budget_ms, backend=name)
    match_id = uuid4().hex
    directory = (args.data_dir / "harness-live" / f"seed{args.seed}-{match_id[:8]}").resolve()
    directory.mkdir(parents=True)
    strategy_file = directory / "strategy.json"
    strategy_file.write_text(STRATEGY.model_dump_json(), encoding="utf-8")
    arena = SharedArena(match_id, args.seed, args.turns, list(bots), args.rule_scenario)
    workers, names = [], []
    with gzip.open(directory / "match.jsonl.gz", "wt", encoding="utf-8", compresslevel=1) as log, \
            socket.socket() as listener:
        match = LiveMatch(directory, arena, bots, args.tick_ms, log)
        listener.bind(("127.0.0.1", 0))
        listener.listen(128)
        url = f"http://127.0.0.1:{listener.getsockname()[1]}"
        server = uvicorn.Server(uvicorn.Config(match.app, lifespan="off", access_log=False, log_level="warning"))
        serving = asyncio.create_task(server.serve(sockets=[listener]))
        try:
            while not server.started:
                await asyncio.sleep(.01)
            for token, name in match.tokens.items():
                env = {**os.environ, "GAME_BOT_LIVE_TOKEN": token}
                stderr = (directory / f"{name}.stderr").open("wb")
                if name == "harness-rust":
                    command = [str(args.harness_bin.resolve()), "run", "--data", str(directory / name),
                               "--match-id", name, "--arena", url, "--strategy-file", str(strategy_file),
                               "--seed", str(args.seed), "--turns", str(args.turns)]
                elif name == "harness-python":
                    command = [sys.executable, "-m", "game_bot.harness_match", "--python-bot", url,
                               str(directory / name), str(args.rust_bin.resolve())]
                else:
                    command = [sys.executable, "-m", "game_bot.live_bot", url, name, str(args.seed), str(args.tick_ms)]
                workers.append(await asyncio.create_subprocess_exec(
                    *command, env=env, stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL,
                    stderr=stderr))
                stderr.close()
                names.append(name)
            await match.play()
        finally:
            await match.finish()
            codes = await stop_workers(workers)
            server.should_exit = True
            await serving
    seats = seat_report(directory / "match.jsonl.gz")
    seats["harness-rust"]["move_selection"] = timing(journal_timings(directory / "harness-rust/matches/harness-rust.jsonl"))
    seats["harness-python"]["move_selection"] = timing(journal_timings(directory / "harness-python/matches/harness-python.jsonl"))
    rust_status = json.loads((directory / "harness-rust/matches/harness-rust.status.json").read_text())
    report = {
        "seed": args.seed, "turns": args.turns, "tick_ms": args.tick_ms, "bots": len(bots),
        "rule_scenario": args.rule_scenario, "directory": str(directory),
        "exit_codes": dict(zip(names, codes, strict=True)), "seats": seats,
        "rust_summary": rust_status["summary"],
    }
    (directory / "harness-report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return report


def main() -> None:
    if len(sys.argv) > 1 and sys.argv[1] == "--python-bot":
        url, data, rust_bin = sys.argv[2:5]
        asyncio.run(python_bot(url, Path(data), Path(rust_bin)))
        return
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--turns", type=int, default=600)
    parser.add_argument("--tick-ms", type=int, default=300)
    parser.add_argument("--rule-scenario", choices=("wrap", "apples-and-collisions"), default="wrap")
    parser.add_argument("--harness-bin", type=Path, default=Path("bot/target/release/game-bot-harness"))
    parser.add_argument("--rust-bin", type=Path, default=Path("rust-analyst/target/release/game-bot-rust-analyst"))
    parser.add_argument("--data-dir", type=Path, default=Path(".game-bot"))
    parser.add_argument("--quiet-roster", action="store_true", help="Play only the two compared seats.")
    args = parser.parse_args()
    report = asyncio.run(run(args))
    brief = {name: {key: seat[key] for key in ("commands", "alive_ticks", "missed", "rejected", "points",
                                                "min_receipt_margin_ms", "move_selection")}
             for name, seat in report["seats"].items()}
    print(json.dumps({"directory": report["directory"], "exit_codes": report["exit_codes"], "seats": brief},
                     indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
