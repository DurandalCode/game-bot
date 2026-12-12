import json, collections, sys


def quant(samples):
    vals = sorted(x for x in samples if x is not None)
    return (
        [round(vals[int((len(vals) - 1) * p)], 2) for p in [0.5, 0.95, 1]]
        if vals
        else []
    )


for rid in sys.argv[2:]:
    rec = {}
    for line in open(sys.argv[1], "rb"):
        if rid.encode() not in line or b'"event":"turn"' not in line:
            continue
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if r["round_id"] == rid:
            rec[r["tick"]] = r
    s = list(rec.values())
    ts = list(rec)
    print(
        rid,
        len(s),
        ts[0],
        ts[-1],
        collections.Counter(x["submission"] for x in s),
        "missing",
        sorted(set(range(1, ts[-1] + 1)) - set(ts)),
    )
    for k in ["planning_ms", "send_ms", "remaining_ms_at_send"]:
        print(k, quant(r.get(k) for r in s))
    a = [r["observation"] for r in s]
    print(
        "size",
        set(tuple(o.get("size", [])) for o in a),
        "squad",
        max(len(o.get("mice", [])) for o in a),
        "speed/boots",
        collections.Counter(
            (m["speed"], m["equipment"]["boots"]) for o in a for m in o.get("mice", [])
        ),
        "immunity",
        max(m["immunityTurns"] for o in a for m in o.get("mice", [])),
    )
    print(
        "traps",
        collections.Counter(str(list(b)) for o in a for b in o.get("traps", [])),
        "events",
        collections.Counter(b["type"] for o in a for b in o.get("trapEvents", [])),
    )
    print(
        "moves",
        collections.Counter(b.get("reason") for o in a for b in o.get("moves", [])),
    )
    print([(m["position"], m["hp"], m["pocket"]) for m in a[-1].get("mice", [])])
