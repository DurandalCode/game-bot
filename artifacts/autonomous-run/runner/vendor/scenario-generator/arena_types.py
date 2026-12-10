"""Events exchanged between the adapters and the referee."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Sample:
    rule: str
    action_tick: int
    value: int
    cap: int | None = None

    def predicted(self, rules):
        value = rules[self.rule]
        return min(value, self.cap) if self.cap is not None else value


@dataclass
class Turn:
    tick: int
    rules: dict
    observation: dict
    action: object
    samples: list[Sample]
    reply: dict | None = None
