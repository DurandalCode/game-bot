//! Optional tactical policies over Navigator v2. Decisions use the team's Arena only.
use super::*;
use crate::{model::Dir, params::Params};
use std::cmp::Reverse;

const GENES: [i32; 6] = [4, 1, 10, 3, 0, 6];

fn paths(
    n: &Navigator,
    start: usize,
    limit: u32,
    allow: impl Fn(usize) -> bool,
) -> HashMap<usize, (usize, u32)> {
    let mut tree = HashMap::from([(start, (start, 0))]);
    let mut queue = VecDeque::from([start]);
    while let Some(at) = queue.pop_front() {
        let d = tree[&at].1;
        if d == limit {
            continue;
        }
        for to in n.cells[at].edges {
            if to == NONE
                || tree.contains_key(&to)
                || (n.cells[to].spawn && !n.cells[at].spawn)
                || !allow(to)
            {
                continue;
            }
            tree.insert(to, (at, d + 1));
            queue.push_back(to);
        }
    }
    tree
}
fn path(n: &Navigator, tree: &HashMap<usize, (usize, u32)>, mut at: usize) -> Vec<P2> {
    let mut out = vec![];
    while tree[&at].0 != at {
        out.push(n.cells[at].pos);
        at = tree[&at].0;
    }
    out.reverse();
    out
}
fn replace(n: &mut Navigator, cmd: &mut TeamCmd, id: &str, action: MouseCmd) {
    // Movement feedback on the next turn must be attributed to the actual command.
    n.previous_paths.remove(id);
    if action.target.is_none() {
        if let Some(p) = &action.path {
            n.previous_paths.insert(id.into(), p.clone());
        }
    }
    *cmd.mice.iter_mut().find(|m| m.id == id).unwrap() = action;
}
fn walk(id: &str, p: Vec<P2>) -> MouseCmd {
    MouseCmd {
        id: id.into(),
        path: Some(p),
        ..Default::default()
    }
}
fn unsafe_cell(n: &Navigator, i: usize, turn: u32, balls: &HashSet<usize>) -> bool {
    balls.contains(&i) || n.cells[i].static_armed_at.is_some_and(|t| turn >= t)
}
fn endpoint(a: &Arena, cmd: &TeamCmd, id: &str) -> P2 {
    cmd.mice
        .iter()
        .find(|c| c.id == id)
        .and_then(|c| c.path.as_ref()?.last().copied())
        .unwrap_or_else(|| a.mice.iter().find(|m| m.id == id).unwrap().position)
}

mod courier_trail;
mod customs;
mod exit_queue;
mod score_risk;
mod teleport_scout;

pub use courier_trail::CourierTrail;
pub use customs::{Customs, HitAndLoot};
pub use exit_queue::ExitQueue;
pub use score_risk::ScoreRisk;
pub use teleport_scout::TeleportScout;

#[cfg(test)]
mod tests;
