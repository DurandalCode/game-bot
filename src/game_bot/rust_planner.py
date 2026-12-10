import json
import os
from pathlib import Path
import selectors
import subprocess
import time

from .arena import DIRECTIONS
from .domain import Observation, SearchResult, Strategy


class RustPlanner:
    """Keep the native planner running and bound the wait for each response."""
    supports_parallel = True

    @staticmethod
    def validate_strategy(strategy: Strategy) -> None:
        search = strategy.search
        if search and (search.depth > 8 or search.width > 40 or search.budget_ms > 45):
            raise ValueError("Rust search supports depth up to 8, width up to 40 and a budget up to 45 ms.")

    def __init__(self, path: Path, depth: int, width: int, budget_ms: float):
        self.path, self.depth, self.width, self.budget_ms = path, depth, width, budget_ms
        self.process: subprocess.Popen | None = None
        self.failures = 0
        self.successes = 0

    def close(self) -> None:
        process, self.process = self.process, None
        if process is not None:
            try:
                process.stdin.close()
            except BrokenPipeError:
                pass
            if process.poll() is None:
                try:
                    process.wait(timeout=.15)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
            process.stdout.close()

    def plan(self, observation: Observation, strategy: Strategy, fallback: str) -> SearchResult:
        if not observation.state["body"]:
            return SearchResult(fallback, 0, 0, "no_path")
        depth, width, budget_ms, workers = self.depth, self.width, self.budget_ms, 1
        if strategy.search is not None:
            depth, width, budget_ms, workers = (
                strategy.search.depth, strategy.search.width, strategy.search.budget_ms, strategy.search.workers,
            )
        budget = min(budget_ms, 45) / 1000
        if observation.deadline is not None:
            budget = min(budget, observation.deadline - time.monotonic() - .02)
        if budget <= 0:
            return SearchResult(fallback, 0, 0, "time_budget")
        try:
            if self.process is None:
                self.process = subprocess.Popen(
                    [str(self.path), "live"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                )
            request = {
                "state": observation.state, "strategy": strategy.model_dump(), "depth": depth,
                "width": width, "budget_us": int(budget * 1_000_000), "workers": workers,
            }
            self.process.stdin.write(json.dumps(request, separators=(",", ":")).encode() + b"\n")
            self.process.stdin.flush()
            cutoff = time.monotonic() + budget + .035
            if observation.deadline is not None:
                cutoff = min(cutoff, observation.deadline - .01)
            raw = b""
            with selectors.DefaultSelector() as selector:
                selector.register(self.process.stdout, selectors.EVENT_READ)
                while not raw.endswith(b"\n"):
                    if not selector.select(max(0, cutoff - time.monotonic())):
                        raise TimeoutError("Rust planner deadline")
                    chunk = os.read(self.process.stdout.fileno(), 4096)
                    if not chunk or len(raw) + len(chunk) > 16000:
                        raise ValueError("Invalid response from the Rust planner.")
                    raw += chunk
            result = json.loads(raw)
            if result["action"] not in DIRECTIONS or result["stop_reason"] not in {"horizon", "no_path", "time_budget"}:
                raise ValueError("Invalid move from the Rust planner.")
            self.successes += 1
            return SearchResult(result["action"], result["depth_reached"], result["expanded_states"],
                                result["stop_reason"], result.get("workers_used", 1))
        except (OSError, ValueError, KeyError, TypeError):
            self.failures += 1
            self.close()
            return SearchResult(fallback, 0, 0, "no_path")
