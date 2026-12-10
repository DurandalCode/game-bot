from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field


Reward = Annotated[int, Field(ge=1, le=20)]
Penalty = Annotated[int, Field(ge=0, le=20)]
Respawn = Annotated[int, Field(ge=1, le=12)]


class RuleSet(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    regular_reward: Reward = 1
    premium_reward: Reward = 5
    collision_penalty: Penalty = 3
    respawn_delay: Respawn = 3
    horizontal_wrap: bool = False

    def reward(self, kind: int) -> int:
        return self.premium_reward if kind == 5 else self.regular_reward


class RulePatch(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    regular_reward: Reward | None = None
    premium_reward: Reward | None = None
    collision_penalty: Penalty | None = None
    respawn_delay: Respawn | None = None
    horizontal_wrap: bool | None = None


class ScheduledRules(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    effective_tick: Annotated[int, Field(ge=0)]
    changes: RulePatch
    visibility: Literal["hidden", "announced"] = "hidden"
    reason: Annotated[str, Field(min_length=1, max_length=400)] = "Operator changed the arena rules."
