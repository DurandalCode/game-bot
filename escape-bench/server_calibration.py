#!/usr/bin/env python3
"""Measure the test server and the local test-server profile the same way.

    python3 server_calibration.py server [--raw R] [--bot B] [--out DIR]
    python3 server_calibration.py sim --out DIR JOURNAL.raw.jsonl ...
    python3 server_calibration.py compare --out DIR
    python3 server_calibration.py extract --out DIR [ROUND ...]

`extract` writes the raw lines of the given rounds (default: the held-out
ones), cut at the end of the surveyor run, one file per round, for
`escape shadow --profile test-server DIR/ROUND.raw.jsonl`.

`server` splits the live raw journal by roundId, classifies each round
(complete / held out / incomplete with the reason), and measures every round.
`sim` measures journals written by `server_profile --journal`. Both use the
same functions, so a number in the comparison means the same thing on both
sides. `compare` writes comparison.md from server.json and sim.json.

Only own observations are used: what /api/arena returned and what we sent.
"""
import argparse
import collections
import json
import math
import os
import statistics
import sys

ROOT = os.path.dirname(os.path.abspath(__file__))
LIVE = os.path.join(ROOT, "..", ".game-bot", "surveyor-test", "matches")
RAW = os.path.join(LIVE, "datsescape-surveyor-test.raw.jsonl")
BOT = os.path.join(LIVE, "datsescape-surveyor-test.jsonl")

# The surveyor run ends here: at this time the same journal was resumed by
# another bot with policy "pack" (bot journal event "resumed", pid 68339).
# Everything at or after it is not surveyor and is ignored.
SURVEYOR_END_TS = 1797025294.99

# Fixed before the profile was fitted. Complete rounds: every turn 1..~898
# recorded, no gap over 3 turns, after the adapter fix. Three whole rounds are
# held out (one 911 map, two 823 maps) and are not used to fit anything.
HOLDOUT = ["18513-cb8b3a", "18519-9cf716", "18523-410818"]
INCOMPLETE = {
    "18511-3736ab": "old adapter until turn 574: frames with coins were not parsed and the turn was skipped; first frame at turn 66",
    "18514-3dbb93": "round restarted after turn 53 (new roundId 18514-4d0d4b)",
    "18514-4d0d4b": "API outage: no successful /api/arena for 535 turns (about 13 minutes)",
    "18520-f50846": "round restarted after turn 177 (new roundId 18520-fa89b5)",
    "18520-fa89b5": "record ends at turn 714",
    "18524-5ae1a4": "record ends at turn 634 (bot stopped)",
}


def load_frames(path, rounds=None, until=None):
    """roundId -> list of (arena, command sent for that frame or None)."""
    frames = collections.defaultdict(list)
    last = None
    with open(path) as f:
        for line in f:
            r = json.loads(line)
            if until is not None and isinstance(r.get("ts"), (int, float)) and r["ts"] >= until:
                break
            if r.get("method") == "GET" and r.get("path") == "/api/arena" and r.get("status") == 200:
                try:
                    a = json.loads(r["response"])
                except (TypeError, ValueError):
                    continue
                rid = a.get("roundId")
                if rounds is not None and rid not in rounds:
                    last = None
                    continue
                frames[rid].append([a, None])
                last = frames[rid][-1]
            elif r.get("method") == "POST" and last is not None and r.get("status") == 200:
                try:
                    body = json.loads(r.get("request") or "null")
                    reply = json.loads(r.get("response") or "{}")
                except ValueError:
                    continue
                if body and not reply.get("errors") and body.get("turnNo", last[0]["turnNo"]) == last[0]["turnNo"]:
                    last[1] = body
    return frames


def submissions(path, until=None):
    out = collections.defaultdict(collections.Counter)
    if not path or not os.path.exists(path):
        return out
    with open(path) as f:
        for line in f:
            r = json.loads(line)
            if until is not None and r.get("ts", 0) >= until:
                break
            if r.get("event") == "turn":
                s = r.get("submission")
                out[r.get("round_id")][s if isinstance(s, str) else (s or {}).get("status", "?")] += 1
    return out


def med(xs):
    return statistics.median(xs) if xs else None


def mean(xs):
    return sum(xs) / len(xs) if xs else None


def measure(frames):
    """All metrics of one round from own frames and own commands."""
    arenas = [a for a, _ in frames]
    turns = sorted(a["turnNo"] for a in arenas)
    gaps = [b - a - 1 for a, b in zip(turns, turns[1:]) if b - a > 1]
    size = next((a["size"][0] for a in arenas if a.get("size")), None)
    if size is None:  # rounds before the server sent `size`
        far = max((max(c) for a in arenas for c in a.get("walls", [])), default=0)
        size = 911 if far > 830 else 823
    half = (size - 1) / 2
    c = (half, half)
    rim = 0.935 * half  # radius 385 on the 823 map: the ring and the rooms

    def r_of(p):
        return math.hypot(p[0] - c[0], p[1] - c[1])

    m = {"frames": len(arenas), "first_turn": turns[0], "last_turn": turns[-1], "gaps": len(gaps),
         "missing_turns": sum(gaps), "max_gap": max(gaps, default=0), "size": size}

    # ---- expeditions, squads, deaths
    exps = []
    cur = None
    prev = {}
    prev_turn = None
    cmd_prev = None
    rejected_doors = []
    hits_out = turns_out = 0
    causes = collections.Counter()
    evac_turns = []
    for a, cmd in frames:
        t = a["turnNo"]
        mice = {x["id"]: x for x in a.get("mice") or []}
        consecutive = prev_turn is not None and t == prev_turn + 1
        moves = {x["mouseId"]: x for x in a.get("moves") or []}
        if mice and not prev:
            cur = {"start": t, "n": len(mice), "inside": {i: True for i in mice}, "left_at": {}, "minr": 1e9,
                   "r0": r_of((sum(x["position"][0] for x in mice.values()) / len(mice), sum(x["position"][1] for x in mice.values()) / len(mice))),
                   "cells": set(tuple(x["position"]) for x in mice.values()), "deaths": collections.Counter(), "evacuated": 0}
            exps.append(cur)
        if cur is not None:
            for i, x in mice.items():
                cur["minr"] = min(cur["minr"], r_of(x["position"]))
                if cur["inside"].get(i) and x["immunityTurns"] > 0:
                    cur["inside"][i] = False
                    cur["left_at"][i] = t - cur["start"]
                if cur["inside"].get(i) and t - cur["start"] < 15:
                    cur["cells"].add(tuple(x["position"]))
                if i in prev and consecutive:
                    drop = prev[i]["hp"] - x["hp"]
                    outside = not cur["inside"].get(i, True)
                    turns_out += outside
                    if drop in (20, 30, 50) and outside:
                        hits_out += 1
            if consecutive:
                for i, x in prev.items():
                    if i in mice:
                        continue
                    mv = moves.get(i)
                    if mv and not mv.get("alive", True) and mv.get("completed") and not mv.get("reason"):
                        cause = "evacuated"
                        cur["evacuated"] += 1
                        evac_turns.append(t)
                    elif cur["inside"].get(i, True) and x["hp"] <= 10:
                        cause = "spawn_delay"
                    elif mv and mv.get("reason") == "trap":
                        cause = "trap_or_ball"
                    elif mv and mv.get("reason") == "spawn" and x["hp"] <= 10:
                        cause = "spawn_delay"
                    else:
                        cause = "hit_or_unseen"
                    causes[cause] += 1
                    cur["deaths"][cause] += 1
            cur["end"] = t if mice else cur.get("end", t)
        # doors of foreign rooms: the first room cell of a refused path
        if cmd_prev and consecutive:
            orders = {o["id"]: o for o in cmd_prev.get("mice", [])}
            for i, mv in moves.items():
                o = orders.get(i)
                if mv.get("reason") == "spawn" and o and o.get("path") and len(o["path"]) > mv["steps"]:
                    rejected_doors.append(r_of(o["path"][mv["steps"]]))
        prev = mice
        prev_turn = t
        cmd_prev = cmd
    starts = [e for e in exps if e["start"] > turns[0] or turns[0] <= 1]
    mice_n = sum(e["n"] for e in starts)
    left = sum(len(e["left_at"]) for e in starts)
    bbox = collections.Counter()
    for e in starts:
        xs = [p[0] for p in e["cells"]]
        ys = [p[1] for p in e["cells"]]
        bbox[tuple(sorted((max(xs) - min(xs) + 1, max(ys) - min(ys) + 1)))] += 1
    deaths = sum(causes.values())
    m.update({
        "expeditions": len(starts),
        "squad_sizes": dict(collections.Counter(e["n"] for e in starts)),
        "squad_start_radius_rel": med([e["r0"] / half for e in starts]),
        "squad_extent_mode": "x".join(map(str, bbox.most_common(1)[0][0])) if bbox else None,
        "squad_extent_3x5_share": (bbox[(3, 5)] / sum(bbox.values())) if bbox else None,
        "expedition_turns_median": med([e["end"] - e["start"] + 1 for e in starts if "end" in e]),
        "share_mice_leaving_room": left / mice_n if mice_n else None,
        "leave_turn_median": med([v for e in starts for v in e["left_at"].values()]),
        "deaths": deaths,
        "death_causes": dict(causes),
        "share_deaths_spawn_delay": causes["spawn_delay"] / deaths if deaths else None,
        "hits_per_100_mouse_turns_outside": 100 * hits_out / turns_out if turns_out else None,
        "mouse_turns_outside": turns_out,
        "evacuations": len(evac_turns),
        "first_evacuation_turn": min(evac_turns) if evac_turns else None,
        "closest_to_centre_rel": min((e["minr"] for e in starts), default=None) and min(e["minr"] for e in starts) / half,
        "foreign_door_radius_median": med(rejected_doors),
        "foreign_door_radius_rel": med(rejected_doors) / half if rejected_doors else None,
    })

    # ---- what we saw
    seen, walls = set(), set()
    coins, cheese = set(), set()
    vis_per_mouse = []
    enemy_band = collections.Counter()
    cell_band = collections.Counter()
    balls_in = cells_in = 0
    teams = set()
    enemies_per_frame = []

    def band(r):
        return "rim" if r >= rim else ("mid" if r >= 0.85 * half else "inner")

    for a in arenas:
        cells = a.get("cells") or []
        ws = a.get("walls") or []
        seen.update(map(tuple, cells))
        walls.update(map(tuple, ws))
        for p in a.get("coins") or []:
            coins.add(tuple(p[:2]))
        for p in a.get("cheese") or []:
            cheese.add(tuple(p[:2]))
        own = a.get("mice") or []
        if not own:
            continue
        out = [x for x in own if x["immunityTurns"] > 0 or r_of(x["position"]) < rim - 2]
        vis_per_mouse.append((len(cells) + len(ws)) / len(own))
        enemies_per_frame.append(len(a.get("enemy") or []))
        for p in cells:
            b = band(r_of(p))
            cell_band[b] += 1
            if b != "rim":
                cells_in += 1
        for e in a.get("enemy") or []:
            enemy_band[band(r_of(e["position"]))] += 1
            teams.add(e.get("teamId"))
        for tr in a.get("traps") or []:
            if tr.get("type") == "ball" and band(r_of(tr["position"])) != "rim":
                balls_in += 1
    floor = seen - walls
    by = collections.Counter(band(r_of(p)) for p in floor)
    lat_in = [p for p in floor if r_of(p) < 0.92 * half]
    on_lattice = sum(1 for p in lat_in if (p[0] - c[0]) % 4 in (0, 1) and (p[1] - c[1]) % 4 in (0, 1))
    pillars = sum(1 for p in lat_in if (p[0] - c[0]) % 4 in (2, 3) and (p[1] - c[1]) % 4 in (2, 3))
    m.update({
        "visible_cells_per_mouse_mean": mean(vis_per_mouse),
        "enemies_visible_per_frame_mean": mean(enemies_per_frame),
        "enemy_teams_seen": len(teams),
        "enemy_per_visible_cell": {b: (enemy_band[b] / cell_band[b] if cell_band[b] else None) for b in ("rim", "mid", "inner")},
        "seen_floor": dict(by),
        "coins_per_10k_floor": {b: (10000 * sum(1 for p in coins if band(r_of(p)) == b) / by[b] if by[b] else None) for b in ("rim", "mid", "inner")},
        "cheese_per_10k_floor": {b: (10000 * sum(1 for p in cheese if band(r_of(p)) == b) / by[b] if by[b] else None) for b in ("rim", "mid", "inner")},
        "balls_per_visible_maze_cell": balls_in / cells_in if cells_in else None,
        "inner_floor_on_lattice_blocks": on_lattice / len(lat_in) if lat_in else None,
        "inner_floor_on_pillars": pillars / len(lat_in) if lat_in else None,
        "inner_floor_cells": len(lat_in),
    })
    return m


SUMMARY_KEYS = [
    "squad_start_radius_rel", "squad_extent_3x5_share", "foreign_door_radius_rel", "expedition_turns_median",
    "share_mice_leaving_room", "leave_turn_median", "share_deaths_spawn_delay", "hits_per_100_mouse_turns_outside",
    "evacuations", "closest_to_centre_rel", "visible_cells_per_mouse_mean", "enemies_visible_per_frame_mean",
    "balls_per_visible_maze_cell", "inner_floor_on_lattice_blocks", "inner_floor_on_pillars",
]


def summarize(rounds):
    out = {}
    for k in SUMMARY_KEYS:
        xs = [r[k] for r in rounds if r.get(k) is not None]
        out[k] = {"mean": mean(xs), "min": min(xs) if xs else None, "max": max(xs) if xs else None, "n": len(xs)}
    out["expeditions"] = sum(r["expeditions"] for r in rounds)
    out["deaths"] = sum(r["deaths"] for r in rounds)
    out["evacuations_total"] = sum(r["evacuations"] for r in rounds)
    for k in ("enemy_per_visible_cell", "coins_per_10k_floor", "cheese_per_10k_floor"):
        out[k] = {b: mean([r[k][b] for r in rounds if r[k].get(b) is not None]) for b in ("rim", "mid", "inner")}
    out["squad_sizes"] = dict(sum((collections.Counter(r["squad_sizes"]) for r in rounds), collections.Counter()))
    return out


def cmd_server(args):
    frames = load_frames(args.raw, until=SURVEYOR_END_TS)
    subs = submissions(args.bot, until=SURVEYOR_END_TS)
    rounds = {}
    for rid, fr in frames.items():
        m = measure(fr)
        m["submissions"] = dict(subs.get(rid, {}))
        if rid in INCOMPLETE:
            m["set"], m["note"] = "incomplete", INCOMPLETE[rid]
        elif rid in HOLDOUT:
            m["set"] = "holdout"
        else:
            m["set"] = "calibration"
        rounds[rid] = m
    out = {"source": os.path.relpath(args.raw, ROOT), "rounds": rounds,
           "calibration": summarize([m for m in rounds.values() if m["set"] == "calibration"]),
           "holdout": summarize([m for m in rounds.values() if m["set"] == "holdout"])}
    write(args.out, "server.json", out)


def cmd_sim(args):
    rounds = {}
    for path in args.journals:
        for rid, fr in load_frames(path).items():
            rounds[os.path.basename(path)] = measure(fr)
    write(args.out, "sim.json", {"rounds": rounds, "summary": summarize(list(rounds.values()))})


def fmt(v):
    if v is None:
        return "—"
    if isinstance(v, float):
        return f"{v:.3f}" if abs(v) < 10 else f"{v:.1f}"
    return str(v)


def cmd_compare(args):
    srv = json.load(open(os.path.join(args.out, "server.json")))
    sim = json.load(open(os.path.join(args.out, "sim.json")))
    rows = ["| Метрика | Калибровка (сервер) | Отложенные (сервер) | Локальный профиль |", "| --- | ---: | ---: | ---: |"]
    for k in SUMMARY_KEYS:
        cal, hold, loc = srv["calibration"][k], srv["holdout"][k], sim["summary"][k]
        rows.append(f"| {k} | {fmt(cal['mean'])} | {fmt(hold['mean'])} | {fmt(loc['mean'])} |")
    for k in ("enemy_per_visible_cell", "coins_per_10k_floor", "cheese_per_10k_floor"):
        for b in ("rim", "mid", "inner"):
            rows.append(f"| {k}.{b} | {fmt(srv['calibration'][k][b])} | {fmt(srv['holdout'][k][b])} | {fmt(sim['summary'][k][b])} |")
    for k in ("expeditions", "deaths", "evacuations_total"):
        rows.append(f"| {k} | {srv['calibration'][k]} | {srv['holdout'][k]} | {sim['summary'][k]} |")
    text = "\n".join(rows) + "\n"
    with open(os.path.join(args.out, "comparison.md"), "w") as f:
        f.write(text)
    print(text)


def cmd_extract(args):
    rounds = args.rounds or HOLDOUT
    os.makedirs(args.out, exist_ok=True)
    outs = {r: open(os.path.join(args.out, r + ".raw.jsonl"), "w") for r in rounds}
    cur = None
    with open(args.raw) as f:
        for line in f:
            r = json.loads(line)
            if not args.all_time and isinstance(r.get("ts"), (int, float)) and r["ts"] >= SURVEYOR_END_TS:
                break
            try:
                if r.get("method") == "GET" and r.get("path") == "/api/arena" and r.get("status") == 200:
                    cur = json.loads(r["response"]).get("roundId", cur)
                elif r.get("method") == "POST":
                    cur = json.loads(r.get("request") or "{}").get("roundId", cur)
            except (TypeError, ValueError):
                pass
            if cur in outs:
                outs[cur].write(line)
    for r, f in outs.items():
        f.close()
        print(f.name)


def write(out, name, obj):
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, name), "w") as f:
        json.dump(obj, f, indent=1, ensure_ascii=False, default=str)
    print(os.path.join(out, name))


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("server")
    s.add_argument("--raw", default=RAW)
    s.add_argument("--bot", default=BOT)
    s.add_argument("--out", default=os.path.join(ROOT, "results", "server-calibration"))
    s = sub.add_parser("sim")
    s.add_argument("--out", default=os.path.join(ROOT, "results", "server-calibration"))
    s.add_argument("journals", nargs="+")
    s = sub.add_parser("compare")
    s.add_argument("--out", default=os.path.join(ROOT, "results", "server-calibration"))
    s = sub.add_parser("extract")
    s.add_argument("--raw", default=RAW)
    s.add_argument("--out", required=True)
    s.add_argument("--all-time", action="store_true", help="do not stop at the end of the surveyor rounds")
    s.add_argument("rounds", nargs="*")
    args = ap.parse_args()
    {"server": cmd_server, "sim": cmd_sim, "compare": cmd_compare, "extract": cmd_extract}[args.cmd](args)


if __name__ == "__main__":
    sys.exit(main())
