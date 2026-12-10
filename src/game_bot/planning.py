from dataclasses import dataclass
from functools import lru_cache
import heapq
import time

from .arena import DIRECTIONS, MotionMap, Point, add, destination, distance, estimated_reward, estimated_rules, inside
from .domain import MODE_MULTIPLIERS, Observation, SearchResult, Strategy


@lru_cache(maxsize=16384)
def neighbors(point: Point, size: Point, wrap: bool) -> tuple[tuple[str, Point], ...]:
    return tuple(
        (action, next_pos)
        for action, delta in DIRECTIONS.items()
        if inside(next_pos := destination(point, delta, size, wrap), size)
    )


@dataclass(frozen=True, slots=True)
class Node:
    body: tuple[Point, ...]
    remaining_food: int
    collected_score: float
    first_move: str
    priority: float


@dataclass(frozen=True)
class BeamPlanner:
    depth: int
    width: int
    budget_ms: float

    def plan(self, observation: Observation, strategy: Strategy, fallback: str) -> SearchResult:
        depth, width, budget_ms = self.depth, self.width, self.budget_ms
        if strategy.search is not None:
            depth, width, budget_ms = strategy.search.depth, strategy.search.width, strategy.search.budget_ms
        deadline = time.monotonic() + budget_ms / 1000
        if observation.deadline is not None:
            deadline = min(deadline, observation.deadline - .005)
        state = observation.state
        body = tuple(tuple(part) for part in state["body"])
        horizon = min(depth, state["turns_remaining"])
        if not body or horizon < 1:
            return SearchResult(fallback, 0, 0, "no_move")
        if time.monotonic() >= deadline:
            return SearchResult(fallback, 0, 0, "time_budget")

        size = tuple(state["size"])
        estimates = estimated_rules(state, strategy)
        wrap = estimates.horizontal_wrap
        motion = MotionMap(state, strategy, wrap) if strategy.motion_overrides else None

        @lru_cache(maxsize=None)
        def next_moves(point: Point) -> tuple[tuple[str, Point], ...]:
            if not motion:
                return neighbors(point, size, wrap)
            return tuple(
                (action, target)
                for action in DIRECTIONS
                if inside(target := motion.target(point, action), size)
            )

        reward_factor, risk_factor, mobility_factor = MODE_MULTIPLIERS[strategy.mode]
        reward_weight = strategy.reward_weight * reward_factor
        mobility_weight = strategy.mobility_weight * mobility_factor / len(DIRECTIONS)
        contact_cost = strategy.collision_weight * risk_factor * (
            estimates.collision_penalty + estimates.respawn_delay
        ) / 6

        blocked = {tuple(pos) for pos in state["obstacles"]}
        threats = set()
        for opponent in state["opponents"].values():
            blocked.update(tuple(pos) for pos in opponent["visible_body"])
            if opponent["head"] is not None:
                threats.update(pos for _, pos in next_moves(tuple(opponent["head"])))
        food = {
            tuple(item["position"]): (1 << index, estimated_reward(state, item, estimates, strategy))
            for index, item in enumerate(state["food"])
        }

        @lru_cache(maxsize=None)
        def remaining_value(position: Point, mask: int) -> float:
            return max(
                (
                    value / (1 + distance(position, target, size, wrap))
                    for target, (tag, value) in food.items()
                    if mask & tag
                ),
                default=0.0,
            )

        frontier = [Node(body, (1 << len(food)) - 1, 0.0, "", 0.0)]
        best = fallback
        explored = 0
        for step in range(horizon):
            children: dict[tuple[tuple[Point, ...], int], Node] = {}
            for node in frontier:
                if time.monotonic() >= deadline:
                    return SearchResult(best, step, explored, "time_budget")
                for action, pos in next_moves(node.body[0]):
                    if motion and len(node.body) > 1 and add(node.body[0], DIRECTIONS[action]) == node.body[1]:
                        continue
                    if pos in blocked or pos in node.body:
                        continue
                    tag, raw_reward = food.get(pos, (0, 0))
                    reward = raw_reward if node.remaining_food & tag else 0
                    next_body = (pos, *node.body) if reward else (pos, *node.body[:-1])
                    food_mask = node.remaining_food ^ tag if reward else node.remaining_food
                    score = node.collected_score + reward_weight * reward
                    if step == 0 and pos in threats:
                        score -= contact_cost
                    exits = sum(q not in blocked and q not in next_body for _, q in next_moves(pos))
                    priority = score + mobility_weight * exits + reward_weight * remaining_value(pos, food_mask)
                    child = Node(next_body, food_mask, score, node.first_move or action, priority)
                    key = next_body, food_mask
                    if key not in children or children[key].priority < priority:
                        children[key] = child
                    explored += 1
            if not children:
                return SearchResult(best, step, explored, "no_path")
            frontier = heapq.nlargest(width, children.values(), key=lambda node: node.priority)
            best = frontier[0].first_move
        return SearchResult(best, horizon, explored, "horizon")
