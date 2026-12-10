"""Single game executor for all Canals variants."""
from collections import Counter
from dataclasses import dataclass

from .arena import HOLD, MAX_INTEGRITY, MAX_RELAYS, SERVICE_COST, DISRUPT_COST, neighbors

MODELS = {
    "meta-sol": "gpt-6.2-sol", "meta-terra": "gpt-6.1-terra", "meta-luna": "gpt-6-luna",
}
LEGACY = {
    "canals-orchard": ("hunter", "orchard", {"harvest": 1.65, "room": .25}),
    "canals-sentry": ("cautious", "sentry", {"service": 2.0, "reserve": 1.2, "disrupt": .2}),
    "canals-raider": ("interceptor", "raider", {"disrupt": 3.4, "room": .9}),
    "canals-survey": ("scout", "survey", {"room": 2.1, "harvest": .75}),
    "canals-ledger": ("search", "ledger", {"room": 1.6, "service": 1.25}),
    "canals-tuner": ("adaptive", "tuner", {"reserve": 1.05}),
}
META = ["meta-fixed", "meta-rust", *MODELS]
NAMES = [*META, *LEGACY]


@dataclass
class Contract:
    field: str = "sites"
    revision: int = 1

    def parse(self, view, player, land):
        if self.field in view:
            field = self.field
        else:
            field = {"sites": "relays", "relays": "sites"}[self.field]
        records = view[field]
        if not isinstance(records, list):
            raise ValueError("relay collection must be an array")
        relays = {}
        home = tuple(view["home"])
        for relay in records:
            point = tuple(relay["at"])
            if (point in relays or point not in land or type(relay["owner"]) is not str
                    or type(relay["integrity"]) is not int or not 1 <= relay["integrity"] <= MAX_INTEGRITY
                    or type(relay["home"]) is not bool):
                raise ValueError("invalid or duplicate relay record")
            relays[point] = relay
        if home not in relays or relays[home]["owner"] != player or not relays[home]["home"]:
            raise ValueError("local home identity must survive contract change")
        if field == self.field:
            return relays, None
        previous = self.field
        self.field = field
        self.revision += 1
        return relays, {
            "from": previous, "to": field, "revision": self.revision,
            "validation": "unique legal relay coordinates, record types, and unchanged owned home",
        }


def candidates(name, view, land, relays, strategy):
    cost = strategy["estimates"]["link_cost"]
    values = strategy["estimates"]
    weights = strategy["weights"]
    charge = view["charge"]
    own = {p for p, r in relays.items() if r["owner"] == name}
    frontage = Counter(adjacent for point in own for adjacent in neighbors(point) if adjacent in land)
    result = [dict(plan=HOLD, utility=0.)]
    for point in sorted(set(frontage) - {tuple(view["home"])}):
        cell, wear, phase = land[point]
        worth = values[f"{cell}_yield"]
        occupied = relays.get(point)
        room = sum(p in land and p not in relays for p in neighbors(point))
        if occupied is None and len(own) < MAX_RELAYS and charge >= cost:
            utility = (weights["harvest"] * worth + weights["room"] * room
                       + .3 * frontage[point] + .1 * wear - weights["reserve"] * cost / 2)
            result.append(dict(plan={"action": "link", "at": list(point)}, utility=utility))
        if occupied is None or occupied["home"]:
            continue
        integrity = occupied["integrity"]
        damage_now = 2 if (view["tick"] + phase) % wear == 0 else 0
        if occupied["owner"] == name and integrity < MAX_INTEGRITY and charge >= SERVICE_COST:
            links = sum(other in own for other in neighbors(point))
            risk = (MAX_INTEGRITY - integrity) / MAX_INTEGRITY
            utility = weights["service"] * risk * (worth + links * 2.0 + damage_now)
            result.append(dict(plan={"action": "service", "at": list(point)}, utility=utility))
        if occupied["owner"] != name and charge >= DISRUPT_COST:
            utility = weights["disrupt"] * ((5 + damage_now) / integrity) * (worth + room * .35)
            result.append(dict(plan={"action": "disrupt", "at": list(point)}, utility=utility))
    return sorted(result, key=lambda row: row["utility"], reverse=True)
