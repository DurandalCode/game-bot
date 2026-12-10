"""Archived DatsSol headers and documented wire fixtures, with no scoring engine."""
from collections import Counter, defaultdict
import csv
from hashlib import sha256
import json
from statistics import median

import httpx
from starlette.applications import Starlette
from starlette.responses import JSONResponse
from starlette.routing import Route

from .arena import neighbors


def historical_plan(view):
    """Propose one connected build if the observation contains enough world state."""
    needed = {"plantations", "mountains", "enemy", "beavers", "construction"}
    if not needed <= view.keys():
        return {"decision": "insufficient_state", "missing": sorted(needed - view.keys()), "body": None}
    width, height = view["size"]
    radius = view["actionRange"]
    friendly = {tuple(p["position"]) for p in view["plantations"] if not p["isIsolated"]}
    occupied = {tuple(p["position"]) for key in ("plantations", "enemy", "beavers") for p in view[key]}
    blocked = occupied | {tuple(p) for p in view["mountains"]}
    projects = {tuple(p["position"]): p["progress"] for p in view["construction"]}
    options = [
        (source, target)
        for source in sorted(friendly) for target in neighbors(source)
        if target not in blocked and 0 <= target[0] < width and 0 <= target[1] < height
        and max(abs(a - b) for a, b in zip(source, target, strict=True)) <= radius
    ]
    if not options:
        return {"decision": "no_supported_build", "body": None}
    source, target = min(options, key=lambda route: (-projects.get(route[1], 0), route))
    return {"decision": "build", "body": {"command": [{"path": [list(source), list(source), list(target)]}]}}


def archived_headers(path):
    counters = Counter()
    groups = defaultdict(list)
    physics = Counter()
    decisions = Counter()
    distinct_positive_geometry = set()
    for row in csv.DictReader(path.open(encoding="utf-8", newline="")):
        view = {
            "turnNo": int(row["turn_no"]), "nextTurnIn": float(row["next_turn_in"]),
            "size": [int(row["map_width"]), int(row["map_height"])], "actionRange": int(row["action_range"]),
        }
        groups[int(row["round_id"])].append((int(row["id"]), view))
        counters["rows"] += 1
        decision = historical_plan(view)
        decisions[decision["decision"]] += 1
        if not all(view["size"]):
            counters["zero_map"] += 1
            continue
        counters["positive_map"] += 1
        distinct_positive_geometry.add((*view["size"], view["actionRange"]))
        physics[tuple(view["size"]) + (view["actionRange"],)] += 1
    rounds = {}
    for number, rows in groups.items():
        valid = [(identity, view) for identity, view in rows if all(view["size"])]
        ticks = [view["turnNo"] for _, view in valid]
        rounds[number] = {"rows": len(rows), "valid_map_rows": len(valid),
                          "nonzero_map_duplicates": len(ticks) - len(set(ticks)),
                          "unobserved_ticks_between_first_and_last": max(ticks) - min(ticks) + 1 - len(set(ticks))
                          if ticks else 0,
                          "median_next_turn_in_s": median([view["nextTurnIn"] for _, view in valid]) if valid else None}
    return {
        **counters, "round_count": len(groups), "decisions": decisions,
        "positive_geometry": sorted(distinct_positive_geometry),
        "rounds": rounds, "sha256": sha256(path.read_bytes()).hexdigest(),
    }, groups


def point(value):
    return isinstance(value, list) and len(value) == 2 and all(type(item) is int for item in value)


class HistoryMock:
    def __init__(self, header):
        self.header = header
        self.tick = 0
        self.submitted = False
        self.request_log = []

    async def arena(self, request):
        if request.headers.get("x-auth-token") != "local-archive-fixture":
            return JSONResponse({"errors": ["unauthorized"]}, status_code=401)
        if self.tick == 0:
            return JSONResponse(self.header)
        plants = [
            {"id": f"fixture-{x}-{y}", "position": [x, y], "isMain": y == 301, "isIsolated": False,
             "immunityUntilTurn": 0, "hp": 50} for x, y in ((396, 301), (396, 302), (396, 303))
        ]
        return JSONResponse({
            "turnNo": self.tick, "nextTurnIn": 1.0, "size": [512, 512], "actionRange": 2, "plantations": plants,
            "enemy": [], "mountains": [], "cells": [], "construction": [{"position": [396, 304], "progress": 10}],
            "beavers": [], "meteoForecasts": [],
            "plantationUpgrades": {"points": 1, "intervalTurns": 30, "maxPoints": 15, "turnsUntilPoints": 19,
                                   "tiers": [{"name": "repair_power", "current": 0, "max": 3}]},
        })

    async def command(self, request):
        if request.headers.get("x-auth-token") != "local-archive-fixture":
            return JSONResponse({"errors": ["unauthorized"]}, status_code=401)
        body = await request.json()
        error = None
        actions, upgrade, relocate = body.get("command", []), body.get("plantationUpgrade"), body.get("relocateMain")
        if self.submitted:
            error = "command already submitted this turn"
        elif not (actions or upgrade or relocate):
            error = "empty command: no plantation actions, no relocateMain, and no plantationUpgrade provided"
        elif not isinstance(actions, list) or any(
            not isinstance(a.get("path"), list) or len(a["path"]) != 3 or not all(point(p) for p in a["path"])
            for a in actions
        ):
            error = "invalid path"
        else:
            own = {(396, 301), (396, 302), (396, 303)}
            paths = [tuple(map(tuple, action["path"])) for action in actions]
            if len({p[0] for p in paths}) != len(paths) or any(
                start not in own or via not in own or max(abs(a - b) for a, b in zip(start, via, strict=True)) > 3
                or max(abs(a - b) for a, b in zip(via, target, strict=True)) > 2
                or not all(0 <= axis < 512 for axis in target) for start, via, target in paths
            ):
                error = "unreachable or duplicate source"
            elif upgrade and upgrade != "repair_power":
                error = "unknown upgrade"
            elif relocate and (not isinstance(relocate, list) or len(relocate) != 2
                               or not all(point(p) and tuple(p) in own for p in relocate)
                               or relocate[0] != [396, 301] or tuple(relocate[1]) not in neighbors(tuple(relocate[0]))):
                error = "invalid relocation"
        errors = [error] if error else []
        self.submitted |= not errors
        self.request_log.append({"turn": self.tick, "body": body, "code": 0, "errors": errors})
        return JSONResponse({"code": 0, "errors": errors})


async def archive_e2e(archive, output, serve):
    stats, groups = archived_headers(archive / "turns.csv")
    document = (archive / "archive-text.txt").read_text(encoding="utf-8-sig")
    note = "Пример реального успешного запроса на строительство:"
    copied = document.split(note, 1)[1].split("Пример реального успешного запроса на апгрейд:", 1)[0].strip()
    documented_command = json.loads(copied.replace("\u00a0", " "))
    row_id, header = next((identity, view) for identity, view in groups[1] if all(view["size"]))
    mock = HistoryMock(header)
    base, engine, task = await serve(Starlette(routes=[
        Route("/api/arena", mock.arena), Route("/api/command", mock.command, methods=["POST"]),
    ]))
    tests = []
    try:
        async with httpx.AsyncClient(base_url=base, trust_env=False, headers={"X-Auth-Token": "local-archive-fixture"}) as client:
            unauthorized = await client.get("/api/arena", headers={"X-Auth-Token": "incorrect"})
            assert unauthorized.status_code == 401
            tests.append("token_required")
            observed = (await client.get("/api/arena")).json()
            assert observed == header and historical_plan(observed)["decision"] == "insufficient_state"
            tests.append("archive_row_round_trip_safe_abstention")
            mock.tick = 1
            augmented = (await client.get("/api/arena")).json()
            proposal = historical_plan(augmented)
            assert proposal["decision"] == "build"
            empty = (await client.post("/api/command", json={})).json()
            bad = (await client.post("/api/command", json={"command": [{"path": [[396, 303], [396, 304]]}]})).json()
            assert empty["code"] == bad["code"] == 0 and empty["errors"] and bad["errors"]
            tests.extend(["empty_body_errors_despite_code_zero", "malformed_path_errors_despite_code_zero"])
            accepted = (await client.post("/api/command", json=proposal["body"])).json()
            duplicate = (await client.post("/api/command", json=proposal["body"])).json()
            assert accepted == {"code": 0, "errors": []} and duplicate["errors"] == [
                "command already submitted this turn"]
            tests.extend(["proposed_build_path_accepted", "duplicate_per_turn_rejected"])
            for tick, body, name in [(2, documented_command, "documented_build_and_relocate"),
                                      (3, {"plantationUpgrade": "repair_power"}, "documented_upgrade")]:
                mock.tick, mock.submitted = tick, False
                reply = (await client.post("/api/command", json=body)).json()
                assert reply == {"code": 0, "errors": []}
                tests.append(name)
    finally:
        engine.should_exit = True
        await task
    result = {
        "source": "historical archived CSV metadata and archive-text.txt contract; authored entity fixture",
        "archive": stats, "fixture_archive_row_id": row_id, "fixture_proposal": proposal,
        "http_checks": tests, "local_http_trace": mock.request_log,
        "historical_score": None,
    }
    (output / "archive-contract.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"DatsSol archive: {stats['rows']} rows, {stats['round_count']} rounds, {len(tests)} HTTP checks passed.", flush=True)
