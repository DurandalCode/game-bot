"""Generate the immutable match assignments without looking at match outcomes."""
import json
import random
from pathlib import Path

OUT = Path(__file__).resolve().parent
candidates = sorted("""
    v2 adaptive opportunist relay courier-trail exit-queue hit-and-loot score-risk
    customs teleport-scout navigator-v0 navigator-v1 navigator-v3 navigator-v4
    expedition expedition-global free-scout raider
    swarm pairs fan_in convoy speedrun pirates scavengers hybrid
""".split())
rng = random.Random(20261211)
seeds = rng.sample(range(2**40, 2**41), 12)
draw = candidates.copy()
rng.shuffle(draw)
# Exactly 20 rotating candidate seats per map. A team never occupies two of
# those seats on the same map.
selection = []
for seed, names in zip(seeds, [draw[:20], draw[:14] + draw[20:]]):
    rng.shuffle(names)
    for i in range(0, 20, 4):
        rotating = ["surveyor", *names[i:i + 4]]
        fixed = [
            next(n for n in group if n not in rotating)
            for group in [("pairs", "swarm", "convoy"), ("raider", "pirates", "hit-and-loot")]
        ]
        selection.append(dict(id=f"S{len(selection)+1:02d}", seed=seed, rotating=rotating, fixed=fixed))
assert len(candidates) == 26 and len(selection) == 10
pools = {
    # First three available are rotated, the next two keep their seats.
    "эвакуация": ["exit-queue", "v2", "adaptive", "score-risk", "pairs", "free-scout"],
    "агрессия": ["customs", "hit-and-loot", "opportunist", "raider", "pirates", "pairs"],
    "смешанный": ["exit-queue", "score-risk", "opportunist", "raider", "pairs", "relay"],
}
patterns = ["эвакуация", "агрессия", "смешанный"] * 3 + ["эвакуация"]
final = [
    dict(id=f"F{i+1:02d}", seed=seed, rivals=label)
    for i, (seed, label) in enumerate(zip(seeds[2:], patterns))
]
design = dict(workers=8, rotations=list(range(5)), incumbent="surveyor", candidates=candidates,
              selection=selection, final=final, rival_pools=pools, bootstrap_seed=129223,
              bootstrap_replicates=100_000)
with (OUT / "design.json").open("x") as f:
    json.dump(design, f, ensure_ascii=False, indent=2)
    f.write("\n")
