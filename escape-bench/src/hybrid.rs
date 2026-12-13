//! Observation-only candidates for the calibrated benchmark. The side length
//! comes from the public arena size (missing from the original Arena DTO).
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    customs_v2::CustomsV2,
    engine::TeamCmd,
    model::Dir,
    pack::Patrol,
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Pack,
    Ring,
    Split,
    Adaptive,
    Rush,
    Research,
    Burst,
}
pub const MODES: [Mode; 5] = [
    Mode::Pack,
    Mode::Ring,
    Mode::Split,
    Mode::Adaptive,
    Mode::Rush,
];

#[derive(Default)]
pub struct Hybrid {
    pack: Patrol,
    customs: Option<CustomsV2>,
    round: Option<String>,
    floor: HashSet<P2>,
    walls: HashSet<P2>,
    blocked: HashSet<P2>,
    traversed: HashMap<P2, u32>,
    assigned: HashSet<String>,
    started: bool,
    hazards: HashSet<P2>,
    orders: Option<(u32, Vec<MouseCmd>)>,
}

fn radius(q: P2, c: P2) -> i32 {
    ((q[0] - c[0]) as f64).hypot((q[1] - c[1]) as f64).round() as i32
}
fn neighbors(q: P2) -> impl Iterator<Item = P2> {
    Dir::ALL.into_iter().map(move |d| {
        let (x, y) = d.delta();
        [q[0] + x, q[1] + y]
    })
}

impl Hybrid {
    pub fn decide(&mut self, a: &Arena, remaining: u32, side: i32, mode: Mode) -> TeamCmd {
        let center = [side / 2; 2];
        let ring = side / 2 - 18;
        if mode == Mode::Pack {
            return self.pack.decide(a, remaining);
        }
        if mode == Mode::Ring {
            return self.pack.ring(a, Some([side; 2]));
        }
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Default::default()
            };
        }
        if a.mice.is_empty() {
            self.started = false;
            self.assigned.clear();
            self.blocked.clear();
            self.orders = None;
            return self
                .customs
                .get_or_insert_with(CustomsV2::customs24)
                .decide(a, Some([side; 2]));
        }
        self.floor.extend(a.cells.iter().copied());
        self.walls.extend(a.walls.iter().copied());
        if let Some((turn, previous)) = self.orders.take() {
            if turn + 1 == a.turn_no {
                for r in &a.moves {
                    let Some(path) = previous
                        .iter()
                        .find(|m| m.id == r.mouse_id)
                        .and_then(|v| v.path.as_ref())
                    else {
                        continue;
                    };
                    for &q in path.iter().take(r.steps as usize) {
                        self.traversed.insert(q, turn);
                    }
                    if r.reason == "spawn" && r.steps < r.requested {
                        if let Some(q) = path.get(r.steps as usize) {
                            self.blocked.insert(*q);
                        }
                    }
                }
            }
        }
        let research = matches!(mode, Mode::Research | Mode::Burst);
        if research {
            for r in &a.moves {
                if r.reason == "trap"
                    && !a
                        .trap_events
                        .iter()
                        .any(|e| e.mouse_id == r.mouse_id && e.kind == "ball")
                {
                    self.hazards.insert(r.position);
                }
            }
        }
        if !self.started {
            self.started = true;
            if (mode == Mode::Split || research) && remaining > 110 {
                let scout = a
                    .mice
                    .iter()
                    .min_by_key(|m| radius(m.position, center))
                    .unwrap();
                self.assigned.insert(scout.id.clone());
            }
        }
        for m in &a.mice {
            self.traversed.insert(m.position, a.turn_no);
            let d = radius(m.position, center);
            // Switch one hunter only after it finds a visible inward path or cargo.
            if mode == Mode::Adaptive
                && self.assigned.is_empty()
                && remaining > 130
                && (d < ring - 6
                    || m.pocket.coins > 0
                    || (d <= ring + 1
                        && a.cells.iter().any(|q| {
                            radius(*q, center) < ring - 10
                                && q[0].abs_diff(m.position[0]) + q[1].abs_diff(m.position[1]) <= 16
                        })))
            {
                self.assigned.insert(m.id.clone());
            }
            if mode == Mode::Rush {
                self.assigned.insert(m.id.clone());
            }
        }
        self.assigned
            .retain(|id| a.mice.iter().any(|m| &m.id == id));
        // A short survey ends as soon as the squad is small enough to recall.
        if mode == Mode::Burst && a.mice.len() <= 2 {
            self.assigned.clear();
        }
        let customs = self.customs.get_or_insert_with(CustomsV2::customs24);
        if self.assigned.is_empty() {
            return customs.decide(a, Some([side; 2]));
        }
        // Only guards enter the joint attack search. A runner cannot
        // supply the second hit, and its current cell is reserved.
        let mut guards = a.clone();
        let mut runners = HashSet::new();
        guards.mice.retain(|m| {
            if self.assigned.contains(&m.id) {
                runners.insert(m.position);
                false
            } else {
                true
            }
        });
        guards.cells.retain(|q| !runners.contains(q));
        let mut c = customs.detachment(&guards, [side; 2], |cmd| {
            cmd.path
                .as_ref()
                .and_then(|p| p.iter().rev().nth(usize::from(cmd.target.is_some())))
                .is_none_or(|q| !runners.contains(q))
        });
        let mut busy: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
        for cmd in &c.mice {
            if let Some(path) = &cmd.path {
                if let Some(q) = path.iter().rev().nth(usize::from(cmd.target.is_some())) {
                    busy.insert(*q);
                }
            }
        }
        for m in a.mice.iter().filter(|m| self.assigned.contains(&m.id)) {
            let cmd = self.courier(a, m, center, &busy, research);
            if let Some(q) = cmd.path.as_ref().and_then(|p| p.last()) {
                busy.insert(*q);
            }
            c.mice.push(cmd);
        }
        self.orders = Some((a.turn_no, c.mice.clone()));
        c
    }

    fn courier(
        &self,
        a: &Arena,
        m: &MouseDto,
        center: P2,
        busy: &HashSet<P2>,
        research: bool,
    ) -> MouseCmd {
        let mut cmd = MouseCmd {
            id: m.id.clone(),
            ..Default::default()
        };
        if m.hp <= 50 && m.pocket.cheese > 0 {
            cmd.heal = Some(1);
            return cmd;
        }
        let mut queue = VecDeque::from([(m.position, 0i32)]);
        let mut parent = HashMap::from([(m.position, m.position)]);
        let mut best = (i32::MIN, m.position);
        let start = radius(m.position, center);
        while let Some((q, d)) = queue.pop_front() {
            if d > 0 && !busy.contains(&q) {
                let near = radius(q, center);
                let progress = start - near;
                let age = self
                    .traversed
                    .get(&q)
                    .map_or(35, |t| a.turn_no.saturating_sub(*t).min(35))
                    as i32;
                let frontier =
                    neighbors(q).any(|p| !self.floor.contains(&p) && !self.walls.contains(&p));
                let bonus = if q == center {
                    10000
                } else if m.pocket.coins < 5 && a.coins.iter().any(|v| v.position == q) {
                    550
                } else if m.pocket.cheese < 2 && a.cheese.iter().any(|v| v.position == q) {
                    340
                } else {
                    0
                };
                // Seek an unseen branch inside the maze. A known dead end
                // should lose to an unexplored fork even if the fork is behind us.
                let score = if research {
                    let interior = if near < center[0] - 30 { 180 } else { 0 };
                    let explore = if frontier && !self.traversed.contains_key(&q) {
                        520
                    } else {
                        0
                    };
                    let hazard = if self.hazards.contains(&q) { 800 } else { 0 };
                    progress * 14 - 6 * d + 3 * age + explore + interior + bonus - hazard
                } else {
                    progress * 15 - 5 * d + age * 5 + if frontier { 65 } else { 0 } + bonus
                };
                best = best.max((score, q));
            }
            if d >= if research { 36 } else { 22 } {
                continue;
            }
            for p in neighbors(q) {
                if self.floor.contains(&p)
                    && !self.blocked.contains(&p)
                    && !parent.contains_key(&p)
                    && !self.hazards.contains(&p)
                {
                    queue.push_back((p, d + 1));
                    parent.insert(p, q);
                }
            }
        }
        let mut path = vec![];
        let mut pos = best.1;
        while pos != m.position {
            path.push(pos);
            pos = parent[&pos];
        }
        path.reverse();
        path.truncate(m.speed as usize);
        while path.last().is_some_and(|q| busy.contains(q)) {
            path.pop();
        }
        if path.is_empty() {
            cmd.facing = Some(
                Dir::parse(&m.facing)
                    .unwrap_or(Dir::Up)
                    .opposite()
                    .name()
                    .into(),
            );
        } else {
            cmd.path = Some(path);
        }
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame() -> Arena {
        Arena {
            round_id: "one".into(),
            turn_no: 1,
            mice: (0..5)
                .map(|i| MouseDto {
                    id: i.to_string(),
                    hp: 100,
                    speed: 5,
                    facing: "right".into(),
                    position: [10, 10 + i],
                    ..Default::default()
                })
                .collect(),
            cells: (10..26)
                .flat_map(|x| (10..15).map(move |y| [x, y]))
                .collect(),
            walls: vec![[10, 9]],
            ..Default::default()
        }
    }

    #[test]
    fn one_map_survives_respawn_but_not_round_change() {
        let mut b = Hybrid::default();
        let mut a = frame();
        b.decide(&a, 900, 823, Mode::Research);
        assert_eq!(b.assigned.len(), 1);
        a.mice.clear();
        a.turn_no += 1;
        a.cells.clear();
        a.walls.clear();
        b.decide(&a, 899, 823, Mode::Research);
        assert!(b.floor.contains(&[11, 14]) && b.walls.contains(&[10, 9]));
        assert!(b.assigned.is_empty());
        a.round_id = "two".into();
        b.decide(&a, 900, 823, Mode::Research);
        assert!(b.floor.is_empty() && b.walls.is_empty() && b.traversed.is_empty());
    }

    #[test]
    fn all_modes_use_only_reachable_cells_and_one_order_per_mouse() {
        for mode in MODES.into_iter().chain([Mode::Research, Mode::Burst]) {
            let mut bot = Hybrid::default();
            let a = frame();
            let c = bot.decide(&a, 900, 823, mode);
            assert!(!c.recall);
            let mut ids = HashSet::new();
            for cmd in c.mice {
                assert!(ids.insert(cmd.id.clone()));
                let m = a.mice.iter().find(|m| m.id == cmd.id).unwrap();
                let mut cur = m.position;
                let path = cmd.path.unwrap_or_default();
                assert!(path.len() <= m.speed as usize);
                for q in path {
                    assert!(neighbors(cur).any(|p| p == q) && a.cells.contains(&q));
                    cur = q;
                }
            }
            assert_eq!(ids.len(), 5);
        }
    }

    #[test]
    fn short_survey_allows_recall_at_two() {
        let mut a = frame();
        a.mice.truncate(2);
        assert!(Hybrid::default().decide(&a, 600, 823, Mode::Burst).recall);
        assert!(
            !Hybrid::default()
                .decide(&a, 600, 823, Mode::Research)
                .recall
        );
    }
}
