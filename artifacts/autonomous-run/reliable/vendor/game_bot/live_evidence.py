from dataclasses import dataclass


@dataclass(frozen=True)
class RuleWitness:
    value: int
    tick: int
    start_tick: int | None = None


class NumericEvidence:
    """Measure rules from consecutive player-visible outcomes."""

    def __init__(self):
        self.previous: int | None = None
        self.collision: int | None = None
        self.latest: dict[str, RuleWitness] = {}

    def record(self, row: dict) -> dict[str, RuleWitness]:
        tick = row["tick"]
        if self.previous != tick - 1:
            self.collision = None
        self.previous = tick
        outcome = row["outcome"]
        found = {}
        if outcome["collision"]:
            self.collision = tick
            points, delta = row["observation"].get("points"), outcome.get("points_delta")
            if type(points) is int and type(delta) is int and 0 <= -delta < points:
                # When the score hits zero, the exact penalty is unknown.
                found["collision_penalty"] = RuleWitness(-delta, tick)
        if outcome.get("respawned") and self.collision is not None:
            if 1 <= tick - self.collision <= 12:
                found["respawn_delay"] = RuleWitness(tick - self.collision, tick, self.collision)
            self.collision = None
        elif row["observation"]["head"] is not None and not outcome["collision"]:
            self.collision = None
        food_kind, reward = row["observation"].get("food_kind"), outcome.get("reward")
        if not outcome["collision"] and food_kind in (1, 5) and type(reward) is int and 1 <= reward <= 20:
            rule = "premium_reward" if food_kind == 5 else "regular_reward"
            found[rule] = RuleWitness(reward, tick)
        self.latest.update(found)
        return found
