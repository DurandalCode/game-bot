import asyncio
import json
from pathlib import Path
from types import SimpleNamespace

from jsonschema import Draft202012Validator

import game_bot.analyst
from game_bot.analyst import OpenAIAnalyst, REVIEW_SCHEMA
from game_bot.cli import parser
from game_bot.evals import run_evaluation, scenario_case


def test_offline_suite_generates_paired_results(tmp_path):
    args = parser().parse_args([
        "--data-dir", str(tmp_path), "eval", "--seeds", "4", "5", "--turns", "25", "--review-every", "5",
    ])
    result = asyncio.run(run_evaluation(args))
    assert result["provider_errors"] == 0
    assert result["providers"]["heuristic"]["scenario_passes"] == 4
    assert result["providers"]["heuristic"]["completed_pairs"] == 2
    report_path = Path(result["report"])
    pairs = json.loads(report_path.read_text())["providers"]["heuristic"]["paired_matches"]
    assert [(pair["seed"], pair["seat"]) for pair in pairs] == [(4, 0), (5, 1)]
    for pair in pairs:
        assert pair["baseline"]["turns"] == pair["candidate"]["turns"] == 25
        assert pair["candidate"]["reviews"] == 4
        assert pair["points_delta"] == pair["candidate"]["points"] - pair["baseline"]["points"]
    log = report_path.parent / "matches" / f'{pairs[0]["candidate"]["match_id"]}.jsonl'
    replay_args = parser().parse_args([
        "--data-dir", str(tmp_path), "eval", "--scenarios-only", "--scenario-log", str(log),
    ])
    replay = asyncio.run(run_evaluation(replay_args))
    cases = json.loads(Path(replay["report"]).read_text())["providers"]["heuristic"]["scenario_results"]
    assert sum(case_id.startswith("recorded:") for case_id in cases) == 4


def test_openai_responses_contract(monkeypatch):
    class Responses:
        async def create(self, **args):
            assert args["model"] == "gpt-6.2-sol"
            assert args["reasoning"] == {"effort": "low"}
            assert args["text"]["format"]["strict"] is True
            case = json.loads(args["input"])
            response = {
                "decision": "keep", "strategy": None,
                "reason": "Four observed turns are insufficient.", "evidence": [case["summary_id"]],
            }
            Draft202012Validator(REVIEW_SCHEMA).validate(response)
            return SimpleNamespace(
                status="completed", model=args["model"], output_text=json.dumps(response),
                usage=SimpleNamespace(input_tokens=137, output_tokens=19),
            )

    class FakeClient:
        responses = Responses()

        async def close(self):
            pass

    monkeypatch.setattr(game_bot.analyst, "AsyncOpenAI", lambda **kwargs: FakeClient())

    async def scenario():
        analyst = OpenAIAnalyst()
        result = await analyst.review(scenario_case("leader-change"))
        assert result.decision.decision == "keep"
        assert result.input_tokens == 137 and result.output_tokens == 19
        await analyst.close()

    asyncio.run(scenario())


def test_planning_only_paired_run_reports_load(tmp_path):
    args = parser().parse_args([
        "--data-dir", str(tmp_path), "eval", "--provider", "fixed", "--planner", "beam",
        "--turns", "8", "--seeds", "7", "--search-depth", "6", "--beam-width", "24",
    ])
    result = asyncio.run(run_evaluation(args))
    assert result["provider_errors"] == 0
    assert result["providers"]["fixed"]["completed_pairs"] == 1
    assert result["providers"]["fixed"]["search_expanded_states"] > 0
    report_path = Path(result["report"])
    pair = json.loads(report_path.read_text())["providers"]["fixed"]["paired_matches"][0]
    assert pair["baseline"]["planner"] == "one-step"
    assert pair["candidate"]["planner"] == "beam" and pair["candidate"]["reviews"] == 0
    assert pair["candidate"]["planning_p95_ms"] > 0
    log = report_path.parent / "matches" / f'{pair["candidate"]["match_id"]}.jsonl'
    turns = [event for line in log.read_text().splitlines() if (event := json.loads(line))["event"] == "turn"]
    assert len(turns) == 8
    assert all("one_step_action" in event and event["search"]["depth_reached"] > 0 for event in turns)
