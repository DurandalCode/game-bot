import asyncio
import json
from pathlib import Path
from uuid import uuid4

import httpx
from pydantic import BaseModel, ConfigDict

from .arena import Arena, ArenaAdapter, ArenaRules
from .contract_config import ContractPatch, propose_from_schema
from .contract_mock import ContractMock
from .contract_recovery import ContractAdapter
from .discovery import codex_structured, subprocess_json
from .domain import Strategy
from .engine import Match
from .storage import Store


MODELS = ("gpt-6.2-sol", "gpt-6.1-terra", "gpt-6-luna")
PROMPT = """Recover a missing field in a game command using only the supplied JSON.
The adapter already identified the missing field. Propose only a patch for missing_path.
Do not alter any existing command values. The observation consists of fields returned by GET.
The patch is a reusable mapping for future turns, so never hardcode a current value.
Use operation "schema" with empty sources and null separator for an advertised valid default
or a declared nullable field without a default. Nullable is a schema property, not a string value.
Use "copy" with one source path relative to observation and a null separator for a field copied
from the observation. Use "join" with two to four observation paths in order and the separator
when the schema description defines a concatenation. Otherwise return a null patch."""


class ProposalResponse(BaseModel):
    model_config = ConfigDict(extra="forbid")

    patch: ContractPatch | None


def solver(provider: str, model: str, effort: str, rust_bin: Path | None, configured: ContractPatch | None):
    async def propose(evidence: dict) -> tuple[ContractPatch | None, dict]:
        if configured is not None:
            return configured, {}
        if provider in ("python", "auto"):
            patch = propose_from_schema(evidence)
            if patch is not None or provider == "python":
                return patch, {}
        payload = json.dumps(evidence, separators=(",", ":"), sort_keys=True).encode()
        if provider == "rust":
            raw = await subprocess_json([str(rust_bin.resolve()), "contract"], payload)
            return ProposalResponse.model_validate_json(raw).patch, {}
        result, usage = await codex_structured(payload, model, PROMPT, ProposalResponse, effort)
        return result.patch, dict(usage)

    return propose


async def run_case(directory: Path, scenario: str, seed: int, turns: int, propose, timeout: float) -> dict:
    store = Store(directory)
    match_id = uuid4().hex
    try:
        rules = ArenaRules()
        server = ContractMock(ArenaAdapter(Arena(match_id, seed, turns), rules), scenario)
        store.create(match_id, seed, turns, Strategy())
        async with httpx.AsyncClient(
            transport=httpx.ASGITransport(app=server.app), base_url="http://mock.game", timeout=5,
        ) as client:
            adapter = ContractAdapter(client, server.command_path, scenario, match_id, store, propose, timeout)
            match = Match(match_id, adapter, rules, store, None, interval=0, submit_timeout=timeout + 10)
            async with asyncio.timeout(timeout + 15):
                summary = await match.run()
        path = None
        if adapter.patch is not None:
            path = store.directory / "contract-patch.json"
            path.write_text(adapter.patch.model_dump_json(indent=2) + "\n", encoding="utf-8")
        return {
            "scenario": scenario, "seed": seed, "rollout_tick": server.rollout_tick,
            "completed": server.accepted == list(range(turns)),
            "accepted_turns": len(server.accepted), "contract_recoveries": adapter.recoveries,
            "status": match.status, "final_tick": summary["tick"],
            "config": str(path) if path else None, "log": str(store.logs / f"{match_id}.jsonl"),
        }
    finally:
        store.close()


async def run_matrix(args) -> dict:
    if not 4 <= args.turns <= 400 or not 1 <= args.jobs <= 8 or not 0 < args.timeout <= 180:
        raise ValueError("Use 4–400 turns, 1–8 concurrent jobs and a timeout of up to 180 seconds.")
    if not 0 <= args.seed < 2**63:
        raise ValueError("The seed must be a nonnegative 63-bit integer.")
    if "rust" in args.provider and (args.rust_bin is None or not args.rust_bin.is_file()):
        raise ValueError("Provide --rust-bin with the compiled offline analyst.")
    config = ContractPatch.model_validate_json(args.patch_file.read_bytes()) if args.patch_file else None
    directory = (args.data_dir / "contract-matrix" / uuid4().hex).resolve()
    gate = asyncio.Semaphore(args.jobs)
    candidates = []
    for provider in dict.fromkeys(args.provider):
        if provider in ("codex", "auto"):
            candidates.extend((provider, model, effort) for model in dict.fromkeys(args.model)
                              for effort in dict.fromkeys(args.effort))
        else:
            candidates.append((provider, None, None))

    async def cell(index: int, scenario: str, provider: str, model: str | None, effort: str | None) -> dict:
        result = {"scenario": scenario, "provider": provider, "model": model, "effort": effort}
        async with gate:
            try:
                details = await run_case(
                    directory / str(index), scenario, args.seed, args.turns,
                    solver(provider, model, effort, args.rust_bin, config), args.timeout,
                )
                return {**result, **details}
            except Exception as error:
                return {**result, "completed": False, "error": type(error).__name__}

    jobs = [(scenario, *candidate) for scenario in dict.fromkeys(args.scenario) for candidate in candidates]
    cells = await asyncio.gather(*(cell(index, *job) for index, job in enumerate(jobs)))
    path = directory / "report.json"
    report = {
        "seed": args.seed, "turns": args.turns, "cells": cells, "report": str(path),
        "provider_errors": sum("error" in row for row in cells),
    }
    path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return report
