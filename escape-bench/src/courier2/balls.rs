//! Optional ball policies layered on top of Screen. No simulator identities.
use super::*;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BallRule {
    Cure,
    Phase,
    Peek,
    Prism,
    Orbit,
    Freight,
    Reflect,
    Flow,
    Ferry,
}

#[derive(Default)]
pub(super) struct BallMemory {
    pub(super) rule: Option<BallRule>,
    pub(super) release: bool,
    pub(super) seen: HashSet<P2>,
    observed: HashSet<P2>,
    observed_walls: HashSet<P2>,
    // Last direct sighting and whether the lane was fully observed then.
    tracks: HashMap<(P2, Dir), (u32, bool)>,
    danger: HashSet<P2>,
    next: HashSet<P2>,
    turn: Option<u32>,
}

impl BallMemory {
    pub(super) fn with_rule(rule: Option<BallRule>) -> Self {
        Self {
            rule,
            ..Self::default()
        }
    }

    pub(super) fn freight(&self) -> bool {
        matches!(
            self.rule,
            Some(BallRule::Freight | BallRule::Ferry | BallRule::Reflect)
        )
    }
    fn flow(&self) -> bool {
        matches!(self.rule, Some(BallRule::Flow | BallRule::Ferry))
    }

    pub(super) fn cure(&self) -> bool {
        matches!(self.rule, Some(BallRule::Cure | BallRule::Prism))
    }

    fn peek(&self) -> bool {
        matches!(self.rule, Some(BallRule::Peek | BallRule::Prism))
    }

    pub(super) fn lane_blocked(&self, stamp: u32, now: u32, depth: u32, speed: u32) -> bool {
        if stamp == 0 {
            return false;
        }
        let age = now.saturating_add(1).saturating_sub(stamp);
        if self.flow() || self.release {
            // Moving hazards are re-evaluated at the next observation. For
            // this turn avoid their path, but do not cut off the whole maze.
            return depth < speed && age == 0;
        }
        age <= 5
    }

    fn closed_lane(&self, [x, y]: P2, d: Dir) -> bool {
        let (dx, dy) = d.delta();
        // Two directly seen walls, no extrapolated or unknown floor between.
        [-1, 1].into_iter().all(|side| {
            for i in 1..=72 {
                let q = [x + i * side * dx, y + i * side * dy];
                if self.observed_walls.contains(&q) {
                    return true;
                }
                if !self.observed.contains(&q) {
                    return false;
                }
            }
            false
        })
    }

    pub(super) fn incoming(&self, p: P2) -> bool {
        self.rule.is_some() && self.danger.contains(&p)
    }

    pub(super) fn unsafe_end(&self, m: &MouseDto, p: P2) -> bool {
        self.rule.is_some() && m.equipment.cap == 0 && m.hp <= 75 && self.next.contains(&p)
    }

    pub(super) fn limit(&self, m: &MouseDto, path: &mut Vec<P2>) {
        if self.rule.is_none()
            || (self.rule != Some(BallRule::Reflect)
                && !self.flow()
                && (m.equipment.cap > 0 || m.hp > 75))
        {
            return;
        }
        if let Some(i) = path.iter().position(|p| self.danger.contains(p)) {
            path.truncate(i);
        }
        // Expose the next turn around a corner before running through it.
        // Permit one blind step when the first cell itself is hidden.
        if self.peek() && m.pocket.coins > 0 {
            if let Some(i) = path.iter().position(|p| !self.seen.contains(p)) {
                path.truncate(i.max(1));
            }
        }
    }
}

impl Courier2 {
    fn roll_ball(&self, p: P2, dir: Dir) -> Option<(P2, Dir)> {
        for d in [dir, dir.opposite()] {
            let (dx, dy) = d.delta();
            let q = [p[0] + dx, p[1] + dy];
            if self.inside(q) && q != self.center() && self.cells[self.idx(q)].terrain < WALL {
                return Some((q, d));
            }
        }
        None
    }

    // If the first unobserved tile is a wall, reflection can take the ball
    // behind its starting position. After three steps the reverse path cannot
    // reach new cells in this turn. Never propagate speculative tracks.
    fn observed_bounces(&mut self, a: &Arena) {
        self.balls.observed.extend(a.cells.iter().copied());
        self.balls.observed_walls.extend(a.walls.iter().copied());
        for b in a.traps.iter().filter(|b| b.kind == "ball" && b.active) {
            let Some(d) = Dir::parse(&b.facing) else {
                continue;
            };
            let (dx, dy) = d.delta();
            let [x, y] = b.position;
            if !self.inside([x, y]) {
                continue;
            }
            for k in 0..3 {
                let next = [x + (k + 1) * dx, y + (k + 1) * dy];
                if !self.inside(next) || next == self.center() {
                    break;
                }
                if !self.balls.observed.contains(&next) {
                    for j in 1..=6 - 2 * k {
                        let q = [x - j * dx, y - j * dy];
                        if !self.inside(q)
                            || q == self.center()
                            || self.balls.observed_walls.contains(&q)
                        {
                            break;
                        }
                        self.balls.danger.insert(q);
                    }
                    break;
                }
            }
        }
    }

    pub(super) fn track_balls(&mut self, a: &Arena) {
        let rule = self.balls.rule;
        if matches!(rule, None | Some(BallRule::Cure)) {
            return;
        }
        self.balls.seen.clear();
        self.balls.seen.extend(a.cells.iter().copied());
        if rule == Some(BallRule::Peek) {
            return;
        }
        self.balls.danger.clear();
        self.balls.next.clear();
        if rule == Some(BallRule::Reflect) {
            self.observed_bounces(a);
        }
        let mut tracks = std::mem::take(&mut self.balls.tracks);
        if self.balls.turn.and_then(|t| t.checked_add(1)) != Some(a.turn_no) {
            tracks.clear();
        }
        self.balls.turn = Some(a.turn_no);
        // Visible objects replace predictions, including inactive balls.
        tracks.retain(|(pos, _), (last, closed)| {
            let horizon = if rule == Some(BallRule::Orbit) || *closed {
                12
            } else {
                3
            };
            a.turn_no.saturating_sub(*last) <= horizon
                && !self.balls.seen.contains(pos)
                && !a.walls.contains(pos)
                && !a.traps.iter().any(|b| b.position == *pos)
                && !a
                    .trap_events
                    .iter()
                    .any(|e| e.kind == "ball" && e.position == *pos)
        });
        for b in a.traps.iter().filter(|b| b.kind == "ball" && b.active) {
            if let Some(dir) = Dir::parse(&b.facing) {
                if self.inside(b.position) {
                    let closed =
                        rule == Some(BallRule::Reflect) && self.balls.closed_lane(b.position, dir);
                    tracks.insert((b.position, dir), (a.turn_no, closed));
                }
            }
        }
        for ((mut p, mut dir), last) in tracks {
            self.balls.danger.insert(p);
            for step in 1..=12 {
                if let Some((q, d)) = self.roll_ball(p, dir) {
                    p = q;
                    dir = d;
                }
                if step <= 6 {
                    self.balls.danger.insert(p);
                }
                if step == 6 {
                    let t = self.balls.tracks.entry((p, dir)).or_default();
                    *t = (*t).max(last);
                }
                if step >= 6 {
                    self.balls.next.insert(p);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::BallDto;

    fn start(rule: BallRule) -> (Courier2, Arena) {
        let mut bot = Courier2::default();
        bot.balls.rule = Some(rule);
        let a = Arena {
            turn_no: 10,
            round_id: "one".into(),
            traps: vec![BallDto {
                position: [1, 3],
                kind: "ball".into(),
                active: true,
                facing: "right".into(),
            }],
            ..Default::default()
        };
        bot.init(&a, [81; 2]);
        (bot, a)
    }

    #[test]
    fn predicts_current_and_next_then_drops_stale_ball() {
        for (rule, ttl) in [(BallRule::Phase, 3), (BallRule::Orbit, 12)] {
            let (mut bot, mut a) = start(rule);
            bot.track_balls(&a);
            assert!(bot.balls.incoming([7, 3]));
            assert!(!bot.balls.incoming([8, 3]));
            assert!(bot.balls.next.contains(&[13, 3]));
            a.traps.clear();
            for dt in 1..=ttl {
                a.turn_no = 10 + dt;
                bot.track_balls(&a);
                assert!(bot.balls.incoming([1 + 6 * dt as i32, 3]));
            }
            a.turn_no += 1;
            bot.track_balls(&a);
            assert!(bot.balls.danger.is_empty());
        }
    }

    #[test]
    fn only_a_confirmed_lane_gets_long_memory() {
        for missing in [None, Some(10), Some(15), Some(21)] {
            let (mut bot, mut a) = start(BallRule::Reflect);
            a.traps[0].position = [13, 3];
            a.cells = (11..21)
                .filter(|x| Some(*x) != missing)
                .map(|x| [x, 3])
                .collect();
            a.walls = [10, 21]
                .into_iter()
                .filter(|x| Some(*x) != missing)
                .map(|x| [x, 3])
                .collect();
            bot.observe(&a);
            bot.track_balls(&a);
            a.traps.clear();
            a.cells.clear();
            a.walls.clear();
            for age in 1..=13 {
                a.turn_no += 1;
                bot.track_balls(&a);
                let alive = if missing.is_none() {
                    age <= 12
                } else {
                    age <= 3
                };
                assert_eq!(!bot.balls.danger.is_empty(), alive);
                if alive && missing.is_none() {
                    assert!(bot
                        .balls
                        .danger
                        .iter()
                        .all(|p| p[1] == 3 && (11..=20).contains(&p[0])));
                }
            }
        }
    }

    #[test]
    fn hidden_wall_is_a_hypothesis_only_for_this_turn() {
        let (mut bot, mut a) = start(BallRule::Reflect);
        a.traps[0].position = [20, 10];
        a.cells = vec![[21, 10]];
        bot.track_balls(&a);
        assert!(bot.balls.incoming([16, 10]));
        assert!(!bot.balls.incoming([15, 10]));
        assert!(bot.balls.incoming([26, 10]));
        assert_eq!(bot.balls.tracks.len(), 1);
        a.turn_no += 1;
        a.cells = vec![[22, 10], [23, 10]];
        bot.track_balls(&a);
        assert!(!bot.balls.incoming([19, 10]));
        a.turn_no += 1;
        a.traps.clear();
        bot.track_balls(&a);
        assert!(!bot.balls.incoming([16, 10]));
    }

    #[test]
    fn wall_bounce_and_disproof_of_a_track() {
        for reason in 0..4 {
            let (mut bot, mut a) = start(BallRule::Phase);
            a.walls.push([6, 3]);
            bot.observe(&a);
            bot.track_balls(&a);
            assert!(!bot.balls.danger.contains(&[6, 3]));
            assert!(bot.balls.tracks.contains_key(&([3, 3], Dir::Left)));
            a.turn_no += 1;
            a.traps.clear();
            match reason {
                0 => a.turn_no += 1,
                1 => a.cells.push([3, 3]),
                2 => a.traps.push(BallDto {
                    position: [3, 3],
                    kind: "ball".into(),
                    active: false,
                    facing: "left".into(),
                }),
                _ => a.trap_events.push(crate::api::TrapEventDto {
                    kind: "ball".into(),
                    position: [3, 3],
                    ..Default::default()
                }),
            }
            bot.track_balls(&a);
            assert!(bot.balls.danger.is_empty());
        }
    }

    #[test]
    fn only_a_vulnerable_carrier_stops_before_a_blind_turn() {
        let (mut bot, mut a) = start(BallRule::Peek);
        a.cells.push([7, 4]);
        bot.track_balls(&a);
        let mut m = MouseDto {
            hp: 75,
            ..Default::default()
        };
        let limit = |m: &MouseDto| {
            let mut path = vec![[7, 4], [7, 5], [8, 5]];
            bot.balls.limit(m, &mut path);
            path.len()
        };
        assert_eq!(limit(&m), 3);
        m.pocket.coins = 4;
        assert_eq!(limit(&m), 1);
        m.equipment.cap = 1;
        assert_eq!(limit(&m), 3);
    }

    #[test]
    fn double_heal_can_survive_a_ball_on_the_start_cell() {
        let (mut bot, mut a) = start(BallRule::Cure);
        a.mice.push(MouseDto {
            id: "c".into(),
            position: [3, 3],
            hp: 25,
            speed: 5,
            ..Default::default()
        });
        a.mice[0].pocket.cheese = 2;
        let cmd = bot.plan(&a, [81; 2], &[], |_| Some(Route::Trail(Trail::Trace)));
        assert_eq!(cmd.mice[0].heal, Some(2));
        assert!(cmd.mice[0].path.is_none());
    }

    #[test]
    fn flow_reopens_distant_lanes_but_limits_immediate_probe() {
        let (mut bot, a) = start(BallRule::Flow);
        bot.track_balls(&a);
        assert!(bot.balls.lane_blocked(11, 10, 4, 5));
        assert!(!bot.balls.lane_blocked(11, 10, 5, 5));
        assert!(!bot.balls.lane_blocked(10, 10, 4, 5));
        let mut path = vec![[5, 4], [5, 3], [5, 2]];
        bot.balls.limit(
            &MouseDto {
                hp: 100,
                ..Default::default()
            },
            &mut path,
        );
        assert_eq!(path, vec![[5, 4]]);
    }
}
