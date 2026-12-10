import asyncio
import json

import httpx
import pytest

from game_bot.contract_config import ContractPatch, propose_from_schema
from game_bot.contract_matrix import run_case, solver
from game_bot.contract_recovery import ContractAdapter
from game_bot.domain import ContractUnrecovered
from game_bot.storage import Store


@pytest.mark.parametrize(("scenario", "field", "expected"), [
    ("nullable", "intent", "auto"),
    ("nullable-only", "intent", None),
    ("copy", "lease", "write-0004"),
])
def test_offline_schema_adapter_resends_one_unconsumed_turn(tmp_path, scenario, field, expected):
    result = asyncio.run(run_case(tmp_path, scenario, 1, 8, solver("python", None, None, None, None), 5))
    assert result["completed"] and result["accepted_turns"] == 8
    with open(result["log"], encoding="utf-8") as file:
        events = [json.loads(line) for line in file]
    recovery = [event for event in events if event["event"].startswith("contract_")]
    assert [event["event"] for event in recovery] == [
        "contract_detected", "contract_analysis", "contract_verified", "contract_applied",
    ]
    assert all(event["tick"] == 4 for event in recovery)
    assert recovery[-1]["body"][field] == expected
    assert [event["tick"] for event in events if event["event"] == "turn" and event["submission"] == "confirmed"] == list(range(8))


@pytest.mark.parametrize("scenario", ["datssol", "datssol-text"])
def test_historical_envelope_uses_config_across_changing_values(tmp_path, scenario):
    patch = ContractPatch(
        field_path=("submitContext", "proof"), operation="join", separator=":",
        sources=(("arenaContext", "writeLease"), ("turnNo",), ("arenaContext", "generation")),
    )
    run = asyncio.run(run_case(tmp_path, scenario, 1, 8, solver("python", None, None, None, patch), 5))
    assert run["completed"] and run["accepted_turns"] == 8
    with open(run["log"], encoding="utf-8") as file:
        events = [json.loads(line) for line in file]
    analysis = next(event["evidence"] for event in events if event["event"] == "contract_analysis")
    applied = next(event["body"] for event in events if event["event"] == "contract_applied")
    assert analysis["operation"] == "POST /api/command"
    assert analysis["rejected_body"]["command"] == applied["command"]
    assert applied["submitContext"]["proof"] == "write-0004:4:2"


def test_required_without_advertised_value_stops_without_a_retry(tmp_path):
    result = asyncio.run(run_case(tmp_path, "undocumented", 1, 8, solver("python", None, None, None, None), 5))
    assert not result["completed"]
    assert result["accepted_turns"] == 4 and result["status"] == "contract_rejected"
    assert result["contract_recoveries"][0]["detected"]
    assert not result["contract_recoveries"][0]["recovered"]


def test_nullable_default_cannot_bypass_enum():
    evidence = {
        "missing_path": ["intent"], "request_schema": {
            "required": ["intent"], "properties": {
                "intent": {"type": "string", "nullable": True, "default": "auto", "enum": ["manual"]},
            },
        }, "rejected_body": {"action": "x+"},
    }
    assert propose_from_schema(evidence) is None


@pytest.mark.parametrize("consumed", [True, None])
def test_ambiguous_post_is_never_retried(tmp_path, consumed):
    async def verify():
        requests = []

        def transport(request):
            requests.append((request.method, request.url.path))
            if request.method == "GET":
                return httpx.Response(200, json={"roundId": "match", "turnNo": 0, "game": {}, "finished": False})
            return httpx.Response(422, json={
                "code": 1, "errors": [{"kind": "required_field", "path": ["intent"]}], "consumed": consumed,
            })

        async def do_not_call(_):
            pytest.fail("No recovery should run for an ambiguous POST result.")

        store = Store(tmp_path)
        try:
            async with httpx.AsyncClient(base_url="http://mock.game", transport=httpx.MockTransport(transport)) as client:
                adapter = ContractAdapter(client, "/api/move", "nullable", "match", store, do_not_call, 5)
                observation = await adapter.observe()
                with pytest.raises(ContractUnrecovered):
                    await adapter.submit(observation.turn_id, "x+")
            assert requests == [("GET", "/api/arena"), ("POST", "/api/move")]
        finally:
            store.close()

    asyncio.run(verify())
