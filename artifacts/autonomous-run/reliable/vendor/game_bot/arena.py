from dataclasses import dataclass
import random

from .arena_config import RulePatch, RuleSet, ScheduledRules
from .domain import Candidate, Observation, Strategy, Submission, choose_move
from .field_paths import field_at


Point = tuple[int, int, int]
SIZE = (16, 16, 6)
DIRECTIONS: dict[str, Point] = {
    "x+": (1, 0, 0),
    "x-": (-1, 0, 0),
    "y+": (0, 1, 0),
    "y-": (0, -1, 0),
    "z+": (0, 0, 1),
    "z-": (0, 0, -1),
}
BOTS = ("player", "safe", "greedy", "balanced")
OPPONENTS = {name: Strategy(mode=name) for name in BOTS[1:]}
SEATS = ((2, 2, 2), (13, 2, 2), (13, 13, 3), (2, 13, 3))


def add(point: Point, delta: Point) -> Point:
    x, y, z = point
    dx, dy, dz = delta
    return x + dx, y + dy, z + dz


def destination(point: Point, delta: Point, size: Point, wrap: bool) -> Point:
    x, y, z = add(point, delta)
    return (x % size[0], y % size[1], z) if wrap else (x, y, z)


def distance(first: Point, second: Point, size: Point = SIZE, wrap: bool = False) -> int:
    dx, dy, dz = (abs(a - b) for a, b in zip(first, second, strict=True))
    if wrap:
        dx, dy = min(dx, size[0] - dx), min(dy, size[1] - dy)
    return dx + dy + dz


def inside(point: Point, size: Point) -> bool:
    return all(0 <= value < limit for value, limit in zip(point, size, strict=True))


@dataclass
class Snake:
    body: list[Point]
    points: int = 0
    collisions: int = 0
    respawn_tick: int = 0


class Arena:
    def __init__(
        self, round_id: str, seed: int, turns: int, seat: int = 0, rule_scenario: str = "fixed",
        *, size: Point = SIZE, spawns: dict[str, Point] | None = None,
        obstacle_count: int = 55, food_count: int = 18, lives: int | None = None,
    ):
        self.round_id = round_id
        self.seed = seed
        self.turns = turns
        self.size = size
        self.food_count = food_count
        self.lives = lives
        self.tick = 0
        self.observed_tick = -1
        self.rules = RuleSet()
        self.public_rules = self.rules
        self.rule_revision = 0
        self.public_rule_revision = 0
        self.last_rule_change: dict | None = None
        self.last_public_rule_change: dict | None = None
        self.scheduled: dict[int, ScheduledRules] = {}
        if rule_scenario != "fixed" and turns >= 4:
            visibility = "announced" if rule_scenario == "announced" else "hidden"
            for tick, changes, reason in (
                (turns // 4, RulePatch(premium_reward=10), "Premium food is now worth more."),
                (turns // 2, RulePatch(collision_penalty=8, respawn_delay=6), "Collisions cost more and respawn takes longer."),
                (3 * turns // 4, RulePatch(horizontal_wrap=True, regular_reward=2, premium_reward=3),
                 "Horizontal edges now wrap and regular food gives more points."),
            ):
                self.schedule_rules(ScheduledRules(
                    effective_tick=tick, changes=changes, visibility=visibility, reason=reason,
                ))
        self.rng = random.Random(seed)
        if spawns is None:
            spawns = {name: SEATS[(slot + seat) % len(SEATS)] for slot, name in enumerate(BOTS)}
        self.snakes = {name: Snake([pos]) for name, pos in spawns.items()}
        self.cells = [
            (x, y, z) for x in range(size[0]) for y in range(size[1]) for z in range(size[2])
        ]
        obstacle_cells = [
            cell for cell in self.cells if all(distance(cell, spawn) > 2 for spawn in spawns.values())
        ]
        self.obstacles = set(self.rng.sample(obstacle_cells, obstacle_count))
        self.food: dict[Point, int] = {}
        self.replenish()

    def occupied(self) -> set[Point]:
        return {part for snake in self.snakes.values() for part in snake.body}

    def free_cells(self) -> list[Point]:
        blocked = self.obstacles | self.occupied() | self.food.keys()
        return [cell for cell in self.cells if cell not in blocked]

    def replenish(self) -> None:
        count = self.food_count - len(self.food)
        if count:
            free = self.free_cells()
            for cell in self.rng.sample(free, min(count, len(free))):
                self.food[cell] = 5 if self.rng.randrange(4) == 0 else 1

    def schedule_rules(self, change: ScheduledRules) -> None:
        tick = change.effective_tick
        if not change.changes.model_dump(exclude_none=True):
            raise ValueError("Provide at least one rule change.")
        if not max(self.tick, self.observed_tick + 1) <= tick < self.turns:
            raise ValueError("The rule change must target a tick whose observation has not been opened.")
        if tick in self.scheduled or (
            self.last_rule_change is not None and self.last_rule_change["effective_tick"] == tick
        ):
            raise ValueError(f"A rule change is already scheduled or applied for tick {tick}.")
        self.scheduled[tick] = change

    def activate_rules(self) -> None:
        change = self.scheduled.pop(self.tick, None)
        if change is None:
            return
        patch = change.changes.model_dump(exclude_none=True)
        self.rules = self.rules.model_copy(update=patch)
        self.rule_revision += 1
        self.last_rule_change = {
            "revision": self.rule_revision,
            "effective_tick": change.effective_tick,
            "changes": patch,
            "visibility": change.visibility,
            "reason": change.reason,
        }
        if change.visibility == "announced":
            self.public_rules = self.public_rules.model_copy(update=patch)
            self.public_rule_revision += 1
            self.last_public_rule_change = {
                **self.last_rule_change, "revision": self.public_rule_revision,
            }

    def rule_status(self) -> dict:
        return {
            "revision": self.rule_revision,
            "first_schedulable_tick": max(self.tick, self.observed_tick + 1),
            "rules": self.rules.model_dump(),
            "public_rules": self.public_rules.model_dump(),
            "scheduled": [
                self.scheduled[tick].model_dump(exclude_none=True) for tick in sorted(self.scheduled)
            ],
        }

    def food_reward(self, kind: int, position: Point) -> int:
        return self.rules.reward(kind)

    def move_target(self, point: Point, action: str) -> Point:
        return destination(point, DIRECTIONS[action], self.size, self.rules.horizontal_wrap)

    def snapshot(self) -> dict:
        return {
            "size": self.size,
            "tick": self.tick,
            "turns": self.turns,
            "rule_revision": self.rule_revision,
            "rules": self.rules.model_dump(),
            "rule_change": self.last_rule_change,
            "obstacles": sorted(self.obstacles),
            "food": [
                {"position": pos, "kind": self.food[pos], "value": self.food_reward(self.food[pos], pos)}
                for pos in sorted(self.food)
            ],
            "snakes": {
                name: {
                    "body": list(snake.body),
                    "points": snake.points,
                    "collisions": snake.collisions,
                    "respawn_tick": snake.respawn_tick,
                }
                for name, snake in self.snakes.items()
            },
        }

    def observe(self, bot_id: str, snapshot: dict | None = None) -> Observation:
        if snapshot is None:
            self.activate_rules()
            self.observed_tick = self.tick
        world = snapshot if snapshot is not None else self.snapshot()
        body = world["snakes"][bot_id]["body"]

        def visible(point: Point) -> bool:
            return bool(body) and distance(body[0], point, self.size, self.public_rules.horizontal_wrap) <= 8

        state = {
            "bot_id": bot_id,
            "size": world["size"],
            "turns_remaining": self.turns - self.tick,
            "body": body,
            "points": world["snakes"][bot_id]["points"],
            "scores": {name: snake["points"] for name, snake in world["snakes"].items()},
            "collisions": world["snakes"][bot_id]["collisions"],
            "obstacles": [pos for pos in world["obstacles"] if visible(pos)],
            "food": [
                {"position": item["position"], "kind": item["kind"], "value": self.public_rules.reward(item["kind"])}
                for item in world["food"] if visible(item["position"])
            ],
            "public_rules": self.public_rules.model_dump(),
            "public_rule_revision": self.public_rule_revision,
            "public_rule_change": self.last_public_rule_change,
            "opponents": {
                name: {
                    "head": snake["body"][0] if snake["body"] and visible(snake["body"][0]) else None,
                    "visible_body": [part for part in snake["body"] if visible(part)],
                }
                for name, snake in world["snakes"].items()
                if name != bot_id
            },
        }
        return Observation(self.round_id, self.tick, state, self.tick >= self.turns)

    def advance(self, actions: dict[str, str]) -> dict[str, dict]:
        if self.tick >= self.turns or actions.keys() != self.snakes.keys():
            raise ValueError("A running arena requires exactly one action per bot.")
        self.activate_rules()
        for name, action in actions.items():
            body = self.snakes[name].body
            if (not body and action != "wait") or (body and action not in DIRECTIONS):
                raise ValueError(f"Invalid action for {name}.")
            if len(body) > 1 and add(body[0], DIRECTIONS[action]) == body[1]:
                raise ValueError(f"A snake cannot reverse into its neck: {name}.")

        occupied = self.occupied()
        targets = {
            name: self.move_target(self.snakes[name].body[0], action)
            for name, action in actions.items()
            if action != "wait"
        }
        counts: dict[Point, int] = {}
        for target in targets.values():
            counts[target] = counts.get(target, 0) + 1
        outcomes = {}
        for name in self.snakes:
            snake = self.snakes[name]
            previous = snake.points
            outcome = {"collision": False, "reward": 0, "respawned": False, "points_delta": 0}
            if name in targets:
                target = targets[name]
                if (
                    not inside(target, self.size)
                    or target in self.obstacles
                    or target in occupied
                    or counts[target] > 1
                ):
                    snake.body = []
                    snake.points = max(0, snake.points - self.rules.collision_penalty)
                    snake.collisions += 1
                    snake.respawn_tick = self.tick + self.rules.respawn_delay + 1
                    outcome["collision"] = True
                else:
                    snake.body.insert(0, target)
                    food_kind = self.food.pop(target, None)
                    outcome["reward"] = self.food_reward(food_kind, target) if food_kind is not None else 0
                    snake.points += outcome["reward"]
                    if food_kind is None:
                        snake.body.pop()
            outcome["points_delta"] = snake.points - previous
            outcome["head"] = snake.body[0] if snake.body else None
            outcomes[name] = outcome

        self.tick += 1
        if self.tick < self.turns:
            for name, snake in self.snakes.items():
                if (not snake.body and snake.respawn_tick <= self.tick
                        and (self.lives is None or snake.collisions < self.lives)):
                    free = self.free_cells()
                    if free:
                        snake.body = [self.rng.choice(free)]
                        outcomes[name]["respawned"] = True
            self.replenish()
        return outcomes


def rule_estimates(strategy: Strategy) -> dict:
    values = {estimate.rule: estimate.value for estimate in strategy.rule_estimates}
    if len(values) != len(strategy.rule_estimates):
        raise ValueError("A strategy can estimate each rule only once.")
    return RulePatch.model_validate(values, strict=True).model_dump(exclude_none=True)


def estimated_rules(state: dict, strategy: Strategy) -> RuleSet:
    return RuleSet.model_validate(state["public_rules"]).model_copy(update=rule_estimates(strategy))


def estimated_reward(state: dict, food: dict, rules: RuleSet, strategy: Strategy) -> int:
    for override in strategy.reward_overrides:
        if override.matches(state, food):
            return override.reward
    return rules.reward(food["kind"])


class MotionMap:
    def __init__(self, state: dict, strategy: Strategy, wrap: bool):
        self.size = tuple(state["size"])
        self.wrap = wrap
        self.redirects: dict[tuple[Point, str], str] = {}
        for rule in strategy.motion_overrides:
            tiles = field_at(state, rule.tiles_path)
            if not isinstance(tiles, (list, tuple)):
                continue
            for tile in tiles:
                position = field_at(tile, ("position",))
                entry, exit_ = field_at(tile, rule.entry_path), field_at(tile, rule.exit_path)
                if (
                    not isinstance(position, (list, tuple)) or len(position) != 3
                    or not all(type(coord) is int for coord in position)
                    or not isinstance(entry, str) or entry not in DIRECTIONS
                    or not isinstance(exit_, str) or exit_ not in DIRECTIONS
                    or not all(condition.matches(tile) for condition in rule.equalities)
                ):
                    continue
                self.redirects.setdefault((tuple(position), entry), exit_)

    def target(self, point: Point, action: str) -> Point:
        direction = self.redirects.get((point, action), action)
        return destination(point, DIRECTIONS[direction], self.size, self.wrap)


class ArenaRules:
    def validate_strategy(self, strategy: Strategy) -> None:
        rule_estimates(strategy)

    def candidates(self, observation: Observation, strategy: Strategy) -> list[Candidate]:
        state = observation.state
        body = [tuple(part) for part in state["body"]]
        if not body:
            return [Candidate("wait", 0, 0, 0)]
        size = tuple(state["size"])
        estimated = estimated_rules(state, strategy)
        motion = MotionMap(state, strategy, estimated.horizontal_wrap) if strategy.motion_overrides else None

        def target_from(point: Point, action: str) -> Point:
            return motion.target(point, action) if motion else destination(
                point, DIRECTIONS[action], size, estimated.horizontal_wrap,
            )

        blocked = {tuple(pos) for pos in state["obstacles"]} | set(body)
        competing_targets = set()
        for opponent in state["opponents"].values():
            blocked.update(tuple(pos) for pos in opponent["visible_body"])
            if opponent["head"] is not None:
                competing_targets.update(
                    target_from(tuple(opponent["head"]), action) for action in DIRECTIONS
                )
        food_rewards = {
            tuple(item["position"]): estimated_reward(state, item, estimated, strategy) for item in state["food"]
        }
        candidates = []
        for action, delta in DIRECTIONS.items():
            if len(body) > 1 and add(body[0], delta) == body[1]:
                continue
            target = target_from(body[0], action)
            fatal = not inside(target, size) or target in blocked
            mobility = sum(
                inside(next_pos, size) and next_pos not in blocked
                for next_pos in (target_from(target, next_action) for next_action in DIRECTIONS)
            ) / len(DIRECTIONS)
            reward = max(
                (
                    value / (1 + distance(target, position, size, estimated.horizontal_wrap))
                    for position, value in food_rewards.items()
                ),
                default=0.0,
            )
            risk = (estimated.collision_penalty + estimated.respawn_delay) / 6 if target in competing_targets else 0.0
            candidates.append(Candidate(action, reward, risk, mobility, fatal))
        return candidates

    def detect_mismatch(
        self, observation: Observation, strategy: Strategy, action: str, outcome: dict
    ) -> dict | None:
        state = observation.state
        if not state["body"]:
            return None
        estimated = estimated_rules(state, strategy)
        if outcome["collision"]:
            expected = min(state["points"], estimated.collision_penalty)
            observed = -outcome["points_delta"]
            if observed != expected:
                return {
                    "rule": "collision_penalty", "expected": expected, "observed": observed,
                    "estimate": observed if observed < state["points"] else None,
                }
            return None
        position, delta, size = tuple(state["body"][0]), DIRECTIONS[action], tuple(state["size"])
        target = (
            MotionMap(state, strategy, estimated.horizontal_wrap).target(position, action)
            if strategy.motion_overrides else destination(position, delta, size, estimated.horizontal_wrap)
        )
        if outcome["head"] != target:
            wrapped = destination(position, delta, size, True)
            unwrapped = destination(position, delta, size, False)
            alternate_wrap = not estimated.horizontal_wrap
            explains_wrap = wrapped != unwrapped and outcome["head"] == (wrapped if alternate_wrap else unwrapped)
            return {
                "rule": "horizontal_wrap" if explains_wrap else "conditional_motion",
                "expected": target, "observed": outcome["head"],
                "estimate": alternate_wrap if explains_wrap else None,
            }
        food = next((item for item in state["food"] if tuple(item["position"]) == target), None)
        if food is not None and outcome["reward"] != estimated_reward(state, food, estimated, strategy):
            if any(override.matches(state, food) for override in strategy.reward_overrides):
                return {
                    "rule": "conditional_reward", "expected": estimated_reward(state, food, estimated, strategy),
                    "observed": outcome["reward"], "estimate": None,
                }
            return {
                "rule": "premium_reward" if food["kind"] == 5 else "regular_reward",
                "expected": estimated.reward(food["kind"]), "observed": outcome["reward"],
                "estimate": outcome["reward"],
            }
        return None


class ArenaAdapter:
    def __init__(self, arena: Arena, rules: ArenaRules):
        self.arena = arena
        self.rules = rules

    async def observe(self) -> Observation:
        return self.arena.observe("player")

    async def submit(self, turn_id: str, action: str) -> Submission:
        observation = self.arena.observe("player")
        world = self.arena.snapshot()
        if observation.turn_id != turn_id:
            raise ValueError("The submitted turn is stale.")
        actions = {"player": action}
        opponents = {}
        for name, strategy in OPPONENTS.items():
            observation = self.arena.observe(name, world)
            move, candidates = choose_move(self.rules, observation, strategy)
            actions[name] = move
            opponents[name] = {
                "strategy_revision": 0,
                "strategy": strategy.model_dump(),
                "observation": observation.state,
                "action": move,
                "candidates": candidates,
            }
        outcomes = self.arena.advance(actions)
        return Submission(
            outcomes["player"],
            {"world": world, "opponents": opponents, "outcomes": outcomes},
        )

