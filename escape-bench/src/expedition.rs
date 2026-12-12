//! Observation-only experimental league policy. Instantiate once per team per round.
use crate::{
    api::{Arena, MouseCmd, P2},
    engine::TeamCmd,
};
use std::collections::{HashMap, HashSet, VecDeque};

pub type Profile = [i32; 6]; // scouts, plaza reward, novelty, banking threshold, risk penalty, recall
fn neighbors([x, y]: P2) -> [P2; 4] {
    [[x - 1, y], [x, y - 1], [x + 1, y], [x, y + 1]]
}
fn dist(a: P2, b: P2) -> i32 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs()
}
#[derive(Default)]
pub struct Expedition {
    floor: HashSet<P2>,
    walls: HashSet<P2>,
    visited: HashMap<P2, u32>,
    foot: HashMap<P2, u32>,
    coins: HashMap<P2, u32>,
    spawn: HashSet<P2>,
    prev_alive: bool,
    exit: Option<P2>,
    home: HashMap<P2, i32>,
    dirty: bool,
    explore_field: HashMap<P2, i32>,
    trusted_goal: bool,
    plaza: HashSet<P2>,
    goals: HashMap<String, P2>,
    traps: HashMap<P2, u32>,
}
impl Expedition {
    pub fn decide(&mut self, a: &Arena, p: Profile, remaining: u32) -> TeamCmd {
        let t = a.turn_no + 1;
        let new = !self.prev_alive && !a.mice.is_empty();
        self.prev_alive = !a.mice.is_empty();
        if new {
            self.goals.clear();
            for m in &a.mice {
                self.spawn.insert(m.position);
            }
        }
        let mut changed = Vec::new();
        for &q in &a.cells {
            if self.floor.insert(q) {
                changed.push(q);
            }
            self.walls.remove(&q);
            self.coins.remove(&q);
        }
        for &q in &a.walls {
            if self.floor.remove(&q) {
                changed.push(q);
            }
            self.walls.insert(q);
        }
        for pile in &a.coins {
            let [x, y] = pile.position;
            let n = pile.amount_or_one();
            self.coins.insert([x, y], n);
        }
        for m in &a.mice {
            self.visited.insert(m.position, t);
        }
        for m in &a.moves {
            if !m.alive && m.completed && m.reason.is_empty() && self.exit != Some(m.position) {
                self.exit = Some(m.position);
                self.dirty = true;
            }
        }
        for tr in &a.trap_events {
            self.traps.insert(tr.position, t);
        }
        self.dirty |= !changed.is_empty();
        for [x, y] in changed {
            for u in x - 1..=x + 1 {
                for v in y - 1..=y + 1 {
                    let c = [u, v];
                    if !self.spawn.contains(&c)
                        && (u - 1..=u + 1)
                            .all(|i| (v - 1..=v + 1).all(|j| self.floor.contains(&[i, j])))
                    {
                        self.plaza.insert(c);
                    } else {
                        self.plaza.remove(&c);
                    }
                }
            }
        }
        if let Some(e) = self.exit {
            if self.dirty {
                self.home.clear();
                let mut q = VecDeque::from([e]);
                self.home.insert(e, 0);
                while let Some(k) = q.pop_front() {
                    let d = self.home[&k];
                    for u in neighbors(k) {
                        if self.floor.contains(&u) && !self.home.contains_key(&u) {
                            self.home.insert(u, d + 1);
                            q.push_back(u);
                        }
                    }
                }
                self.dirty = false;
            }
        }
        // The global variants route scouts through known corridors. A suspected
        // plaza remains a hypothesis until an observed evacuation.
        let global = p[5] > 0 || p[2] == 3;
        if global && self.exit.is_none() && (t % 4 == 1 || self.explore_field.is_empty()) {
            self.explore_field.clear();
            let remote = |q: &P2| self.spawn.iter().all(|sp| dist(*sp, *q) > 9);
            let mut queue: VecDeque<_> = self
                .plaza
                .iter()
                .filter(|q| !self.visited.contains_key(*q) && remote(q))
                .copied()
                .collect();
            self.trusted_goal = !queue.is_empty();
            if queue.is_empty() {
                queue.extend(
                    self.floor
                        .iter()
                        .filter(|q| {
                            !self.spawn.contains(*q)
                                && !self.visited.contains_key(*q)
                                && remote(q)
                                && neighbors(**q)
                                    .iter()
                                    .any(|u| !self.walls.contains(u) && !self.floor.contains(u))
                        })
                        .copied(),
                );
            }
            if queue.is_empty() {
                queue.extend(
                    self.floor
                        .iter()
                        .filter(|q| !self.visited.contains_key(*q) && remote(q))
                        .copied(),
                );
            }
            for &q in &queue {
                self.explore_field.insert(q, 0);
            }
            while let Some(k) = queue.pop_front() {
                let d = self.explore_field[&k];
                for u in neighbors(k) {
                    if self.floor.contains(&u) && !self.explore_field.contains_key(&u) {
                        self.explore_field.insert(u, d + 1);
                        queue.push_back(u);
                    }
                }
            }
        }
        let mut reserved: HashSet<_> = a.mice.iter().map(|m| m.position).collect();
        let mut cmd = TeamCmd::default();
        let mut taking = HashSet::new();
        for (i, m) in a.mice.iter().enumerate() {
            let start = m.position;
            reserved.remove(&start);
            let home = self.home.get(&start).copied();
            let banking = home.is_some()
                && (m.pocket.coins >= p[3] as u32
                    || remaining < 30
                    || a.mice.len() <= 3
                    || (self.coins.is_empty() && m.pocket.coins > 0));
            let scout = i < p[0] as usize && self.exit.is_none();
            if scout {
                let goal = self
                    .goals
                    .get(&m.id)
                    .copied()
                    .filter(|q| self.plaza.contains(q) && !self.visited.contains_key(q));
                if let Some(q) = goal.or_else(|| {
                    self.plaza
                        .iter()
                        .filter(|q| !self.visited.contains_key(*q) && !taking.contains(*q))
                        .min_by_key(|&&q| (dist(start, q), q))
                        .copied()
                }) {
                    taking.insert(q);
                    self.goals.insert(m.id.clone(), q);
                } else {
                    self.goals.remove(&m.id);
                }
            }
            let goal = self.goals.get(&m.id).copied().filter(|_| scout);
            let mut nodes = vec![(start, 0usize, 0u32, 0i32)];
            let mut seen = HashSet::from([start]);
            let mut at = 0;
            let mut best = None;
            while at < nodes.len() {
                let (k, _, d, h) = nodes[at];
                if d > 0 && !reserved.contains(&k) {
                    let steps = i64::from(d);
                    let novelty = if self.visited.contains_key(&k) { 0 } else { 10 };
                    let age = t - self.foot.get(&k).copied().unwrap_or(0);
                    let unknown = neighbors(k)
                        .iter()
                        .filter(|q| !self.floor.contains(*q) && !self.walls.contains(*q))
                        .count() as i64;
                    let coin = i64::from(
                        self.coins
                            .get(&k)
                            .copied()
                            .unwrap_or(0)
                            .min((5 + 2 * m.equipment.belt).saturating_sub(m.pocket.coins)),
                    );
                    let mut v = (novelty + unknown * 3) * i64::from(p[2])
                        + i64::from(age.min(60))
                        + steps * 2
                        + coin * if scout { 5 } else { 65 };
                    if global && self.exit.is_none() && (i < p[0].max(3) as usize || p[5] > 0) {
                        if let (Some(a), Some(b)) =
                            (self.explore_field.get(&start), self.explore_field.get(&k))
                        {
                            v += i64::from(a - b) * if self.trusted_goal { 200 } else { 75 };
                            if *b == 0 && !self.visited.contains_key(&k) {
                                v += 300;
                            }
                        }
                    }
                    if let Some(g) = goal.filter(|_| !global) {
                        v += i64::from(p[1]) * i64::from(dist(start, g) - dist(k, g));
                        if g == k {
                            v += 500;
                        }
                    }
                    if let Some(h0) = home {
                        if let Some(h1) = self.home.get(&k) {
                            v += i64::from(h0 - h1) * if banking { 160 } else { 8 };
                            if self.exit == Some(k) {
                                v += if banking {
                                    1000
                                } else if m.pocket.coins > 0 {
                                    120
                                } else {
                                    -200
                                };
                            }
                        }
                    }
                    v -= i64::from(h * p[4]);
                    if self.spawn.contains(&k) {
                        v -= 250;
                    }
                    let tie = (v, steps, -k[0], -k[1]);
                    if best.is_none_or(|(b, _)| tie > b) {
                        best = Some((tie, at));
                    }
                }
                if d < m.speed {
                    for u in neighbors(k) {
                        if self.floor.contains(&u)
                            && (!self.spawn.contains(&u) || self.spawn.contains(&k))
                            && seen.insert(u)
                        {
                            let hazard = i32::from(self.traps.get(&u).is_some_and(|n| t - n >= 6))
                                + 2 * i32::from(
                                    a.traps.iter().any(|b| b.active && dist(b.position, u) <= 2),
                                );
                            nodes.push((u, at, d + 1, h + hazard));
                        }
                    }
                }
                at += 1;
            }
            if let Some((_, mut k)) = best {
                let end = nodes[k].0;
                reserved.insert(end);
                let mut path = vec![];
                while k != 0 {
                    path.push(nodes[k].0);
                    self.foot.insert(nodes[k].0, t);
                    k = nodes[k].1;
                }
                path.reverse();
                cmd.mice.push(MouseCmd {
                    id: m.id.clone(),
                    path: Some(path),
                    ..Default::default()
                });
            } else {
                reserved.insert(start);
                cmd.mice.push(MouseCmd {
                    id: m.id.clone(),
                    facing: Some(
                        match m.facing.as_str() {
                            "up" => "right",
                            "right" => "down",
                            "down" => "left",
                            _ => "up",
                        }
                        .into(),
                    ),
                    ..Default::default()
                });
            }
        }
        if p[5] > 0
            && remaining > 100
            && !a.mice.is_empty()
            && a.mice.len() <= 2
            && a.mice.iter().all(|m| m.pocket.coins == 0)
            && self.exit.is_none()
        {
            cmd.recall = true;
            cmd.mice.clear();
        }
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MouseDto, MoveResult, Pocket};
    fn mouse(x: i32, coins: u32) -> MouseDto {
        MouseDto {
            id: "a".into(),
            position: [x, 0],
            hp: 100,
            speed: 5,
            facing: "right".into(),
            pocket: Pocket { coins, cheese: 0 },
            ..Default::default()
        }
    }
    const P: Profile = [1, 60, 8, 3, 18, 0];
    #[test]
    fn stops_on_known_exit_with_full_cargo() {
        let mut e = Expedition::default();
        let a = Arena {
            cells: (0..5).map(|x| [x, 0]).collect(),
            mice: vec![mouse(0, 5)],
            moves: vec![MoveResult {
                alive: false,
                completed: true,
                position: [3, 0],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            e.decide(&a, P, 900).mice[0].path.as_ref().unwrap().last(),
            Some(&[3, 0])
        );
    }
    #[test]
    fn avoids_unseen_shortcut() {
        let mut e = Expedition::default();
        let a = Arena {
            cells: vec![[0, 0], [1, 0], [3, 0]],
            mice: vec![mouse(0, 0)],
            ..Default::default()
        };
        assert_eq!(e.decide(&a, P, 900).mice[0].path, Some(vec![[1, 0]]));
    }
    #[test]
    fn recall_clears_actions() {
        let mut e = Expedition::default();
        let a = Arena {
            cells: vec![[0, 0], [1, 0]],
            mice: vec![mouse(0, 0)],
            ..Default::default()
        };
        let c = e.decide(&a, [0, 0, 9, 3, 14, 1], 899);
        assert!(c.recall && c.mice.is_empty());
    }
}
