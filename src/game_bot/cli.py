import argparse
import asyncio
import json
from pathlib import Path
import sys

import uvicorn
from openai import OpenAIError

from . import contract_matrix, discovery, evals, live_match, spectator
from .analyst import DEFAULT_MODEL, PROFILES, HeuristicAnalyst, OpenAIAnalyst
from .contract_mock import SCENARIOS as CONTRACT_SCENARIOS
from .domain import Strategy
from .mcp_server import create_app
from .motion_arena import MOTION_ARENAS
from .service import MatchOptions, new_match
from .storage import Store


def planner_arguments(command: argparse.ArgumentParser) -> None:
    command.add_argument("--planner", choices=("one-step", "beam"), default="one-step")
    command.add_argument("--search-depth", type=int, default=6)
    command.add_argument("--beam-width", type=int, default=24)
    command.add_argument("--search-budget-ms", type=float, default=35)


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(prog="game-bot")
    root.add_argument("--data-dir", type=Path, default=Path(".game-bot"))
    commands = root.add_subparsers(dest="command", required=True)

    serve = commands.add_parser("serve", help="Serve local MCP controls.")
    serve.add_argument("--port", type=int, default=8765)
    serve.add_argument("--rust-bot", type=Path, help="Run matches in the Rust bot (bot/ binary game-bot-harness). "
                       "Also set by GAME_BOT_RUST_BOT.")

    run = commands.add_parser("run", help="Play one simulated match.")
    run.add_argument("--seed", type=int, default=1)
    run.add_argument("--turns", type=int, default=200)
    run.add_argument("--seat", type=int, default=0)
    run.add_argument("--rule-scenario", choices=("fixed", "hidden", "announced", *MOTION_ARENAS), default="fixed")
    run.add_argument("--strategy-file", type=Path, help="Load a strategy JSON for this match.")
    run.add_argument("--analyst", choices=("off", "heuristic", "openai", "verified-motion"), default="off")
    run.add_argument("--motion-provider", choices=("codex", "openai"), default="codex")
    run.add_argument("--model", default=DEFAULT_MODEL)
    run.add_argument("--profile", choices=PROFILES, default=PROFILES[0])
    run.add_argument("--review-every", type=int, default=20)
    run.add_argument("--review-timeout", type=float)
    run.add_argument("--interval", type=float, default=0.2)
    planner_arguments(run)

    evaluate = commands.add_parser("eval", help="Run analysis cases and paired matches.")
    evaluate.add_argument("--provider", choices=("fixed", "offline", "sol", "luna", "profiles", "codex", "all"),
                          default="offline")
    evaluate.add_argument("--seeds", type=int, nargs="+", default=[1, 2, 3, 4])
    evaluate.add_argument("--turns", type=int, default=100)
    evaluate.add_argument("--rule-scenario", choices=("fixed", "hidden", "announced"), default="fixed")
    evaluate.add_argument("--review-every", type=int, default=20)
    evaluate.add_argument("--review-timeout", type=float, default=45)
    evaluate.add_argument("--skill", type=Path,
                          default=Path(".agents/skills/analyze-game-strategy/SKILL.md"))
    evaluate.add_argument("--scenarios-only", action="store_true")
    evaluate.add_argument("--case-id", choices=tuple(evals.SCENARIOS))
    evaluate.add_argument("--scenario-log", type=Path, action="append", default=[],
                          help="Also evaluate saved review input from a match JSONL file.")
    planner_arguments(evaluate)

    discover = commands.add_parser("discover", help="Compare analysts on a blind mechanics change.")
    discover.add_argument("--provider", choices=("heuristic", "rust", "openai", "codex"),
                          nargs="+", default=["heuristic"])
    discover.add_argument("--rust-bin", type=Path)
    discover.add_argument("--model", default=DEFAULT_MODEL)
    discover.add_argument("--scenario", choices=("reward", *MOTION_ARENAS), default="reward")
    discover.add_argument("--seed", type=int, default=1)
    discover.add_argument("--turns", type=int, default=240)
    discover.add_argument("--timeout", type=float, default=120)

    contract = commands.add_parser("contract-matrix", help="Compare recovery after a required POST field appears.")
    contract.add_argument("--provider", choices=("python", "rust", "codex", "auto"), nargs="+", default=["python"])
    contract.add_argument("--scenario", choices=CONTRACT_SCENARIOS, nargs="+", default=["nullable", "datssol"])
    contract.add_argument("--model", choices=contract_matrix.MODELS, nargs="+", default=list(contract_matrix.MODELS))
    contract.add_argument("--effort", choices=("low", "medium", "high", "xhigh"), nargs="+",
                          default=["low", "medium"])
    contract.add_argument("--rust-bin", type=Path)
    contract.add_argument("--patch-file", type=Path)
    contract.add_argument("--seed", type=int, default=1)
    contract.add_argument("--turns", type=int, default=24)
    contract.add_argument("--jobs", type=int, default=3)
    contract.add_argument("--timeout", type=float, default=80)

    live = commands.add_parser("live-match", help="Run one shared 24-bot match over real loopback HTTP.")
    live.add_argument("--seed", type=int, default=1)
    live.add_argument("--turns", type=int, default=600)
    live.add_argument("--tick-ms", type=int, default=300)
    live.add_argument("--mixed", action="store_true", help="Add Rust, LLM and hybrid target bots.")
    live.add_argument("--rust-bin", type=Path)
    live.add_argument("--rust-selector", action="store_true", help="Add the native Rust analyzer-selection bot.")
    live.add_argument("--rust-strategy-file", type=Path, help="Initial strategy JSON for --rust-selector.")
    live.add_argument("--hybrid-strategy-file", type=Path, help="Initial strategy JSON for super-sol-rust in --mixed.")
    live.add_argument("--meta-strategy-file", type=Path, help="Compare Rust, Sol, Terra, Luna and a fixed control with this JSON.")
    live.add_argument("--rule-scenario", choices=("wrap", "apples-and-collisions"), default="wrap")
    live.add_argument("--shuffle-rules", action="store_true", help="Shuffle the five rule changes and jitter their ticks.")

    watch = commands.add_parser("watch-match", help="Follow match events or export a replay.")
    watch.add_argument("log", type=Path)
    watch.add_argument("--port", type=int, default=8767)
    watch.add_argument("--commentary", action="store_true")
    watch.add_argument("--template", type=Path)
    watch.add_argument("--export", type=Path)
    watch.add_argument("--export-data", type=Path)
    return root


async def run_match(args: argparse.Namespace) -> dict:
    options = {key: value for key, value in vars(args).items() if key in MatchOptions.model_fields}
    if args.strategy_file:
        options["strategy"] = Strategy.model_validate_json(args.strategy_file.read_bytes())
    config = MatchOptions.model_validate(options)
    store = Store(args.data_dir)
    try:
        if config.analyst == "openai":
            analyst = OpenAIAnalyst(config.model, config.profile)
        elif config.analyst == "heuristic":
            analyst = HeuristicAnalyst()
        else:
            analyst = None
        match = new_match(store, config, analyst)
        return {"match_id": match.id, "log": str(store.logs / f"{match.id}.jsonl"), **await match.run()}
    finally:
        store.close()


def main() -> None:
    root = parser()
    args = root.parse_args()
    try:
        if args.command == "serve":
            if not 1024 <= args.port <= 65535:
                root.error("--port must be between 1024 and 65535")
            uvicorn.run(create_app(args.data_dir, args.port, args.rust_bot), host="127.0.0.1", port=args.port)
            return
        if args.command == "run":
            result = asyncio.run(run_match(args))
        elif args.command == "discover":
            result = asyncio.run(discovery.run_discovery(args))
        elif args.command == "contract-matrix":
            result = asyncio.run(contract_matrix.run_matrix(args))
        elif args.command == "live-match":
            result = asyncio.run(live_match.run_live(args))
        elif args.command == "watch-match":
            result = spectator.watch(args)
            if result is None:
                return
        else:
            if args.case_id and not args.scenarios_only:
                root.error("--case-id requires --scenarios-only")
            result = asyncio.run(evals.run_evaluation(args))
        print(json.dumps(result, indent=2, ensure_ascii=False))
        if result.get("provider_errors"):
            raise SystemExit(1)
    except (ValueError, OSError) as error:
        print(f"game-bot: {error}", file=sys.stderr)
        raise SystemExit(1) from error
    except OpenAIError as error:
        print(f"game-bot: OpenAI client error ({type(error).__name__}). Check OPENAI_API_KEY.", file=sys.stderr)
        raise SystemExit(1) from error


if __name__ == "__main__":
    main()
