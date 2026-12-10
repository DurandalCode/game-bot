from copy import deepcopy
from typing import Annotated, Literal

from pydantic import BaseModel, ConfigDict, Field, model_validator

from .field_paths import FieldPath, field_at, same_scalar


class ContractPatch(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    field_path: FieldPath
    operation: Literal["schema", "copy", "join"]
    sources: Annotated[tuple[FieldPath, ...], Field(max_length=4)]
    separator: Annotated[str, Field(max_length=4)] | None

    @model_validator(mode="after")
    def check_operation(self) -> "ContractPatch":
        if self.operation == "schema" and not self.sources and self.separator is None:
            return self
        if self.operation == "copy" and len(self.sources) == 1 and self.separator is None:
            return self
        if self.operation == "join" and len(self.sources) >= 2 and self.separator is not None:
            return self
        raise ValueError("Invalid sources or separator for the selected operation.")


def permits(schema: dict, value) -> bool:
    types = schema.get("type")
    types = types if isinstance(types, list) else [types]
    matches_type = (
        ("null" in types or (schema.get("nullable") is True and types != [None])) if value is None
        else ("string" in types and type(value) is str)
        or ("integer" in types and type(value) is int)
        or ("number" in types and type(value) in (float, int))
        or ("boolean" in types and type(value) is bool)
    )
    if not matches_type:
        return False
    if "enum" in schema and not any(
        (value is None and option is None) or same_scalar(value, option) for option in schema["enum"]
    ):
        return False
    if "const" in schema and not (
        (value is None and schema["const"] is None) or same_scalar(value, schema["const"])
    ):
        return False
    # This interpreter handles the scalar subset used by the mock. Composed schemas need a validator.
    if any(key in schema for key in ("$ref", "allOf", "oneOf", "anyOf", "not")):
        return False
    if type(value) is str:
        if "pattern" in schema or "format" in schema:
            return False
        return schema.get("minLength", 0) <= len(value) <= schema.get("maxLength", 256)
    if type(value) in (int, float):
        if any(key in schema for key in ("exclusiveMinimum", "exclusiveMaximum", "multipleOf")):
            return False
        return schema.get("minimum", float("-inf")) <= value <= schema.get("maximum", float("inf"))
    return True


def schema_value(schema: dict):
    if "default" in schema and permits(schema, schema["default"]):
        return schema["default"]
    if permits(schema, None):
        return None
    raise ValueError("The schema provides no admissible fallback value.")


def required_field(schema: dict, path: FieldPath) -> dict:
    current = schema
    for key in path:
        if key not in current.get("required", ()):
            raise ValueError("The rejected field is not required by the advertised schema.")
        current = current.get("properties", {}).get(key)
        if not isinstance(current, dict):
            raise ValueError("The rejected field is absent from the advertised schema.")
    return current


def missing_required_fields(schema: dict, body: dict, prefix: tuple[str, ...] = ()):
    if len(prefix) >= 6:
        return
    for key in schema.get("required", ()):
        child = schema.get("properties", {}).get(key, {})
        path = (*prefix, key)
        if child.get("type") == "object" and child.get("required") and isinstance(body.get(key, {}), dict):
            yield from missing_required_fields(child, body.get(key, {}), path)
        elif key not in body:
            yield path


def apply_contract_patch(body: dict, state: dict, schema: dict, patch: ContractPatch) -> dict:
    field = required_field(schema, patch.field_path)
    if patch.operation == "schema":
        value = schema_value(field)
    else:
        values = [field_at(state, path) for path in patch.sources]
        if any(type(value) not in (str, int) for value in values):
            raise ValueError("A source field is missing or is not a supported scalar.")
        value = values[0] if patch.operation == "copy" else patch.separator.join(map(str, values))
    if not permits(field, value):
        raise ValueError("The derived value is invalid under the advertised schema.")
    result = deepcopy(body)
    parent = result
    for key in patch.field_path[:-1]:
        parent = parent.setdefault(key, {})
        if not isinstance(parent, dict):
            raise ValueError("The patch would modify an existing command field.")
    key = patch.field_path[-1]
    if key in parent:
        raise ValueError("The patch would overwrite an existing command field.")
    parent[key] = value
    return result


def propose_from_schema(evidence: dict) -> ContractPatch | None:
    schema = evidence["request_schema"]
    missing = list(missing_required_fields(schema, evidence["rejected_body"]))
    if missing != [tuple(evidence["missing_path"])]:
        return None
    path = missing[0]
    field = required_field(schema, path)
    try:
        schema_value(field)
    except ValueError:
        source = field.get("x-value-from")
        if source is None:
            return None
        return ContractPatch(field_path=path, operation="copy", sources=(source,), separator=None)
    return ContractPatch(field_path=path, operation="schema", sources=(), separator=None)
