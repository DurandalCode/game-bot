from starlette.applications import Starlette
from starlette.requests import Request
from starlette.responses import JSONResponse
from starlette.routing import Route

from .arena import ArenaAdapter, DIRECTIONS, SIZE, add
from .contract_config import permits
from .field_paths import field_at


SCENARIOS = ("nullable", "datssol", "datssol-text", "nullable-only", "copy", "undocumented")
REQUEST_SCHEMA = "application/json"


def command_body(scenario: str, action: str, state: dict) -> dict:
    if not scenario.startswith("datssol"):
        return {"action": action}
    # Project the mock's 3D cells into a 2D wire route. Only the envelope comes from DatsSol.
    point = tuple(state["body"][0]) if state["body"] else (0, 0, 0)
    target = add(point, DIRECTIONS[action]) if action != "wait" else point
    source_xy = [point[0] + SIZE[0] * point[2], point[1]]
    target_xy = [target[0] + SIZE[0] * target[2], target[1]]
    return {"command": [{"path": [source_xy, source_xy, target_xy]}]}


class ContractMock:
    def __init__(self, adapter: ArenaAdapter, scenario: str):
        self.adapter = adapter
        self.scenario = scenario
        self.turn_count = adapter.arena.turns
        self.rollout_tick = self.turn_count // 2
        self.command_path = "/api/command" if scenario.startswith("datssol") else "/api/move"
        self.accepted: list[int] = []
        self.app = Starlette(routes=[
            Route("/api/arena", self.arena),
            Route("/openapi.json", self.openapi),
            Route(self.command_path, self.submit, methods=["POST"]),
            Route("/mock/validate-command", self.validate, methods=["POST"]),
        ])

    def extra(self) -> tuple[tuple[str, ...], dict]:
        if self.scenario.startswith("datssol"):
            return ("submitContext", "proof"), {
                "type": "string", "maxLength": 120,
                "description": (
                    "Three colon-separated components. Start with the write lease of the current turn. "
                    "For the middle component, use the turn number when this observation was made, "
                    "expressed as a decimal integer. End with the generation of the active arena. "
                    "The read lease is scoped to GET and cannot be used for a command."
                ),
            }
        if self.scenario == "nullable":
            return ("intent",), {"type": "string", "nullable": True, "default": "auto",
                                "description": "Use the declared default when no intent is supplied."}
        if self.scenario == "nullable-only":
            return ("intent",), {"type": ["string", "null"]}
        if self.scenario == "copy":
            return ("lease",), {"type": "string", "x-value-from": ["arenaContext", "writeLease"]}
        return ("intent",), {"type": "string"}

    def request_schema(self) -> dict:
        if self.scenario.startswith("datssol"):
            schema = {
                "type": "object", "required": ["command"],
                "properties": {"command": {"type": "array", "items": {
                    "type": "object", "required": ["path"],
                    "properties": {"path": {"type": "array", "items": {
                        "type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2,
                    }}},
                }}},
            }
        else:
            schema = {"type": "object", "required": ["action"],
                      "properties": {"action": {"type": "string"}}}
        if self.adapter.arena.tick >= self.rollout_tick:
            path, field = self.extra()
            parent = schema
            for key in path[:-1]:
                parent["required"].append(key)
                child = {"type": "object", "required": [], "properties": {}}
                parent["properties"][key] = child
                parent = child
            parent["required"].append(path[-1])
            parent["properties"][path[-1]] = field
        return schema

    async def openapi(self, request: Request) -> JSONResponse:
        return JSONResponse({
            "openapi": "3.0.3" if self.scenario == "nullable" else "3.1.0",
            "info": {"title": "Game Bot mock", "version": "1"},
            "paths": {self.command_path: {"post": {
                "requestBody": {"required": True, "content": {REQUEST_SCHEMA: {"schema": self.request_schema()}}},
                "responses": {"200": {"description": "Command accepted"}, "422": {"description": "Command rejected"}},
            }}},
        })

    async def state(self) -> dict:
        observed = await self.adapter.observe()
        tick = observed.tick
        return {
            "roundId": observed.round_id, "turnNo": tick, "nextTurnIn": 1.0, "finished": observed.finished,
            "arenaContext": {"generation": 2 + tick // 7, "writeLease": f"write-{tick:04d}",
                             "readLease": f"read-{tick:04d}"},
            "game": observed.state,
        }

    async def arena(self, request: Request) -> JSONResponse:
        return JSONResponse(await self.state())

    @staticmethod
    def reject(code: str, status: int, path: tuple[str, ...] = ()) -> JSONResponse:
        return JSONResponse({"code": 1, "errors": [{"kind": code, "path": list(path)}],
                             "consumed": False}, status_code=status)

    async def check(self, request: Request):
        state = await self.state()
        tick = state["turnNo"]
        if state["finished"] or request.headers.get("x-mock-turn") != str(tick):
            return self.reject("stale_turn", 409)
        body = await request.json()
        if not isinstance(body, dict):
            return self.reject("invalid_command", 422)
        base_keys = ("command",) if self.scenario.startswith("datssol") else ("action",)
        base = {key: body.get(key) for key in base_keys}
        actions = DIRECTIONS if state["game"]["body"] else ("wait",)
        action = next((name for name in actions if base == command_body(self.scenario, name, state["game"])), None)
        if action is None:
            return self.reject("invalid_command", 422)
        if tick >= self.rollout_tick:
            path, field = self.extra()
            parent = field_at(body, path[:-1])
            if not isinstance(parent, dict) or path[-1] not in parent:
                if self.scenario == "datssol-text":
                    return JSONResponse({"code": 0, "errors": ["invalid command payload"], "consumed": False})
                return self.reject("required_field", 422, path)
            value = parent[path[-1]]
            context = state["arenaContext"]
            if not permits(field, value):
                return self.reject("invalid_field", 422, path)
            expected = {
                "datssol": f"{context['writeLease']}:{tick}:{context['generation']}",
                "datssol-text": f"{context['writeLease']}:{tick}:{context['generation']}",
                "copy": context["writeLease"],
            }.get(self.scenario, value)
            if value != expected:
                return self.reject("invalid_field", 422, path)
        return state, action

    async def validate(self, request: Request) -> JSONResponse:
        checked = await self.check(request)
        if isinstance(checked, JSONResponse):
            return checked
        return JSONResponse({"code": 0, "errors": [], "consumed": False})

    async def submit(self, request: Request) -> JSONResponse:
        checked = await self.check(request)
        if isinstance(checked, JSONResponse):
            return checked
        state, action = checked
        tick = state["turnNo"]
        result = await self.adapter.submit(f"{state['roundId']}:{tick}", action)
        self.accepted.append(tick)
        return JSONResponse({"code": 0, "errors": [], "consumed": True,
                             "outcome": result.outcome, "frame": result.frame})
