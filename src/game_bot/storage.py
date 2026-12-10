from collections import deque
from dataclasses import dataclass
import json
import os
from pathlib import Path
import sqlite3
from typing import Any

from .domain import Strategy


SECRET_FIELDS = {
    "authorization", "proxy-authorization", "headers", "api_key",
    "openai_api_key", "codex_api_key", "token", "team_token",
    "access_token", "refresh_token", "bearer_token", "x_api_key", "secret", "password",
}


def clean(value: Any, secrets: tuple[str, ...]) -> Any:
    if isinstance(value, dict):
        return {
            key: clean(item, secrets)
            for key, item in value.items()
            if key.lower().replace("-", "_") not in SECRET_FIELDS and key.lower() not in SECRET_FIELDS
        }
    if isinstance(value, (list, tuple)):
        return [clean(item, secrets) for item in value]
    if isinstance(value, str):
        for secret in secrets:
            value = value.replace(secret, "[redacted]")
    return value


@dataclass(frozen=True)
class Revision:
    number: int
    strategy: Strategy


class Store:
    def __init__(self, directory: Path):
        self.directory = directory.resolve()
        self.logs = self.directory / "matches"
        self.logs.mkdir(parents=True, exist_ok=True)
        self.secrets = tuple(
            value for key in ("OPENAI_API_KEY", "CODEX_API_KEY", "ANTHROPIC_API_KEY", "DATS_TOKEN", "DATS_TEAM_TOKEN")
            if (value := os.environ.get(key))
        )
        self.db = sqlite3.connect(self.directory / "strategies.sqlite3")
        self.db.row_factory = sqlite3.Row
        self.db.executescript(
            """
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS matches (
                id TEXT PRIMARY KEY,
                status TEXT NOT NULL,
                seed INTEGER NOT NULL,
                turn_limit INTEGER NOT NULL,
                summary TEXT,
                managed INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS revisions (
                match_id TEXT NOT NULL REFERENCES matches(id),
                revision INTEGER NOT NULL,
                strategy TEXT NOT NULL,
                source TEXT NOT NULL,
                reason TEXT NOT NULL,
                PRIMARY KEY(match_id, revision)
            );
            """
        )

    def close(self) -> None:
        self.db.close()

    def create(
        self, match_id: str, seed: int, turns: int, strategy: Strategy, *, managed: bool = False
    ) -> None:
        with self.db:
            self.db.execute(
                "INSERT INTO matches (id, status, seed, turn_limit, managed) VALUES (?, 'running', ?, ?, ?)",
                (match_id, seed, turns, managed),
            )
            self.db.execute(
                "INSERT INTO revisions VALUES (?, 1, ?, 'initial', 'Starting strategy')",
                (match_id, strategy.model_dump_json()),
            )

    def interrupt_previous(self) -> None:
        with self.db:
            self.db.execute(
                "UPDATE matches SET status = 'interrupted' WHERE managed = 1 AND status IN ('running', 'paused')"
            )

    def set_status(self, match_id: str, status: str, summary: dict | None = None) -> None:
        with self.db:
            self.db.execute(
                "UPDATE matches SET status = ?, summary = ? WHERE id = ?",
                (status, json.dumps(summary) if summary is not None else None, match_id),
            )

    def get_match(self, match_id: str) -> dict:
        record = self.db.execute("SELECT * FROM matches WHERE id = ?", (match_id,)).fetchone()
        if record is None:
            raise ValueError(f"Unknown match: {match_id}")
        result = dict(record)
        result["match_id"] = result.pop("id")
        result.pop("managed")
        if result["summary"] is not None:
            result["summary"] = json.loads(result["summary"])
        return result

    def revision(self, match_id: str, number: int | None = None) -> Revision:
        if number is None:
            row = self.db.execute(
                "SELECT revision, strategy FROM revisions WHERE match_id = ? "
                "ORDER BY revision DESC LIMIT 1", (match_id,)
            ).fetchone()
        else:
            row = self.db.execute(
                "SELECT revision, strategy FROM revisions WHERE match_id = ? AND revision = ?",
                (match_id, number),
            ).fetchone()
        if row is None:
            raise ValueError(f"Unknown strategy revision for {match_id}: {number}")
        return Revision(row["revision"], Strategy.model_validate_json(row["strategy"]))

    def replace(
        self, match_id: str, expected: int, strategy: Strategy, source: str, reason: str
    ) -> Revision | None:
        with self.db:
            change = self.db.execute(
                """
                INSERT INTO revisions
                SELECT ?, ?, ?, ?, ?
                WHERE (SELECT MAX(revision) FROM revisions WHERE match_id = ?) = ?
                """,
                (
                    match_id, expected + 1, strategy.model_dump_json(), source,
                    clean(reason, self.secrets), match_id, expected,
                ),
            )
        return Revision(expected + 1, strategy) if change.rowcount else None

    def history(self, match_id: str, limit: int = 20) -> list[dict]:
        self.get_match(match_id)
        rows = self.db.execute(
            "SELECT revision, strategy, source, reason FROM revisions WHERE match_id = ? "
            "ORDER BY revision DESC LIMIT ?", (match_id, limit)
        )
        return [{**dict(row), "strategy": json.loads(row["strategy"])} for row in rows]

    def log(self, match_id: str, event: str, **payload: Any) -> None:
        record = clean({"match_id": match_id, "event": event, **payload}, self.secrets)
        with (self.logs / f"{match_id}.jsonl").open("a", encoding="utf-8") as file:
            file.write(json.dumps(record, ensure_ascii=False, allow_nan=False, separators=(",", ":")))
            file.write("\n")


def tail_events(path: Path, limit: int) -> list[dict]:
    if not path.is_file():
        return []
    # Keep only the requested records in memory, including when a long match is inspected.
    with path.open(encoding="utf-8") as file:
        return [json.loads(line) for line in deque(file, maxlen=limit) if line.endswith("\n")]
