//! Optional combat overlay. All decisions use only the current arena.
use crate::{
    api::{Arena, MouseCmd, P2},
    customs_genome::Genome,
    engine::TeamCmd,
    model::Dir,
    params::Params,
};
use std::collections::{HashMap, HashSet, VecDeque};

pub(crate) fn route(cells: &HashSet<P2>, start: P2, end: P2, target: P2, limit: usize) -> Option<Vec<P2>> {
    let mut parent = HashMap::from([(start, start)]);
    let mut todo = VecDeque::from([(start, 0)]);
    while let Some((q, d)) = todo.pop_front() {
        if q == end {
            let mut path = vec![target];
            let mut here = q;
            while here != start {
                path.push(here);
                here = parent[&here];
            }
            path.reverse();
            return Some(path);
        }
        if d >= limit {
            continue;
        }
        for dir in Dir::ALL {
            let (x, y) = dir.delta();
            let n = [q[0] + x, q[1] + y];
            if n != target && cells.contains(&n) && !parent.contains_key(&n) {
                parent.insert(n, q);
                todo.push_back((n, d + 1));
            }
        }
    }
    None
}

/// Override movement for personally visible targets. Finish mode takes only
/// solo lethal hits, assuming unchanged facing and no enemy action.
pub fn engage(a: &Arena, c: &mut TeamCmd, finish: bool) {
    if a.enemy.is_empty() || c.recall {
        return;
    }
    let cells: HashSet<_> = a.cells.iter().copied().collect();
    engage_on(a, c, finish, &cells);
}

pub(crate) fn engage_on(a: &Arena, c: &mut TeamCmd, finish: bool, cells: &HashSet<P2>) {
    engage_with(a, c, finish, cells, None, None)
}

pub(crate) fn engage_with(
    a: &Arena,
    c: &mut TeamCmd,
    finish: bool,
    cells: &HashSet<P2>,
    remembered: Option<&HashSet<P2>>,
    genes: Option<&Genome>,
) {
    engage_timed(a, c, finish, cells, remembered, genes, false)
}

pub(crate) fn engage_timed(
    a: &Arena,
    c: &mut TeamCmd,
    finish: bool,
    cells: &HashSet<P2>,
    remembered: Option<&HashSet<P2>>,
    genes: Option<&Genome>,
    tempo: bool,
) {
    if a.enemy.is_empty() || c.recall {
        return;
    }
    let p = Params::default();
    let risk_percent = genes.map_or(0, |g| g.risk_percent);
    let mut busy: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
    let mut hp: Vec<_> = a.enemy.iter().map(|e| e.hp).collect();
    let mut armored: Vec<_> = a.enemy.iter().map(|e| e.equipment.armor > 0).collect();
    for m in &a.mice {
        if m.dash_cooldown != 0 {
            continue;
        }
        let Some(dir) = Dir::parse(&m.facing) else {
            continue;
        };
        let (dx, dy) = dir.delta();
        let bonus = if m.equipment.boots > 0 {
            p.boots_bonus
        } else {
            0
        };
        let normal = p.dash_range + bonus;
        let limit = if m.pocket.cheese >= p.dash_boost_cost {
            p.dash_boosted_range + bonus
        } else {
            normal
        };
        let min_damage = genes.map_or(0, |g| {
            if m.immunity_turns > 0 {
                g.min_damage.max(g.immune_min_damage)
            } else {
                g.min_damage
            }
        });
        let best = a
            .enemy
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                if hp[i] <= 0 || e.immunity_turns > 0 || !e.seen_by.as_ref()?.contains(&m.id) {
                    return None;
                }
                let end = [e.position[0] - dx, e.position[1] - dy];
                if end != m.position && busy.contains(&end) {
                    return None;
                }
                let facing = Dir::parse(&e.facing)?;
                let dmg = if armored[i] {
                    0
                } else if facing == dir {
                    p.dmg_back
                } else if facing == dir.opposite() {
                    p.dmg_front
                } else {
                    p.dmg_side
                };
                let kill = dmg >= hp[i];
                if !kill && (finish || dmg < min_damage as i32) {
                    return None;
                }
                // Prefer a fully visible path. Only an estimated lethal attack
                // can fall back to a recently observed part of the ring.
                let path = route(cells, m.position, end, e.position, limit).or_else(|| {
                    if !kill {
                        return None;
                    }
                    route(remembered?, m.position, end, e.position, limit)
                })?;
                let risk = if risk_percent > 0 {
                    crate::customs_v21::landing_risk(a, i, end, dir, m.hp, kill, &p)
                        * risk_percent as i32
                        / 100
                } else {
                    0
                };
                let priority = (
                    kill,
                    // A ready target can dash away before hits resolve.
                    dmg - hp[i] - risk + if tempo && e.dash_cooldown > 0 { 35 } else { 0 },
                    e.dash_cooldown > 0,
                    std::cmp::Reverse(path.len()),
                );
                Some((priority, i, end, dmg, path))
            })
            .max_by_key(|v| v.0);
        if let Some((_, i, end, dmg, path)) = best {
            busy.insert(end);
            hp[i] -= dmg;
            armored[i] = false;
            c.mice.retain(|v| v.id != m.id);
            c.mice.push(MouseCmd {
                id: m.id.clone(),
                target: Some(a.enemy[i].id.clone()),
                boost: path.len() - 1 > normal,
                path: Some(path),
                ..Default::default()
            });
        }
    }
}
