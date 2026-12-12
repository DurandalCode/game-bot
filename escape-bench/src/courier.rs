//! Route through observed corridors to the central exit or to a new cell toward it.
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    engine::TeamCmd,
    model::Dir,
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Default)]
struct Supply {
    coins: bool,
    cheese: bool,
    cap: bool,
    boots: bool,
    belt: bool,
}

impl Supply {
    fn value(self, m: &MouseDto) -> i32 {
        if self.coins && m.pocket.coins < 5 + 2 * u32::from(m.equipment.belt > 0) {
            return 65;
        }
        if self.cheese && m.pocket.cheese < 2 {
            return 55;
        }
        if (self.cap && m.equipment.cap == 0)
            || (self.boots && m.equipment.boots == 0)
            || (self.belt && m.equipment.belt == 0)
        {
            return 60;
        }
        0
    }
}

#[derive(Default)]
pub struct Courier {
    round: Option<String>,
    floor: HashSet<P2>,
    walls: HashSet<P2>,
    spawn_doors: HashSet<P2>,
    hatches: HashSet<P2>,
    supply: HashMap<P2, Supply>,
    ball_lanes: HashMap<P2, u32>,
    safe_steps: HashSet<P2>,
    orders: HashMap<String, Vec<P2>>,
    last_turn: Option<u32>,
}

fn step(p: P2, d: Dir) -> P2 {
    let (x, y) = d.delta();
    [p[0] + x, p[1] + y]
}

fn radius(p: P2, center: P2) -> i32 {
    ((p[0] - center[0]) as f64)
        .hypot((p[1] - center[1]) as f64)
        .round() as i32
}

impl Courier {
    fn observe(&mut self, a: &Arena) {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Self::default()
            };
        }
        for p in &a.cells {
            self.supply.remove(p);
        }
        for pile in &a.coins {
            self.supply.entry(pile.position).or_default().coins = true;
        }
        for pile in &a.cheese {
            self.supply.entry(pile.position).or_default().cheese = true;
        }
        for p in &a.belts {
            self.supply.entry(*p).or_default().belt = true;
        }
        for p in &a.caps {
            self.supply.entry(*p).or_default().cap = true;
        }
        for p in &a.boots {
            self.supply.entry(*p).or_default().boots = true;
        }
        self.floor.extend(a.cells.iter().copied());
        self.walls.extend(a.walls.iter().copied());
        self.hatches.extend(
            a.trap_events
                .iter()
                .filter(|e| e.kind == "hatch")
                .map(|e| e.position),
        );
        if self.last_turn.and_then(|t| t.checked_add(1)) == Some(a.turn_no) {
            for result in &a.moves {
                let Some(path) = self.orders.get(&result.mouse_id) else {
                    continue;
                };
                let steps = result.steps as usize;
                self.floor.extend(path.iter().copied().take(steps));
                self.safe_steps
                    .extend(path.iter().copied().take(steps.saturating_sub(1)));
                if result.completed && result.reason.is_empty() {
                    self.safe_steps.insert(result.position);
                }
                if let Some(&next) = path.get(steps) {
                    match result.reason.as_str() {
                        "spawn" => {
                            self.spawn_doors.insert(next);
                        }
                        "border" | "wall" => {
                            self.walls.insert(next);
                        }
                        _ => {}
                    }
                }
            }
        }
        self.last_turn = Some(a.turn_no);
        self.orders.clear();
        if a.mice.is_empty() {
            self.spawn_doors.clear();
        }

        self.ball_lanes
            .retain(|_, seen| a.turn_no.saturating_sub(*seen) <= 8);
        for ball in a.traps.iter().filter(|b| b.kind == "ball" && b.active) {
            let Some(mut dir) = Dir::parse(&ball.facing) else {
                continue;
            };
            let mut p = ball.position;
            self.ball_lanes.insert(p, a.turn_no);
            for _ in 0..6 {
                if self.walls.contains(&step(p, dir)) {
                    dir = dir.opposite();
                }
                if self.walls.contains(&step(p, dir)) {
                    break;
                }
                p = step(p, dir);
                self.ball_lanes.insert(p, a.turn_no);
            }
        }
    }

    pub fn decide(&mut self, a: &Arena, size: P2) -> TeamCmd {
        self.observe(a);
        let center = [size[0] / 2, size[1] / 2];
        let mut reserved: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
        let mut command = TeamCmd::default();
        for m in &a.mice {
            reserved.remove(&m.position);
            let mut order = MouseCmd {
                id: m.id.clone(),
                ..Default::default()
            };
            if m.hp <= 75
                && m.pocket.cheese > 0
                && self.ball_lanes.get(&m.position) != Some(&a.turn_no)
            {
                order.heal = Some(1);
            } else {
                let path = self.route(m, size, center, &reserved);
                if !path.is_empty() {
                    self.orders.insert(m.id.clone(), path.clone());
                    order.path = Some(path);
                }
            }
            reserved.insert(
                order
                    .path
                    .as_ref()
                    .and_then(|p| p.last())
                    .copied()
                    .unwrap_or(m.position),
            );
            if order.path.is_some() || order.heal.is_some() {
                command.mice.push(order);
            }
        }
        command
    }

    fn route(&self, m: &MouseDto, size: P2, center: P2, reserved: &HashSet<P2>) -> Vec<P2> {
        // A frontier is the first unknown square beyond a reachable passage. A
        // blocked probe becomes evidence on the next turn, even behind the head.
        let mut queue = VecDeque::from([(m.position, 0)]);
        let mut parent = HashMap::from([(m.position, m.position)]);
        let origin = radius(m.position, center);
        let mut best = None;
        let mut limit = i32::MAX;
        while let Some((p, d)) = queue.pop_front() {
            if d > limit {
                break;
            }
            let unknown = !self.floor.contains(&p);
            if d > 0 && !reserved.contains(&p) {
                let pickup = self.supply.get(&p).map_or(0, |item| item.value(m));
                if p == center || unknown || pickup > 0 {
                    let candidate = (
                        p == center,
                        4 * (origin - radius(p, center)) - 3 * d + pickup,
                        p,
                    );
                    if best.is_none_or(|old| candidate > old) {
                        best = Some(candidate);
                    }
                    limit = limit.min(d + 24);
                }
            }
            if unknown && d > 0 {
                continue;
            }
            let mut neighbors = Dir::ALL.map(|dir| step(p, dir));
            // Follow a previously crossed lane when equivalent paths exist.
            neighbors.sort_by_key(|q| !self.safe_steps.contains(q));
            for q in neighbors {
                if q[0] < 0
                    || q[1] < 0
                    || q[0] >= size[0]
                    || q[1] >= size[1]
                    || self.walls.contains(&q)
                    || self.spawn_doors.contains(&q)
                    || self.hatches.contains(&q)
                    || self.ball_lanes.contains_key(&q)
                    || parent.contains_key(&q)
                {
                    continue;
                }
                parent.insert(q, p);
                queue.push_back((q, d + 1));
            }
        }
        let Some((_, _, mut p)) = best else {
            return vec![];
        };
        let mut path = vec![];
        while p != m.position {
            path.push(p);
            p = parent[&p];
        }
        path.reverse();
        path.truncate(m.speed as usize);
        while path.last().is_some_and(|q| reserved.contains(q)) {
            path.pop();
        }
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MoveResult;

    #[test]
    fn only_a_consecutive_blocked_move_marks_the_next_cell() {
        let mut policy = Courier::default();
        let mut a = Arena {
            round_id: "one".into(),
            mice: vec![MouseDto {
                id: "m".into(),
                position: [1, 0],
                ..Default::default()
            }],
            ..Default::default()
        };
        policy.observe(&a);
        policy.orders.insert("m".into(), vec![[1, 1], [1, 2]]);
        a.turn_no = 1;
        a.moves.push(MoveResult {
            mouse_id: "m".into(),
            reason: "wall".into(),
            steps: 1,
            ..Default::default()
        });
        policy.observe(&a);
        assert!(policy.floor.contains(&[1, 1]));
        assert!(policy.walls.contains(&[1, 2]));
        policy.orders.insert("m".into(), vec![[1, 1], [2, 1]]);
        a.turn_no = 3;
        policy.observe(&a);
        assert!(!policy.walls.contains(&[2, 1]));
        a.round_id = "two".into();
        policy.observe(&a);
        assert!(policy.walls.is_empty());
    }
}
