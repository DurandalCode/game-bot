import ast, csv, collections, json, sys
from pathlib import Path


def compare(base, shadow):
    choices = {}
    for l in Path(shadow).read_text(encoding="utf-8-sig").splitlines():
        if l.startswith("PILOT "):
            _, t, i, p = l.split(" ", 3)
            choices[int(t), int(i)] = list(map(tuple, json.loads(p)))
    assert choices
    counts = collections.Counter()
    for r in csv.DictReader(open(Path(base) / "hazards.csv", encoding="utf8")):
        t = int(r["t"])
        p = ast.literal_eval(r["position"])
        key = t, int(r["slot"])
        # An alternative route on this turn cannot change its origin.
        if key not in choices or int(r["step"]) == 0:
            continue
        proposed = choices[key]
        if r["prior_hit"] == "50" and int(r["last_hit"]) >= 5:
            kind = "repeat50"
        elif r["kind"] == "fatal":
            kind = "otherfatal"
        else:
            continue
        counts[kind, "total"] += 1
        counts[kind, "fatal"] += int(r["kind"] == "fatal")
        counts[
            kind, "same" if p in proposed else "reroute" if proposed else "wait"
        ] += 1
        if p not in proposed and r["kind"] == "fatal":
            counts[kind, "changed_fatal"] += 1
            counts[kind, "load"] += int(r["load"])
    print(base, counts)


if __name__ == "__main__":
    compare(sys.argv[1], sys.argv[2])
