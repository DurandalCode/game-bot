from collections.abc import Mapping
from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field, StrictBool, StrictFloat, StrictInt, model_validator

from .field_paths import FieldPath, field_at, same_scalar


class FieldCondition(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True, allow_inf_nan=False)

    source: Literal["food", "observation"]
    path: FieldPath
    op: Literal["eq", "ge", "le"]
    value: StrictBool | StrictInt | StrictFloat | Annotated[str, Field(max_length=100)]

    @model_validator(mode="after")
    def numeric_comparison(self) -> "FieldCondition":
        if self.op != "eq" and type(self.value) not in (int, float):
            raise ValueError("Ordered comparisons require a number.")
        return self

    def matches(self, observation: Mapping, food: Mapping) -> bool:
        actual = field_at(food if self.source == "food" else observation, self.path)
        if self.op == "eq":
            return same_scalar(self.value, actual)
        if type(actual) not in (int, float):
            return False
        return actual >= self.value if self.op == "ge" else actual <= self.value


class RewardOverride(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    conditions: Annotated[tuple[FieldCondition, ...], Field(min_length=1, max_length=4)]
    reward: Annotated[StrictInt, Field(ge=1, le=20)]

    def matches(self, observation: Mapping, food: Mapping) -> bool:
        return all(condition.matches(observation, food) for condition in self.conditions)
