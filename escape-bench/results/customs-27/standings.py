"""Сверка публичного табло и назначений политик. Сохраняет только сводные строки."""
import csv
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "customs-26"))
import live_results as live


def main(last):
    # Reuse a single read of the public leaderboard for both comparisons.
    data = live.site["fetch"]()
    live.HERE = HERE
    live.site["fetch"] = lambda: data
    live.main(last)
    tabs = {n: live.site["table"](data, n) for n in range(49, last + 1)}
    stable = set.intersection(*(set(tabs[n][1][:20]) for n in (49, 50, 51))) - {live.US}
    rows = []
    for n in range(51, last + 1):
        field, pvp = tabs[n]
        us = field[live.US]
        for name in sorted(stable | {live.US, "RapiraCloud"}):
            if name not in field:
                continue
            r = field[name]
            same = name in pvp and live.site["near"](field, name)
            def rate(key):
                return round(1000 * r[key] / r["distance"], 3) if r["distance"] else None
            rows.append(dict(**r, regular=int(name in stable), similar=int(same),
                             delta=r["points"] - us["points"],
                             kills_per_1000=rate("kills"), deaths_per_1000=rate("deaths")))
    with (HERE / "peers.csv").open("w", encoding="utf8", newline="") as f:
        out = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        out.writeheader()
        out.writerows(rows)


if __name__ == "__main__":
    main(int(sys.argv[1]) if len(sys.argv) > 1 else 53)
