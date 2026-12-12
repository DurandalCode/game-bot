"""Read the three experiment tables or replay one series using a temporary Rust build."""
import argparse
import csv
import json
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from statistics import mean, median

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
CASES = {
    "training": (range(79201, 79205), ["trial1", "trial2", "trial3"], 2),
    "holdout": (range(79301, 79309), ["convoy-switch", "convoy-wave", "customs21", "courier2"], 1),
    "health": (range(79401, 79409), ["trial3", "trial4"], 3),
}
FIELDS = ("seat", "strategy", "score", "tournament_points", "rank", "coins_delivered",
          "evacuated", "kills", "deaths", "recalled", "expeditions", "penalties", "invalid_commands")
COUNTS = ("attempts", "committed", "returned", "early")


def jobs(case):
    seeds, names, copies = CASES[case]
    return [(s, r, names, copies) for s in seeds for r in range(len(names))]


def extract(raw, job):
    seed, rotation, names, copies = job
    g = json.loads(raw)
    c = g["config"]
    size = len(names) * copies
    if (g["engine"], c["map_seed"], c["rotation"], c["lineup"], c["copies"], c["teams"],
            g["size"], g["turns"], g["squad_size"], g["immunity_turns"], c["population"],
            len(g["field"]), g["rivals"]["teams"]) != (
            "test-server-7x8", seed, rotation, names, copies, 250, 823, 900, 7, 8, "server-v2", 18, 232-size):
        raise ValueError(f"Unexpected match setup for {seed}/{rotation}")
    seats = g["seats"]
    if sorted(p["seat"] for p in seats) != list(range(size)) or any(
            p["strategy"] != names[(p["seat"] + rotation) % len(names)]
            or p["invalid_commands"] for p in seats):
        raise ValueError(f"Invalid rotation or commands for {seed}/{rotation}")
    return [dict(seed=seed, rotation=rotation, **{k: p[k] for k in FIELDS},
                 **{k: p.get("probes", {}).get(k, 0) for k in COUNTS}) for p in seats]


def build(folder, case):
    for crate in ("escape-bench", "escape-engine", "escape-strategy"):
        dest = folder / crate
        shutil.copytree(ROOT / crate / "src", dest / "src")
        for manifest in (ROOT / crate).glob("Cargo.*"):
            shutil.copyfile(manifest, dest / manifest.name)
    if case != "holdout":
        subprocess.run(["git", "apply", str(HERE / "trials.patch")], cwd=folder, check=True)
    bench = folder / "escape-bench"
    subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "arena"],
                   cwd=bench, check=True)
    return bench / "target/release" / ("arena.exe" if sys.platform == "win32" else "arena")


def run(exe, job):
    seed, rotation, names, copies = job
    raw = subprocess.check_output([
        str(exe), "--engine", "test-server-7x8", "--map-seed", str(seed),
        "--teams", "250", "--lineup", ",".join(names), "--copies", str(copies),
        "--population", "server-v2", "--rotation", str(rotation)])
    return extract(raw, job)


def save(path, rows):
    with path.open("x", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, ("seed", "rotation", *FIELDS, *COUNTS), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def summarize(case, rows):
    seeds, names, copies = CASES[case]
    slots = range(len(names)*copies)
    keys = {(s, i, name) for s in seeds for i in slots for name in names}
    entries = {(int(r["seed"]), int(r["seat"]), r["strategy"]): r for r in rows}
    if set(entries) != keys or len(rows) != len(keys):
        raise ValueError("Missing or repeated starts")
    print(case)
    for name in names:
        group = [r for r in rows if r["strategy"] == name]
        scores = [int(r["score"]) for r in group]
        points = [int(r["tournament_points"]) for r in group]
        print(name, len(group), "score", round(mean(scores), 2), "median", median(scores),
              "points", round(mean(points), 2), "unranked", points.count(0),
              "top3", sum(int(r["rank"]) <= 3 for r in group),
              "deliveries", sum(int(r["coins_delivered"]) > 0 for r in group),
              "coins", sum(int(r["coins_delivered"]) for r in group),
              "probes", [sum(int(r[k]) for r in group) for k in COUNTS])
    if case != "training":
        for rival in names[1:]:
            diff = [sum(int(entries[s, i, names[0]]["tournament_points"]) -
                        int(entries[s, i, rival]["tournament_points"]) for i in slots) for s in seeds]
            print(names[0], "vs", rival, "points delta by map", diff,
                  "maps ahead", sum(d > 0 for d in diff), "tied", diff.count(0))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES, default="holdout")
    parser.add_argument("--run", type=Path, help="run selected series into a new CSV")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    if args.run:
        if args.run.exists() or args.jobs < 1:
            parser.error("Choose a new file and a positive worker count")
        with tempfile.TemporaryDirectory() as folder:
            exe = build(Path(folder), args.case)
            with ThreadPoolExecutor(args.jobs) as pool:
                rows = sum(pool.map(lambda job: run(exe, job), jobs(args.case)), [])
        save(args.run, rows)
    else:
        with (HERE / f"{args.case}.csv").open(encoding="utf-8") as f:
            rows = list(csv.DictReader(f))
    summarize(args.case, rows)
