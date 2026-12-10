from collections.abc import Mapping
from typing import Annotated

from pydantic import Field


FieldPath = Annotated[tuple[Annotated[str, Field(min_length=1, max_length=80)], ...], Field(min_length=1, max_length=6)]


def field_at(value, path: FieldPath):
    for part in path:
        if isinstance(value, Mapping):
            value = value.get(part)
        elif isinstance(value, (list, tuple)) and part.isascii() and part.isdecimal():
            index = int(part)
            value = value[index] if index < len(value) else None
        else:
            return None
    return value


def same_scalar(left, right) -> bool:
    if type(left) in (int, float):
        return type(right) in (int, float) and left == right
    return type(left) in (str, bool) and type(left) is type(right) and left == right
