import asyncio
from collections.abc import Awaitable, Callable
import json

from .analyst import ReviewResult
from .discovery import analyze
from .domain import ReviewDecision, Strategy
from .motion_arena import MovementArena
from .motion_discovery import MovementDiagnosis, grade


class VerifiedMotionAnalyst:
    def __init__(
        self, arena: MovementArena, model: str, provider: str,
        diagnose: Callable[[bytes], Awaitable[tuple[MovementDiagnosis, dict]]] | None = None,
    ):
        self.arena = arena
        self.model = model
        self.provider = provider
        self.diagnose = diagnose or self._diagnose

    async def _diagnose(self, payload: bytes) -> tuple[MovementDiagnosis, dict]:
        return await analyze(self.provider, payload, self.model, None, "movement")

    async def review(self, case: dict) -> ReviewResult:
        payload = case["movement_trace"]
        wire = json.dumps(payload, separators=(",", ":"), ensure_ascii=False).encode()
        diagnosis, usage = await self.diagnose(wire)
        checks = await asyncio.to_thread(grade, self.arena, payload, diagnosis)
        verified = checks["passed"] and diagnosis.motion_override is not None
        strategy = Strategy.model_validate(case["strategy"])
        replacement = strategy.model_copy(update={"motion_overrides": (diagnosis.motion_override,)}) if verified else None
        return ReviewResult(
            decision=ReviewDecision(
                decision="replace" if verified else "keep", strategy=replacement,
                reason=diagnosis.explanation.strip()[:600] or "The analyst did not provide an explanation.",
                evidence=[f"turn:{tick}" for tick in diagnosis.evidence[:6]] if verified else [case["summary_id"]],
            ),
            model=self.model, input_tokens=usage.get("input_tokens", 0), output_tokens=usage.get("output_tokens", 0),
            verification={"passed": verified, "grade": checks, "hypothesis": diagnosis.model_dump(mode="json")},
        )

    async def close(self) -> None:
        pass
