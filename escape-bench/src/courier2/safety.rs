//! Optional experiments. Only the player's map, movement history and visible balls.
use super::*;

impl Courier2 {
    // Bag contents are hidden. Use the last pocket seen before a teammate died.
    pub(super) fn remember_spills(&mut self, a: &Arena) {
        if self.last.and_then(|t| t.checked_add(1)) != Some(a.turn_no) {
            self.loads.clear();
            self.spills.clear();
        }
        let visible = |p: P2| {
            a.bags.iter().any(|b| b.position == p)
                && !a.mice.iter().chain(&a.enemy).any(|m| m.position == p)
        };
        self.spills
            .retain(|p, (_, turn)| a.turn_no.saturating_sub(*turn) <= 12 && visible(*p));
        for r in &a.moves {
            if !r.alive
                && r.action != "recall"
                && r.position != self.center()
                && visible(r.position)
                && !a.mice.iter().any(|m| m.id == r.mouse_id)
            {
                if let Some(&v) = self.loads.get(&r.mouse_id) {
                    self.spills.insert(r.position, (v, a.turn_no));
                }
            }
        }
        self.loads.clear();
        self.loads.extend(
            a.mice
                .iter()
                .filter(|m| m.pocket.coins > 0)
                .map(|m| (m.id.clone(), m.pocket.coins)),
        );
    }

    // All cells occupied during this turn are checked for a crossing, including
    // the starting square. Avoid *ending* in next turn's path as well.
    pub(super) fn forecast(&self, a: &Arena) -> Vec<P2> {
        let mut next = Vec::new();
        for b in a.traps.iter().filter(|b| b.kind == "ball" && b.active) {
            let Some(mut dir) = Dir::parse(&b.facing) else {
                continue;
            };
            let mut p = b.position;
            if !self.inside(p) {
                continue;
            }
            for step in 1..=12 {
                let advance = |d: Dir| {
                    let (dx, dy) = d.delta();
                    let q = [p[0] + dx, p[1] + dy];
                    (self.inside(q) && q != self.center() && self.cells[self.idx(q)].terrain < WALL)
                        .then_some(q)
                };
                let q = advance(dir).or_else(|| {
                    dir = dir.opposite();
                    advance(dir)
                });
                let Some(q) = q else {
                    break;
                };
                p = q;
                if step >= 6 {
                    next.push(p);
                }
            }
        }
        next
    }

    // Keep the original goal. Try a short, safer route to the same waypoint
    // using the legal cells of the current search, without probing through fog.
    pub(super) fn detour(&self, start: usize, path: &mut Vec<P2>) {
        use std::{cmp::Reverse, collections::BinaryHeap};
        let prefix = path.len().min(9);
        if prefix == 0 {
            return;
        }
        let target = self.idx(path[prefix - 1]);
        let cost = |i: usize| if self.cells[i].crossed { 1usize } else { 5 };
        let original: usize = path[..prefix].iter().map(|&q| cost(self.idx(q))).sum();
        if original == prefix {
            return;
        }
        let mut queue = BinaryHeap::from([Reverse((0usize, start))]);
        let mut parent = HashMap::from([(start, (0usize, start))]);
        let w = self.stride;
        while let Some(Reverse((distance, i))) = queue.pop() {
            if distance != parent[&i].0 {
                continue;
            }
            if i == target {
                let mut rev = Vec::new();
                let mut j = i;
                while j != start {
                    rev.push(self.pos(j));
                    j = parent[&j].1;
                }
                if rev.len() <= prefix + 4 {
                    path.splice(..prefix, rev.into_iter().rev());
                }
                break;
            }
            if self.cells[i].terrain == UNKNOWN && i != start {
                continue;
            }
            for j in [i - w, i + 1, i + w, i - 1] {
                // depth is set only for cells reached by this mouse's BFS.
                if self.cells[j].depth == 0 || self.cells[j].depth as usize > prefix + 5 {
                    continue;
                }
                let candidate = distance + cost(j);
                if candidate < original && parent.get(&j).is_none_or(|v| candidate < v.0) {
                    parent.insert(j, (candidate, i));
                    queue.push(Reverse((candidate, j)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::BallDto;

    #[test]
    fn forecast_bounces_and_excludes_inactive_balls() {
        let mut a = Arena {
            traps: vec![BallDto {
                kind: "ball".into(),
                active: true,
                facing: "right".into(),
                position: [1, 5],
            }],
            walls: vec![[10, 5]],
            ..Default::default()
        };
        let mut bot = Courier2::default();
        bot.init(&a, [31; 2]);
        bot.observe(&a);
        assert_eq!(
            bot.forecast(&a),
            vec![[7, 5], [8, 5], [9, 5], [8, 5], [7, 5], [6, 5], [5, 5]]
        );
        a.traps[0].active = false;
        assert!(bot.forecast(&a).is_empty());
    }

    #[test]
    fn shelter_can_heal_before_a_ball_hits_the_start_cell() {
        let mut a = Arena {
            mice: vec![MouseDto {
                id: "courier".into(),
                position: [4, 5],
                speed: 5,
                hp: 50,
                ..Default::default()
            }],
            traps: vec![BallDto {
                kind: "ball".into(),
                active: true,
                facing: "right".into(),
                position: [1, 5],
            }],
            ..Default::default()
        };
        a.mice[0].pocket.cheese = 1;
        let cmd =
            Courier2::default().plan(&a, [31; 2], &[], |_| Some(Route::Trail(Trail::Shelter)));
        assert_eq!(cmd.mice[0].heal, Some(1));
    }

    #[test]
    fn trace_can_trade_two_steps_for_a_known_path_but_never_cut_a_wall() {
        let mut bot = Courier2::default();
        bot.init(&Arena::default(), [21; 2]);
        let start = bot.idx([2, 4]);
        let tested = [[2, 5], [3, 5], [4, 5], [5, 5], [5, 4]];
        let original = vec![[3, 4], [4, 4], [5, 4]];
        for &p in tested.iter().chain(original.iter()) {
            let i = bot.idx(p);
            bot.cells[i].terrain = PASSAGE;
            bot.cells[i].depth = 1 + (p[0] - 2 + p[1] - 4) as u16;
            bot.cells[i].crossed = tested.contains(&p);
        }
        let mut path = original.clone();
        bot.detour(start, &mut path);
        assert_eq!(path, tested);
        let blocked = bot.idx([3, 5]);
        bot.cells[blocked].depth = 0;
        bot.cells[blocked].terrain = WALL;
        path = original.clone();
        bot.detour(start, &mut path);
        assert_eq!(path, original);
    }

    #[test]
    fn salvage_needs_a_recent_observed_loss_and_a_visible_bag() {
        use crate::api::{BagDto, MoveResult};
        let mut bot = Courier2::default();
        let mut a = Arena::default();
        bot.init(&a, [31; 2]);
        let mut mouse = MouseDto {
            id: "a".into(),
            position: [2, 3],
            ..Default::default()
        };
        mouse.pocket.coins = 5;
        a.mice.push(mouse.clone());
        bot.remember_spills(&a);
        bot.observe(&a);
        a.mice.clear();
        let p = [3, 3];
        a.bags.push(BagDto {
            position: p,
            ..Default::default()
        });
        a.moves.push(MoveResult {
            mouse_id: mouse.id.clone(),
            position: p,
            action: "move".into(),
            alive: false,
            ..Default::default()
        });
        a.turn_no = 1;
        bot.remember_spills(&a);
        assert_eq!(bot.spills.get(&p), Some(&(5, 1)));
        bot.observe(&a);
        a.turn_no = 2;
        a.moves.clear();
        a.bags.clear();
        bot.remember_spills(&a);
        assert!(bot.spills.is_empty());
        bot.loads.insert(mouse.id.clone(), 5);
        a.turn_no = 4;
        a.bags.push(BagDto {
            position: p,
            ..Default::default()
        });
        a.moves.push(MoveResult {
            mouse_id: mouse.id,
            position: p,
            action: "move".into(),
            alive: false,
            ..Default::default()
        });
        bot.remember_spills(&a);
        assert!(bot.spills.is_empty());
    }

    #[test]
    fn only_salvage_turns_back_for_a_known_large_bag() {
        use crate::api::BagDto;
        let bag = [1, 25];
        let a = Arena {
            mice: vec![MouseDto {
                id: "c".into(),
                hp: 100,
                speed: 5,
                position: [6, 25],
                ..Default::default()
            }],
            cells: (1..=20).map(|x| [x, 25]).collect(),
            bags: vec![BagDto {
                position: bag,
                ..Default::default()
            }],
            ..Default::default()
        };
        let choose = |trail| {
            let mut bot = Courier2::default();
            bot.init(&a, [51; 2]);
            bot.spills.insert(bag, (6, 0));
            let cmd = bot.plan(&a, [51; 2], &[], |_| Some(Route::Trail(trail)));
            *cmd.mice[0].path.as_ref().unwrap().last().unwrap()
        };
        assert_eq!(choose(Trail::Relay), [11, 25]);
        assert_eq!(choose(Trail::Salvage), bag);
    }
}
