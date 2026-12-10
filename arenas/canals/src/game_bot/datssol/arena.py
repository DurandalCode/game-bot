"""Canals is an original shared-map resource game for the transfer experiment."""
from collections import Counter
from copy import deepcopy
from dataclasses import dataclass
from random import Random

WIDTH, HEIGHT = 24, 18
MAX_INTEGRITY, MAX_CHARGE, MAX_RELAYS = 10, 18, 9
SERVICE_COST, DISRUPT_COST = 2, 3
HOLD = {"action": "hold", "at": None}
BASE_RULES = {"clay_yield": 5, "chalk_yield": 2, "link_cost": 4}
POINTS = [(x, y) for y in range(HEIGHT) for x in range(WIDTH)]


def neighbors(point):
    x, y = point
    return ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1))


@dataclass
class Relay:
    owner: str
    hp: int
    home: bool = False


class Arena:
    def __init__(self, seed, names, turns, *, shifts=True, smoke=False):
        self.seed, self.names, self.turns, self.tick = seed, names, turns, 0
        self.rules = BASE_RULES.copy()
        random = Random(seed)
        self.land = {
            point: (random.choice(("clay", "chalk")), random.choice((3, 4, 5, 6)), random.randrange(12))
            for point in POINTS if random.random() >= .11
        }
        seats = [(x, y) for y in (2, 8, 15) for x in (2, 8, 15, 21)]
        Random(913).shuffle(seats)
        seats = seats[:len(names)]
        offset = (seed - 101) % len(names)
        self.home = {name: seats[(i + offset) % len(seats)] for i, name in enumerate(names)}
        for point in self.home.values():
            self.land[point] = ("clay", 6, 0)
            for neighbor in neighbors(point):
                self.land.setdefault(neighbor, ("chalk", 4, 0))
        self.relays = {point: Relay(name, MAX_INTEGRITY, True) for name, point in self.home.items()}
        self.charge = dict.fromkeys(names, 10)
        self.points = dict.fromkeys(names, 0)
        self.ledger = {name: [] for name in names}
        self.openings = {}
        self.contract = 1
        self.schedule = {}
        if shifts:
            shift_rng = Random(seed ^ 381)
            first, second, contract, final = (4, 10, 15, 23) if smoke else (
                32 + shift_rng.randint(-3, 3), 78 + shift_rng.randint(-3, 3),
                100 + shift_rng.randint(-2, 2), 128 + shift_rng.randint(-3, 3),
            )
            self.schedule = {
                first: {"clay_yield": 1, "chalk_yield": 7},
                second: {"link_cost": 7},
                contract: {"contract": 2},
                final: {"clay_yield": 8, "chalk_yield": 2},
            }

    def start_tick(self, tick):
        self.tick = tick
        for key, value in self.schedule.get(tick, {}).items():
            if key == "contract":
                self.contract = value
            else:
                self.rules[key] = value

    def snapshot(self, name):
        return {
            "home": self.home[name], "tick": self.tick, "charge": self.charge[name],
            "ledger": self.ledger[name], "points": self.points[name],
            ("sites" if self.contract == 1 else "relays"): [
                {"at": point, "owner": relay.owner, "integrity": relay.hp, "home": relay.home}
                for point, relay in self.relays.items()
            ],
        }

    def terrain(self):
        return [[*point, *attributes] for point, attributes in self.land.items()]

    def validate(self, name, plan):
        if not isinstance(plan, dict) or set(plan) != {"action", "at"}:
            return False
        action, at = plan["action"], plan["at"]
        if action == "hold":
            return at is None
        if not isinstance(at, list) or len(at) != 2 or any(type(n) is not int for n in at):
            return False
        point = tuple(at)
        relay = self.relays.get(point)
        if action == "service":
            return bool(relay and relay.owner == name and not relay.home and relay.hp < MAX_INTEGRITY
                        and self.charge[name] >= SERVICE_COST)
        adjacent = any(self.relays.get(p) and self.relays[p].owner == name for p in neighbors(point))
        if action == "link":
            return (point in self.land and relay is None and adjacent
                    and sum(item.owner == name for item in self.relays.values()) < MAX_RELAYS)
        if action == "disrupt":
            return bool(adjacent and relay and relay.owner != name and not relay.home
                        and self.charge[name] >= DISRUPT_COST)
        return False

    def settle(self, plans):
        for name in self.names:
            self.ledger[name] = []
        proposed = Counter(tuple(plan["at"]) for plan in plans.values() if plan["action"] == "link")
        damage = Counter()
        for name, plan in plans.items():
            action = plan["action"]
            if action == "hold":
                continue
            point = tuple(plan["at"])
            if action == "link":
                if self.charge[name] < self.rules["link_cost"]:
                    self.ledger[name].append({"key": "link_refused", "value": self.charge[name]})
                elif proposed[point] == 1:
                    self.charge[name] -= self.rules["link_cost"]
                    self.relays[point] = Relay(name, MAX_INTEGRITY)
                    self.ledger[name].append({"key": "link_cost", "value": self.rules["link_cost"]})
                else:
                    self.ledger[name].append({"key": "link_contested", "value": 1})
            elif action == "service":
                self.charge[name] -= SERVICE_COST
                self.relays[point].hp = min(MAX_INTEGRITY, self.relays[point].hp + 5)
            elif action == "disrupt":
                self.charge[name] -= DISRUPT_COST
                damage[point] += 5

        for point, relay in list(self.relays.items()):
            if relay.home:
                continue
            _, interval, phase = self.land[point]
            relay.hp -= damage[point] + ((self.tick + phase) % interval == 0) * 2
            if relay.hp <= 0:
                del self.relays[point]

        for name, home in self.home.items():
            seen, queue, harvest = {home}, [home], set()
            for point in queue:
                kind = self.land[point][0]
                harvest.add(kind)
                self.points[name] += self.rules[f"{kind}_yield"]
                for other in neighbors(point):
                    if other not in seen and other in self.relays and self.relays[other].owner == name:
                        seen.add(other)
                        queue.append(other)
            for point, relay in list(self.relays.items()):
                if relay.owner == name and point not in seen:
                    del self.relays[point]
            self.charge[name] = min(MAX_CHARGE, self.charge[name] + 2 + len(seen) // 4)
            self.ledger[name].extend({"key": f"{kind}_yield", "value": self.rules[f"{kind}_yield"]}
                                     for kind in sorted(harvest))
        for name, entries in self.ledger.items():
            for n, entry in enumerate(entries):
                entry.update(id=f"{self.tick}:{n}", tick=self.tick)

    def fork(self):
        fork = self.__class__.__new__(self.__class__)
        fork.__dict__ = self.__dict__.copy()
        fork.rules = self.rules.copy()
        fork.relays = deepcopy(self.relays)
        fork.charge, fork.points = self.charge.copy(), self.points.copy()
        fork.ledger = {name: [] for name in self.names}
        return fork
