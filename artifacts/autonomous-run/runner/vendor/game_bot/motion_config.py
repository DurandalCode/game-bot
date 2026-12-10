from typing import Annotated

from pydantic import BaseModel, ConfigDict, Field

from .field_paths import FieldPath, field_at, same_scalar


class TileEquality(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    left: FieldPath
    right: FieldPath

    def matches(self, tile: dict) -> bool:
        return same_scalar(field_at(tile, self.left), field_at(tile, self.right))


class MotionOverride(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    tiles_path: FieldPath
    entry_path: FieldPath
    exit_path: FieldPath
    equalities: Annotated[tuple[TileEquality, ...], Field(max_length=4)]
