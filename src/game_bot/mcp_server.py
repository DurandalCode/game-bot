from contextlib import asynccontextmanager
import os
from pathlib import Path
from typing import Annotated, Any

if os.name == "nt":
    import msvcrt
else:
    import fcntl

from mcp.server.fastmcp import FastMCP
from mcp.types import ToolAnnotations
from pydantic import Field
from starlette.applications import Starlette
from starlette.routing import Mount

from .arena_config import ScheduledRules
from .domain import Strategy
from .service import MatchOptions, Service


def rust_bot_from_env() -> Path | None:
    value = os.environ.get("GAME_BOT_RUST_BOT")
    return Path(value) if value else None


def create_app(directory: Path, port: int, rust_bot: Path | None = None) -> Starlette:
    """Serve MCP controls. With `rust_bot` (or GAME_BOT_RUST_BOT) matches run in the Rust bot."""
    from .harness import PythonControls, RustService

    rust_bot = rust_bot or rust_bot_from_env()
    service = None

    @asynccontextmanager
    async def lifespan(_: Starlette):
        nonlocal service
        directory.mkdir(parents=True, exist_ok=True)
        with (directory / "serve.lock").open("a") as lock:
            try:
                if os.name == "nt":
                    lock.seek(0)
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except (BlockingIOError, PermissionError) as error:
                raise RuntimeError(f"A game-bot server is already using {directory}.") from error
            service = RustService(directory, rust_bot) if rust_bot else PythonControls(Service(directory))
            try:
                async with mcp.session_manager.run():
                    yield
            finally:
                await service.close()

    mcp = FastMCP(
        "game-bot", host="127.0.0.1", port=port,
        stateless_http=True, json_response=True,
    )

    @mcp.tool()
    async def start_match(config: MatchOptions | None = None) -> dict[str, Any]:
        """Start a local arena match in the background and return its ID."""
        return await service.start(config or MatchOptions())

    @mcp.tool(annotations=ToolAnnotations(readOnlyHint=True))
    async def match_status(match_id: str) -> dict[str, Any]:
        """Read the status, scoreboard, progress and current strategy."""
        return await service.status(match_id)

    @mcp.tool(annotations=ToolAnnotations(readOnlyHint=True))
    async def recent_events(match_id: str, limit: Annotated[int, Field(ge=1, le=20)] = 3) -> list[dict[str, Any]]:
        """Read the latest JSONL events, including decisions and available snapshots."""
        return await service.events(match_id, limit)

    @mcp.tool()
    async def pause_match(match_id: str) -> dict[str, Any]:
        """Pause the match before its next available turn boundary."""
        return await service.pause(match_id)

    @mcp.tool()
    async def resume_match(match_id: str) -> dict[str, Any]:
        """Continue a paused match."""
        return await service.resume(match_id)

    @mcp.tool()
    async def stop_match(match_id: str) -> dict[str, Any]:
        """Request a graceful stop and retain the match's logs and strategy history."""
        return await service.stop(match_id)

    @mcp.tool()
    async def review_strategy(match_id: str) -> dict[str, Any]:
        """Queue a strategy review if analysis is enabled and no review is already scheduled."""
        return await service.review(match_id)

    @mcp.tool(annotations=ToolAnnotations(readOnlyHint=True))
    async def strategy_history(match_id: str, limit: Annotated[int, Field(ge=1, le=100)] = 20) -> list[dict[str, Any]]:
        """List recent stored strategy revisions, newest first."""
        return await service.history(match_id, limit)

    @mcp.tool()
    async def replace_strategy(
        match_id: str, expected_revision: int, strategy: Strategy,
        reason: Annotated[str, Field(min_length=1, max_length=600)],
    ) -> dict[str, Any]:
        """Replace the strategy if the supplied revision is still active."""
        return await service.replace(match_id, expected_revision, strategy, reason)

    @mcp.tool()
    async def rollback_strategy(match_id: str, expected_revision: int, target_revision: int) -> dict[str, Any]:
        """Create a new revision from an older revision of this match."""
        return await service.rollback(match_id, expected_revision, target_revision)

    @mcp.tool()
    async def schedule_rule_change(match_id: str, change: ScheduledRules) -> dict[str, Any]:
        """Schedule a rule change for an unplayed tick of the local arena."""
        return await service.schedule_rules(match_id, change)

    return Starlette(routes=[Mount("/", app=mcp.streamable_http_app())], lifespan=lifespan)
