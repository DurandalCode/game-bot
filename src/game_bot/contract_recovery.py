import asyncio
from collections.abc import Awaitable, Callable
from hashlib import sha256
import json
import time

import httpx

from .contract_config import ContractPatch, apply_contract_patch, missing_required_fields, required_field
from .contract_mock import REQUEST_SCHEMA, command_body
from .domain import ContractUnrecovered, Observation, Submission
from .storage import Store, clean


Proposal = Callable[[dict], Awaitable[tuple[ContractPatch | None, dict]]]


class ContractAdapter:
    """Recover a missing-field rejection using the published request schema."""

    def __init__(
        self, client: httpx.AsyncClient, command_path: str, scenario: str, match_id: str,
        store: Store, propose: Proposal, timeout: float,
    ):
        self.client = client
        self.command_path = command_path
        self.scenario = scenario
        self.match_id = match_id
        self.store = store
        self.propose = propose
        self.timeout = timeout
        self.state: dict | None = None
        self.patch: ContractPatch | None = None
        self.schema: dict | None = None
        self.recoveries: list[dict] = []

    async def observe(self) -> Observation:
        try:
            response = await self.client.get("/api/arena")
            response.raise_for_status()
            state = response.json()
        except httpx.HTTPError as error:
            raise ConnectionError("The arena observation could not be fetched.") from error
        self.state = state
        return Observation(state["roundId"], state["turnNo"], state["game"], state["finished"])

    async def post(self, path: str, body: dict, tick: int) -> tuple[int, dict]:
        try:
            response = await self.client.post(path, headers={"x-mock-turn": str(tick)}, json=body)
            return response.status_code, response.json()
        except (httpx.HTTPError, ValueError) as error:
            raise ContractUnrecovered("No confirmed rejection, so the command cannot safely be retried.") from error

    @staticmethod
    def accepted(status: int, reply: dict) -> bool:
        return status == 200 and reply.get("code") == 0 and reply.get("errors") == [] and reply.get("consumed") is True

    async def submit(self, turn_id: str, action: str) -> Submission:
        state = self.state
        if state is None or turn_id != f"{state['roundId']}:{state['turnNo']}":
            raise ContractUnrecovered("No matching observation for the command.")
        tick = state["turnNo"]
        base = command_body(self.scenario, action, state["game"])
        body = base
        if self.patch is not None:
            body = apply_contract_patch(base, state, self.schema, self.patch)
        status, reply = await self.post(self.command_path, body, tick)
        if self.accepted(status, reply):
            return Submission(reply["outcome"], reply["frame"])
        return await self.recover(state, body, status, reply)

    async def recover(self, state: dict, body: dict, status: int, reply: dict) -> Submission:
        tick = state["turnNo"]
        errors = reply.get("errors")
        if reply.get("consumed") is not False or not isinstance(errors, list) or len(errors) != 1:
            raise ContractUnrecovered("No explicit, unconsumed required-field rejection.")
        error = errors[0]
        named = (
            status == 422 and isinstance(error, dict) and error.get("kind") == "required_field"
            and isinstance(error.get("path"), list) and bool(error["path"])
            and all(isinstance(key, str) and key for key in error["path"])
        )
        legacy = status == 200 and isinstance(error, str) and bool(error) and reply.get("code") == 0
        if not (named or legacy):
            raise ContractUnrecovered("The response did not identify a recoverable contract rejection.")
        attempt = {"tick": tick, "detected": False, "recovered": False}
        started = time.monotonic()
        try:
            response = await self.client.get("/openapi.json")
            response.raise_for_status()
            schema = response.json()["paths"][self.command_path]["post"]["requestBody"]["content"][REQUEST_SCHEMA]["schema"]
            missing = list(missing_required_fields(schema, body))
            if len(missing) != 1 or (named and tuple(error["path"]) != missing[0]):
                raise ValueError("The rejection does not correspond to one missing field in Swagger.")
            path = missing[0]
            required_field(schema, path)
            attempt.update({"detected": True, "field_path": list(path)})
            self.recoveries.append(attempt)
            self.store.log(self.match_id, "contract_detected", tick=tick, status=status, rejection=reply,
                           field_path=list(path))
            evidence = clean({
                "schema_version": 1, "operation": f"POST {self.command_path}", "missing_path": list(path),
                "request_schema": schema, "rejected_body": body, "rejection": reply,
                "observation": {key: value for key, value in state.items() if key not in {"roundId", "game"}},
            }, self.store.secrets)
            payload = json.dumps(evidence, separators=(",", ":"), sort_keys=True).encode()
            attempt["input_sha256"] = sha256(payload).hexdigest()
            self.store.log(self.match_id, "contract_analysis", tick=tick, evidence=evidence,
                           input_sha256=attempt["input_sha256"])
            async with asyncio.timeout(self.timeout):
                patch, usage = await self.propose(evidence)
            attempt["usage"] = usage
            if patch is None:
                raise ValueError("No verifiable value could be derived.")
            if patch.field_path != path:
                raise ValueError("The proposal changes a different field.")
            fixed = apply_contract_patch(body, state, schema, patch)
            status, checked = await self.post("/mock/validate-command", fixed, tick)
            if status != 200 or checked.get("code") != 0 or checked.get("errors") != [] or checked.get("consumed") is not False:
                raise ValueError("The mock rejected the proposal during validation.")
            self.store.log(self.match_id, "contract_verified", tick=tick, patch=patch.model_dump(), body=fixed)

            current = await self.observe()
            if current.finished or current.tick != tick or current.round_id != state["roundId"]:
                raise ValueError("The turn advanced before a safe retry.")
            if apply_contract_patch(body, self.state, schema, patch) != fixed:
                raise ValueError("The observed value changed before a safe retry.")
            status, reply = await self.post(self.command_path, fixed, tick)
            if not self.accepted(status, reply):
                raise ValueError("The repaired command was not accepted.")
            self.patch, self.schema = patch, schema
            attempt["recovered"] = True
            attempt["patch"] = patch.model_dump(mode="json")
            self.store.log(self.match_id, "contract_applied", tick=tick, patch=attempt["patch"], body=fixed)
            return Submission(reply["outcome"], reply["frame"])
        except (ValueError, KeyError, TypeError, TimeoutError, httpx.HTTPError,
                ContractUnrecovered, ConnectionError, RuntimeError) as error:
            attempt["failure"] = str(error) if type(error) is ValueError else type(error).__name__
            if not attempt["detected"]:
                self.recoveries.append(attempt)
            self.store.log(self.match_id, "contract_recovery_rejected", tick=tick, failure=attempt["failure"])
            raise ContractUnrecovered("The required field was detected but could not be repaired safely.") from error
        finally:
            attempt["seconds"] = round(time.monotonic() - started, 6)
