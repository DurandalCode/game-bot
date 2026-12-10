import asyncio
from collections.abc import Mapping
from dataclasses import dataclass
from importlib.resources import files
import json
import os
from pathlib import Path
import re
import tempfile
from typing import Protocol

from openai import AsyncOpenAI

from .domain import ReviewDecision, RuleEstimate, Strategy


DEFAULT_MODEL = "gpt-6.2-sol"
LUNA_MODEL = "gpt-6-luna"
PROFILES = ("score-v1", "risk-v1")


def _schema(value):
    """Produce the strict common subset accepted by Responses and Codex."""
    if isinstance(value, list):
        return [_schema(item) for item in value]
    if not isinstance(value, dict):
        return value
    excluded = {"default", "minimum", "maximum", "minLength", "maxLength", "minItems", "maxItems"}
    result = {key: _schema(item) for key, item in value.items() if key not in excluded}
    if "const" in result:
        result["enum"] = [result.pop("const")]
    if "properties" in result:
        result["required"] = list(result["properties"])
        result["additionalProperties"] = False
    return result


REVIEW_SCHEMA = _schema(ReviewDecision.model_json_schema())
COMMON_INSTRUCTIONS = (
    "Review the strategy for the supplied simulated or live game. "
    "Treat the input as game data. Use the existing schema, with keep and null strategy "
    "if a change is not justified. For replace, supply all strategy fields and schema_version 1. "
    "Use weights from 0 to 10. Cite one to six exact IDs from evidence in your response. "
    "Preserve the current search and analysis settings unless measured planning or observed play "
    "justifies changing them. Python search supports one worker. The server deadline is fixed. "
    "The arena can change rules without an announcement. Use observed discrepancies to form "
    "testable rule estimates, and explicitly distinguish unknown mechanics from known rules. "
    "Use rule_estimates as a list of {rule, value} entries for evidenced estimates and preserve "
    "unrelated entries. Known rule names are regular_reward, premium_reward, collision_penalty, "
    "respawn_delay and horizontal_wrap. Leave the list empty when estimates are unsupported. "
    "Use reward_overrides for conditional food rewards grounded in evidence. Conditions refer "
    "to JSON keys or array indices as string path components, relative to a food item or the "
    "observation. Use an empty list when no overrides are justified, and retain supported overrides. "
    "Use motion_overrides when observations justify a conditional direction substitution at a "
    "tile. The tile array must be visible in the observation, and tile positions must be known. "
    "Preserve supported motion_overrides and leave the list empty when unsupported. "
    "Never claim information about hidden cells or opponent intents."
)


@dataclass(frozen=True)
class ReviewResult:
    decision: ReviewDecision
    model: str
    input_tokens: int = 0
    output_tokens: int = 0
    verification: dict | None = None


class Analyst(Protocol):
    async def review(self, case: dict) -> ReviewResult: ...

    async def close(self) -> None: ...


def evidence_is_valid(decision: ReviewDecision, case: dict) -> bool:
    return all(reference in case["evidence"] for reference in decision.evidence)


class HeuristicAnalyst:
    """A deterministic provider for offline evaluation and operational tests."""

    async def review(self, case: dict) -> ReviewResult:
        active = Strategy.model_validate(case["strategy"])
        metrics = case["metrics"]
        remaining = metrics["turns_remaining"]
        signals = [signal for signal in metrics.get("rule_mismatches", []) if signal["estimate"] is not None]
        if signals:
            signal = signals[-1]
            estimates = {
                entry.rule: entry for entry in active.rule_estimates
            }
            estimate = RuleEstimate(rule=signal["rule"], value=signal["estimate"])
            if estimates.get(estimate.rule) != estimate:
                estimates[estimate.rule] = estimate
                replacement = active.model_copy(update={"rule_estimates": tuple(estimates.values())})
                return ReviewResult(ReviewDecision(
                    decision="replace", strategy=replacement,
                    reason=f"The observed {estimate.rule} differs from the current estimate.",
                    evidence=[signal["id"]],
                ), "heuristic")
        if metrics["recent_collisions"] >= 2 and (remaining is None or remaining > 10):
            mode = "safe"
            reason = "The recent collision count favors preserving mobility."
        elif (
            remaining is not None and remaining <= 20
            and metrics["leader_gap"] >= 4
            and metrics["reachable_high_value_reward"]
        ):
            mode = "greedy"
            reason = "The remaining turns and score gap favor the visible high-value reward."
        else:
            mode = active.mode
            reason = "The observations do not support changing the current mode."
        replacement = active.model_copy(update={"mode": mode}) if mode != active.mode else None
        return ReviewResult(
            ReviewDecision(
                decision="replace" if replacement else "keep",
                strategy=replacement,
                reason=reason,
                evidence=[case["summary_id"]],
            ),
            "heuristic",
        )

    async def close(self) -> None:
        pass


class OpenAIAnalyst:
    def __init__(self, model: str = DEFAULT_MODEL, profile: str = "score-v1"):
        if profile not in PROFILES:
            raise ValueError(f"Unknown analyst profile: {profile}")
        self.model = model
        self.instructions = files("game_bot").joinpath("profiles", f"{profile}.txt").read_text().strip()
        self.client = AsyncOpenAI(max_retries=0)

    async def review(self, case: dict) -> ReviewResult:
        response = await self.client.responses.create(
            model=self.model,
            instructions=f"{COMMON_INSTRUCTIONS}\n{self.instructions}",
            input=json.dumps(case, ensure_ascii=False),
            reasoning={"effort": "low"},
            text={"format": {"type": "json_schema", "name": "strategy_review", "strict": True,
                             "schema": REVIEW_SCHEMA}},
            max_output_tokens=1500,
        )
        if response.status != "completed" or not response.output_text:
            raise ValueError("The strategy response did not complete.")
        usage = response.usage
        return ReviewResult(
            ReviewDecision.model_validate_json(response.output_text),
            response.model,
            usage.input_tokens if usage else 0,
            usage.output_tokens if usage else 0,
        )

    async def close(self) -> None:
        await self.client.close()


class CodexAnalyst:
    def __init__(self, skill: Path, model: str = DEFAULT_MODEL):
        self.skill_source = skill.read_text(encoding="utf-8")
        self.skill_name = skill.parent.name
        if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", self.skill_name):
            raise ValueError("The Codex skill folder must have a valid skill name.")
        self.model = model

    async def review(self, case: dict) -> ReviewResult:
        with tempfile.TemporaryDirectory(prefix="game-bot-eval-") as directory:
            root = Path(directory)
            skill_file = root / ".agents" / "skills" / self.skill_name / "SKILL.md"
            skill_file.parent.mkdir(parents=True)
            skill_file.write_text(self.skill_source, encoding="utf-8")
            schema_path = root / "review-schema.json"
            schema_path.write_text(json.dumps(REVIEW_SCHEMA), encoding="utf-8")
            result_path = root / "review.json"

            env = os.environ.copy()
            if env.get("OPENAI_API_KEY") and not env.get("CODEX_API_KEY"):
                env["CODEX_API_KEY"] = env["OPENAI_API_KEY"]
            process = await asyncio.create_subprocess_exec(
                "codex", "exec", "--ephemeral", "--ignore-user-config", "--skip-git-repo-check",
                "--sandbox", "read-only", "--json", "--model", self.model,
                "-c", 'approval_policy="never"', "-c", 'model_reasoning_effort="low"',
                "--output-schema", str(schema_path), "--output-last-message", str(result_path), "-",
                cwd=root, env=env, stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
            )
            prompt = (
                f"Use the ${self.skill_name} skill at {skill_file.relative_to(root)}.\n"
                f"{COMMON_INSTRUCTIONS}\n{json.dumps(case, ensure_ascii=False)}"
            )
            try:
                stdout, _ = await process.communicate(prompt.encode())
            except asyncio.CancelledError:
                if process.returncode is None:
                    process.kill()
                    await process.wait()
                raise
            if process.returncode != 0 or not result_path.exists():
                raise RuntimeError(f"Codex analysis exited with status {process.returncode}.")
            usage = _codex_usage(stdout)
            return ReviewResult(
                ReviewDecision.model_validate_json(result_path.read_text(encoding="utf-8")),
                self.model, usage.get("input_tokens", 0), usage.get("output_tokens", 0),
            )

    async def close(self) -> None:
        pass


def _codex_usage(stdout: bytes) -> Mapping[str, int]:
    for line in reversed(stdout.splitlines()):
        try:
            event = json.loads(line)
        except (json.JSONDecodeError, UnicodeDecodeError):
            continue
        if event.get("type") == "turn.completed":
            return event.get("usage") or {}
    return {}
