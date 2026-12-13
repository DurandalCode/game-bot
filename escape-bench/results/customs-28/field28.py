"""Срез верхних мест. Доставки видны в таблице, алгоритм соперника неизвестен."""
import csv
from pathlib import Path
import runpy
import sys
HERE = Path(__file__).resolve().parent
site = runpy.run_path(str(HERE.parent/"customs-26/gap/leaders.py"))


def main(last):
    data = site["fetch"]()
    rows = []
    for n in range(49,last+1):
        field,pvp = site["table"](data,n)
        t = list(field.values())
        p = [field[name] for name in pvp]
        deliveries = [r for r in t if r["coins"]>0]
        record = dict(round=n,seconds=t[0]["seconds"],teams=len(t),pvp=len(p),delivered=len(deliveries),
                      best_pvp_rank=p[0]["rank"],best_pvp_tour=p[0]["tournament"],
                      best_pvp_points=p[0]["points"],best_delivered=deliveries[0]["points"])
        for k in (3,5,10,20,50):
            top = t[:k]
            record[f"top{k}_threshold"] = top[-1]["points"]
            record[f"top{k}_pvp"] = sum(r["team"] in pvp for r in top)
            record[f"top{k}_deliveries"] = sum(r["coins"]>0 for r in top)
            record[f"top{k}_pvp_tour"] = sum(r["tournament"] for r in top if r["team"] in pvp)
            record[f"top{k}_all_tour"] = sum(r["tournament"] for r in top)
        for k in [10,20]:
            record[f"pvp{k}_points"] = p[k-1]["points"]
            record[f"pvp{k}_rank"] = p[k-1]["rank"]
            record[f"pvp{k}_tour"] = p[k-1]["tournament"]
        rows.append(record)
        print(n,*(record[key] for key in ("best_pvp_rank","best_pvp_points","best_delivered",
              "top3_pvp","top5_pvp","top10_pvp","top20_pvp","top50_pvp","pvp10_tour","pvp20_tour")))
    with (HERE/"field.csv").open("w",encoding="utf8",newline="") as out:
        w=csv.DictWriter(out,fieldnames=rows[0],lineterminator="\n")
        w.writeheader()
        w.writerows(rows)


if __name__=="__main__":
    main(int(sys.argv[1]) if len(sys.argv)>1 else 54)
