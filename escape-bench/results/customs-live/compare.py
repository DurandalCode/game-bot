"""Summarize by map and compare policies starting at the same seat."""
import json
from pathlib import Path
from statistics import mean

HERE = Path(__file__).resolve().parent
for seeds, names in [
    ([9231, 9232], ["Customs2", "Safe", "Duo", "Both"]),
    ([9233, 9234], ["Customs2", "Memory"]),
    ([9235, 9236], ["Customs2", "Combined"]),
]:
    by_seat = {}
    for seed in seeds:
        for rot in range(len(names)):
            match = json.loads((HERE / f"{seed}-{rot}.json").read_text())
            assert (match["seed"], match["turns"], match["teams"], match["size"]) == (seed, 900, 101, 823)
            assert match["aggression"] == (0.3 if seed % 2 else 0.6)
            assert len(match["players"]) == 20
            for p in match["players"]:
                assert p["policy"] == names[(p["seat"]+rot) % len(names)]
                assert p["invalid"] == 0
                by_seat.setdefault((seed, p["seat"]), {})[p["policy"]] = p
    assert len(by_seat) == 40
    for name in names:
        pairs = [(r[name],r["Customs2"]) for r in by_seat.values()]
        avg = {k: round(mean(p[k] for p, _ in pairs), 3) for k in ("score", "kills", "lost", "penalties", "dashes", "recalls")}
        scores = [mean(r[name]["score"] for (s,_),r in by_seat.items() if seed == s) for seed in seeds]
        delta = [p["score"]-b["score"] for p,b in pairs]
        print(name, scores, avg, "delta", mean(delta), "W/D/L", sum(d>0 for d in delta),delta.count(0),sum(d<0 for d in delta))
