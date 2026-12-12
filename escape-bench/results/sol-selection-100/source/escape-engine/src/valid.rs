//! Legal actions: reachable cells within a step budget, routes, dash options.
//! Works on any World, including the shadow's (unknown cells count as floor).
use crate::api::MouseCmd;
use crate::engine::World;
use crate::model::*;
use std::collections::{HashMap, VecDeque};

/// Can a mouse standing on `from` step into `to` (no wall, border, spawn entry)?
pub fn can_step(w: &World, from: Pos, to: Pos) -> bool {
    let t = w.grid.tile(to);
    t.walkable() && !(t.is_spawn() && !w.grid.tile(from).is_spawn())
}

/// BFS from `start` up to `max` steps; returns cell -> parent.
pub fn bfs_tree(w: &World, start: Pos, max: usize, avoid_traps: bool) -> HashMap<Pos, (Pos, usize)> {
    let mut seen: HashMap<Pos, (Pos, usize)> = HashMap::new();
    seen.insert(start, (start, 0));
    let mut q = VecDeque::from([start]);
    while let Some(p) = q.pop_front() {
        let d = seen[&p].1;
        if d >= max {
            continue;
        }
        for dir in Dir::ALL {
            let n = dir.step(p);
            if seen.contains_key(&n) || !can_step(w, p, n) {
                continue;
            }
            if avoid_traps && w.traps.iter().any(|t| t.pos == n) {
                continue;
            }
            seen.insert(n, (p, d + 1));
            q.push_back(n);
        }
    }
    seen
}

pub fn route(tree: &HashMap<Pos, (Pos, usize)>, goal: Pos) -> Option<Vec<Pos>> {
    let mut out = Vec::new();
    let mut cur = goal;
    loop {
        let &(parent, d) = tree.get(&cur)?;
        if d == 0 {
            break;
        }
        out.push(cur);
        cur = parent;
    }
    out.reverse();
    Some(out)
}

/// Distance field over walkable cells to the given goals (u32::MAX = unreachable).
pub fn distance_field(w: &World, goals: &[Pos]) -> Vec<u32> {
    w.grid.bfs(goals)
}

/// Every dash this mouse may start now: (enemy index, command).
pub fn dash_options(w: &World, m: usize, boost: bool) -> Vec<(usize, MouseCmd)> {
    let me = &w.mice[m];
    if w.turn < me.dash_ready_at || (boost && me.cheese < w.p.dash_boost_cost) {
        return vec![];
    }
    let range = if boost { w.p.dash_boosted_range } else { w.p.dash_range } + if me.eq.boots { w.p.boots_bonus } else { 0 };
    let tree = bfs_tree(w, me.pos, range, true);
    let (fx, fy) = me.facing.delta();
    let mut out = Vec::new();
    for (ti, e) in w.mice.iter().enumerate() {
        if !e.alive || e.team == me.team || !w.sees(m, e.pos) {
            continue;
        }
        let stop = (e.pos.0 - fx, e.pos.1 - fy);
        let Some(mut path) = route(&tree, stop) else { continue };
        path.push(e.pos);
        out.push((
            ti,
            MouseCmd { id: me.id.clone(), path: Some(path.iter().map(|q| [q.0, q.1]).collect()), target: Some(e.id.clone()), boost, ..Default::default() },
        ));
    }
    out
}

/// Damage a dash would deal (before armor/immunity) given current facings.
pub fn hit_damage(w: &World, attacker: Dir, target: Dir) -> i32 {
    if attacker == target {
        w.p.dmg_back
    } else if attacker == target.opposite() {
        w.p.dmg_front
    } else {
        w.p.dmg_side
    }
}
