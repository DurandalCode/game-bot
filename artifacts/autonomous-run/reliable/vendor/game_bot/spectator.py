import asyncio
from contextlib import asynccontextmanager
import json
from pathlib import Path
import sys
import zlib

from starlette.applications import Starlette
from starlette.requests import Request
from starlette.responses import HTMLResponse, JSONResponse
from starlette.routing import Route
import uvicorn

from .arena import DIRECTIONS, add


class Spectator:
    def __init__(self, path: Path):
        self.path = path
        self.offset = 0
        self.incomplete = b""
        self.decoder = zlib.decompressobj(zlib.MAX_WBITS | 16)
        self.meta: dict = {}
        self.frames: list[dict] = []
        self.events: list[dict] = []
        self.finished = False
        self.leader = None
        self.last_leader_note = -100
        self.wrapped: set[str] = set()
        self.block_misses = 0
        self.target_offsets: dict[Path, int] = {}

    def note(self, tick: int, kind: str, message: str, bot: str | None = None) -> None:
        self.events.append({"tick": tick, "kind": kind, "message": message, "bot": bot})

    def event(self, row: dict) -> None:
        kind = row["event"]
        if kind == "match_started":
            self.meta = {key: row[key] for key in ("id", "seed", "map", "turns", "tick_ms", "lives", "profiles")}
            self.note(0, "match", f"Старт матча. Ботов на карте — {len(row['profiles'])}.")
            return
        if kind not in {"tick", "match_finished"}:
            return
        world = row["world"]
        tick = world["tick"]
        if not self.frames:
            self.meta["obstacles"] = world["obstacles"]
        snakes = world["snakes"]
        self.frames.append({
            "tick": tick, "snakes": {name: [snake["body"], snake["points"], snake["collisions"]]
                                    for name, snake in snakes.items()},
            "food": [[*item["position"], item["kind"]] for item in world["food"]],
            "wrap": world["rules"]["horizontal_wrap"],
        })
        if kind == "match_finished":
            self.finished = True
            self.note(tick, "match", "Матч завершён. Итоговый счёт зафиксирован.")
            return
        change = world.get("rule_change")
        if change and change["effective_tick"] == tick:
            descriptions = {
                "regular_reward": lambda value: f"Обычное яблоко теперь даёт {value} очк.",
                "premium_reward": lambda value: f"Ценное яблоко даёт {value} очк.",
                "collision_penalty": lambda value: f"Столкновение стоит {value} очк.",
                "respawn_delay": lambda value: f"Возвращение занимает {value} тик(ов).",
                "horizontal_wrap": lambda value: "Боковые края соединены." if value else "Боковые края снова закрыты.",
            }
            messages = [descriptions[key](value) for key, value in change["changes"].items() if key in descriptions]
            self.note(tick, "rule", " ".join(messages) or "Сервер применил новые параметры арены.")
        leader = min(snakes, key=lambda name: (-snakes[name]["points"], snakes[name]["collisions"], name))
        if snakes[leader]["points"] > 0 and leader != self.leader and tick - self.last_leader_note >= 12:
            self.note(tick, "lead", f"{leader} лидирует с {snakes[leader]['points']} очками.", leader)
            self.leader, self.last_leader_note = leader, tick
        self.block_misses += len(row["missed"])
        if (tick + 1) % 25 == 0:
            if self.block_misses:
                self.note(tick + 1, "deadline", f"За последние 25 тиков сервер применил резервный ход {self.block_misses} раз.")
            self.block_misses = 0
        for name, outcome in row["outcomes"].items():
            if outcome["collision"] and snakes[name]["collisions"] + 1 == self.meta["lives"]:
                self.note(tick + 1, "out", f"{name} исчерпал запас жизней на тике {tick}.", name)
        if not world["rules"]["horizontal_wrap"]:
            return
        for name, target in row["targets"].items():
            if name in self.wrapped or row["outcomes"][name]["collision"]:
                continue
            head = snakes[name]["body"][0]
            if tuple(target) != add(head, DIRECTIONS[row["applied"][name]]):
                self.note(tick + 1, "rule", f"{name} пересёк соединённый край на тике {tick}.", name)
                self.wrapped.add(name)

    def read_new(self) -> None:
        if self.path.is_file() and not self.decoder.eof:
            with self.path.open("rb") as file:
                file.seek(self.offset)
                while chunk := file.read(65536):
                    self.offset += len(chunk)
                    rows = (self.incomplete + self.decoder.decompress(chunk)).split(b"\n")
                    self.incomplete = rows.pop()
                    for row in rows:
                        if row:
                            self.event(json.loads(row))
        self.read_targets()

    def read_targets(self) -> None:
        for path in sorted((self.path.parent / "targets").glob("*/matches/*.jsonl")):
            offset = self.target_offsets.get(path, 0)
            with path.open("rb") as file:
                file.seek(offset)
                for line in file:
                    if not line.endswith(b"\n"):
                        break
                    offset += len(line)
                    row = json.loads(line)
                    if type(row.get("tick")) is not int:
                        continue
                    if row["event"] == "review_requested":
                        self.note(row["tick"], "review", f"{path.stem} запустил пересмотр стратегии в фоне.", path.stem)
                    elif row["event"] == "strategy":
                        mode = row["strategy"]["mode"]
                        self.note(row["tick"], "review",
                                  f"{path.stem} применил ревизию {row['strategy_revision']} ({mode}).", path.stem)
                    elif row["event"] == "review_result" and row["disposition"] == "verification_rejected":
                        self.note(row["tick"], "review", f"Гипотеза {path.stem} не прошла проверку.", path.stem)
            self.target_offsets[path] = offset

    def payload(self, after: int = -1) -> dict:
        return {
            "meta": self.meta,
            "frames": self.frames[max(0, after + 1):],
            "events": sorted(self.events, key=lambda item: item["tick"]),
            "finished": self.finished,
        }


def html(template: str, payload: dict | None = None) -> str:
    if template.count("__MATCH_DATA__") != 1:
        raise ValueError("The spectator template must contain exactly one __MATCH_DATA__ marker.")
    data = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).replace("<", "\\u003c")
    return template.replace("__MATCH_DATA__", data, 1)


def watch(args) -> dict | None:
    if not args.log.is_file():
        raise ValueError(f"No match log at {args.log}.")
    spectator = Spectator(args.log)
    template = args.template.read_text(encoding="utf-8") if args.template else None
    page_html = html(template) if template is not None else None
    if args.export or args.export_data:
        if args.export and template is None:
            raise ValueError("An HTML export requires --template.")
        spectator.read_new()
        if not spectator.frames:
            raise ValueError("The log does not have any completed frames yet.")
        data = spectator.payload()
        result = {"frames": len(spectator.frames), "finished": spectator.finished}
        if args.export:
            args.export.parent.mkdir(parents=True, exist_ok=True)
            args.export.write_text(html(template, data), encoding="utf-8")
            result["replay"] = str(args.export.resolve())
        if args.export_data:
            args.export_data.parent.mkdir(parents=True, exist_ok=True)
            args.export_data.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
            result["data"] = str(args.export_data.resolve())
        return result

    guard = asyncio.Lock()

    @asynccontextmanager
    async def lifespan(app):
        async def poll():
            emitted = None
            while True:
                async with guard:
                    await asyncio.to_thread(spectator.read_new)
                if args.commentary:
                    start = max(0, len(spectator.events) - 5) if emitted is None else emitted
                    for event in spectator.events[start:]:
                        print(f"[{event['tick']:03d}] {event['message']}", file=sys.stderr, flush=True)
                emitted = len(spectator.events)
                if spectator.finished and spectator.decoder.eof:
                    break
                await asyncio.sleep(.8)

        task = asyncio.create_task(poll())
        try:
            yield
        finally:
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)

    async def page(request: Request):
        if page_html is None:
            return JSONResponse({"data": "/data", "viewer": "Supply --template to serve the frontend."})
        return HTMLResponse(page_html)

    async def snapshot(request: Request):
        try:
            after = int(request.query_params.get("after", -1))
        except ValueError:
            return JSONResponse({"error": "invalid tick"}, status_code=400)
        async with guard:
            return JSONResponse(spectator.payload(after))

    app = Starlette(routes=[Route("/", page), Route("/data", snapshot)], lifespan=lifespan)
    if not 1024 <= args.port <= 65535:
        raise ValueError("Use a spectator port between 1024 and 65535.")
    uvicorn.run(app, host="127.0.0.1", port=args.port, access_log=False)
    return None
