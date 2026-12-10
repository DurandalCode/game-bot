from dataclasses import dataclass
from typing import Any, Literal, Protocol

from pydantic import BaseModel, ConfigDict, Field, model_validator

from .motion_config import MotionOverride
from .reward_config import RewardOverride
from .strategy_config import AnalysisSettings, SearchSettings


class RuleEstimate(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    rule: str = Field(min_length=1, max_length=50)
    value: int | bool


class Strategy(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    schema_version: Literal[1] = 1
    mode: Literal["balanced", "safe", "greedy"] = "balanced"
    reward_weight: float = Field(default=1.0, ge=0, le=10)
    collision_weight: float = Field(default=2.0, ge=0, le=10)
    mobility_weight: float = Field(default=0.5, ge=0, le=10)
    rule_estimates: tuple[RuleEstimate, ...] = Field(default=(), max_length=5)
    reward_overrides: tuple[RewardOverride, ...] = Field(default=(), max_length=8)
    motion_overrides: tuple[MotionOverride, ...] = Field(default=(), max_length=8)
    search: SearchSettings | None = None
    analysis: AnalysisSettings | None = None


class ReviewDecision(BaseModel):
    model_config = ConfigDict(extra="forbid")

    decision: Literal["keep", "replace"]
    strategy: Strategy | None
    reason: str = Field(min_length=1, max_length=600)
    evidence: list[str] = Field(min_length=1, max_length=6)

    @model_validator(mode="after")
    def check_replacement(self) -> "ReviewDecision":
        if (self.decision == "replace") != (self.strategy is not None):
            raise ValueError("Only a replacement decision must provide a strategy.")
        if not self.reason.strip():
            raise ValueError("A review must explain its decision.")
        return self


@dataclass(frozen=True)
class ObservedMove:
    tick: int
    action: str
    outcome: dict[str, Any]


@dataclass(frozen=True)
class Observation:
    round_id: str
    tick: int
    state: dict[str, Any]
    finished: bool = False
    deadline: float | None = None  # Monotonic time in the bot process.
    last_move: ObservedMove | None = None

    @property
    def turn_id(self) -> str:
        return f"{self.round_id}:{self.tick}"


@dataclass(frozen=True)
class Candidate:
    action: str
    reward: float
    collision_risk: float
    mobility: float
    fatal: bool = False


@dataclass(frozen=True)
class Submission:
    outcome: dict[str, Any] | None
    frame: dict[str, Any] | None = None


class ContractUnrecovered(Exception):
    """The server rejected a command and the adapter could not establish a safe repair."""


@dataclass(frozen=True)
class SearchResult:
    action: str
    depth_reached: int
    expanded_states: int
    stop_reason: Literal["horizon", "time_budget", "no_path", "no_move"]
    workers_used: int = 1


class MovePlanner(Protocol):
    def plan(
        self, observation: Observation, strategy: Strategy, fallback: str,
    ) -> SearchResult: ...


class GameAdapter(Protocol):
    async def observe(self) -> Observation: ...

    async def submit(self, turn_id: str, action: str) -> Submission: ...


class GameRules(Protocol):
    def candidates(self, observation: Observation, strategy: Strategy) -> list[Candidate]: ...

    def validate_strategy(self, strategy: Strategy) -> None: ...

    def detect_mismatch(
        self, observation: Observation, strategy: Strategy, action: str, outcome: dict
    ) -> dict | None: ...


MODE_MULTIPLIERS = {
    "balanced": (1.0, 1.0, 1.0),
    "safe": (0.75, 2.0, 1.5),
    "greedy": (2.0, 0.75, 0.75),
}


def choose_move(
    rules: GameRules, observation: Observation, strategy: Strategy
) -> tuple[str, list[dict[str, Any]]]:
    reward_factor, risk_factor, mobility_factor = MODE_MULTIPLIERS[strategy.mode]
    evaluated = []
    for candidate in rules.candidates(observation, strategy):
        components = {
            "reward": round(candidate.reward * strategy.reward_weight * reward_factor, 6),
            "collision": round(
                -candidate.collision_risk * strategy.collision_weight * risk_factor, 6
            ),
            "mobility": round(candidate.mobility * strategy.mobility_weight * mobility_factor, 6),
        }
        evaluated.append(
            {
                "action": candidate.action,
                "fatal": candidate.fatal,
                "components": components,
                "score": round(sum(components.values()), 6),
            }
        )
    if not evaluated:
        return "wait", []
    best = max(evaluated, key=lambda move: (not move["fatal"], move["score"]))
    return best["action"], evaluated
