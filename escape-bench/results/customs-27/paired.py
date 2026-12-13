"""Сопоставление карт и контроль точности сводок испытаний 2.7."""
from pathlib import Path
import csv
from itertools import product
import statistics as st

HERE = Path(__file__).resolve().parent


def read(name):
    with (HERE / (name + ".csv")).open(encoding="utf8") as f:
        return list(csv.DictReader(f))


def main(phases=("combine", "control", "stress")):
    frozen = (HERE / "frozen.txt").read_text(encoding="ascii").strip()
    hashes = {read(f"{p}-build")[0]["sha256"] for p in phases}
    assert len(hashes) == 1
    results = []
    for phase in ("control", "stress"):
        rows = read(phase + "-pairs")
        assert len({r["seed"] for r in rows}) == len(rows) == 10
        a, b = read(phase + "-models")
        assert (a["strategy"], b["strategy"]) == ("customs26", frozen)
        for key in ("tournament_points", "score", "kills", "deaths", "penalties", "recalled", "distance"):
            v = [float(r[key]) for r in rows]
            avg, sd = st.mean(v), st.stdev(v)
            assert abs(float(b[key]) - float(a[key]) - avg) < .0011
            d = 2.262 * sd / len(v) ** .5
            z = [round(x * (12 if phase == "control" else 1)) for x in v]
            extreme = sum(abs(sum(x*s for x,s in zip(z, signs))) >= abs(sum(z))
                          for signs in product([-1,1],repeat=len(z)))
            r = dict(phase=phase, metric=key, wins=sum(x>0 for x in v), ties=v.count(0),
                     mean=avg, median=st.median(v), sd=sd, lo=min(v), hi=max(v),
                     ci_low=avg-d, ci_high=avg+d, p=extreme/2**len(z))
            results.append({k:round(x,6) if isinstance(x, float) else x for k,x in r.items()})
    with (HERE / "paired.csv").open("w", encoding="utf8", newline="") as f:
        w = csv.DictWriter(f, fieldnames=results[0], lineterminator="\n")
        w.writeheader()
        w.writerows(results)


if __name__ == "__main__":
    main()
