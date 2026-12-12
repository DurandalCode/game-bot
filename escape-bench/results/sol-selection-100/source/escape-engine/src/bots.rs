//! Simple local policies for engine checks and first strategy comparisons.
//! They read the full World (omniscient), so they are diagnostic, not a model
//! of what a live bot can see.
use crate::api::MouseCmd;
use crate::engine::{TeamCmd, World};
use crate::model::*;
use crate::valid::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// grab coins until full, then walk to the exit
    Collector,
    /// collector that also dashes visible enemies from the side or back
    Raider,
    /// everybody waits (spawn-damage and penalty checks)
    Idle,
}

impl Policy {
    pub fn parse(s: &str) -> Option<Policy> {
        match s {
            "collector" => Some(Policy::Collector),
            "raider" => Some(Policy::Raider),
            "idle" => Some(Policy::Idle),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Policy::Collector => "collector",
            Policy::Raider => "raider",
            Policy::Idle => "idle",
        }
    }
}

pub fn decide(w: &World, t: usize, policy: Policy, exit_field: &[u32]) -> TeamCmd {
    let mut cmd = TeamCmd::default();
    if policy == Policy::Idle {
        return cmd;
    }
    let mut claimed: std::collections::HashSet<Pos> = std::collections::HashSet::new();
    let mut ends: std::collections::HashSet<Pos> = std::collections::HashSet::new();
    let turns_left = w.p.turns.saturating_sub(w.turn) as u32;
    for m in w.on_map(t).collect::<Vec<_>>() {
        let me = &w.mice[m];
        if policy == Policy::Raider {
            let best = dash_options(w, m, false)
                .into_iter()
                .filter(|(ti, _)| hit_damage(w, me.facing, w.mice[*ti].facing) > w.p.dmg_front && w.mice[*ti].immunity == 0)
                .max_by_key(|(ti, _)| w.mice[*ti].coins);
            if let Some((_, c)) = best {
                cmd.mice.push(c);
                continue;
            }
        }
        let speed = w.speed(me);
        let cap = w.p.carry_coins + if me.eq.belt { w.p.belt_bonus } else { 0 };
        let here = w.grid.idx(me.pos).map(|i| exit_field[i]).unwrap_or(u32::MAX);
        let go_home = me.coins >= cap || (me.coins > 0 && here.saturating_add(speed as u32 * 3) / speed as u32 >= turns_left);
        let tree = bfs_tree(w, me.pos, if go_home { speed } else { 60 }, true);
        let goal = if go_home {
            tree.keys().copied().min_by_key(|q| (w.grid.idx(*q).map(|i| exit_field[i]).unwrap_or(u32::MAX), tree[q].1))
        } else {
            tree.iter()
                .filter(|(q, _)| w.coins.contains_key(q) && !claimed.contains(q))
                .min_by_key(|(_, v)| v.1)
                .map(|(q, _)| *q)
                .or_else(|| tree.keys().copied().min_by_key(|q| w.grid.idx(*q).map(|i| exit_field[i]).unwrap_or(u32::MAX)))
        };
        let Some(goal) = goal else { continue };
        claimed.insert(goal);
        let Some(mut path) = route(&tree, goal) else { continue };
        path.truncate(speed);
        // own mice ending on one cell push each other back: keep end cells distinct
        while let Some(&end) = path.last() {
            if ends.contains(&end) || w.mice.iter().any(|o| o.alive && o.pos == end) {
                path.pop();
            } else {
                break;
            }
        }
        if path.is_empty() {
            ends.insert(me.pos);
            continue;
        }
        ends.insert(*path.last().unwrap());
        cmd.mice.push(MouseCmd { id: me.id.clone(), path: Some(path.iter().map(|q| [q.0, q.1]).collect()), ..Default::default() });
    }
    cmd
}
