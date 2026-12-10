from typing import Annotated

from pydantic import BaseModel, ConfigDict, Field


Depth = Annotated[int, Field(ge=1, le=40)]
Width = Annotated[int, Field(ge=1, le=512)]
SearchBudget = Annotated[float, Field(gt=0, le=500, allow_inf_nan=False)]
Workers = Annotated[int, Field(ge=1, le=4)]
ReviewEvery = Annotated[int, Field(ge=1, le=1000)]
EvidenceWindow = Annotated[int, Field(ge=4, le=240)]
ScoreWeight = Annotated[float, Field(ge=0, le=10, allow_inf_nan=False)]


class SearchSettings(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    depth: Depth = 4
    width: Width = 25
    budget_ms: SearchBudget = 20
    workers: Workers = 1


class SelectorSettings(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    window: int = Field(default=5, ge=2, le=32)
    confirmations: int = Field(default=2, ge=2, le=8)
    decay: float = Field(default=0.25, gt=0, le=1, allow_inf_nan=False)
    switch_margin: float = Field(default=0.04, ge=0, le=1, allow_inf_nan=False)
    switch_cooldown: int = Field(default=4, ge=1, le=100)


class AnalysisSettings(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    review_every: ReviewEvery = 120
    evidence_window: EvidenceWindow = 32
    selector: SelectorSettings = Field(default_factory=SelectorSettings)
