"""Balance of training rounds 48-50 (2026-12-12) from the sanitized replays.

Input: the two streams of escape-bench/results/replays-speed8 (main, d4670eb):
    python3 analyze.py [REPLAYS_DIR]        # default ../replays-speed8
Reads turns.jsonl.gz / wire.jsonl.gz (or the unpacked *.jsonl / *.raw.jsonl).
Writes summary.json next to this script and prints the tables of report.md.

Pairing: an order is the body of an accepted POST /api/move (status 200,
code 0, no errors) for (roundId, turnNo = t); its result is the `moves` entry
with the same mouseId in the frame turnNo t + 1 of the same round. Excluded:
turns with more than one accepted order, frames seen twice with different
bodies, gaps (no frame t or t + 1), the turn of a policy switch, orders the
turns stream does not mark `accepted`.
Nothing here is a fit: every number is a count over the pairs.
"""
import collections
import gzip
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROUNDS = {'18557-a11840': 48, '18558-993201': 49, '18559-03e935': 50}
DIRS = {'up': (0, -1), 'down': (0, 1), 'left': (-1, 0), 'right': (1, 0)}


def stream(d, packed, plain):
    p = d / packed
    if p.exists():
        return [json.loads(l) for l in gzip.open(p, 'rt')]
    return [json.loads(l) for l in open(d / plain)]


def load(d):
    wire = stream(d, 'wire.jsonl.gz', 'datsescape-surveyor-test.raw.jsonl')
    turns = stream(d, 'turns.jsonl.gz', 'datsescape-surveyor-test.jsonl')
    frames, dup_conflict = {}, set()
    orders = collections.defaultdict(list)
    for w in wire:
        if w['path'] == '/api/arena':
            a = json.loads(w['response'])
            k = (a['roundId'], a['turnNo'])
            if k in frames and frames[k] != a:
                dup_conflict.add(k)
            frames[k] = a
        elif w['path'] == '/api/move':
            cmd = json.loads(w['request'])
            resp = json.loads(w['response']) if w['response'] else None
            if w['status'] == 200 and resp and resp.get('code') == 0 and not resp.get('errors'):
                orders[(cmd['roundId'], cmd['turnNo'])].append(cmd)
    accepted, switch = set(), set()
    pending = False
    for t in turns:
        if t['event'] == 'resumed':
            pending = True
            continue
        if t['event'] == 'turn':
            k = (t['round_id'], t['tick'])
            if t['submission'] == 'accepted':
                accepted.add(k)
            if pending:
                switch.add(k)
                pending = False
    return frames, dup_conflict, orders, accepted, switch


def rel_damage(att, tgt):
    if att == tgt:
        return 50
    if DIRS[att] == tuple(-x for x in DIRS[tgt]):
        return 20
    return 30


def main():
    d = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE.parent / 'replays-speed8'
    frames, dup_conflict, orders, accepted, switch = load(d)
    excl = collections.Counter()
    out = {}
    for rid, rno in ROUNDS.items():
        R = collections.Counter()
        speed = collections.Counter()      # (who, boots, speed)
        walked = collections.Counter()     # enemy cells walked last turn, by boots
        moves = collections.Counter()      # (ordered len, boots, steps, completed, reason)
        dashes = collections.Counter()     # (ordered len, boots, completed, reason)
        too_long = collections.Counter()
        cool = collections.Counter()       # turns from dash to dashCooldown 0
        imm_first = collections.Counter()  # first immunityTurns seen after the exit
        imm_max = 0
        hits = collections.Counter()       # (expected, observed drop, armor)
        recalls = collections.Counter()
        squad = collections.Counter()
        turns_seen = sorted(t for (r, t) in frames if r == rid)
        ntime = collections.Counter()
        for t in turns_seen:
            a = frames[(rid, t)]
            ntime[round(a['nextTurnIn'], 1)] += 1
            mice = a.get('mice') or []
            if mice:
                squad[len(mice)] += 1
            for m in mice:
                speed[('own', m['equipment']['boots'], m['speed'])] += 1
                imm_max = max(imm_max, m['immunityTurns'])
            for e in a.get('enemy') or []:
                speed[('enemy', e['equipment']['boots'], e['speed'])] += 1
                if e.get('walked'):
                    walked[(e['equipment']['boots'], len(e['walked']) - 1)] += 1
        # immunity counters per own mouse: the first non-zero value after a 0-run in the start zone
        last = {}
        for t in turns_seen:
            for m in frames[(rid, t)].get('mice') or []:
                v = m['immunityTurns']
                if v > 0 and last.get(m['id'], 0) == 0:
                    imm_first[v] += 1
                last[m['id']] = v
        for t in turns_seen:
            k, k1 = (rid, t), (rid, t + 1)
            if k not in orders:
                continue
            if len(orders[k]) > 1:
                excl['several_orders'] += 1
                continue
            if k1 not in frames:
                excl['gap_next_frame'] += 1
                continue
            if k in dup_conflict or k1 in dup_conflict:
                excl['duplicate_conflict'] += 1
                continue
            if k in switch:
                excl['policy_switch'] += 1
                continue
            if k not in accepted:
                excl['not_marked_accepted'] += 1
                continue
            a, b = frames[k], frames[k1]
            cmd = orders[k][0]
            R['paired_turns'] += 1
            own = {m['id']: m for m in a.get('mice') or []}
            own1 = {m['id']: m for m in b.get('mice') or []}
            enemies = {e['id']: e for e in a.get('enemy') or []}
            enemies1 = {e['id']: e for e in b.get('enemy') or []}
            res = {r['mouseId']: r for r in b.get('moves') or []}
            if cmd.get('recall'):
                rr = [r for r in res.values() if r['action'] == 'recall']
                recalls[(len(own), bool(rr))] += 1
            for c in cmd['mice']:
                m = own.get(c['id'])
                r = res.get(c['id'])
                if m is None or r is None:
                    R['order_without_mouse_or_result'] += 1
                    continue
                boots = m['equipment']['boots']
                n = len(c.get('path') or [])
                if c.get('target'):
                    dashes[(n - 1, boots, r['action'], r['completed'], r.get('reason'))] += 1
                    if r['action'] == 'dash' and r['completed']:
                        # cooldown: turns until dashCooldown returns to 0
                        for dt in range(1, 12):
                            f = frames.get((rid, t + dt))
                            mm = next((x for x in (f or {}).get('mice') or [] if x['id'] == c['id']), None)
                            if mm is None:
                                break
                            if mm['dashCooldown'] == 0:
                                cool[dt] += 1
                                break
                        e, e1 = enemies.get(c['target']), enemies1.get(c['target'])
                        moved = e1 is not None and e1['position'] != e['position'] if e else True
                        if e and e1 and not moved and e1['immunityTurns'] == 0 and e['immunityTurns'] == 0:
                            hits[(rel_damage(r['facing'], e['facing']), e['hp'] - e1['hp'], e['equipment']['armor'])] += 1
                elif n:
                    moves[(n, boots, r['action'], r['steps'], r['completed'], r.get('reason'))] += 1
                    if n > m['speed']:
                        too_long[(n, m['speed'], r['action'], r['steps'], r.get('reason'))] += 1
        s = {
            'round': rno,
            'frames': len(turns_seen),
            'first_last_turn': [turns_seen[0], turns_seen[-1]] if turns_seen else None,
            'nextTurnIn': dict(ntime.most_common(5)),
            'paired': dict(R),
            'speed': {f'{w} boots={b} speed={v}': c for (w, b, v), c in sorted(speed.items())},
            'enemy_walked_cells': {f'boots={b} cells={n}': c for (b, n), c in sorted(walked.items())},
            'max_enemy_walked_no_boots': max([n for (b, n) in walked if not b], default=None),
            'max_enemy_walked_boots': max([n for (b, n) in walked if b], default=None),
            'moves': {f'len={n} boots={b} {act} steps={st} completed={co} reason={re}': c
                      for (n, b, act, st, co, re), c in sorted(moves.items(), key=str)},
            'max_move_completed_no_boots': max([st for (n, b, act, st, co, re) in moves if not b and act == 'move'], default=None),
            'orders_longer_than_speed': {str(k): c for k, c in too_long.items()},
            'dashes': {f'cells={n} boots={b} {act} completed={co} reason={re}': c
                       for (n, b, act, co, re), c in sorted(dashes.items(), key=str)},
            'max_dash_completed': max([n for (n, b, act, co, re) in dashes if act == 'dash' and co], default=None),
            'dash_cooldown_back_to_0_after_turns': dict(sorted(cool.items())),
            'immunity_max': imm_max,
            'immunity_first_value_after_exit': dict(sorted(imm_first.items())),
            'hits_expected_vs_drop': {f'expected={x} drop={y} armor={z}': c for (x, y, z), c in sorted(hits.items())},
            'recall_orders_by_squad': {f'mice={n} recalled={ok}': c for (n, ok), c in sorted(recalls.items())},
            'squad_sizes_in_frames': dict(sorted(squad.items())),
        }
        out[rid] = s
    out['excluded'] = dict(excl)
    (HERE / 'summary.json').write_text(json.dumps(out, indent=1, ensure_ascii=False))
    for rid, s in out.items():
        print(rid, json.dumps(s, ensure_ascii=False, indent=1))


if __name__ == '__main__':
    main()
