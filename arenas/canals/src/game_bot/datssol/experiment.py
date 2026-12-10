"""Loopback HTTP benchmark with real deadlines and background review tasks."""
import argparse
import asyncio
from collections import deque
from copy import deepcopy
import json
from pathlib import Path
import socket
import time

import httpx
import uvicorn
from starlette.applications import Starlette
from starlette.requests import ClientDisconnect, Request
from starlette.responses import JSONResponse
from starlette.routing import Route

from .arena import Arena, HOLD, neighbors
from .archive import archive_e2e
from .meta import RustWorker, deterministic_review, model_review, review_case, verify
from .planner import Contract, LEGACY, MODELS, NAMES, candidates


class Match:
    def __init__(self, seed, turns, tick_seconds, names, smoke, shifts):
        self.arena = Arena(seed, names, turns, shifts=shifts, smoke=smoke)
        self.seconds, self.smoke = tick_seconds, smoke
        self.condition = asyncio.Condition()
        self.tick, self.closed, self.done = -1, True, False
        self.views, self.plans, self.shadow = {}, {}, {}
        self.log, self.frames = [], []
        self.ready = set()
        self.deadline = 0

    def event(self, event, **fields):
        self.log.append(dict(event=event, **fields))

    async def observe(self, name, after):
        async with self.condition:
            self.ready.add(name)
            self.condition.notify_all()
            await self.condition.wait_for(lambda: self.done or (self.tick > after and not self.closed))
            if self.done:
                return {"finished": True}
            return {**self.views[name], "remaining_ms": max(0, (self.deadline - time.monotonic()) * 1000)}

    def submit(self, name, body):
        now = time.monotonic()
        tick = body.get("tick")
        revision = body.get("revision")
        plan = body.get("plan")
        error = None
        if type(tick) is not int or tick != self.tick:
            error = "stale_tick"
        elif self.closed or now >= self.deadline:
            error = "deadline"
        elif name in self.plans:
            error = "duplicate"
        elif revision != self.arena.contract:
            error = "stale_contract"
        elif not self.arena.validate(name, plan):
            error = "illegal_plan"
        if error:
            self.event("http_rejection", bot=name, tick=self.tick, submitted_tick=tick, status=error)
            return JSONResponse({"error": error}, status_code=409)
        self.plans[name] = plan
        self.event("http_accept", bot=name, tick=tick, strategy_revision=body.get("strategy_revision"),
                   contract_revision=revision, remaining_ms=(self.deadline - now) * 1000, plan=plan)
        return JSONResponse({"tick": tick, "accepted": True})

    async def run(self, delay):
        async with self.condition:
            await asyncio.wait_for(self.condition.wait_for(
                lambda: len(self.ready) == len(self.arena.names)), timeout=25)
        origin = time.monotonic() + delay + .25
        next_open = origin
        for tick in range(self.arena.turns):
            await asyncio.sleep(max(0, next_open - time.monotonic()))
            async with self.condition:
                self.arena.start_tick(tick)
                self.tick, self.closed, self.plans, self.shadow = tick, False, {}, {}
                self.views = {name: self.arena.snapshot(name) for name in self.arena.names}
                opened = time.monotonic()
                self.deadline = opened + self.seconds
                next_open = self.deadline
                self.condition.notify_all()
            await asyncio.sleep(max(0, self.deadline - time.monotonic()))
            self.closed = True
            closed = time.monotonic()
            before = self.arena.points.copy()
            taken = self.plans.copy()
            sampled = self.arena.fork() if self.shadow else None
            self.arena.settle(taken)
            self.frames.append({
                "tick": tick, "since_start_ms": (opened - origin) * 1000,
                "close_lateness_ms": (closed - self.deadline) * 1000,
                "accepted": list(taken), "points": self.arena.points.copy(),
                "charge": self.arena.charge.copy(),
                "relays": {name: sum(r.owner == name for r in self.arena.relays.values()) for name in self.arena.names},
                "refused": [name for name, rows in self.arena.ledger.items()
                            if any(row["key"] == "link_refused" for row in rows)],
                "contested": [name for name, rows in self.arena.ledger.items()
                              if any(row["key"] == "link_contested" for row in rows)],
            })
            if tick > 0 and tick % 30 == 0 and self.arena.seed == 101:
                print(f"seed 101: tick {tick}/{self.arena.turns}", flush=True)
            if sampled is not None:
                for name, detail in self.shadow.items():
                    self.score_branches(name, sampled, taken, self.arena.points[name] - before[name], detail)
        async with self.condition:
            self.done = True
            self.condition.notify_all()

    def score_branches(self, name, snapshot, taken, factual, detail):
        start = time.perf_counter()
        cases = []
        for row in detail["rows"]:
            branch = snapshot.fork()
            plan = row["plan"]
            if not branch.validate(name, plan):
                continue
            branch.settle({**taken, name: plan})
            one = branch.points[name] - snapshot.points[name]
            for next_tick in (self.tick + 1, self.tick + 2):
                branch.start_tick(next_tick)
                branch.settle({})
            cases.append({**row, "actual_one": one, "actual_three": branch.points[name] - snapshot.points[name]})
        assert cases[0]["plan"] == taken[name] and cases[0]["actual_one"] == factual
        baseline = next(row for row in cases if row["plan"] == HOLD)
        bases = {key: baseline[key] for key in ("actual_one", "actual_three")}
        for case in cases:
            for key, base in bases.items():
                case[key] -= base
        self.event("shadow_settled", bot=name, tick=self.tick, factual_one=factual,
                   branch_wall_ms=(time.perf_counter() - start) * 1000, cases=cases,
                   worker_us=detail["worker_us"], worker_roundtrip_ms=detail["worker_roundtrip_ms"],
                   strategy_revision=detail["strategy_revision"], fixed_plan=detail["fixed_plan"],
                   shadow_total_ms=detail["shadow_total_ms"])


class Bot:
    def __init__(self, name, match, initial, rust, url, models):
        self.name, self.match, self.rust, self.url, self.models = name, match, rust, url, models
        self.initial = initial
        self.strategy = deepcopy(initial)
        if name in LEGACY:
            self.strategy["weights"].update(LEGACY[name][2])
        self.contract, self.revision = Contract(), 1
        self.history = deque(maxlen=150)
        self.review = None
        self.recent_attempt = {}
        self.probe = None
        self.contract_probe = None
        self.shadow_task = None
        self.land = match.arena.land   # public immutable terrain, shared with the executor

    def event(self, event, **fields):
        self.match.event(event, bot=self.name, **fields)

    async def get_review(self, case):
        if self.name == "meta-rust":
            return await self.rust.request({"job": "review", "case": case})
        if self.name in MODELS:
            return await model_review(MODELS[self.name], case)
        return deterministic_review(case)

    def apply(self, tick, stamp, case, holdout, result, probe=None):
        base, epoch = stamp
        details = dict(tick=tick, requested_tick=case["tick"], base_revision=base,
                       base_contract=epoch, observed_revision=self.revision, observed_contract=self.contract.revision,
                       source=result.get("source"), probe=probe)
        if base != self.revision or epoch != self.contract.revision:
            self.event("review_discarded", **details,
                       status="stale_revision" if base != self.revision else "stale_contract")
            return
        patch, checks = verify(result, case, holdout, self.history, tick)
        if not patch:
            self.event("review_retained", **details, checks=checks)
            return
        changes = {key: {"from": self.strategy["estimates"][key], "to": value} for key, value in patch.items()}
        self.strategy["estimates"].update(patch)
        self.revision += 1
        self.event("revision", **details, revision=self.revision, changes=changes, checks=checks)
        if self.match.smoke and self.name == "meta-rust" and self.probe is None and self.revision == 2:
            self.probe = (stamp, case, holdout, result)
            self.contract_probe = (case, holdout, result)

    def poll_review(self, tick):
        if self.review and self.review[0].done():
            task, stamp, case, holdout = self.review
            self.review = None
            timing = dict(tick=tick, requested_tick=case["tick"])
            try:
                result = task.result()
            except Exception as error:
                self.event("review_failed", **timing, error=f"{type(error).__name__}: {error}")
            else:
                self.event("review_response", **timing, **result)
                self.apply(tick, stamp, case, holdout, result)
        if self.probe:
            stamp, case, holdout, result = self.probe
            if tick > case["tick"] + 1:
                self.apply(tick, stamp, case, holdout, result, probe="duplicate_previous_revision")
                self.probe = None
        if self.contract_probe and self.contract.revision > 1:
            case, holdout, result = self.contract_probe
            self.apply(tick, (self.revision, 1), case, holdout, result, probe="previous_contract_generation")
            self.contract_probe = None

    def maybe_review(self, tick):
        eligible = {"meta-rust", "canals-tuner"} | (MODELS.keys() if self.models else set())
        if self.name not in eligible or self.review is not None or tick >= self.match.arena.turns - 3:
            return
        case, holdout = review_case(self.history, self.strategy["estimates"], tick,
                                    confirmations=5 if self.name == "canals-tuner" else 3)
        if not holdout:
            return
        signature = tuple((key, row["value"]) for key, row in holdout.items())
        last, count = self.recent_attempt.get(signature, (-40, 0))
        if tick - last < 16 or count >= 2:
            return
        # The estimate has changed again once applied, so future recurrences can be reviewed.
        stamp = (self.revision, self.contract.revision)
        self.recent_attempt[signature] = tick, count + 1
        if self.name in MODELS and self.match.arena.turns - tick < 19:
            return
        self.event("review_requested", **case, base_revision=stamp[0], base_contract=stamp[1])
        self.review = asyncio.create_task(self.get_review(case)), stamp, case, holdout

    async def run_shadow(self, tick, options, view, relays):
        started = time.monotonic()
        try:
            fixed = candidates(self.name, view, self.land, relays, self.initial)[0]
            if all(row["plan"] != fixed["plan"] for row in options):
                options.append(fixed)
            own = [point for point, relay in relays.items() if relay["owner"] == self.name]
            relevant_land = set(own) | {tuple(row["plan"]["at"]) for row in options if row["plan"]["at"]}
            result = await self.rust.request({
                "job": "shadow", "candidates": [row["plan"] for row in options],
                "sites": [[*point, relays[point]["integrity"]] for point in own],
                "terrain": [[*point, *self.land[point]] for point in sorted(relevant_land)],
                "home": view["home"], "tick": tick, "estimates": self.strategy["estimates"].copy(),
            })
        except Exception as error:
            self.event("shadow_failed", tick=tick, error=str(error))
            return
        if self.match.closed or self.match.tick != tick or time.monotonic() >= self.match.deadline:
            self.event("shadow_expired", tick=tick)
            return
        self.match.shadow[self.name] = {
            "rows": [dict(plan=options[row["index"]]["plan"], predicted_one=row["one"],
                          predicted_three=row["three"]) for row in result["projections"]],
            "strategy_revision": self.revision,
            "fixed_plan": fixed["plan"], "shadow_total_ms": (time.monotonic() - started) * 1000,
            "worker_us": result["worker_us"], "worker_roundtrip_ms": result["wall_ms"],
        }

    async def send_plan(self, client, payload, deadline):
        uncertain = False
        for _ in range(2):
            try:
                reply = await client.post(self.url + "/plan", json=payload, timeout=max(.01, deadline - time.monotonic()))
            except httpx.TransportError as error:
                self.event("submit_transport_error", tick=payload["tick"], status=type(error).__name__)
                uncertain = True
                if deadline - time.monotonic() < .04:
                    break
            else:
                duplicate = uncertain and reply.status_code == 409 and reply.json().get("error") == "duplicate"
                return reply.is_success or duplicate, uncertain
        return False, uncertain

    async def run(self):
        limits = httpx.Limits(max_connections=1, max_keepalive_connections=1, keepalive_expiry=10)
        async with httpx.AsyncClient(limits=limits, timeout=30, trust_env=False) as client:
            try:
                await self.play(client)
            finally:
                if self.review and not self.review[0].done():
                    self.review[0].cancel()
                    await asyncio.gather(self.review[0], return_exceptions=True)

    async def play(self, client):
        tick = -1
        while True:
            try:
                response = await client.get(self.url + "/view", params={"after": tick})
                response.raise_for_status()
            except httpx.TransportError as error:
                self.event("observe_transport_error", tick=tick, status=type(error).__name__)
                await asyncio.sleep(.035)
                continue
            view = response.json()
            if view.get("finished"):
                break
            tick = view["tick"]
            received = time.monotonic()
            try:
                relays, migration = self.contract.parse(view, self.name, self.land)
            except (TypeError, KeyError, ValueError) as error:
                self.event("contract_invalid", tick=tick, error=str(error))
                continue
            if migration:
                self.event("contract_recovered", tick=tick, **migration)
            self.history.extend(view["ledger"])
            self.poll_review(tick)
            options = candidates(self.name, view, self.land, relays, self.strategy)
            if self.name == "canals-ledger":
                # A shallow second layer: prefer edges that open a valuable following link.
                def second_step(row):
                    action = row["plan"]
                    if action["action"] != "link":
                        return 0
                    available = [self.strategy["estimates"][f"{self.land[p][0]}_yield"]
                                 for p in neighbors(tuple(action["at"])) if p in self.land and p not in relays]
                    return max(available, default=0) * .5
                options.sort(key=lambda row: row["utility"] + second_step(row), reverse=True)
            plan = options[0]["plan"]
            planning_ms = (time.monotonic() - received) * 1000
            payload = dict(tick=tick, revision=self.contract.revision, strategy_revision=self.revision, plan=plan)
            submitted, uncertain = await self.send_plan(client, payload, received + view["remaining_ms"] / 1000)
            self.event("turn", tick=tick, strategy_revision=self.revision, contract_revision=self.contract.revision,
                       planning_ms=planning_ms, submitted=submitted, submission_uncertain=uncertain,
                       remaining_ms=view["remaining_ms"], review_pending=self.review is not None,
                       send_ms=(time.monotonic() - received) * 1000)
            if self.name == "meta-rust" and tick % 5 == 2 and tick + 2 < self.match.arena.turns:
                if submitted and self.match.deadline - time.monotonic() > .15:
                    alternatives = [row for row in options[1:] if row["plan"] != HOLD][:4]
                    if plan != HOLD:
                        alternatives.append(next(row for row in options if row["plan"] == HOLD))
                    if alternatives:
                        self.shadow_task = asyncio.create_task(self.run_shadow(tick, [options[0], *alternatives], view, relays))
                    else:
                        self.event("shadow_no_alternative", tick=tick)
                else:
                    self.event("shadow_no_budget", tick=tick)
            if self.match.smoke and self.name == "meta-rust" and tick in {1, 2}:
                probe = {**payload, "tick": tick - 1} if tick == 2 else payload
                rejected = await client.post(self.url + "/plan", json=probe)
                assert rejected.status_code == 409
            self.maybe_review(tick)
        if self.review:
            task, _, case, _ = self.review
            if task.done():
                try:
                    self.event("review_after_finish", requested_tick=case["tick"], **task.result())
                except Exception as error:
                    self.event("review_failed", requested_tick=case["tick"], error=str(error))
            else:
                self.event("review_cancelled", requested_tick=case["tick"], status="match_finished")
                task.cancel()
                await asyncio.gather(task, return_exceptions=True)

async def server(app):
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(256)
    address = f"http://127.0.0.1:{listener.getsockname()[1]}"
    engine = uvicorn.Server(uvicorn.Config(app, access_log=False, log_level="warning", lifespan="off", timeout_keep_alive=20))
    task = asyncio.create_task(engine.serve(sockets=[listener]))
    while not engine.started:
        if task.done():
            await task
            raise RuntimeError("HTTP server stopped before startup")
        await asyncio.sleep(.01)
    return address, engine, task


async def run_matches(args, initial):
    seeds = [101] if args.command == "smoke" else args.seeds
    smoke = args.command == "smoke"
    names = NAMES
    suite = {seed: Match(seed, args.turns, args.tick_ms / 1000, names, smoke, args.command != "steady")
             for seed in seeds}
    for model in args.enable_models:
        assert model in MODELS

    async def route(request: Request):
        try:
            match = suite[int(request.path_params["seed"])]
            name = request.path_params["name"]
            if name not in match.arena.names:
                return JSONResponse({"error": "unknown actor"}, status_code=404)
            if request.method == "GET":
                return JSONResponse(await match.observe(name, int(request.query_params.get("after", -1))))
            return match.submit(name, await request.json())
        except ClientDisconnect:
            match.event("submit_disconnected", bot=name, tick=match.tick)
            return JSONResponse({"error": "client_disconnected"}, status_code=400)
        except (KeyError, ValueError):
            return JSONResponse({"error": "invalid request"}, status_code=400)

    path = "/{seed:int}/{name}"
    base, engine, engine_task = await server(Starlette(routes=[
        Route(path + "/view", route), Route(path + "/plan", route, methods=["POST"]),
    ]))
    rust = RustWorker(str(args.rust.resolve()))
    try:
        async with asyncio.TaskGroup() as group:
            for i, (seed, match) in enumerate(suite.items()):
                for name in names:
                    bot = Bot(name, match, initial, rust, f"{base}/{seed}/{name}", name in args.enable_models)
                    group.create_task(bot.run())
                group.create_task(match.run(i * .025))
            print(f"{args.command}: loopback ready, {len(suite)} matches, {len(names)} players each", flush=True)
    finally:
        await rust.close()
        engine.should_exit = True
        await engine_task

    for seed, match in suite.items():
        fname = args.out / f"seed-{seed}.json"
        data = {
            "seed": seed, "kind": args.command, "tick_ms": args.tick_ms, "turns": args.turns,
            "clock": "fixed_window_from_publication",
            "names": names, "base_strategy": initial, "spawns": match.arena.home,
            "schedule": match.arena.schedule, "final_scores": match.arena.points,
            "models": {name: MODELS[name] for name in args.enable_models},
            "frames": match.frames, "events": match.log,
        }
        fname.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
        print(seed, match.arena.points, fname, flush=True)
    return suite


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["archive", "smoke", "series", "steady"])
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--rust", type=Path)
    parser.add_argument("--config", type=Path, default=Path("examples/datssol-strategy.json"))
    parser.add_argument("--turns", type=int, default=180)
    parser.add_argument("--tick-ms", type=int, default=600)
    parser.add_argument("--seeds", nargs="+", type=int, default=list(range(101, 111)))
    parser.add_argument("--enable-models", nargs="*", default=list(MODELS))
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.command == "archive":
        await archive_e2e(args.archive, args.out, server)
    else:
        await run_matches(args, json.loads(args.config.read_text(encoding="utf-8")))


if __name__ == "__main__":
    asyncio.run(main())
