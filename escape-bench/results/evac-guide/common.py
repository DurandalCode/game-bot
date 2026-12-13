"""Pair only within a map. Pool the three policies present in every field."""
from collections import Counter
from statistics import mean

from guide import ARMS, EXTRA, HERE, PHASES, league, read, verify_cargo

COMMON = ("customs24", "tide-trace", "tide-screen")


def pooled():
    games = []
    loads = []
    seeds = []
    for name, block in {**PHASES, **EXTRA}.items():
        arms = ARMS if name in PHASES else (*COMMON, "tide-" + name)
        rows = read(HERE / f"{name}.csv")
        detail = read(HERE / f"{name}-loads.csv")
        league.verify(rows, league.Schedule(block, arms, 12 // len(arms)))
        verify_cargo(rows, detail)
        assert not any(int(r["invalid_commands"]) for r in rows)
        games.extend(rows)
        loads.extend(detail)
        seeds.extend(block)
    assert len(set(seeds)) == len(seeds)
    print("maps", len(seeds), "games", len(games) // 12)
    means = {}
    for arm in COMMON:
        group = [r for r in games if r["strategy"] == arm]
        assert len(group) == 12 * len(seeds)
        per_seed = [mean(int(r["tournament_points"]) for r in group if int(r["seed"]) == s)
                    for s in seeds]
        print(arm, len(group), "points", round(mean(per_seed), 3),
              "zero", sum(int(r["tournament_points"]) == 0 for r in group),
              "first", sum(int(r["rank"]) == 1 for r in group),
              "paid", sum(int(r["coins_delivered"]) > 0 for r in group))
        cargo = Counter()
        for row in loads:
            if row["strategy"] == arm:
                cargo[row["outcome"]] += int(row["coins"])
        print("  cargo", dict(cargo))
        if arm == "tide-screen":
            print("  probes, followed, shortened",
                  *(sum(int(r[k]) for r in group) for k in ("probes", "followed", "shortened")))
        for ref, baseline in means.items():
            delta = [a-b for a,b in zip(per_seed, baseline)]
            print("  vs", ref, "mean CI wins ties", *(round(x,3) for x in league.paired(delta)))
        means[arm] = per_seed


if __name__ == "__main__":
    pooled()
