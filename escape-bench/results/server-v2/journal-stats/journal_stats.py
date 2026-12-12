#!/usr/bin/env python3
"""Read-only statistics over DatsEscape test-server recordings.

Streams the raw HTTP journal (GET /api/arena observations and POST /api/move
commands) and writes rounds.json, opponents.json, map.json and summary.md next
to this script.  Standard library only; no network access.

    python3 journal_stats.py [--raw PATH] [--journal PATH] [--out DIR]
"""
import argparse
import collections
import json
import math
import os
import re
import statistics
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
SURVEY = os.path.join(REPO, ".game-bot", "surveyor-test")
RAW = os.path.join(SURVEY, "matches", "datsescape-surveyor-test.raw.jsonl")
JOURNAL = os.path.join(SURVEY, "matches", "datsescape-surveyor-test.jsonl")

ROUND_OFFSET = 18509
FOCUS_MIN = 18525
DIRS = {"up": (0, -1), "down": (0, 1), "left": (-1, 0), "right": (1, 0)}
N4 = ((1, 0), (-1, 0), (0, 1), (0, -1))
BANDS = ("rim", "mid", "inner")
C = collections.Counter


def rnum(rid):
    return int(rid.split("-")[0])


def band_of(x, y, w, h):
    cx, cy = (w - 1) / 2.0, (h - 1) / 2.0
    r = math.hypot(x - cx, y - cy)
    half = w / 2.0
    if r >= 0.935 * half:
        return "rim"
    if r >= 0.85 * half:
        return "mid"
    return "inner"


def radius(x, y, w, h, conv="half"):
    if conv == "half":
        cx, cy = (w - 1) / 2.0, (h - 1) / 2.0
    else:
        cx, cy = w // 2, h // 2
    return math.hypot(x - cx, y - cy)


def pos_of(item):
    if isinstance(item, dict):
        p = item.get("position") or [item.get("x"), item.get("y")]
        return tuple(p)
    return tuple(item[:2])


def quantiles(vals, qs=(0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 0.99, 1.0)):
    if not vals:
        return {}
    v = sorted(vals)
    out = {}
    for q in qs:
        i = min(len(v) - 1, max(0, int(round(q * (len(v) - 1)))))
        out["p%d" % int(q * 100)] = v[i]
    out["mean"] = round(sum(v) / len(v), 3)
    out["n"] = len(v)
    return out


def ckey(c):
    """Counter -> dict with sortable string keys."""
    def k(x):
        return x if isinstance(x, str) else json.dumps(x)
    try:
        items = sorted(c.items(), key=lambda kv: (isinstance(kv[0], str), kv[0]))
    except TypeError:
        items = sorted(c.items(), key=lambda kv: str(kv[0]))
    return {k(a): b for a, b in items}


def share(a, b):
    return round(a / b, 5) if b else None


def per100(a, b):
    return round(100.0 * a / b, 4) if b else None


def hp_bin(hp):
    return min(100, (int(hp) // 10) * 10)


def disp_bin(d):
    if d <= 5:
        return str(d)
    if d <= 10:
        return "6-10"
    return ">10"


def drop_bin(d):
    return str(d) if d in (10, 20, 30, 40, 50) else "other"


# ----------------------------------------------------------------------------
# policy timeline
# ----------------------------------------------------------------------------

def policy_timeline(journal_path):
    events = []
    for fn in os.listdir(SURVEY):
        m = re.match(r"launcher-(\d+)(?:-(.+))?\.log$", fn)
        if m:
            ns = int(m.group(1))
            pol = m.group(2) or "surveyor"
            events.append((ns / 1e9, pol, "launcher"))
    started = []
    try:
        with open(journal_path) as f:
            for line in f:
                if '"match_started"' in line or '"resumed"' in line:
                    d = json.loads(line)
                    started.append((d["ts"], d.get("event"), d.get("policy")))
    except OSError:
        pass
    for ts, ev, pol in started:
        if ev == "match_started" and pol:
            if not any(abs(ts - e[0]) < 5 for e in events):
                events.append((ts, pol, "journal"))
    events.sort()
    return events, started


def policy_at(events, ts):
    pol = None
    for t, p, _ in events:
        if t <= ts:
            pol = p
        else:
            break
    return pol


# ----------------------------------------------------------------------------
# per-round state
# ----------------------------------------------------------------------------

class RoundState:
    def __init__(self, rid):
        self.rid = rid
        self.frames = 0
        self.empty_frames = 0
        self.records = C()
        self.first_turn = None
        self.last_turn = None
        self.first_ts = None
        self.last_ts = None
        self.size = None
        self.policies = C()
        self.turns = set()
        self.walk = set()
        self.wall = set()
        self.conflict = 0
        self.coins = set()
        self.cheese = set()
        self.traps = set()
        self.bags = set()
        self.max_coord = 0
        self.prev = None  # previous frame digest
        self.own_ids = set()
        self.expeditions = []  # spawn info
        self.cur_room = None
        self.after_empty = False
        self.still = {}
        self.left_room = {}
        self.enemy_still = {}
        self.min_radius = None
        self.min_radius_turn = None
        # opponents
        self.team_frames = collections.defaultdict(set)
        self.team_mice = collections.defaultdict(set)
        self.team_pos = collections.defaultdict(set)
        self.team_turns = collections.defaultdict(list)
        self.team_sight = collections.defaultdict(list)
        self.mouse_team = collections.defaultdict(set)
        self.mouse_sight = collections.defaultdict(list)  # id -> [(turn,pos)]
        self.mouse_first = {}
        self.o = Acc()
        # vision corridor samples: list of (turn, x, y, facing, vis_run, end)
        self.corr = []


class Acc:
    """Additive accumulator: Counters and ints."""

    def __init__(self):
        self.c = collections.defaultdict(C)
        self.n = C()
        self.lists = collections.defaultdict(list)

    def merge(self, other):
        for k, v in other.c.items():
            self.c[k].update(v)
        self.n.update(other.n)
        for k, v in other.lists.items():
            self.lists[k].extend(v)


# ----------------------------------------------------------------------------
# main pass
# ----------------------------------------------------------------------------

def process(raw_path, events):
    rounds = collections.OrderedDict()
    post_acc = collections.defaultdict(Acc)
    last_rid = None
    with open(raw_path) as f:
        for line in f:
            try:
                d = json.loads(line)
            except ValueError:
                continue
            ts = float(d.get("ts") or 0)
            method, path, status = d.get("method"), d.get("path"), d.get("status")
            if method == "POST" and path == "/api/move":
                req = d.get("request")
                q = None
                if req:
                    try:
                        q = json.loads(req)
                    except ValueError:
                        q = None
                rid = (q or {}).get("roundId") or last_rid
                if rid is None:
                    continue
                st = rounds.setdefault(rid, RoundState(rid))
                st.records["POST"] += 1
                st.records["POST_status_%s" % status] += 1
                a = post_acc[rid]
                if q:
                    a.n["posts"] += 1
                    if q.get("recall"):
                        a.n["recall_commands"] += 1
                        rc = q["recall"]
                        a.n["recall_mice"] += len(rc) if isinstance(rc, list) else 1
                    for m in q.get("mice") or []:
                        a.n["mouse_cmds"] += 1
                        if m.get("target"):
                            a.n["dash_orders"] += 1
                        if m.get("boost"):
                            a.n["boost_orders"] += 1
                        if m.get("heal"):
                            a.n["heal_orders"] += 1
                        if m.get("facing"):
                            a.n["facing_orders"] += 1
                resp = d.get("response")
                if resp:
                    try:
                        rr = json.loads(resp)
                        if isinstance(rr, dict):
                            a.c["post_code"][rr.get("code")] += 1
                            for e in rr.get("errors") or []:
                                a.c["post_errors"][str(e)[:80]] += 1
                    except ValueError:
                        pass
                continue
            if method != "GET" or path != "/api/arena":
                continue
            if status != 200 or not d.get("response"):
                if last_rid:
                    rounds[last_rid].records["GET_status_%s" % status] += 1
                continue
            try:
                r = json.loads(d["response"])
            except ValueError:
                continue
            if not isinstance(r, dict) or "roundId" not in r:
                continue
            rid = r["roundId"]
            last_rid = rid
            st = rounds.get(rid)
            if st is None:
                st = rounds[rid] = RoundState(rid)
            st.records["GET"] += 1
            t = r.get("turnNo")
            st.first_turn = t if st.first_turn is None else min(st.first_turn, t)
            st.last_turn = t if st.last_turn is None else max(st.last_turn, t)
            st.first_ts = ts if st.first_ts is None else st.first_ts
            st.last_ts = ts
            st.policies[policy_at(events, ts)] += 1
            if r.get("size"):
                st.size = tuple(r["size"])
            if "mice" not in r or not r.get("mice"):
                st.empty_frames += 1
                st.after_empty = True
                moves_stats(st, r)
                st.prev = None
                continue
            st.frames += 1
            st.turns.add(t)
            frame(st, r, t)
    return rounds, post_acc


def moves_stats(st, r):
    o = st.o
    moves = r.get("moves") or []
    mv_by = {}
    for mv in moves:
        mv_by[mv.get("mouseId")] = mv
        act, reason = mv.get("action"), mv.get("reason")
        o.n["move_results"] += 1
        o.c["move_result"]["%s|%s|%s|%s" % (act, reason, mv.get("completed"), mv.get("alive"))] += 1
        if mv.get("alive") is False:
            if reason == "recalled":
                o.n["recalls"] += 1
            else:
                o.n["deaths"] += 1
                o.c["death_reason"]["%s|%s" % (act, reason)] += 1
        if act == "dash":
            o.n["dash_results"] += 1
            o.c["dash_result"]["%s|%s" % (mv.get("completed"), reason)] += 1
            o.c["dash_steps"]["%s/%s" % (mv.get("steps"), mv.get("requested"))] += 1
    trap_ev = C()
    for ev in r.get("trapEvents") or []:
        trap_ev[(ev.get("mouseId"), ev.get("type"))] += 1
        o.c["trap_events"][ev.get("type")] += 1

    return mv_by, trap_ev


def frame(st, r, t):
    o = st.o
    mice = r.get("mice") or []
    enemies = r.get("enemy") or []
    cells = [tuple(c[:2]) for c in r.get("cells") or []]
    walls = [tuple(c[:2]) for c in r.get("walls") or []]
    for p in cells:
        if p in st.wall:
            st.conflict += 1
        st.walk.add(p)
        st.max_coord = max(st.max_coord, p[0], p[1])
    for p in walls:
        if p in st.walk:
            st.conflict += 1
        st.wall.add(p)
        st.max_coord = max(st.max_coord, p[0], p[1])
    for p in r.get("coins") or []:
        st.coins.add(pos_of(p))
    for p in r.get("cheese") or []:
        st.cheese.add(pos_of(p))
    for p in r.get("traps") or []:
        st.traps.add(pos_of(p))
    for p in r.get("bags") or []:
        st.bags.add(pos_of(p))
    w, h = st.size or (st.max_coord + 1, st.max_coord + 1)
    if not st.size:
        # early rounds had no size field: infer below at finalisation; use a
        # provisional guess for bands
        w = h = 911 if st.max_coord > 822 else 823
    own_pos = [tuple(m["position"]) for m in mice]
    for (x, y) in own_pos:
        rr = radius(x, y, w, h)
        if st.min_radius is None or rr < st.min_radius:
            st.min_radius, st.min_radius_turn = rr, t
    o.n["frames"] += 1
    o.n["mouse_frames"] += len(mice)
    o.c["own_mice_per_frame"][len(mice)] += 1

    # ---- fresh squad / spawn rooms: first frame with mice after a frame
    # without mice (or round start), or every mouse jumped >12 cells
    ids = {m["id"] for m in mice}
    new = ids - st.own_ids
    jumped = False
    if st.prev is not None and mice:
        pp = st.prev["own"]
        common = [m for m in mice if m["id"] in pp]
        if common and all(abs(m["position"][0] - pp[m["id"]]["position"][0]) + abs(m["position"][1] - pp[m["id"]]["position"][1]) > 12 for m in common):
            jumped = True
    fresh = mice and (st.after_empty or not st.own_ids or jumped)
    st.after_empty = False
    if fresh:
        o.n["expeditions"] += 1
        o.c["expedition_new_ids"][len(new)] += 1
        o.c["expedition_reused_ids"][len(ids) - len(new)] += 1
        bx = [p[0] for p in own_pos]
        by = [p[1] for p in own_pos]
        cs, ws = set(cells), set(walls)
        st.cur_room = {
            "turn": t,
            "n_mice": len(mice),
            "bbox": [min(bx), min(by), max(bx), max(by)],
            "positions": own_pos,
            "frame_cells": len(cells),
            "frame_walls": len(walls),
            "cells_set": cs,
            "walls_set": ws,
            "immunity": [m.get("immunityTurns") for m in mice],
            "prev_turn_seen": max(st.turns - {t}) if len(st.turns) > 1 else None,
        }
        st.cur_room["new_ids"] = len(new)
        # spawn 3x3 room from the spawn frame itself
        bx0, by0, bx1, by1 = st.cur_room["bbox"]
        cands = []
        for ox in range(bx1 - 2, bx0 + 1):
            for oy in range(by1 - 2, by0 + 1):
                blk = {(ox + i, oy + j) for i in range(3) for j in range(3)}
                if blk <= cs:
                    nw = sum(1 for i in range(-1, 4) for j in range(-1, 4) if (ox + i, oy + j) in ws)
                    cands.append((nw, blk))
        cands.sort(key=lambda z: -z[0])
        st.cur_room["room3"] = cands[0][1] if cands else {(x, y) for x in range(bx0, bx1 + 1) for y in range(by0, by1 + 1)}
        st.left_room = {}
        st.expeditions.append(st.cur_room)
    elif new:
        o.n["partial_new_ids_frames"] += 1
        o.n["partial_new_ids"] += len(new)
    st.own_ids |= ids

    # ---- visibility
    nvis = len(cells) + len(walls)
    if mice:
        o.c["vis_per_mouse_multi"][int(nvis / len(mice)) // 10 * 10] += 1
        o.n["vis_total"] += nvis
    if len(mice) == 1:
        m = mice[0]
        x, y = own_pos[0]
        fac = m.get("facing")
        in_room = False
        if st.cur_room:
            b = st.cur_room["bbox"]
            in_room = (b[0] - 1 <= x <= b[2] + 1 and b[1] - 1 <= y <= b[3] + 1)
        o.c["vis1_hist"][nvis // 10 * 10] += 1
        o.c["vis1_sum_by_facing"][fac] += nvis
        o.c["vis1_n_by_facing"][fac] += 1
        o.c["vis1_sum_by_room"][str(in_room)] += nvis
        o.c["vis1_n_by_room"][str(in_room)] += 1
        o.c["vis1_walk_hist"][len(cells) // 10 * 10] += 1
        if not enemies and fac in DIRS:
            dx, dy = DIRS[fac]
            maxe = maxf = maxman = 0.0
            minf = 0.0
            maxlat = 0
            behind = 0
            for (cx, cy) in cells + walls:
                ox, oy = cx - x, cy - y
                e = math.hypot(ox, oy)
                fwd = ox * dx + oy * dy
                lat = abs(ox * dy - oy * dx)
                maxe = max(maxe, e)
                maxf = max(maxf, fwd)
                minf = min(minf, fwd)
                maxman = max(maxman, abs(ox) + abs(oy))
                maxlat = max(maxlat, lat)
                if fwd < 0:
                    behind += 1
                o.n["v1_cells"] += 1
                if lat > fwd:
                    o.n["v1_lat_gt_fwd"] += 1
                if fwd == 0 and lat > 0:
                    o.n["v1_fwd0_lateral"] += 1
                o.c["v1_cell_forward_dist"][min(fwd, 60)] += 1
            o.lists["v1_max_euclid"].append(round(maxe, 2))
            o.lists["v1_max_forward"].append(maxf)
            o.lists["v1_min_forward"].append(minf)
            o.lists["v1_max_lateral"].append(maxlat)
            o.lists["v1_max_manhattan"].append(maxman)
            o.lists["v1_behind_share"].append(round(behind / max(1, nvis), 3))
            o.lists["v1_n_visible"].append(nvis)
    # straight-corridor reach sample (all frames, every mouse)
    cs = set(cells)
    wsf = set(walls)
    occ = {tuple(e["position"]): "enemy" for e in enemies}
    for q in own_pos:
        occ.setdefault(q, "own")
    for m, (x, y) in zip(mice, own_pos):
        fac = m.get("facing")
        if fac not in DIRS:
            continue
        dx, dy = DIRS[fac]
        k = 0
        while True:
            q = (x + dx * (k + 1), y + dy * (k + 1))
            if q in cs:
                k += 1
                continue
            end = "wall" if q in wsf else "unseen"
            break
        if end == "unseen":
            end = "unseen_after_" + (occ.get((x + dx * k, y + dy * k), "nothing") if k else "self")
        st.corr.append((x, y, fac, k, end, len(mice)))

    # ---- enemies
    o.n["enemy_sightings"] += len(enemies)
    o.c["enemies_per_frame"][len(enemies)] += 1
    if enemies:
        o.n["frames_with_enemy"] += 1
    vis_band = C(band_of(x, y, w, h) for (x, y) in cells)
    o.c["visible_walk_by_band"].update(vis_band)
    for e in enemies:
        ex, ey = e["position"]
        b = band_of(ex, ey, w, h)
        o.c["enemy_by_band"][b] += 1
        o.c["enemy_hp"][hp_bin(e.get("hp", 0))] += 1
        dc = e.get("dashCooldown") or 0
        o.c["enemy_dashcd"][dc] += 1
        o.c["enemy_immunity_pos"][bool((e.get("immunityTurns") or 0) > 0)] += 1
        o.c["enemy_immunity"][e.get("immunityTurns") or 0] += 1
        for k, v in (e.get("equipment") or {}).items():
            o.c["enemy_equip_" + k][v] += 1
        pk = e.get("pocket") or {}
        o.c["enemy_pocket_coins_pos"][bool(pk.get("coins"))] += 1
        o.c["enemy_pocket_cheese_pos"][bool(pk.get("cheese"))] += 1
        o.c["enemy_speed"][e.get("speed")] += 1
        o.c["enemy_seenby_n"][len(e.get("seenBy") or [])] += 1
        if "walked" in e:
            o.c["enemy_walked_len"][len(e["walked"] or [])] += 1
        else:
            o.c["enemy_walked_len"]["absent"] += 1
        tid = e.get("teamId")
        mid = e["id"]
        st.team_frames[tid].add(t)
        st.team_mice[tid].add(mid)
        st.team_pos[tid].add((ex, ey))
        st.team_turns[tid].append(t)
        st.team_sight[tid].append((t, (ex, ey)))
        st.mouse_team[mid].add(tid)
        st.mouse_sight[mid].append((t, (ex, ey), e.get("facing"), b))
        if mid not in st.mouse_first:
            st.mouse_first[mid] = t
        # contacts with our mice
        if own_pos:
            dm = min(abs(ex - x) + abs(ey - y) for (x, y) in own_pos)
            o.c["enemy_min_dist_to_own"][min(dm, 30)] += 1
    if own_pos and enemies:
        dm = min(abs(e["position"][0] - x) + abs(e["position"][1] - y)
                 for e in enemies for (x, y) in own_pos)
        if dm <= 1:
            o.c["contact_frames"]["<=1"] += 1
        elif dm <= 5:
            o.c["contact_frames"]["2-5"] += 1
        elif dm <= 9:
            o.c["contact_frames"]["6-9"] += 1
        else:
            o.c["contact_frames"][">=10"] += 1
    elif own_pos:
        o.c["contact_frames"]["no_enemy"] += 1

    mv_by, trap_ev = moves_stats(st, r)

    # ---- consecutive-frame analysis
    cur = {
        "t": t,
        "own": {m["id"]: m for m in mice},
        "enemy": {e["id"]: e for e in enemies},
        "own_pos": own_pos,
        "enemy_pos": [tuple(e["position"]) for e in enemies],
    }
    # stationary streaks (turns standing on the same cell)
    streak = {}
    for m in mice:
        p = tuple(m["position"])
        sv = st.still.get(m["id"])
        if sv is None or sv[0] != p:
            st.still[m["id"]] = (p, t)
            streak[m["id"]] = 0
        else:
            streak[m["id"]] = t - sv[1]
    estreak = {}
    for e in enemies:
        p = tuple(e["position"])
        sv = st.enemy_still.get(e["id"])
        if sv is None or sv[0] != p or sv[2] < t - 1:
            st.enemy_still[e["id"]] = [p, t, t]
            estreak[e["id"]] = 0
        else:
            sv[2] = t
            estreak[e["id"]] = t - sv[1]
    # spawn-room residence: has the mouse left its expedition's 3x3 room?
    room3 = st.cur_room["room3"] if st.cur_room else set()
    since_spawn = t - st.cur_room["turn"] if st.cur_room else None
    for m in mice:
        if tuple(m["position"]) not in room3:
            st.left_room[m["id"]] = True
    prev = st.prev
    if prev is not None and prev["t"] == t - 1:
        o.n["consecutive_pairs"] += 1
        for mid, m in cur["own"].items():
            pm = prev["own"].get(mid)
            if pm is None:
                continue
            o.n["own_mouse_turns_pairs"] += 1
            sk = min(streak.get(mid, 0), 30)
            inroom = not st.left_room.get(mid) and since_spawn is not None
            ss = min(since_spawn, 40) if since_spawn is not None else None
            if inroom:
                o.c["own_pairs_inroom_by_since_spawn"][ss] += 1
            else:
                o.c["own_pairs_by_still_streak"][sk] += 1
            rkey = None
            if room3 and since_spawn is not None:
                rx0 = min(q[0] for q in room3); rx1 = max(q[0] for q in room3)
                ry0 = min(q[1] for q in room3); ry1 = max(q[1] for q in room3)
                mx, my = m["position"]
                cheb = max(rx0 - mx, mx - rx1, ry0 - my, my - ry1, 0)
                cb = "0" if cheb == 0 else str(cheb) if cheb <= 3 else "4-5" if cheb <= 5 else "6-10" if cheb <= 10 else ">10"
                rkey = "cheb%s|left=%s|since>10=%s" % (cb, bool(st.left_room.get(mid)), since_spawn > 10)
                o.c["own_pairs_by_room_cheb"][rkey] += 1
            dhp = (pm.get("hp") or 0) - (m.get("hp") or 0)
            if dhp > 0:
                mv = mv_by.get(mid) or {}
                pp = [tuple(pm["position"]), tuple(m["position"])]
                adj = [e for e in enemies if min(abs(e["position"][0] - q[0]) + abs(e["position"][1] - q[1]) for q in pp) <= 1]
                adj_prev = [e for e in prev["enemy"].values() if min(abs(e["position"][0] - q[0]) + abs(e["position"][1] - q[1]) for q in pp) <= 1]
                ep = prev["enemy_pos"] + cur["enemy_pos"]
                dmin = min((abs(a[0] - b[0]) + abs(a[1] - b[1]) for a in ep for b in pp), default=None)
                if any(k[0] == mid and k[1] == "ball" for k in trap_ev):
                    src = "ball_event"
                elif any(k[0] == mid and k[1] == "hatch" for k in trap_ev):
                    src = "hatch_event"
                elif mv.get("reason") == "trap":
                    src = "trap_reason_no_event"
                elif not adj and not adj_prev and dhp == 10 and rkey and (rkey.startswith("cheb0") or rkey.startswith("cheb1|")) and since_spawn > 10:
                    src = "spawn_room_overstay"
                elif not adj and not adj_prev and dhp == 10 and streak.get(mid, 0) >= 10:
                    src = "idle_stationary_outside_room"
                elif adj or adj_prev:
                    src = "enemy_adjacent"
                else:
                    src = "unexplained"
                o.c["hp_drop_src"][src] += 1
                o.c["hp_drop_size_" + src][drop_bin(dhp)] += 1
                o.c["hp_drop_exact"][dhp] += 1
                if dhp == 10 and not adj and not adj_prev:
                    if rkey:
                        o.c["drop10_noadj_by_room_cheb"][rkey] += 1
                    if inroom:
                        o.c["hp_drop10_noadj_inroom_by_since_spawn"][ss] += 1
                    else:
                        o.c["hp_drop10_noadj_by_still_streak"][sk] += 1
                else:
                    o.c["hp_drop_other_by_still_streak"][sk] += 1
                if (pm.get("immunityTurns") or 0) > 0:
                    o.n["hp_drop_while_immune_prev"] += 1
                if src in ("enemy_adjacent", "unexplained"):
                    o.c["enemy_hit_nearest_enemy_dist"][min(dmin, 20) if dmin is not None else "no_enemy_visible"] += 1
                if src == "enemy_adjacent":
                    att = {e["id"]: e for e in adj + adj_prev}
                    dashed = 0
                    for eid in att:
                        pe = prev["enemy"].get(eid)
                        ce = cur["enemy"].get(eid)
                        if pe and ce and (pe.get("dashCooldown") or 0) == 0 and (ce.get("dashCooldown") or 0) > 0:
                            dashed += 1
                    o.c["adjacent_hit_size_by_n_adjacent"]["n%d|%s" % (len(att), drop_bin(dhp))] += 1
                    o.c["adjacent_hit_size_by_attacker_dash_started"]["%s|%s" % (bool(dashed), drop_bin(dhp))] += 1
                    if len(adj) == 1:
                        e1 = adj[0]
                        vx, vy = e1["position"][0] - m["position"][0], e1["position"][1] - m["position"][1]
                        fx, fy = DIRS.get(pm.get("facing"), (0, 0))
                        dot = vx * fx + vy * fy
                        rel = "same_cell" if (vx, vy) == (0, 0) else "front" if dot > 0 else "back" if dot < 0 else "side"
                        efx, efy = DIRS.get(e1.get("facing"), (0, 0))
                        toward = (-vx * efx - vy * efy) > 0
                        o.c["single_adjacent_hit_size_by_attacker_position_vs_our_prev_facing"]["%s|%s" % (rel, dhp)] += 1
                        o.c["single_adjacent_hit_size_by_attacker_facing_us"]["%s|%s" % (toward, dhp)] += 1
                        o.c["single_adjacent_hit_size_by_our_hp_before"]["%s|%s" % (pm.get("hp"), dhp)] += 1
                if src == "unexplained":
                    o.c["unexplained_drop_size"][dhp] += 1
            elif dhp < 0:
                o.c["hp_gain"][-dhp] += 1
        for mid, e in cur["enemy"].items():
            pe = prev["enemy"].get(mid)
            if pe is None:
                continue
            o.n["enemy_pairs"] += 1
            dd = abs(e["position"][0] - pe["position"][0]) + abs(e["position"][1] - pe["position"][1])
            o.c["enemy_disp"][disp_bin(dd)] += 1
            if e.get("facing") != pe.get("facing"):
                o.n["enemy_facing_change"] += 1
            if dd == 0:
                o.n["enemy_still"] += 1
            if (pe.get("dashCooldown") or 0) == 0 and (e.get("dashCooldown") or 0) > 0:
                o.c["enemy_dash_start_disp"][disp_bin(dd)] += 1
                o.c["enemy_dash_cd_after"][e.get("dashCooldown")] += 1
            sk = min(estreak.get(mid, 0), 30)
            o.c["enemy_pairs_by_still_streak"][sk] += 1
            edh = (pe.get("hp") or 0) - (e.get("hp") or 0)
            if edh > 0:
                near_own = any(abs(e["position"][0] - q[0]) + abs(e["position"][1] - q[1]) <= 1 for q in own_pos + prev["own_pos"])
                o.c["enemy_hp_drop_size"][edh] += 1
                if near_own:
                    o.c["enemy_hp_drop_size_adjacent_to_own"][edh] += 1
                if edh == 10 and not near_own:
                    o.c["enemy_drop10_noown_by_still_streak"][sk] += 1
    st.prev = cur


# ----------------------------------------------------------------------------
# finalisation
# ----------------------------------------------------------------------------

def infer_size(st):
    if st.size:
        return list(st.size), "server"
    s = 911 if st.max_coord > 822 else 823
    return [s, s], "inferred_from_max_coord"


def finalize_opponents(st):
    o = st.o
    out = {}
    tids = [t for t in st.team_frames if t is not None]
    out["unique_team_ids"] = len(tids)
    out["unique_enemy_mouse_ids"] = len(st.mouse_sight)
    mice_per_team = C(len(st.team_mice[t]) for t in tids)
    out["mouse_ids_per_team_hist"] = ckey(mice_per_team)
    out["teams_with_more_than_5_mouse_ids"] = sum(1 for t in tids if len(st.team_mice[t]) > 5)
    out["mouse_ids_with_multiple_team_ids"] = sum(1 for m, s in st.mouse_team.items() if len(s) > 1)
    fpt = [len(st.team_frames[t]) for t in tids]
    out["team_ids_seen_in_one_frame"] = sum(1 for v in fpt if v == 1)
    out["frames_per_team_quantiles"] = quantiles(fpt)
    out["frames_per_team_hist"] = ckey(C(
        "1" if v == 1 else "2-4" if v < 5 else "5-19" if v < 20 else "20-99" if v < 100 else ">=100"
        for v in fpt))
    dpos = [len(st.team_pos[t]) for t in tids]
    out["distinct_positions_per_team_quantiles"] = quantiles(dpos)
    # team rotation: do new mouse ids of a team appear in bursts (expeditions)?
    rot = []
    for tid in tids:
        firsts = sorted(st.mouse_first[m] for m in st.team_mice[tid])
        if len(firsts) > 5:
            rot.append(firsts)
    out["rotating_team_examples_first_seen_turns"] = rot[:3]
    visits = C()
    far = 0
    for tid in tids:
        ts_ = sorted(st.team_turns[tid])
        nv = 1 + sum(1 for a, b in zip(ts_, ts_[1:]) if b - a > 50)
        visits[min(nv, 6)] += 1
        if nv >= 2:
            ps = [p for (_, p) in sorted(st.team_sight[tid])]
            if max(abs(a[0] - b[0]) + abs(a[1] - b[1]) for a in ps[:1] for b in ps) > 100:
                far += 1
    out["team_visits_hist(gap>50 turns)"] = ckey(visits)
    out["teams_revisited_>100_cells_away"] = far
    out["teams_with_>=20_frames"] = sum(1 for v in fpt if v >= 20)
    # capture-recapture: halves of the round
    h1 = {t for t in tids if any(x <= 450 for x in st.team_frames[t])}
    h2 = {t for t in tids if any(x > 450 for x in st.team_frames[t])}
    m = len(h1 & h2)
    chap = (len(h1) + 1) * (len(h2) + 1) / (m + 1) - 1 if (h1 or h2) else None
    out["capture_recapture_halves"] = {
        "n_first_half": len(h1), "n_second_half": len(h2), "recaptured": m,
        "chapman_N": round(chap, 1) if chap is not None else None}
    # chao1 over 100-turn occasions
    occ = C()
    for tid in tids:
        occ[len({x // 100 for x in st.team_frames[tid]})] += 1
    f1, f2 = occ.get(1, 0), occ.get(2, 0)
    chao = len(tids) + (f1 * f1 / (2 * f2) if f2 else f1 * (f1 - 1) / 2.0)
    out["chao1_100turn_occasions"] = {"S_obs": len(tids), "f1": f1, "f2": f2,
                                      "chao1_N": round(chao, 1),
                                      "occasions_hist": ckey(occ)}
    # saturation curve
    first_team = {}
    for tid in tids:
        first_team[tid] = min(st.team_frames[tid])
    curve = {}
    for b in range(100, 1000, 100):
        curve[b] = sum(1 for v in first_team.values() if v < b)
    out["cumulative_team_ids_by_turn"] = curve
    # enemy mouse level AFK detection
    afk = 0
    afk_band = C()
    well = 0
    max_runs = []
    for mid, sights in st.mouse_sight.items():
        sights.sort()
        if len(sights) < 10:
            continue
        well += 1
        run = best = 1
        for i in range(1, len(sights)):
            if sights[i][1] == sights[i - 1][1]:
                run += 1
            else:
                run = 1
            best = max(best, run)
        max_runs.append(best)
        if best >= 10:
            afk += 1
            afk_band[sights[0][3]] += 1
    out["enemy_mice_with_>=10_sightings"] = well
    out["afk_like_mice_(>=10_consecutive_sightings_same_cell)"] = afk
    out["afk_like_mice_band_of_first_sighting"] = ckey(afk_band)
    out["max_still_run_quantiles"] = quantiles(max_runs)
    team_afk = 0
    team_well = 0
    for tid in tids:
        ws = [m for m in st.team_mice[tid] if len(st.mouse_sight[m]) >= 10]
        if not ws:
            continue
        team_well += 1
        if len(st.team_pos[tid]) <= 5 and len(st.team_frames[tid]) >= 10:
            team_afk += 1
    out["teams_with_a_mouse_seen_>=10"] = team_well
    out["teams_static_(<=5_distinct_positions,>=10_frames)"] = team_afk
    return out, set(tids)


def summarize_acc(o):
    """Turn an Acc of frame statistics into a JSON-able dict."""
    n, c = o.n, o.c
    res = {}
    res["frames"] = n["frames"]
    res["own_mouse_frames"] = n["mouse_frames"]
    res["enemy_sightings"] = n["enemy_sightings"]
    res["enemies_per_frame_mean"] = round(n["enemy_sightings"] / n["frames"], 4) if n["frames"] else None
    res["frames_with_enemy_share"] = share(n["frames_with_enemy"], n["frames"])
    res["enemies_per_frame_hist"] = ckey(c["enemies_per_frame"])
    dens = {}
    for b in BANDS:
        dens[b] = {
            "enemy_sightings": c["enemy_by_band"][b],
            "visible_walkable_cell_frames": c["visible_walk_by_band"][b],
            "enemies_per_1000_visible_walkable": round(1000.0 * c["enemy_by_band"][b] / c["visible_walk_by_band"][b], 4) if c["visible_walk_by_band"][b] else None,
        }
    res["enemy_density_by_band"] = dens
    tot = sum(c["enemy_by_band"].values())
    res["enemy_sighting_share_by_band"] = {b: share(c["enemy_by_band"][b], tot) for b in BANDS}
    es = n["enemy_sightings"]
    res["enemy_state"] = {
        "hp_hist": ckey(c["enemy_hp"]),
        "dashCooldown_pos_share": share(es - c["enemy_dashcd"][0], es),
        "dashCooldown_hist": ckey(c["enemy_dashcd"]),
        "immunity_pos_share": share(c["enemy_immunity_pos"][True], es),
        "immunity_hist": ckey(c["enemy_immunity"]),
        "equipment_shares": {k[len("enemy_equip_"):]: share(sum(v2 for k2, v2 in c[k].items() if k2), es)
                             for k in sorted(c) if k.startswith("enemy_equip_")},
        "pocket_coins_pos_share": share(c["enemy_pocket_coins_pos"][True], es),
        "pocket_cheese_pos_share": share(c["enemy_pocket_cheese_pos"][True], es),
        "speed_hist": ckey(c["enemy_speed"]),
        "seenBy_count_hist": ckey(c["enemy_seenby_n"]),
        "walked_len_hist": ckey(c["enemy_walked_len"]),
    }
    ep = n["enemy_pairs"]
    res["enemy_movement"] = {
        "consecutive_pairs": ep,
        "displacement_hist": ckey(c["enemy_disp"]),
        "still_share": share(n["enemy_still"], ep),
        "facing_change_share": share(n["enemy_facing_change"], ep),
        "displacement_when_dashCooldown_starts": ckey(c["enemy_dash_start_disp"]),
        "dashCooldown_value_right_after_start": ckey(c["enemy_dash_cd_after"]),
        "enemy_pairs_by_still_streak": ckey(c["enemy_pairs_by_still_streak"]),
        "enemy_drop10_not_near_own_by_still_streak": ckey(c["enemy_drop10_noown_by_still_streak"]),
        "enemy_idle_drop_rate_by_streak": {str(k): share(c["enemy_drop10_noown_by_still_streak"][k], c["enemy_pairs_by_still_streak"][k]) for k in sorted(c["enemy_pairs_by_still_streak"])},
        "enemy_hp_drop_size": ckey(c["enemy_hp_drop_size"]),
        "enemy_hp_drop_size_adjacent_to_own": ckey(c["enemy_hp_drop_size_adjacent_to_own"]),
    }
    res["contact_frames"] = ckey(c["contact_frames"])
    res["contact_frame_shares"] = {k: share(v, n["frames"]) for k, v in c["contact_frames"].items()}
    res["enemy_min_manhattan_to_own_hist(capped30)"] = ckey(c["enemy_min_dist_to_own"])
    mt = n["own_mouse_turns_pairs"]
    src = c["hp_drop_src"]
    res["incoming_damage"] = {
        "own_mouse_turn_pairs": mt,
        "hp_drop_events_per_100": {k: per100(v, mt) for k, v in src.items()},
        "hp_drop_events_total_per_100": per100(sum(src.values()), mt),
        "drop_size_by_source": {k[len("hp_drop_size_"):]: ckey(v) for k, v in c.items() if k.startswith("hp_drop_size_")},
        "drop_exact_hist": ckey(c["hp_drop_exact"]),
        "hp_lost_per_100": per100(sum(k * v for k, v in c["hp_drop_exact"].items()), mt),
        "drops_while_prev_immune": n["hp_drop_while_immune_prev"],
        "enemy_hit_nearest_enemy_manhattan(prev_or_cur_frame)": ckey(c["enemy_hit_nearest_enemy_dist"]),
        "hp_gain_hist": ckey(c["hp_gain"]),
        "own_pairs_inroom_by_turns_since_spawn(never_left_3x3)": ckey(c["own_pairs_inroom_by_since_spawn"]),
        "drop10_no_adjacent_enemy_inroom_by_turns_since_spawn": ckey(c["hp_drop10_noadj_inroom_by_since_spawn"]),
        "inroom_drop10_rate_by_turns_since_spawn": {str(k): share(c["hp_drop10_noadj_inroom_by_since_spawn"][k], c["own_pairs_inroom_by_since_spawn"][k]) for k in sorted(c["own_pairs_inroom_by_since_spawn"])},
        "own_pairs_outside_room_by_still_streak(capped30)": ckey(c["own_pairs_by_still_streak"]),
        "drop10_rate_by_chebyshev_from_spawn_room": {k: "%d/%d=%s" % (c["drop10_noadj_by_room_cheb"][k], v, share(c["drop10_noadj_by_room_cheb"][k], v)) for k, v in sorted(c["own_pairs_by_room_cheb"].items())},
        "drop10_no_adjacent_enemy_outside_room_by_still_streak": ckey(c["hp_drop10_noadj_by_still_streak"]),
        "other_drops_by_still_streak": ckey(c["hp_drop_other_by_still_streak"]),
        "outside_room_idle_drop10_rate_by_still_streak": {str(k): share(c["hp_drop10_noadj_by_still_streak"][k], c["own_pairs_by_still_streak"][k]) for k in sorted(c["own_pairs_by_still_streak"]) if k <= 30},
        "adjacent_hit_size_by_n_adjacent": ckey(c["adjacent_hit_size_by_n_adjacent"]),
        "adjacent_hit_size_by_attacker_dash_started": ckey(c["adjacent_hit_size_by_attacker_dash_started"]),
        "unexplained_drop_size": ckey(c["unexplained_drop_size"]),
        "single_adjacent_hit_size_by_attacker_position_vs_our_prev_facing": ckey(c["single_adjacent_hit_size_by_attacker_position_vs_our_prev_facing"]),
        "single_adjacent_hit_size_by_attacker_facing_us": ckey(c["single_adjacent_hit_size_by_attacker_facing_us"]),
        "single_adjacent_hit_size_by_our_hp_before": ckey(c["single_adjacent_hit_size_by_our_hp_before"]),
        "trap_events": ckey(c["trap_events"]),
    }
    mf = n["mouse_frames"]
    res["deaths"] = {
        "deaths": n["deaths"], "deaths_per_100_mouse_frames": per100(n["deaths"], mf),
        "recalls": n["recalls"], "recalls_per_100_mouse_frames": per100(n["recalls"], mf),
        "death_reason_hist": ckey(c["death_reason"]),
    }
    res["move_results"] = ckey(c["move_result"])
    res["own_dash"] = {
        "dash_results": n["dash_results"],
        "dash_result_hist(completed|reason)": ckey(c["dash_result"]),
        "dash_steps/requested": ckey(c["dash_steps"]),
    }
    res["fresh_squad_partial_new_ids_frames"] = n["partial_new_ids_frames"]
    res["own_expeditions"] = {"expeditions": n["expeditions"],
                              "new_ids_at_expedition_start_hist": ckey(c["expedition_new_ids"]),
                              "reused_ids_at_expedition_start_hist": ckey(c["expedition_reused_ids"])}
    return res


# ----------------------------------------------------------------------------
# map statistics
# ----------------------------------------------------------------------------

def map_stats(st, w, h):
    walk, wall = st.walk, st.wall
    A = Acc()
    c = A.c

    def known(p):
        return p in walk or p in wall

    def b(p):
        return band_of(p[0], p[1], w, h)

    for p in walk:
        c["known_walk_by_band"][b(p)] += 1
    for p in wall:
        c["known_wall_by_band"][b(p)] += 1
    # run lengths (horizontal and vertical maximal walkable runs bounded by walls)
    for axis, (dx, dy) in (("h", (1, 0)), ("v", (0, 1))):
        for p in walk:
            prevp = (p[0] - dx, p[1] - dy)
            if prevp in walk:
                continue  # not a run start
            if prevp not in wall:
                continue
            L = 0
            q = p
            while q in walk:
                L += 1
                q = (q[0] + dx, q[1] + dy)
            if q in wall:
                c["run_%s" % axis][min(L, 40)] += 1
                c["run_%s_%s" % (axis, b(p))][min(L, 40)] += 1
    # per cell width = min(h-run, v-run), both bounded
    hrun = {}
    for p in walk:
        if (p[0] - 1, p[1]) in walk:
            continue
        if (p[0] - 1, p[1]) not in wall:
            continue
        L, q, cellsrun = 0, p, []
        while q in walk:
            cellsrun.append(q)
            L += 1
            q = (q[0] + 1, q[1])
        if q in wall:
            for z in cellsrun:
                hrun[z] = L
    for p in walk:
        if (p[0], p[1] - 1) in walk or (p[0], p[1] - 1) not in wall:
            continue
        L, q, cellsrun = 0, p, []
        while q in walk:
            cellsrun.append(q)
            L += 1
            q = (q[0], q[1] + 1)
        if q in wall:
            for z in cellsrun:
                if z in hrun:
                    wd = min(L, hrun[z])
                    c["cell_width"][min(wd, 20)] += 1
                    c["cell_width_" + b(z)][min(wd, 20)] += 1
    # neighbourhood classes, 1-wide straight tunnels
    for p in walk:
        nb = [(p[0] + dx, p[1] + dy) for dx, dy in N4]
        if not all(known(q) for q in nb):
            continue
        nw = sum(1 for q in nb if q in walk)
        bb = b(p)
        c["deg_" + bb][nw] += 1
        c["deg_all"][nw] += 1
    for axis, (dx, dy) in (("h", (1, 0)), ("v", (0, 1))):
        px, py = dy, dx  # perpendicular

        def tunnel(q):
            return (q in walk and (q[0] + px, q[1] + py) in wall and (q[0] - px, q[1] - py) in wall)

        for p in walk:
            if not tunnel(p) or tunnel((p[0] - dx, p[1] - dy)):
                continue
            L, q = 0, p
            while tunnel(q):
                L += 1
                q = (q[0] + dx, q[1] + dy)
            c["tunnel_len"][min(L, 40)] += 1
            c["tunnel_len_" + b(p)][min(L, 40)] += 1
    # 2x2 blocks
    for p in walk:
        blk = [p, (p[0] + 1, p[1]), (p[0], p[1] + 1), (p[0] + 1, p[1] + 1)]
        if all(known(q) for q in blk):
            ok = all(q in walk for q in blk)
            c["b2x2_" + b(p)][ok] += 1
    for p in wall:
        blk = [p, (p[0] + 1, p[1]), (p[0], p[1] + 1), (p[0] + 1, p[1] + 1)]
        if all(known(q) for q in blk):
            c["b2x2_" + b(p)][False] += 1
    # 9x9 windows on a stride-9 lattice
    xs = [p[0] for p in walk] or [0]
    ys = [p[1] for p in walk] or [0]
    for x0 in range((min(xs) // 9) * 9, max(xs) + 1, 9):
        for y0 in range((min(ys) // 9) * 9, max(ys) + 1, 9):
            nwall = 0
            ok = True
            for xx in range(x0, x0 + 9):
                for yy in range(y0, y0 + 9):
                    q = (xx, yy)
                    if q in wall:
                        nwall += 1
                    elif q not in walk:
                        ok = False
                        break
                if not ok:
                    break
            if ok:
                bb = b((x0 + 4, y0 + 4))
                A.lists["win9_" + bb].append(nwall / 81.0)
    # 9x9 windows on a stride-3 lattice that are >=80% known (wall share of known)
    for x0 in range((min(xs) // 3) * 3, max(xs) + 1, 3):
        for y0 in range((min(ys) // 3) * 3, max(ys) + 1, 3):
            nk = nwl = 0
            for xx in range(x0, x0 + 9):
                for yy in range(y0, y0 + 9):
                    q = (xx, yy)
                    if q in wall:
                        nk += 1
                        nwl += 1
                    elif q in walk:
                        nk += 1
            if nk >= 65:
                A.lists["win9p_" + b((x0 + 4, y0 + 4))].append(nwl / float(nk))
    # resources
    for name, s in (("coins", st.coins), ("cheese", st.cheese), ("traps", st.traps), ("bags", st.bags)):
        for p in s:
            c["res_" + name][b(p)] += 1
    return A


def corridor_reach(st):
    """Compare visible straight reach along facing with union-map corridor length."""
    A = Acc()
    for (x, y, fac, k, end, nm) in st.corr:
        dx, dy = DIRS[fac]
        # union corridor length from the mouse along facing
        L = 0
        while True:
            q = (x + dx * (L + 1), y + dy * (L + 1))
            if q in st.walk:
                L += 1
                if L > 200:
                    break
                continue
            break
        A.c["reach_end"][end] += 1
        if end.startswith("unseen"):
            A.c["truncated_reach_" + end][min(k, 60)] += 1
            if end == "unseen_after_nothing":
                A.c["unexplained_truncation_union_len"][min(L, 60)] += 1
            A.c["truncated_reach"][min(k, 60)] += 1
            A.c["truncated_union_len_minus_reach"][min(L - k, 60)] += 1
            if L > k:
                A.n["truncated_with_known_walkable_beyond"] += 1
                A.c["truncated_known_beyond_reach"][min(k, 60)] += 1
                if nm == 1:
                    A.c["truncated_known_beyond_reach_single"][min(k, 60)] += 1
        else:
            A.c["wall_bounded_reach"][min(k, 60)] += 1
            A.lists["wall_bounded_reach_raw"].append(k)
        A.n["samples"] += 1
        A.lists["reach_all"].append(k)
    return A


def spawn_analysis(st, w, h):
    rooms = []
    for ex in st.expeditions:
        x0, y0, x1, y1 = ex["bbox"]
        best = None
        for ox in range(x1 - 2, x0 + 1):
            for oy in range(y1 - 2, y0 + 1):
                blk = [(ox + i, oy + j) for i in range(3) for j in range(3)]
                if not all(q in st.walk for q in blk):
                    continue
                ring = [(ox + i, oy + j) for i in range(-1, 4) for j in range(-1, 4)
                        if not (0 <= i <= 2 and 0 <= j <= 2)]
                nw = sum(1 for q in ring if q in st.wall)
                if best is None or nw > best[0]:
                    best = (nw, ox, oy, ring)
        if best is None:
            room = {(x, y) for x in range(x0, x1 + 1) for y in range(y0, y1 + 1)}
            ring = [(x, y) for x in range(x0 - 1, x1 + 2) for y in range(y0 - 1, y1 + 2) if (x, y) not in room]
            is3 = False
        else:
            _, ox, oy, ring = best
            room = {(ox + i, oy + j) for i in range(3) for j in range(3)}
            is3 = True
        cxr = sum(p[0] for p in room) / len(room)
        cyr = sum(p[1] for p in room) / len(room)
        ring_corner = [q for q in ring if abs(q[0] - cxr) > 1.5 and abs(q[1] - cyr) > 1.5]
        ring_side = [q for q in ring if q not in ring_corner]
        exits = [q for q in ring_side if q in st.walk]
        ring_walls = sum(1 for q in ring if q in st.wall)
        ring_unknown = sum(1 for q in ring if q not in st.wall and q not in st.walk)
        corner_walk = sum(1 for q in ring_corner if q in st.walk)
        cvec = ((w - 1) / 2.0 - cxr, (h - 1) / 2.0 - cyr)
        cn = math.hypot(*cvec) or 1.0
        exit_info = []
        for q in exits:
            dv = (q[0] - cxr, q[1] - cyr)
            dn = math.hypot(*dv) or 1.0
            cosang = (dv[0] * cvec[0] + dv[1] * cvec[1]) / (dn * cn)
            if abs(dv[0]) > abs(dv[1]):
                side, along = ("right" if dv[0] > 0 else "left"), dv[1]
                sdx, sdy = (1 if dv[0] > 0 else -1), 0
            else:
                side, along = ("down" if dv[1] > 0 else "up"), dv[0]
                sdx, sdy = 0, (1 if dv[1] > 0 else -1)
            # corridor beyond the door: straight walkable run and its width
            L, z = 0, q
            while True:
                z2 = (z[0] + sdx, z[1] + sdy)
                if z2 in st.walk:
                    L += 1
                    z = z2
                    if L > 30:
                        break
                else:
                    break
            perp = [(q[0] + sdy, q[1] + sdx), (q[0] - sdy, q[1] - sdx)]
            door_side_walls = sum(1 for z in perp if z in st.wall)
            exit_info.append({"cell": list(q), "offset": [round(dv[0], 2), round(dv[1], 2)],
                              "side": side, "offset_along_side": round(along, 2),
                              "cos_to_centre": round(cosang, 3),
                              "straight_walkable_beyond_door": L,
                              "door_flank_walls(0-2)": door_side_walls})
        ic, jc = int(round(cxr)), int(round(cyr))
        art = []
        for yy in range(jc - 4, jc + 5):
            row = ""
            for xx in range(ic - 4, ic + 5):
                q = (xx, yy)
                if q in room:
                    row += "R"
                elif q in exits:
                    row += "D"
                elif q in st.walk:
                    row += "."
                elif q in st.wall:
                    row += "#"
                else:
                    row += "?"
            art.append(row)
        rooms.append({
            "turn": ex["turn"], "n_mice": ex["n_mice"], "new_ids": ex.get("new_ids"),
            "squad_bbox": ex["bbox"],
            "squad_bbox_size": [ex["bbox"][2] - ex["bbox"][0] + 1, ex["bbox"][3] - ex["bbox"][1] + 1],
            "room_is_3x3_walkable": is3,
            "ring16_known_walls": ring_walls, "ring16_unknown": ring_unknown,
            "ring_corner_walkable": corner_walk,
            "n_doors": len(exits),
            "frame_cells": ex["frame_cells"], "frame_walls": ex["frame_walls"],
            "room_centre": [round(cxr, 2), round(cyr, 2)],
            "radius_centre_(w-1)/2": round(radius(cxr, cyr, w, h, "half"), 2),
            "radius_centre_w//2": round(radius(cxr, cyr, w, h, "floor"), 2),
            "doors": exit_info,
            "immunity_at_spawn": ex["immunity"], "union_map_9x9": art,
        })
    return rooms


# ----------------------------------------------------------------------------
# outputs
# ----------------------------------------------------------------------------

def hist_merge(dst, src):
    for k, v in src.items():
        dst[k] += v


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--raw", default=RAW)
    ap.add_argument("--journal", default=JOURNAL)
    ap.add_argument("--out", default=HERE)
    args = ap.parse_args()
    events, started = policy_timeline(args.journal)
    rounds, post_acc = process(args.raw, events)

    rounds_out = collections.OrderedDict()
    opp_out = {"per_round": collections.OrderedDict(), "pooled": {}}
    map_out = {"per_round": collections.OrderedDict(), "pooled": {}}
    pooled = {"all": Acc(), "focus": Acc()}
    pooled_post = {"all": Acc(), "focus": Acc()}
    pooled_map = {"all": Acc(), "focus": Acc()}
    pooled_reach = {"all": Acc(), "focus": Acc()}
    team_rounds = collections.defaultdict(set)
    team_stats_pool = collections.defaultdict(list)
    spawn_all = []
    for rid, st in rounds.items():
        size, size_src = infer_size(st)
        w, h = size
        n = rnum(rid)
        complete = bool(st.turns) and st.first_turn <= 5 and st.last_turn >= 895 and (st.frames + st.empty_frames) >= 750
        rounds_out[rid] = {
            "site_round": n - ROUND_OFFSET,
            "records": dict(st.records),
            "get_frames_with_mice": st.frames,
            "get_frames_without_mice": st.empty_frames,
            "first_turn": st.first_turn, "last_turn": st.last_turn,
            "distinct_turns_with_mice": len(st.turns),
            "first_ts": st.first_ts, "last_ts": st.last_ts,
            "policies_by_frames": dict(st.policies),
            "map_size": size, "map_size_source": size_src,
            "complete": complete,
            "focus": n >= FOCUS_MIN,
            "expeditions_detected": len(st.expeditions),
            "min_radius_reached": round(st.min_radius, 2) if st.min_radius is not None else None,
            "min_radius_turn": st.min_radius_turn,
            "union_walkable": len(st.walk), "union_walls": len(st.wall),
            "walk_wall_conflicts": st.conflict,
        }
        if st.frames == 0:
            continue
        orr, tids = finalize_opponents(st)
        fr = summarize_acc(st.o)
        orr.update({"policies": dict(st.policies), "site_round": n - ROUND_OFFSET,
                    "complete": complete})
        orr["frame_stats"] = fr
        pa = post_acc.get(rid)
        if pa:
            orr["own_commands"] = dict(pa.n)
        opp_out["per_round"][rid] = orr
        for tid in tids:
            team_rounds[tid].add(rid)
        keys = ["all"] + (["focus"] if n >= FOCUS_MIN else [])
        ms = map_stats(st, w, h)
        cr = corridor_reach(st)
        sp = spawn_analysis(st, w, h)
        for k in keys:
            pooled[k].merge(st.o)
            if pa:
                pooled_post[k].merge(pa)
            pooled_map[k].merge(ms)
            pooled_reach[k].merge(cr)
            team_stats_pool[k].append(orr)
        for room in sp:
            room["round"] = rid
        spawn_all.extend(sp)
        map_out["per_round"][rid] = {
            "map_size": size, "union_walkable": len(st.walk), "union_walls": len(st.wall),
            "min_radius_reached": rounds_out[rid]["min_radius_reached"],
            "coins_seen": len(st.coins), "cheese_seen": len(st.cheese),
            "traps_seen": len(st.traps), "bags_seen": len(st.bags),
            "spawn_rooms": [{k2: v2 for k2, v2 in r2.items() if k2 != "union_map_9x9"} for r2 in sp],
            "spawn_room_distances": pairwise(sp),
        }

    # ---- pooled opponents
    for k in ("all", "focus"):
        res = summarize_acc(pooled[k])
        rs = team_stats_pool[k]
        full = [r for r in rs if r["complete"]]
        res["rounds_used"] = [rid for rid in opp_out["per_round"] if (k == "all" or rnum(rid) >= FOCUS_MIN)]
        res["complete_rounds_used"] = [rid for rid, r in opp_out["per_round"].items()
                                       if r["complete"] and (k == "all" or rnum(rid) >= FOCUS_MIN)]
        res["per_complete_round_team_estimates"] = {
            "unique_team_ids": quantiles([r["unique_team_ids"] for r in full]),
            "chapman_N": quantiles([r["capture_recapture_halves"]["chapman_N"] for r in full if r["capture_recapture_halves"]["chapman_N"] is not None]),
            "chao1_N": quantiles([r["chao1_100turn_occasions"]["chao1_N"] for r in full]),
            "team_ids_seen_in_one_frame": quantiles([r["team_ids_seen_in_one_frame"] for r in full]),
            "unique_enemy_mouse_ids": quantiles([r["unique_enemy_mouse_ids"] for r in full]),
            "teams_with_more_than_5_mouse_ids": quantiles([r["teams_with_more_than_5_mouse_ids"] for r in full]),
            "afk_like_mice": quantiles([r["afk_like_mice_(>=10_consecutive_sightings_same_cell)"] for r in full]),
            "teams_with_>=20_frames": quantiles([r["teams_with_>=20_frames"] for r in full]),
            "teams_revisited_>100_cells_away": quantiles([r["teams_revisited_>100_cells_away"] for r in full]),
            "teams_static": quantiles([r["teams_static_(<=5_distinct_positions,>=10_frames)"] for r in full]),
        }
        mph = C()
        for r in rs:
            for kk, v in r["mouse_ids_per_team_hist"].items():
                mph[int(kk)] += v
        res["mouse_ids_per_team_hist_pooled"] = ckey(mph)
        res["mouse_ids_with_multiple_team_ids"] = sum(r["mouse_ids_with_multiple_team_ids"] for r in rs)
        pp = pooled_post[k]
        res["own_commands"] = dict(pp.n)
        res["own_commands"]["post_codes"] = ckey(pp.c["post_code"])
        res["own_commands"]["post_errors_top"] = dict(pp.c["post_errors"].most_common(10))
        opp_out["pooled"][k] = res
    # team id persistence across rounds
    rr_hist = C(len(v) for v in team_rounds.values())
    opp_out["pooled"]["team_ids_across_rounds"] = {
        "distinct_team_ids_all_rounds": len(team_rounds),
        "rounds_per_team_id_hist": ckey(rr_hist),
        "team_ids_seen_in_>=3_rounds": sum(1 for v in team_rounds.values() if len(v) >= 3),
        "team_ids_seen_in_>=10_rounds": sum(1 for v in team_rounds.values() if len(v) >= 10),
    }
    # cross-round Chao1 with rounds as occasions (focus rounds)
    occ = C()
    for tid, rs_ in team_rounds.items():
        f = [x for x in rs_ if rnum(x) >= FOCUS_MIN]
        if f:
            occ[len(f)] += 1
    f1, f2 = occ.get(1, 0), occ.get(2, 0)
    opp_out["pooled"]["team_ids_across_rounds"]["focus_rounds_chao1"] = {
        "S_obs": sum(occ.values()), "f1": f1, "f2": f2,
        "chao1_N": round(sum(occ.values()) + (f1 * f1 / (2 * f2) if f2 else 0), 1)}

    # ---- pooled map
    for k in ("all", "focus"):
        A = pooled_map[k]
        c = A.c
        res = {}
        res["known_walkable_by_band"] = ckey(c["known_walk_by_band"])
        res["known_wall_by_band"] = ckey(c["known_wall_by_band"])
        res["wall_share_of_known_by_band"] = {b: share(c["known_wall_by_band"][b], c["known_wall_by_band"][b] + c["known_walk_by_band"][b]) for b in BANDS}
        res["run_length_horizontal_bounded(capped40)"] = ckey(c["run_h"])
        res["run_length_vertical_bounded(capped40)"] = ckey(c["run_v"])
        res["run_length_by_band"] = {b: ckey(c["run_h_" + b] + c["run_v_" + b]) for b in BANDS}
        res["cell_corridor_width_min_hv(capped20)"] = ckey(c["cell_width"])
        res["cell_corridor_width_by_band"] = {b: ckey(c["cell_width_" + b]) for b in BANDS}
        res["straight_1wide_tunnel_length(capped40)"] = ckey(c["tunnel_len"])
        res["straight_1wide_tunnel_length_by_band"] = {b: ckey(c["tunnel_len_" + b]) for b in BANDS}
        deg = {}
        for b in BANDS:
            d = c["deg_" + b]
            tot = sum(d.values())
            deg[b] = {"cells_with_4_known_neighbours": tot,
                      "walkable_neighbour_hist": ckey(d),
                      "dead_end_share(1_walkable_nb)": share(d[1], tot),
                      "corridor_share(2)": share(d[2], tot),
                      "junction_share(3-4)": share(d[3] + d[4], tot),
                      "isolated(0)": d[0]}
        res["neighbourhood_by_band"] = deg
        res["open_2x2_share_by_band"] = {b: share(c["b2x2_" + b][True], sum(c["b2x2_" + b].values())) for b in BANDS}
        res["open_2x2_known_blocks_by_band"] = {b: sum(c["b2x2_" + b].values()) for b in BANDS}
        res["wall_density_fully_known_9x9_windows_by_band"] = {b: quantiles([round(x, 3) for x in A.lists["win9_" + b]]) for b in BANDS}
        res["wall_density_9x9_windows_>=80pct_known_stride3_by_band"] = {b: quantiles([round(x, 3) for x in A.lists["win9p_" + b]]) for b in BANDS}
        res["resources_per_10k_known_walkable_by_band"] = {
            name: {b: round(1e4 * c["res_" + name][b] / c["known_walk_by_band"][b], 3) if c["known_walk_by_band"][b] else None for b in BANDS}
            for name in ("coins", "cheese", "traps", "bags")}
        res["resources_unique_positions_by_band"] = {name: ckey(c["res_" + name]) for name in ("coins", "cheese", "traps", "bags")}
        # visibility
        o = pooled[k]
        oc = o.c
        res["visibility_single_mouse_frames"] = {
            "hist_visible_cells_plus_walls(bin10)": ckey(oc["vis1_hist"]),
            "hist_visible_walkable(bin10)": ckey(oc["vis1_walk_hist"]),
            "mean_by_facing": {f: round(oc["vis1_sum_by_facing"][f] / oc["vis1_n_by_facing"][f], 2) for f in oc["vis1_n_by_facing"]},
            "n_by_facing": ckey(oc["vis1_n_by_facing"]),
            "mean_by_in_spawn_room": {f: round(oc["vis1_sum_by_room"][f] / oc["vis1_n_by_room"][f], 2) for f in oc["vis1_n_by_room"]},
            "n_by_in_spawn_room": ckey(oc["vis1_n_by_room"]),
            "mean": round(sum(oc["vis1_sum_by_facing"].values()) / max(1, sum(oc["vis1_n_by_facing"].values())), 2),
        }
        res["visibility_multi_mouse_frames_cells_per_mouse_hist(bin10)"] = ckey(oc["vis_per_mouse_multi"])
        res["vision_range_single_mouse_no_enemy"] = {
            "max_euclid": quantiles(o.lists["v1_max_euclid"]),
            "max_forward_along_facing": quantiles(o.lists["v1_max_forward"]),
            "min_forward_(negative=behind)": quantiles(o.lists["v1_min_forward"]),
            "max_lateral": quantiles(o.lists["v1_max_lateral"]),
            "max_manhattan": quantiles(o.lists["v1_max_manhattan"]),
            "share_of_visible_cells_behind": quantiles(o.lists["v1_behind_share"]),
            "n_visible": quantiles(o.lists["v1_n_visible"]),
            "cells_total": o.n["v1_cells"],
            "share_cells_with_lateral_gt_forward": share(o.n["v1_lat_gt_fwd"], o.n["v1_cells"]),
            "share_cells_on_lateral_line(forward=0)": share(o.n["v1_fwd0_lateral"], o.n["v1_cells"]),
            "visible_cells_by_forward_distance": ckey(o.c["v1_cell_forward_dist"]),
            "max_euclid_hist(bin5)": ckey(C(int(v // 5 * 5) for v in o.lists["v1_max_euclid"])),
            "max_forward_hist": ckey(C(min(60, int(v)) for v in o.lists["v1_max_forward"])),
        }
        R = pooled_reach[k]
        res["straight_reach_along_facing_vs_union_map"] = {
            "samples": R.n["samples"],
            "reach_end": ckey(R.c["reach_end"]),
            "wall_bounded_reach_hist": ckey(R.c["wall_bounded_reach"]),
            "unseen_bounded_reach_hist": ckey(R.c["truncated_reach"]),
            "unexplained_truncation_reach_hist(no mouse on last visible cell)": ckey(R.c["truncated_reach_unseen_after_nothing"]),
            "unexplained_truncation_union_corridor_len": ckey(R.c["unexplained_truncation_union_len"]),
            "wall_bounded_reach_quantiles": quantiles(R.lists["wall_bounded_reach_raw"]),
            "truncated_with_known_walkable_beyond": R.n["truncated_with_known_walkable_beyond"],
            "reach_hist_when_truncated_and_union_continues": ckey(R.c["truncated_known_beyond_reach"]),
            "same_single_mouse_frames": ckey(R.c["truncated_known_beyond_reach_single"]),
            "union_len_minus_reach_when_truncated": ckey(R.c["truncated_union_len_minus_reach"]),
            "reach_quantiles": quantiles(R.lists["reach_all"]),
        }
        map_out["pooled"][k] = res
    # spawn rooms pooled
    side_rel = C()
    cos_list = []
    art_examples = []
    for room in spawn_all:
        for e in room["doors"]:
            cos_list.append(e["cos_to_centre"])
            side_rel["towards_centre(cos>0.7)" if e["cos_to_centre"] > 0.7 else "sideways(|cos|<=0.7)" if e["cos_to_centre"] >= -0.7 else "away(cos<-0.7)"] += 1
        if room["room_is_3x3_walkable"] and room["ring16_unknown"] <= 2 and len(art_examples) < 6:
            art_examples.append({"round": room["round"], "turn": room["turn"], "map": room["union_map_9x9"]})
    full = [r for r in spawn_all if r["room_is_3x3_walkable"] and r["ring16_unknown"] == 0]
    clean = [r for r in spawn_all if r["squad_bbox_size"][0] <= 3 and r["squad_bbox_size"][1] <= 3 and r["n_mice"] == 5]
    dists = []
    same_room = 0
    for rid, mr in map_out["per_round"].items():
        dists.extend(mr["spawn_room_distances"]["pairwise"])
        same_room += mr["spawn_room_distances"]["same_room_pairs"]
    map_out["pooled"]["spawn_rooms"] = {
        "n_expeditions": len(spawn_all),
        "n_mice_at_spawn_hist": ckey(C(r["n_mice"] for r in spawn_all)),
        "new_ids_at_spawn_hist": ckey(C(r["new_ids"] for r in spawn_all)),
        "squad_bbox_hist": ckey(C(json.dumps(r["squad_bbox_size"]) for r in spawn_all)),
        "room_is_3x3_walkable_share": share(sum(1 for r in spawn_all if r["room_is_3x3_walkable"]), len(spawn_all)),
        "clean_expeditions(5 mice within 3x3 at first frame)": len(clean),
        "clean_room_is_3x3_walkable_share": share(sum(1 for r in clean if r["room_is_3x3_walkable"]), len(clean)),
        "rooms_with_fully_known_ring": len(full),
        "door_offset_along_side_hist_fully_known_ring": ckey(C(str(e["offset_along_side"]) for r in full for e in r["doors"])),
        "door_flank_walls_hist_fully_known_ring": ckey(C(e["door_flank_walls(0-2)"] for r in full for e in r["doors"])),
        "straight_walkable_beyond_door_fully_known_ring": quantiles([e["straight_walkable_beyond_door"] for r in full for e in r["doors"]]),
        "door_direction_relative_to_centre_fully_known_ring": ckey(C("towards_centre(cos>0.7)" if e["cos_to_centre"] > 0.7 else "sideways(|cos|<=0.7)" if e["cos_to_centre"] >= -0.7 else "away(cos<-0.7)" for r in full for e in r["doors"])),
        "doors_per_room_hist_fully_known_ring": ckey(C(r["n_doors"] for r in full)),
        "ring16_walls_hist_fully_known_ring": ckey(C(r["ring16_known_walls"] for r in full)),
        "ring_corner_walkable_hist_fully_known_ring": ckey(C(r["ring_corner_walkable"] for r in full)),
        "doors_per_room_hist_all": ckey(C(r["n_doors"] for r in spawn_all)),
        "door_offset_along_side_hist": ckey(C(str(e["offset_along_side"]) for r in spawn_all for e in r["doors"])),
        "door_flank_walls_hist": ckey(C(e["door_flank_walls(0-2)"] for r in spawn_all for e in r["doors"])),
        "straight_walkable_beyond_door": quantiles([e["straight_walkable_beyond_door"] for r in spawn_all for e in r["doors"]]),
        "door_direction_relative_to_centre": ckey(side_rel),
        "door_cos_to_centre": quantiles(cos_list),
        "spawn_frame_visible_cells_walls_turn1": ckey(C("%d+%d" % (r["frame_cells"], r["frame_walls"]) for r in spawn_all if r["turn"] <= 1)),
        "radius_centre_(w-1)/2": quantiles([r["radius_centre_(w-1)/2"] for r in spawn_all]),
        "radius_centre_w//2": quantiles([r["radius_centre_w//2"] for r in spawn_all]),
        "radius_823_maps_(w-1)/2": quantiles([r["radius_centre_(w-1)/2"] for r in spawn_all if size_of(rounds_out, r["round"]) == 823]),
        "radius_911_maps_(w-1)/2": quantiles([r["radius_centre_(w-1)/2"] for r in spawn_all if size_of(rounds_out, r["round"]) == 911]),
        "radius_clean_823_(w-1)/2": quantiles([r["radius_centre_(w-1)/2"] for r in clean if size_of(rounds_out, r["round"]) == 823]),
        "radius_clean_823_w//2": quantiles([r["radius_centre_w//2"] for r in clean if size_of(rounds_out, r["round"]) == 823]),
        "radius_over_half": quantiles([round(r["radius_centre_(w-1)/2"] / (size_of(rounds_out, r["round"]) / 2.0), 4) for r in spawn_all]),
        "pairwise_room_distance_within_round": quantiles([round(x, 1) for x in dists]),
        "same_room_reused_pairs(dist<3)": same_room,
        "examples_union_map(R=room,D=door,.=walk,#=wall,?=unknown)": art_examples,
    }
    map_out["pooled"]["min_radius_reached_per_round"] = {rid: r["min_radius_reached"] for rid, r in rounds_out.items()}

    meta = {"raw": args.raw, "journal": args.journal,
            "policy_events": [{"ts": t, "policy": p, "source": s} for t, p, s in events],
            "bands": "rim: r>=0.935*half, mid: r>=0.85*half, inner: below; r=euclid from ((w-1)/2,(h-1)/2), half=w/2",
            "focus": "roundId prefix >= %d" % FOCUS_MIN}
    os.makedirs(args.out, exist_ok=True)
    dump(os.path.join(args.out, "rounds.json"), {"meta": meta, "rounds": rounds_out})
    dump(os.path.join(args.out, "opponents.json"), opp_out)
    dump(os.path.join(args.out, "map.json"), map_out)
    try:
        write_summary(os.path.join(args.out, "summary.md"), rounds_out, opp_out, map_out)
    except Exception as exc:  # keep JSON outputs even if the summary template breaks
        print("summary failed:", repr(exc), file=sys.stderr)
    print("wrote", args.out)


def size_of(rounds_out, rid):
    return rounds_out[rid]["map_size"][0]


def pairwise(sp):
    cs = [r["room_centre"] for r in sp]
    out = []
    same = 0
    for i in range(len(cs)):
        for j in range(i + 1, len(cs)):
            dd = math.hypot(cs[i][0] - cs[j][0], cs[i][1] - cs[j][1])
            out.append(round(dd, 2))
            if dd < 3:
                same += 1
    return {"pairwise": out, "same_room_pairs": same}


def dump(path, obj):
    with open(path, "w") as f:
        json.dump(obj, f, indent=1, default=lambda x: list(x) if isinstance(x, (set, tuple)) else str(x))


def write_summary(path, rounds_out, opp, mp):
    L = []
    P = L.append

    def q(d, k="p50"):
        return d.get(k) if d else None

    P("# DatsEscape test-server journal statistics\n")
    P("Generated by `journal_stats.py` (stdlib, read-only) from `.game-bot/surveyor-test/matches/datsescape-surveyor-test.raw.jsonl`. "
      "Bands: rim r>=0.935*half, mid r>=0.85*half, inner below (euclidean r from ((w-1)/2,(h-1)/2); for odd w this equals w//2). "
      "'focus' = roundId >= 18525 (pack/ring/customs2/customs21); 'all' = every round.\n")
    P("## Rounds\n")
    comp = [rid for rid, r in rounds_out.items() if r["complete"]]
    P("- %d round ids, %d complete (turns 1..>=895, >=750 frames): %s." % (len(rounds_out), len(comp), ", ".join(
        "%s(r%d)" % (rid.split('-')[0], rounds_out[rid]["site_round"]) for rid in comp)))
    for rid, r in rounds_out.items():
        P("  - %s (site round %d): %d frames (+%d without mice), turns %s-%s, map %s%s, policy %s%s" % (
            rid, r["site_round"], r["get_frames_with_mice"], r["get_frames_without_mice"], r["first_turn"], r["last_turn"],
            r["map_size"][0], "" if r["map_size_source"] == "server" else " (inferred)",
            ",".join("%s:%d" % (k, v) for k, v in r["policies_by_frames"].items()),
            ", complete" if r["complete"] else ""))
    for k in ("focus", "all"):
        o = opp["pooled"][k]
        e = o["per_complete_round_team_estimates"]
        P("\n## Opponents - %s (%d rounds, %d complete: %s)\n" % (k, len(o["rounds_used"]), len(o["complete_rounds_used"]), ", ".join(x.split('-')[0] for x in o["complete_rounds_used"])))
        P("- Team ids per complete round: median %s (range %s-%s); teams seen >=20 frames median %s; seen in one frame median %s; enemy mouse ids median %s." % (
            q(e["unique_team_ids"]), q(e["unique_team_ids"], "p0"), q(e["unique_team_ids"], "p100"),
            q(e["teams_with_>=20_frames"]), q(e["team_ids_seen_in_one_frame"]), q(e["unique_enemy_mouse_ids"])))
        P("- Team-count estimates per complete round: Chapman capture-recapture between halves (turn<=450 vs >450) median %s (range %s-%s); Chao1 with 100-turn blocks as occasions median %s (range %s-%s). The new-team curve does not saturate (roughly linear, ~15 new team ids per 100 turns), so these are lower-bound-ish (heterogeneous detection)." % (
            q(e["chapman_N"]), q(e["chapman_N"], "p0"), q(e["chapman_N"], "p100"), q(e["chao1_N"]), q(e["chao1_N"], "p0"), q(e["chao1_N"], "p100")))
        P("- teamId is stable within a round while mouse ids rotate: teams with >5 mouse ids median %s per round; teams re-met >100 cells away (new expedition) median %s; mouse ids per team hist %s; mouse ids with >1 teamId: %s." % (
            q(e["teams_with_more_than_5_mouse_ids"]), q(e["teams_revisited_>100_cells_away"]), o["mouse_ids_per_team_hist_pooled"], o["mouse_ids_with_multiple_team_ids"]))
        P("- Enemies per frame %s; frames with >=1 enemy %s. Enemies per 1000 visible walkable cell-frames: rim %s, mid %s, inner %s (visible cell-frames rim %s, mid %s, inner %s). Sighting share rim %s." % (
            o["enemies_per_frame_mean"], o["frames_with_enemy_share"],
            *[o["enemy_density_by_band"][b]["enemies_per_1000_visible_walkable"] for b in BANDS],
            *[o["enemy_density_by_band"][b]["visible_walkable_cell_frames"] for b in BANDS],
            o["enemy_sighting_share_by_band"]["rim"]))
        s_ = o["enemy_state"]
        es = sum(s_["hp_hist"].values())
        P("- Enemy state per sighting: hp=100 %s, hp<=50 %s; dashCooldown>0 %s (cd hist %s); immunity>0 %s; equipment boots %s belt %s armor %s cap %s; pocket coins>0 %s, cheese>0 %s; walked length hist %s." % (
            share(s_["hp_hist"].get("100", 0), es), share(sum(v for kk, v in s_["hp_hist"].items() if int(kk) <= 50), es),
            s_["dashCooldown_pos_share"], s_["dashCooldown_hist"], s_["immunity_pos_share"],
            s_["equipment_shares"].get("boots"), s_["equipment_shares"].get("belt"), s_["equipment_shares"].get("armor"), s_["equipment_shares"].get("cap"),
            s_["pocket_coins_pos_share"], s_["pocket_cheese_pos_share"], s_["walked_len_hist"]))
        m = o["enemy_movement"]
        P("- Enemy movement (t,t+1 pairs=%s): displacement %s; still %s; facing change %s; dashCooldown right after a dash starts %s." % (
            m["consecutive_pairs"], m["displacement_hist"], m["still_share"], m["facing_change_share"], m["dashCooldown_value_right_after_start"]))
        P("- AFK-like enemy mice (>=10 consecutive sightings on one cell) median %s per complete round; static teams (<=5 distinct cells, >=10 frames) median %s." % (
            q(e["afk_like_mice"]), q(e["teams_static"])))
        P("- Contact frames (min manhattan enemy-own): %s." % o["contact_frame_shares"])
        d = o["incoming_damage"]
        P("- Our hp-drop events per 100 mouse-turns (t,t+1 pairs=%s): %s; total %s; hp lost per 100 mouse-turns %s." % (
            d["own_mouse_turn_pairs"], d["hp_drop_events_per_100"], d["hp_drop_events_total_per_100"], d["hp_lost_per_100"]))
        P("- Drop sizes by source: %s. Nearest visible enemy at non-room drops: %s." % (d["drop_size_by_source"], d["enemy_hit_nearest_enemy_manhattan(prev_or_cur_frame)"]))
        dd = o["deaths"]
        P("- Deaths %s (%s per 100 mouse-frames), reasons %s; recalls %s (%s per 100)." % (
            dd["deaths"], dd["deaths_per_100_mouse_frames"], dd["death_reason_hist"], dd["recalls"], dd["recalls_per_100_mouse_frames"]))
        P("- Own dashes: %s orders with target; results %s; dash steps/requested top %s." % (
            o["own_commands"].get("dash_orders"), o["own_dash"]["dash_result_hist(completed|reason)"],
            dict(sorted(o["own_dash"]["dash_steps/requested"].items(), key=lambda kv: -kv[1])[:8])))
    P("\n- Server move errors (all rounds): %s. Note the recall rule: recall is refused while the squad has >=3 active mice." % opp["pooled"]["all"]["own_commands"]["post_errors_top"])
    t = opp["pooled"]["team_ids_across_rounds"]
    P("\n- teamIds never repeat across rounds (%d distinct ids, rounds-per-id %s): ids are per-round, so cross-round tracking is impossible." % (
        t["distinct_team_ids_all_rounds"], t["rounds_per_team_id_hist"]))
    da = opp["pooled"]["all"]["incoming_damage"]
    P("\n## Spawn-room overstay damage (new mechanic evidence)\n")
    P("- Mice that never left the 3x3 spawn room: drop-10 rate by turns since spawn %s." % {k2: v for k2, v in da["inroom_drop10_rate_by_turns_since_spawn"].items()})
    P("- By Chebyshev distance from the room (left=ever left; since>10): %s." % da["drop10_rate_by_chebyshev_from_spawn_room"])
    P("- Reading: from the 11th turn after spawn every turn spent in the room or its 1-cell ring (door) costs exactly 10 hp (death at ~turn 20 after spawn); at distance >=2 there is no such damage. Enemy 10-hp drops away from our mice are consistent with AFK teams dying the same way.")
    for k in ("all",):
        m = mp["pooled"][k]
        P("\n## Map (%s rounds pooled; per-round union of seen cells)\n" % k)
        P("- Known walkable cells by band %s, walls %s, wall share %s. Inner band is barely observed (only coin-fix rounds reached r~302)." % (
            m["known_walkable_by_band"], m["known_wall_by_band"], m["wall_share_of_known_by_band"]))
        P("- Corridor width per cell (min of wall-bounded horizontal/vertical runs, capped 20): %s." % m["cell_corridor_width_min_hv(capped20)"])
        P("- Wall-bounded horizontal runs: %s; vertical: %s." % (m["run_length_horizontal_bounded(capped40)"], m["run_length_vertical_bounded(capped40)"]))
        P("- 1-wide straight tunnel lengths: %s." % m["straight_1wide_tunnel_length(capped40)"])
        for b in BANDS:
            n = m["neighbourhood_by_band"][b]
            w9 = m["wall_density_9x9_windows_>=80pct_known_stride3_by_band"][b]
            P("- %s: dead-end share %s, corridor(2 nb) %s, junction(3-4 nb) %s, open 2x2 share %s, 9x9 wall density (fully known, stride 9) median %s (n=%s); (>=80%% known, stride 3) p25/p50/p75 %s/%s/%s (n=%s)." % (
                b, n["dead_end_share(1_walkable_nb)"], n["corridor_share(2)"],
                n["junction_share(3-4)"], m["open_2x2_share_by_band"][b],
                q(m["wall_density_fully_known_9x9_windows_by_band"][b]), m["wall_density_fully_known_9x9_windows_by_band"][b].get("n"),
                q(w9, "p25"), q(w9), q(w9, "p75"), w9.get("n")))
        P("- Resources per 10k known walkable cells: %s." % m["resources_per_10k_known_walkable_by_band"])
        v = m["visibility_single_mouse_frames"]
        P("- Visible cells+walls per single own mouse: mean %s, by facing %s, in spawn room %s (n=%s)." % (
            v["mean"], v["mean_by_facing"], v["mean_by_in_spawn_room"], v["n_by_in_spawn_room"]))
        vr = m["vision_range_single_mouse_no_enemy"]
        P("- Vision geometry (single mouse, no enemy, n=%s): no visible cell is ever behind the mouse (min forward offset always 0; behind share 0); cells on the lateral line forward=0 are visible (%s of cells); %s of cells have |lateral|>forward, i.e. a 180-degree half-plane, not a narrow cone. Max euclidean distance of a visible cell: median %s, p90 %s, max %s; max forward offset max %s." % (
            vr["max_euclid"].get("n"), vr["share_cells_on_lateral_line(forward=0)"], vr["share_cells_with_lateral_gt_forward"],
            q(vr["max_euclid"]), q(vr["max_euclid"], "p90"), q(vr["max_euclid"], "p100"), q(vr["max_forward_along_facing"], "p100")))
        sr = m["straight_reach_along_facing_vs_union_map"]
        P("- Straight reach along facing (all frames, every mouse, n=%s): ends %s; wall-bounded reach quantiles %s. Every truncation in single-mouse frames ends on an enemy-occupied cell; mice (ours and enemies) block line of sight. Unexplained truncations (no mouse on last cell): %s of samples. Conclusion: no range limit up to >=%s cells; vision = forward half-plane with wall and mouse occlusion." % (
            sr["samples"], sr["reach_end"], sr["wall_bounded_reach_quantiles"], share(sr["reach_end"].get("unseen_after_nothing", 0), sr["samples"]), q(sr["wall_bounded_reach_quantiles"], "p100")))
    s_ = mp["pooled"]["spawn_rooms"]
    P("\n## Spawn rooms\n")
    P("- %d expeditions detected (%d clean: 5 mice inside a 3x3 at the first frame). Rooms with all 16 ring cells known: %d; all are a 3x3 walkable room, ring of 15 walls + exactly 1 door (%s), door in the middle of a side (%s), flanked by walls on both sides (%s), door side facing the map centre (%s); straight walkable run beyond the door: %s." % (
        s_["n_expeditions"], s_["clean_expeditions(5 mice within 3x3 at first frame)"], s_["rooms_with_fully_known_ring"],
        s_["doors_per_room_hist_fully_known_ring"], s_["door_offset_along_side_hist_fully_known_ring"],
        s_["door_flank_walls_hist_fully_known_ring"], s_["door_direction_relative_to_centre_fully_known_ring"],
        s_["straight_walkable_beyond_door_fully_known_ring"]))
    P("- Spawn-frame visibility at turn 1: %s (cells+walls)." % s_["spawn_frame_visible_cells_walls_turn1"])
    P("- Room-centre radius on 823 maps (clean): %s (w odd so (w-1)/2 == w//2); on 911 maps %s; radius/half %s." % (
        s_["radius_clean_823_(w-1)/2"], s_["radius_911_maps_(w-1)/2"], s_["radius_over_half"]))
    P("- Each expedition spawns in a different room: pairwise room distance within a round %s; same room reused %s pairs. Dead mice keep their id on respawn, recalled mice get new ids (new ids at expedition start %s)." % (
        s_["pairwise_room_distance_within_round"], s_["same_room_reused_pairs(dist<3)"], s_["new_ids_at_spawn_hist"]))
    P("- Deepest radius reached per round: %s." % mp["pooled"]["min_radius_reached_per_round"])
    P("\n## Caveats\n")
    P("- Fog of war: all numbers come from our own vision (forward half-plane, occluded by walls and mice); enemies and map are sampled only where our mice were, overwhelmingly the rim. Focus rounds saw only 1 inner-band cell; mid/inner statistics come mostly from coin-fix rounds and are thin.")
    P("- Team counts are of teams that entered our vision; heterogeneous detection (spawn neighbours seen often, distant teams never) biases both Chapman and Chao1 low.")
    P("- Hits from behind are invisible (half-plane vision), so 'unexplained' 20/30/50 drops are most likely melee hits by unseen attackers; 'enemy_adjacent' requires a visible enemy within manhattan 1 in t or t+1.")
    P("- Missed GETs break t,t+1 pairs; movement/damage rates use only consecutive pairs. Early rounds (18511..18514-3dbb93) have no size field; size inferred from max coordinate.")
    P("- 'trap_reason_no_event' = move result reason 'trap' without a trapEvents entry (always 50 hp); trapEvents were reported only 9 times in the whole journal.")
    with open(path, "w") as f:
        f.write("\n".join(L) + "\n")


if __name__ == "__main__":
    main()
