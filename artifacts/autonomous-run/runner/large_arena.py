"""Large geometry and fixed mixed rosters for the local Snake simulator."""
from dataclasses import replace
from random import Random
import json
from pathlib import Path

from game_bot.arena import Arena, Snake, distance
from game_bot.domain import Strategy
from game_bot.live_bot import BotProfile, roster
from game_bot.strategy_config import SearchSettings

SIZE = (64, 64, 12)
CENTERS = [(x, y, z) for z in (3, 8) for y in (11, 32, 52) for x in (8, 24, 40, 56)]
FOOD = 192
OBSTACLES = 384
DEEP = SearchSettings(depth=6, width=32, budget_ms=28, workers=1)
SIMPLE_NAMES = (
    "starter-balanced", "orchard", "sugar", "forager", "rush", "sentry", "bastion", "keeper", "tortoise",
    "pincer", "shadow", "cutoff", "raider", "survey", "coast", "wander", "perimeter", "auditor", "reactor",
)
STRONG_NAMES = ("rust-grazer", "rust-guard", "rust-risk", "rust-frontier", "rust-depth", "horizon", "ledger", "lookout")
MIXES = {"cheap-heavy": (*STRONG_NAMES[:4], *SIMPLE_NAMES), "strong-heavy": (*STRONG_NAMES, *SIMPLE_NAMES[:15])}


def depth_profile(name):
    return BotProfile(name, "rust-depth", Strategy(reward_weight=1.3, collision_weight=2, mobility_weight=.5,
                      search=DEEP), 0, depth=6, width=32, search_ms=28, adaptive=True, backend="rust")


def select(which):
    available = roster(mixed=True)
    available["rust-depth"] = depth_profile("rust-depth")
    available["starter-balanced"] = BotProfile("starter-balanced", "baseline", Strategy(), 0)
    result = {}
    for name in MIXES[which]:
        profile = available[name]
        if profile.backend == "rust" and profile.strategy.search is None:
            search = SearchSettings(depth=profile.depth, width=profile.width, budget_ms=profile.search_ms, workers=1)
            profile = replace(profile, strategy=profile.strategy.model_copy(update={"search": search}))
        result[name] = profile
    assert len(result) == 23
    return result


def ball(centers, radius):
    xs, ys, zs = SIZE
    cells = set()
    for x, y, z in centers:
        for dx in range(-radius, radius + 1):
            for dy in range(-radius + abs(dx), radius - abs(dx) + 1):
                rest = radius - abs(dx) - abs(dy)
                for dz in range(-rest, rest + 1):
                    if 0 <= x + dx < xs and 0 <= y + dy < ys and 0 <= z + dz < zs:
                        cells.add((x + dx, y + dy, z + dz))
    return cells


class LargeArena(Arena):
    """Use the original tick engine with a larger map and rejection-sampled replenishment."""
    def __init__(self, match_id, seed, turns, names):
        self.hotspots = tuple(sorted(ball(CENTERS, 7)))
        slots = list(CENTERS)
        Random(seed ^ 101).shuffle(slots)
        assert len(names) == len(slots) == 24
        # Place all participants after the base geometry is initialized. The same geometry is used in each pair.
        super().__init__(match_id, seed, turns, size=SIZE, spawns={"player": slots[0]}, obstacle_count=0,
                         food_count=0, lives=8)
        self.snakes = {name: Snake([point]) for name, point in zip(names, slots, strict=True)}
        excluded = ball(slots, 2)
        self.obstacles = set(self.rng.sample([cell for cell in self.cells if cell not in excluded], OBSTACLES))
        self.food_count = FOOD
        self.replenish()

    def replenish(self):
        missing = self.food_count - len(self.food)
        if missing <= 0:
            return
        blocked = self.occupied() | self.obstacles | self.food.keys()
        for _ in range(missing):
            domain = self.hotspots if self.rng.random() < .72 else self.cells
            point = self.rng.choice(domain)
            while point in blocked:
                point = self.rng.choice(domain)
            self.food[point] = 5 if self.rng.randrange(4) == 0 else 1
            blocked.add(point)
