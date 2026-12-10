from random import Random

from .arena import Arena, DIRECTIONS, Point, distance
from .domain import Observation


class MovementArena(Arena):
    compound = False

    def __init__(self, round_id: str, seed: int, turns: int, changed: bool, *, seat: int = 0):
        super().__init__(round_id, seed, turns, seat=seat)
        self.rollout_tick = turns // 2
        self.changed = changed
        rng = Random(seed ^ 0x74696C65)
        levels = 2 if self.compound else 3
        self.tiles: dict[Point, dict] = {}
        for point in self.cells:
            entry, exit_ = rng.sample(list(DIRECTIONS), 2)
            self.tiles[point] = {
                "position": point,
                "conduit": {"entry": entry, "exit": exit_},
                "signal": {"local": rng.randrange(levels), "remote": rng.randrange(levels)},
                "texture": rng.choice(("dull", "glossy")),
            }
            if self.compound:
                self.tiles[point]["clock"] = {"source": rng.randrange(2), "sink": rng.randrange(2)}

    def move_target(self, point: Point, action: str) -> Point:
        if self.changed and self.tick >= self.rollout_tick:
            tile = self.tiles[point]
            conduit, signal = tile["conduit"], tile["signal"]
            clock = tile.get("clock", {})
            if (
                conduit["entry"] == action and signal["local"] == signal["remote"]
                and (not self.compound or clock["source"] == clock["sink"])
            ):
                action = conduit["exit"]
        return super().move_target(point, action)

    def observe(self, bot_id: str, snapshot: dict | None = None) -> Observation:
        observation = super().observe(bot_id, snapshot)
        body = observation.state["body"]
        if body and self.tick >= self.rollout_tick:
            head = tuple(body[0])
            observation.state["tiles"] = [
                self.tiles[point] for point in self.cells if distance(head, point) <= 3
            ]
        return observation


class CompoundMovementArena(MovementArena):
    compound = True


MOTION_ARENAS = {"movement": MovementArena, "movement-compound": CompoundMovementArena}
