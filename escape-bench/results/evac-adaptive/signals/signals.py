"""Reproduce the Courier2 signal study without modifying the working tree."""
import argparse
import csv
import json
import shutil
import statistics
import subprocess
import sys
import tempfile
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
CASES = [("solo", s) for s in range(79101, 79113)] + [
    (field, s) for field in ("crowd", "server-v2") for s in range(79113, 79121)
]
TRACE = r"""
            if i < k {
                let rr=|q:[i32;2]| ((q[0]-411) as f64).hypot((q[1]-411) as f64).round() as i32;
                let mut radii=a.mice.iter().map(|m|rr(m.position)).collect::<Vec<_>>();
                radii.sort();
                let t=&w.teams[i];
                eprintln!("{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",i,w.turn,t.expedition,
                    t.evacuated,t.coins_delivered,
                    radii.len(),radii.first().unwrap_or(&411),radii.get(1).unwrap_or(&411),
                    a.mice.iter().map(|m|m.pocket.coins).sum::<u32>(),
                    a.mice.iter().map(|m|m.pocket.cheese).sum::<u32>(),
                    a.mice.iter().map(|m|m.hp).sum::<i32>(),
                    a.cells.iter().map(|q|rr(*q)).min().unwrap_or(411),
                    a.moves.iter().map(|m|m.steps).sum::<u32>(),
                    a.moves.iter().filter(|m|m.reason=="wall").count(),
                    a.trap_events.len(),a.enemy.len(),a.coins.len(),
                    a.mice.iter().filter(|m|m.pocket.coins>0).count(),
                    a.moves.iter().filter(|m|m.reason=="collision").count());
            }
"""


def setup(folder):
    for crate in ("escape-bench", "escape-engine", "escape-strategy"):
        dest = folder / crate
        shutil.copytree(ROOT / crate / "src", dest / "src")
        for manifest in (ROOT / crate).glob("Cargo.*"):
            shutil.copyfile(manifest, dest / manifest.name)
    bench = folder / "escape-bench"
    src = bench / "src/bin/arena.rs"
    needle = "            let a = observe(&w, i);\n"
    text = src.read_text(encoding="utf-8")
    if text.count(needle) != 1:
        raise ValueError("Check the place where arena.rs creates an observation")
    src.write_text(text.replace(needle, needle + TRACE), encoding="utf-8")
    subprocess.run(["cargo", "build", "--release", "--offline", "--locked",
                    "--no-default-features", "--bin", "arena", "-j", "3"], cwd=bench, check=True)
    return bench / "target/release" / ("arena.exe" if sys.platform == "win32" else "arena")


def extract(trace, game, field, seed):
    teams = 12 if field == "solo" else 250
    assert (game["size"], game["turns"], game["squad_size"], game["immunity_turns"],
            game["config"]["map_seed"], game["config"]["teams"]) == (823, 900, 7, 8, seed, teams)
    assert len(game["seats"]) == 12 and all(
        p["strategy"] == "courier2" and not p["invalid_commands"] for p in game["seats"])
    groups = defaultdict(list)
    with trace.open() as stream:
        for raw in csv.reader(stream):
            x = list(map(int, raw))
            groups[x[0], x[2]].append(x)
    assert sum(map(len, groups.values())) == 12 * 900
    rows = []
    for (seat, num), g in groups.items():
        if g[0][1] > 300:
            continue
        # The referee's counters label the outcome only, never the predictor.
        nxt = groups.get((seat, num+1))
        total = nxt[0][4] if nxt else game["seats"][seat]["coins_delivered"]
        for age in (30, 50):
            if len(g) <= age or not g[age][5] or g[age][4] != g[0][4]:
                continue
            a = g[age]
            prefix = g[1:age+1]
            rows.append(dict(field=field, seed=seed, seat=seat, expedition=num,
                             start=g[0][1], age=age, alive=a[5], depth=393-a[6],
                             second=393-a[7], coins=a[8], cheese=a[9], hp=a[10],
                             walls=sum(x[13] for x in prefix), traps=sum(x[14] for x in prefix),
                             enemies=sum(x[15] for x in prefix), delivered=total-g[0][4]))
    return rows


def simulate(exe, folder, job):
    field, seed = job
    trace = folder / f"{field}-{seed}.csv"
    with trace.open("w") as err:
        raw = subprocess.check_output([
            str(exe), "--engine", "test-server-7x8", "--map-seed", str(seed),
            "--lineup", "courier2", "--copies", "12", "--teams", "12" if field == "solo" else "250",
            "--population", "crowd" if field == "solo" else field], stderr=err)
    return extract(trace, json.loads(raw), field, seed)


def save(path, rows):
    with path.open("x", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0].keys(), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def summarize(rows):
    for field in ("solo", "crowd", "server-v2"):
        for t in (30, 50):
            data = [x for x in rows if x["field"] == field and x["age"] == t]
            if not data:
                continue
            pos = [x for x in data if x["delivered"]]
            neg = [x for x in data if not x["delivered"]]
            def auc(k):
                return statistics.mean((p[k] > n[k]) + 0.5*(p[k] == n[k]) for p in pos for n in neg)
            print(field, t, {k: round(auc(k), 3) for k in ("depth", "second", "hp", "coins", "traps")})
            for name, criterion in [
                ("all", lambda x: True),
                ("strong", lambda x: x["hp"] >= 500 and x["second"] >= 2*t and x["traps"] <= 4),
                ("weak", lambda x: x["alive"] < 5 or x["depth"] < 1.2*t),
                ("traps7+", lambda x: x["traps"] >= 7),
                ("no coins", lambda x: x["coins"] == 0),
                ("healthy", lambda x: x["hp"] >= 500),
                ("damaged", lambda x: x["hp"] < 400),
                ("health & progress", lambda x: x["hp"] >= 500 and x["second"] >= 1.6*t),
            ]:
                part = [r for r in data if criterion(r)]
                print(name, sum(r["delivered"] > 0 for r in part), "/", len(part),
                      "coins", sum(r["delivered"] for r in part))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", type=Path, help="Re-run all matches into a new CSV")
    args = parser.parse_args()
    if args.run:
        if args.run.exists():
            parser.error("Choose a new output file")
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            binary = setup(directory)
            with ThreadPoolExecutor(max_workers=3) as pool:
                rows = sum(pool.map(lambda j: simulate(binary, directory, j), CASES), [])
            save(args.run, rows)
    else:
        with (HERE / "signals.csv").open(encoding="utf-8") as f:
            rows = [{k: v if k == "field" else int(v) for k, v in r.items()} for r in csv.DictReader(f)]
    summarize(rows)
