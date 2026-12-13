"""Пересчёт парных сравнений, проверка стартов и полноты таблиц игроков."""
from collections import Counter
import sys
import statistics as st
from study28 import HERE, candidate
sys.path.insert(0,str(HERE.parent/"customs-27"))
import paired
paired.HERE = HERE


def verify(phase, count):
    matches = paired.read(phase+"-standings")
    starts = paired.read(phase+"-starts")
    keys = ("seed","rotation","entrant") if phase=="stress" else ("seed","rotation")
    def key(row):
        return tuple(row[k] for k in keys)
    assert len(matches) == count * 250
    assert len(set((key(r),r["rank"]) for r in matches)) == len(matches)
    assert len(set((key(r),r["player_id"]) for r in matches)) == len(matches)
    assert set(Counter(key(r) for r in matches).values()) == {250}
    expected = {(key(r), r["player_id"]):r for r in matches if r["source"]=="lineup"}
    assert len(starts) == len(expected)
    for r in starts:
        k = (r["seed"], r["rotation"]) + ((r["strategy"],) if phase=="stress" else ())
        other = expected.pop((k,r["player_id"]))
        assert all(r[f]==other[f] for f in other if f!="entrant")
        assert int(r["invalid_commands"]) == int(r["invalid_orders"]) == 0
    assert not expected
    return sum(int(r["submitted_orders"]) for r in starts)


def main():
    frozen = (HERE/"frozen.txt").read_text(encoding="ascii").strip()
    assert frozen == candidate()
    print("submitted",sum(verify(p,n) for p,n in (("select",24),("control",20),("stress",20))))
    paired.main(("select", "control", "stress"))
    for change in ("scout","fragile","rally"):
        data = [r for r in paired.read("effects") if r["change"]==change]
        assert len(data)==3
        print(change, *(round(st.mean(float(r[k]) for r in data),3)
              for k in ("tournament_points","score","kills","deaths","penalties","distance")))
    for r in paired.read("paired"):
        if r["metric"] in ("score","tournament_points"):
            print(r["phase"],r["metric"], *(r[k] for k in ("wins","ties","mean","median","sd","p")))


if __name__=="__main__":
    main()
