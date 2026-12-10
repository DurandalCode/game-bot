import asyncio
from collections import Counter
from dataclasses import dataclass, field, replace
import gzip
import json
import os
from pathlib import Path
from random import Random
from secrets import token_urlsafe
import socket
import sys
import time
from uuid import uuid4

from starlette.applications import Starlette
from starlette.requests import Request
from starlette.responses import JSONResponse
from starlette.routing import Route
import uvicorn

from .arena import Arena, ArenaRules, DIRECTIONS, Point, Snake, add, distance, inside
from .arena_config import RulePatch, ScheduledRules
from .domain import Strategy
from .live_bot import BotProfile, roster
from .rust_planner import RustPlanner
from .strategy_config import AnalysisSettings, SearchSettings


MAP_SIZE = (32, 32, 8)
LIVES = 8
CENTERS = ((9, 9, 3), (22, 10, 4), (16, 23, 3))
META_PROVIDERS = {
    "meta-rust": "rust",
    "meta-sol": "gpt-6.2-sol",
    "meta-terra": "gpt-6.1-terra",
    "meta-luna": "gpt-6-luna",
    "meta-fixed": "fixed",
}


class SharedArena(Arena):
    def __init__(self, match_id: str, seed: int, turns: int, names: list[str], rule_scenario: str = "wrap",
                 *, shuffle_rules: bool = False):
        spawn_points = [
            (x, y, z) for z in (2, 5) for y in (4, 12, 20, 27) for x in (4, 12, 20, 27)
        ]
        Random(seed).shuffle(spawn_points)
        self.feeding_cells = {
            (x, y, z) for x in range(MAP_SIZE[0]) for y in range(MAP_SIZE[1]) for z in range(MAP_SIZE[2])
            if any(distance((x, y, z), center) <= 6 for center in CENTERS)
        }
        original_count = min(len(names), 24)
        super().__init__(match_id, seed, turns, size=MAP_SIZE, obstacle_count=220, food_count=96, lives=LIVES,
                         spawns=dict(zip(names[:original_count], spawn_points[:original_count], strict=True)))
        if len(names) > original_count:
            additional = spawn_points[original_count:] + [(x, y, 3) for y in (4, 12, 20, 27) for x in (4, 12, 20, 27)]
            blocked = self.occupied() | self.obstacles | self.food.keys()
            seats = [point for point in additional if point not in blocked]
            for name, point in zip(names[original_count:], seats[:len(names) - original_count], strict=True):
                self.snakes[name] = Snake([point])
        self.rule_scenario = rule_scenario
        self.rules_shuffled = shuffle_rules
        if rule_scenario == "wrap":
            changes = [(turns // 2, RulePatch(horizontal_wrap=True), "Horizontal movement wraps around the map edges.")]
        elif rule_scenario == "apples-and-collisions" and turns >= 6:
            changes = [
                (turns // 6, RulePatch(regular_reward=4, premium_reward=2), "Ordinary apples become more valuable."),
                (turns // 3, RulePatch(collision_penalty=7), "Collisions cost more points."),
                (turns // 2, RulePatch(respawn_delay=8), "Respawn takes longer."),
                (2 * turns // 3, RulePatch(regular_reward=2, premium_reward=9), "Premium apples become more valuable."),
                (5 * turns // 6, RulePatch(collision_penalty=2, respawn_delay=1), "Collisions cost less and respawn is faster."),
            ]
        else:
            raise ValueError("The apples-and-collisions scenario needs at least six turns.")
        if shuffle_rules:
            if rule_scenario != "apples-and-collisions":
                raise ValueError("Shuffling needs the apples-and-collisions scenario.")
            schedule_rng = Random(seed ^ 0xD5A784BA)
            patches = [(patch, reason) for _, patch, reason in changes]
            schedule_rng.shuffle(patches)
            jitter = min(20, (turns // 6) // 4)
            changes = [
                (tick + schedule_rng.randint(-jitter, jitter), patch, reason)
                for (tick, _, _), (patch, reason) in zip(changes, patches, strict=True)
            ]
        for tick, patch, reason in changes:
            self.schedule_rules(ScheduledRules(effective_tick=tick, changes=patch, reason=reason))

    def replenish(self) -> None:
        missing = self.food_count - len(self.food)
        if missing <= 0:
            return
        free = self.free_cells()
        hotspots = [point for point in free if point in self.feeding_cells]
        clustered = sum(point in self.feeding_cells for point in self.food)
        count = min(missing, len(hotspots), max(0, 60 - clustered))
        chosen = self.rng.sample(hotspots, count)
        picked = set(chosen)
        rest = [point for point in free if point not in picked]
        chosen.extend(self.rng.sample(rest, min(missing - count, len(rest))))
        for point in chosen:
            self.food[point] = 5 if self.rng.randrange(4) == 0 else 1


@dataclass
class Frame:
    tick: int
    deadline: float
    views: dict
    commands: dict = field(default_factory=dict)
    closed: bool = False


class LiveMatch:
    def __init__(self, directory: Path, arena: Arena, bots: dict[str, BotProfile], tick_ms: int, log):
        self.directory = directory
        self.arena = arena
        self.bots = bots
        self.tick_ms = tick_ms
        self.log = log
        self.tokens = {token_urlsafe(24): name for name in bots}
        self.ready: set[str] = set()
        self.all_ready = asyncio.Event()
        self.updated = asyncio.Condition()
        self.frame: Frame | None = None
        self.finished = False
        self.last = {}
        self.headings: dict[str, str] = {}
        self.origin: float | None = None
        self.app = Starlette(routes=[
            Route("/arena", self.observe), Route("/move", self.submit, methods=["POST"]),
        ])

    def event(self, event_type: str, **fields) -> None:
        self.log.write(json.dumps({"event": event_type, **fields}, separators=(",", ":"), ensure_ascii=False) + "\n")

    def actor(self, request: Request) -> str | None:
        token = request.headers.get("authorization", "")
        return self.tokens.get(token[7:]) if token.startswith("Bearer ") else None

    async def observe(self, request: Request) -> JSONResponse:
        name = self.actor(request)
        if name is None:
            return JSONResponse({"error": "unauthorized"}, 401)
        try:
            after = int(request.query_params.get("after", "-1"))
        except ValueError:
            return JSONResponse({"error": "invalid tick"}, 400)
        self.ready.add(name)
        if len(self.ready) == len(self.bots):
            self.all_ready.set()
        async with self.updated:
            await self.updated.wait_for(lambda: self.finished or (
                self.frame is not None and not self.frame.closed and self.frame.tick > after
            ))
            if self.finished:
                return JSONResponse({
                    "finished": True, "eliminated": False, "match_id": self.arena.round_id,
                    "tick": self.arena.tick, "state": self.arena.observe(name).state,
                    "remaining_ms": 0, "last": self.last.get(name),
                })
            frame = self.frame
            return JSONResponse({
                "match_id": self.arena.round_id, "tick": frame.tick, "state": frame.views[name],
                "remaining_ms": max(0, (frame.deadline - time.monotonic()) * 1000),
                "last": self.last.get(name), "finished": False,
                "eliminated": self.arena.lives is not None and frame.views[name]["collisions"] >= self.arena.lives,
            })

    def reject(self, name: str, tick, reason: str) -> JSONResponse:
        self.event(
            "move_rejected", bot=name, requested_tick=tick, observed_tick=self.arena.tick, reason=reason,
            elapsed_ms=round((time.monotonic() - self.origin) * 1000, 3) if self.origin is not None else None,
        )
        return JSONResponse({"error": reason}, 409)

    async def submit(self, request: Request) -> JSONResponse:
        name = self.actor(request)
        if name is None:
            return JSONResponse({"error": "unauthorized"}, 401)
        raw = await request.body()
        if len(raw) > 16000:
            return JSONResponse({"error": "body too large"}, 413)
        try:
            message = json.loads(raw)
        except (ValueError, UnicodeError):
            return self.reject(name, None, "malformed")
        if not isinstance(message, dict) or type(message.get("tick")) is not int:
            return self.reject(name, None, "malformed")
        tick, action = message["tick"], message.get("action")
        frame = self.frame
        now = time.monotonic()
        if frame is None or tick > frame.tick:
            return self.reject(name, tick, "future")
        if self.finished or frame.closed or tick < frame.tick or now >= frame.deadline:
            return self.reject(name, tick, "late")
        if name in frame.commands:
            return self.reject(name, tick, "duplicate")
        if action not in legal_moves(frame.views[name]["body"]):
            return self.reject(name, tick, "illegal")
        frame.commands[name] = {
            "action": action, "decision": message.get("decision"),
            "remaining_ms_at_receipt": round((frame.deadline - now) * 1000, 3),
        }
        return JSONResponse({"accepted": True, "tick": tick})

    async def finish(self) -> None:
        async with self.updated:
            self.finished = True
            self.updated.notify_all()

    async def play(self) -> None:
        try:
            async with asyncio.timeout(25):
                await self.all_ready.wait()
            period = self.tick_ms / 1000
            self.origin = time.monotonic() + .10
            self.event("match_started", id=self.arena.round_id, seed=self.arena.seed,
                       map=self.arena.size, turns=self.arena.turns, tick_ms=self.tick_ms, lives=self.arena.lives,
                       rule_scenario=self.arena.rule_scenario, rules_shuffled=self.arena.rules_shuffled,
                       profiles={name: profile_metadata(profile) for name, profile in self.bots.items()})
            for tick in range(self.arena.turns):
                self.arena.activate_rules()
                self.arena.observed_tick = tick
                world = self.arena.snapshot()
                views = {name: self.arena.observe(name, world).state for name in self.bots}
                opens = self.origin + tick * period
                deadline = opens + period
                await asyncio.sleep(max(0, opens - time.monotonic()))
                frame = Frame(tick, deadline, views)
                async with self.updated:
                    self.frame = frame
                    self.updated.notify_all()
                opened = time.monotonic()
                await asyncio.sleep(max(0, deadline - time.monotonic()))
                frame.closed = True
                self.resolve(frame, world, opened)
                if tick % 20 == 19 or self.arena.tick == self.arena.turns:
                    self.progress()
            self.event("match_finished", world=self.arena.snapshot(),
                       elapsed_seconds=round(time.monotonic() - self.origin, 6))
        finally:
            await self.finish()
            self.log.flush()

    def resolve(self, frame: Frame, world: dict, opened: float) -> None:
        actions, missing = {}, []
        for name, snake in self.arena.snakes.items():
            if not snake.body:
                actions[name] = "wait"
            elif name in frame.commands:
                actions[name] = frame.commands[name]["action"]
            else:
                options = legal_moves(snake.body)
                prior = self.headings.get(name)
                actions[name] = prior if prior in options else options[0]
                missing.append(name)
        targets = {name: self.arena.move_target(self.arena.snakes[name].body[0], action)
                   for name, action in actions.items() if action != "wait"}
        occupied = self.arena.occupied()
        contention = Counter(targets.values())
        causes = {}
        for name, target in targets.items():
            reasons = []
            if not inside(target, self.arena.size):
                reasons.append("wall")
            if target in self.arena.obstacles:
                reasons.append("obstacle")
            if target in occupied:
                reasons.append("body")
            if contention[target] > 1:
                reasons.append("same_target")
            if reasons:
                causes[name] = reasons
        closed = time.monotonic()
        outcomes = self.arena.advance(actions)
        self.last = {name: {"tick": frame.tick, "action": action, "outcome": outcomes[name]}
                     for name, action in actions.items()}
        self.headings.update({name: action for name, action in actions.items() if action != "wait"})
        self.event(
            "tick", tick=frame.tick, world=world, observations=frame.views,
            commands=frame.commands, applied=actions, missed=missing, targets=targets,
            collision_causes=causes, outcomes=outcomes,
            available_ms=round((frame.deadline - opened) * 1000, 3),
            close_overrun_ms=round((closed - frame.deadline) * 1000, 3),
        )

    def progress(self) -> None:
        self.log.flush()
        path = self.directory / "progress.json"
        temporary = path.with_suffix(".tmp")
        temporary.write_text(json.dumps({
            "tick": self.arena.tick, "turns": self.arena.turns,
            "alive_now": sum(bool(snake.body) for snake in self.arena.snakes.values()),
            "eliminated": sum(snake.collisions >= self.arena.lives for snake in self.arena.snakes.values()),
            "rule_revision": self.arena.rule_revision,
        }), encoding="utf-8")
        temporary.replace(path)


def legal_moves(body: list[Point]) -> tuple[str, ...]:
    if not body:
        return ()
    return tuple(action for action, delta in DIRECTIONS.items()
                 if len(body) == 1 or add(body[0], delta) != tuple(body[1]))


def profile_metadata(profile: BotProfile) -> dict:
    return {
        "family": profile.family, "strategy": profile.strategy.model_dump(), "adaptive": profile.adaptive,
        "delay_ms": profile.delay_ms, "spike_probability": profile.spike_probability,
        "backend": profile.backend, "model": profile.model,
        "search": {"depth": profile.depth, "width": profile.width, "budget_ms": profile.search_ms},
    }


async def stop_workers(workers: list[asyncio.subprocess.Process]) -> list[int]:
    try:
        async with asyncio.timeout(8):
            return await asyncio.gather(*(worker.wait() for worker in workers))
    except TimeoutError:
        for worker in workers:
            if worker.returncode is None:
                worker.kill()
        return await asyncio.gather(*(worker.wait() for worker in workers))


async def run_live(args) -> dict:
    if not 4 <= args.turns <= 2000 or not 30 <= args.tick_ms <= 5000 or not 0 <= args.seed < 2**63:
        raise ValueError("Use 4–2000 turns, a tick from 30 to 5000 ms, and a nonnegative 63-bit seed.")
    from .live_report import summarize

    comparison = args.meta_strategy_file is not None
    if comparison and (args.mixed or args.rust_selector or args.rust_strategy_file or args.hybrid_strategy_file):
        raise ValueError("--meta-strategy-file already selects the comparison roster.")
    if (args.mixed or args.rust_selector or comparison) and (args.rust_bin is None or not args.rust_bin.is_file()):
        raise ValueError("Provide --rust-bin with the compiled Rust planner.")
    path_to_strategy = args.rust_strategy_file
    if path_to_strategy and not args.rust_selector:
        raise ValueError("--rust-strategy-file requires --rust-selector.")
    bots = roster(args.mixed)
    hybrid_strategy = None
    if args.hybrid_strategy_file:
        if not args.mixed:
            raise ValueError("--hybrid-strategy-file requires --mixed.")
        hybrid = bots["super-sol-rust"]
        hybrid_strategy = Strategy.model_validate_json(args.hybrid_strategy_file.read_bytes())
        validate_native_strategy(hybrid_strategy)
        search = hybrid_strategy.search or SearchSettings(
            depth=hybrid.depth, width=hybrid.width, budget_ms=hybrid.search_ms,
        )
        hybrid_strategy = hybrid_strategy.model_copy(update={
            "search": search, "analysis": hybrid_strategy.analysis or AnalysisSettings(),
        })
        bots[hybrid.name] = replace(
            hybrid, strategy=hybrid_strategy, depth=search.depth, width=search.width, search_ms=search.budget_ms,
        )
    if args.rust_selector:
        strategy = (
            Strategy.model_validate_json(path_to_strategy.read_bytes()) if path_to_strategy
            else Strategy(reward_weight=1.1, mobility_weight=1.3)
        )
        validate_native_strategy(strategy)
        search = strategy.search or SearchSettings()
        strategy = strategy.model_copy(update={"search": search, "analysis": strategy.analysis or AnalysisSettings()})
        bots["rust-selector"] = BotProfile(
            "rust-selector", "adaptive", strategy, 0,
            depth=search.depth, width=search.width, search_ms=search.budget_ms, adaptive=True, backend="rust-selector",
        )
    if comparison:
        strategy = Strategy.model_validate_json(args.meta_strategy_file.read_bytes())
        validate_native_strategy(strategy)
        search = strategy.search or SearchSettings()
        strategy = strategy.model_copy(update={"search": search, "analysis": strategy.analysis or AnalysisSettings()})
        bots = {name: profile for name, profile in roster(mixed=True).items() if profile.model is None}
        for name, provider in META_PROVIDERS.items():
            bots[name] = BotProfile(
                name, "meta-control" if provider == "fixed" else "meta-analysis",
                strategy, 0, depth=search.depth, width=search.width, search_ms=search.budget_ms,
                adaptive=provider != "fixed", backend="native-meta", model=provider if provider.startswith("gpt-") else None,
            )
    match_id = uuid4().hex
    directory = (args.data_dir / "live" / match_id).resolve()
    directory.mkdir(parents=True)
    path = directory / "match.jsonl.gz"
    if args.rust_selector or comparison:
        native_config = directory / "rust-initial-strategy.json"
        name = "meta-rust" if comparison else "rust-selector"
        native_config.write_text(bots[name].strategy.model_dump_json(indent=2), encoding="utf-8")
    if hybrid_strategy is not None:
        hybrid_config = directory / "hybrid-initial-strategy.json"
        hybrid_config.write_text(hybrid_strategy.model_dump_json(indent=2), encoding="utf-8")
    seats = list(bots)
    if comparison:
        Random(args.seed ^ 0xC0FFEE).shuffle(seats)
    arena = SharedArena(match_id, args.seed, args.turns, seats, args.rule_scenario,
                        shuffle_rules=args.shuffle_rules)
    workers = []
    worker_bots = []
    with gzip.open(path, "wt", encoding="utf-8", compresslevel=1) as log, socket.socket() as listener:
        match = LiveMatch(directory, arena, bots, args.tick_ms, log)
        listener.bind(("127.0.0.1", 0))
        listener.listen(128)
        port = listener.getsockname()[1]
        url = f"http://127.0.0.1:{port}"
        server = uvicorn.Server(uvicorn.Config(match.app, lifespan="off", access_log=False, log_level="warning"))
        serving = asyncio.create_task(server.serve(sockets=[listener]))
        try:
            async with asyncio.timeout(5):
                while not server.started:
                    if serving.done():
                        await serving
                        raise RuntimeError("The live HTTP server did not start.")
                    await asyncio.sleep(.01)
            game_workers = [
                (token, name) for token, name in match.tokens.items() if not comparison or name in META_PROVIDERS
            ]
            if comparison:
                historical = {name: token for token, name in match.tokens.items() if name not in META_PROVIDERS}
                with (directory / "historical.stderr").open("wb") as error_log:
                    group = await asyncio.create_subprocess_exec(
                        sys.executable, "-m", "game_bot.live_bot", url, "--group", str(args.seed), str(args.tick_ms),
                        env={**os.environ, "GAME_BOT_RUST_PLANNER": str(args.rust_bin.resolve())},
                        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.DEVNULL, stderr=error_log,
                    )
                workers.append(group)
                worker_bots.append(tuple(historical))
                group.stdin.write(json.dumps(historical).encode())
                await group.stdin.drain()
                group.stdin.close()
            for token, name in game_workers:
                with (directory / f"{name}.stderr").open("wb") as error_log:
                    environment = {**os.environ, "GAME_BOT_LIVE_TOKEN": token}
                    if args.rust_bin is not None:
                        environment["GAME_BOT_RUST_PLANNER"] = str(args.rust_bin.resolve())
                    if bots[name].model is not None and not comparison:
                        environment["GAME_BOT_TARGET_LOG"] = str(directory / "targets" / name)
                        environment["GAME_BOT_LIVE_RULE_REVIEWS"] = "6" if args.rule_scenario == "apples-and-collisions" else "4"
                    if name == "super-sol-rust" and hybrid_strategy is not None:
                        environment["GAME_BOT_TARGET_STRATEGY"] = str(hybrid_config)
                    if comparison:
                        environment["GAME_BOT_META_PROVIDER"] = META_PROVIDERS[name]
                        environment["GAME_BOT_META_PYTHON"] = sys.executable
                    if bots[name].backend in {"rust-selector", "native-meta"}:
                        with (directory / f"{name}.json").open("wb") as summary:
                            workers.append(await asyncio.create_subprocess_exec(
                                str(args.rust_bin.resolve()), "live-agent", url, str(native_config), env=environment,
                                stdin=asyncio.subprocess.DEVNULL, stdout=summary, stderr=error_log,
                            ))
                    else:
                        workers.append(await asyncio.create_subprocess_exec(
                            sys.executable, "-m", "game_bot.live_bot", url, name, str(args.seed), str(args.tick_ms),
                            env=environment,
                            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL, stderr=error_log,
                        ))
                    worker_bots.append((name,))
            await match.play()
        finally:
            await match.finish()
            worker_codes = await stop_workers(workers)
            server.should_exit = True
            await serving
        match.event("worker_exit", codes={
            name: code for names, code in zip(worker_bots, worker_codes, strict=True) for name in names
        })
    return summarize(path)


def validate_native_strategy(strategy: Strategy) -> None:
    ArenaRules().validate_strategy(strategy)
    RustPlanner.validate_strategy(strategy)
    if strategy.motion_overrides or strategy.reward_overrides:
        raise ValueError("The native planner does not support conditional overrides.")
