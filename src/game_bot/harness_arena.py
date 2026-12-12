"""A single-bot practice arena that speaks the live-match HTTP contract.

`GET /arena?after=N` and `POST /move {tick, action}` behave like `live_match.LiveMatch`, so the Rust
bot plays it with the same contract module it uses in live-match. The tick closes as soon as the bot's
command is in (after `min_interval`) or at the deadline; three built-in opponents move with
`choose_move`. It runs in a background thread, so the MCP server can schedule rule changes on it.

Test hooks: `drop_response_at` accepts the command for that tick and closes the connection without a
reply; `attempts`, `accepted` and `rejected` record what the server saw.
"""

from collections import Counter
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from secrets import token_urlsafe
import socket
import threading
import time
from urllib.parse import parse_qs, urlparse

from .arena import Arena, ArenaRules, OPPONENTS
from .domain import choose_move
from .live_match import legal_moves


class PracticeArena:
    def __init__(self, round_id: str, seed: int, turns: int, *, seat: int = 0, rule_scenario: str = "fixed",
                 tick_ms: int = 300, min_interval: float = 0.0, drop_response_at: int | None = None,
                 start_delay: float = 0.0):
        self.arena = Arena(round_id, seed, turns, seat, rule_scenario)
        self.rules = ArenaRules()
        self.tick_ms = tick_ms
        self.min_interval = min_interval
        self.drop_response_at = drop_response_at
        self.start_delay = start_delay
        self.token = token_urlsafe(18)
        self.lock = threading.Condition()
        self.deadline = 0.0
        self.opened = 0.0
        self.view: dict | None = None
        self.command: str | None = None
        self.headings: dict[str, str] = {}
        self.last: dict | None = None
        self.finished = False
        self.attempts: Counter[int] = Counter()
        self.accepted: dict[int, str] = {}
        self.rejected: list[dict] = []
        self.dropped: list[int] = []
        self.missed: list[int] = []
        self.server: ThreadingHTTPServer | None = None
        self.threads: list[threading.Thread] = []
        self.stopped = threading.Event()

    @property
    def url(self) -> str:
        assert self.server is not None
        return f"http://127.0.0.1:{self.server.server_address[1]}"

    def start(self) -> "PracticeArena":
        arena = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def reply(self, payload, status=200):
                body = json.dumps(payload).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
                self.close_connection = True

            def authorized(self) -> bool:
                if self.headers.get("Authorization") != f"Bearer {arena.token}":
                    self.reply({"error": "unauthorized"}, 401)
                    return False
                return True

            def do_GET(self):
                url = urlparse(self.path)
                if url.path != "/arena":
                    return self.reply({"error": "unknown"}, 404)
                if not self.authorized():
                    return
                try:
                    after = int(parse_qs(url.query).get("after", ["-1"])[0])
                except ValueError:
                    return self.reply({"error": "invalid tick"}, 400)
                self.reply(arena.observe(after))

            def do_POST(self):
                if self.path != "/move":
                    return self.reply({"error": "unknown"}, 404)
                if not self.authorized():
                    return
                raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
                status, payload, drop = arena.submit(raw)
                if drop:
                    self.close_connection = True
                    self.connection.shutdown(socket.SHUT_RDWR)
                    return
                self.reply(payload, status)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.threads = [threading.Thread(target=self.server.serve_forever, daemon=True),
                        threading.Thread(target=self.play, daemon=True)]
        for thread in self.threads:
            thread.start()
        return self

    def close(self) -> None:
        self.stopped.set()
        with self.lock:
            self.finished = True
            self.lock.notify_all()
        if self.server is not None:
            self.server.shutdown()
            self.server.server_close()

    def observe(self, after: int) -> dict:
        with self.lock:
            self.lock.wait_for(lambda: self.finished or (self.view is not None and self.arena.tick > after), timeout=10)
            if self.finished or self.view is None:
                return {"match_id": self.arena.round_id, "tick": self.arena.tick, "finished": True, "eliminated": False,
                        "state": self.arena.observe("player", self.arena.snapshot()).state, "remaining_ms": 0,
                        "last": self.last}
            return {"match_id": self.arena.round_id, "tick": self.arena.tick, "state": self.view,
                    "remaining_ms": max(0.0, (self.deadline - time.monotonic()) * 1000), "last": self.last,
                    "finished": False, "eliminated": False}

    def submit(self, raw: bytes) -> tuple[int, dict, bool]:
        try:
            message = json.loads(raw)
            tick, action = message["tick"], message.get("action")
            if type(tick) is not int:
                raise TypeError
        except (ValueError, KeyError, TypeError):
            return 409, {"error": "malformed"}, False
        with self.lock:
            self.attempts[tick] += 1
            reason = None
            if self.view is None or tick > self.arena.tick:
                reason = "future"
            elif self.finished or tick < self.arena.tick or time.monotonic() >= self.deadline:
                reason = "late"
            elif self.command is not None:
                reason = "duplicate"
            elif action not in legal_moves(self.view["body"]):
                reason = "illegal"
            if reason:
                self.rejected.append({"tick": tick, "reason": reason})
                return 409, {"error": reason}, False
            self.command = action
            self.accepted[tick] = action
            self.lock.notify_all()
            drop = tick == self.drop_response_at and tick not in self.dropped
            if drop:
                self.dropped.append(tick)
            return 200, {"accepted": True, "tick": tick}, drop

    def play(self) -> None:
        time.sleep(self.start_delay)
        period = self.tick_ms / 1000
        while not self.stopped.is_set():
            with self.lock:
                if self.arena.tick >= self.arena.turns:
                    self.finished = True
                    self.lock.notify_all()
                    return
                observation = self.arena.observe("player")
                world = self.arena.snapshot()
                self.view = observation.state
                self.command = None
                self.opened = time.monotonic()
                self.deadline = self.opened + period
                self.lock.notify_all()
                alive = bool(self.view["body"])
                self.lock.wait_for(lambda: self.stopped.is_set() or self.command is not None or not alive,
                                   timeout=period)
                while (remaining := self.opened + self.min_interval - time.monotonic()) > 0 and not self.stopped.is_set():
                    self.lock.wait(remaining)
                self.close_tick(world)

    def close_tick(self, world: dict) -> None:
        actions = {}
        for name, snake in self.arena.snakes.items():
            if not snake.body:
                actions[name] = "wait"
            elif name == "player":
                if self.command is not None:
                    actions[name] = self.command
                else:
                    options = legal_moves(snake.body)
                    prior = self.headings.get(name)
                    actions[name] = prior if prior in options else options[0]
                    self.missed.append(self.arena.tick)
            else:
                actions[name], _ = choose_move(self.rules, self.arena.observe(name, world), OPPONENTS[name])
        tick = self.arena.tick
        outcomes = self.arena.advance(actions)
        self.headings.update({name: action for name, action in actions.items() if action != "wait"})
        self.last = {"tick": tick, "action": actions["player"], "outcome": outcomes["player"]}
        self.view = None
        self.lock.notify_all()
