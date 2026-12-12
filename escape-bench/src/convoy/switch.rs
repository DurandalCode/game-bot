//! Decide on a whole expedition from its own observations. Time is counted
//! from the first observed frame of this squad, not from the start of the round.
use super::{distance, Arena, Route, P2};
use std::collections::HashMap;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Phase {
    #[default]
    Assess,
    Probe,
    Deliver,
    Patrol,
}

#[derive(Default)]
pub(super) struct Switch {
    phase: Phase,
    born: u32,
    started: u32,
    traffic: u32,
    last_try: Option<u32>,
    // Count decisions in the benchmark without accessing simulator state.
    pub(super) attempts: u32,
    pub(super) committed: u32,
    pub(super) returned: u32,
}

fn radius(q: P2, c: P2) -> i32 {
    ((q[0] - c[0]) as f64).hypot((q[1] - c[1]) as f64).round() as i32
}

impl Switch {
    pub(super) fn update(
        &mut self,
        a: &Arena,
        center: P2,
        remaining: u32,
        expedition: u32,
        fresh: bool,
        roles: &mut HashMap<String, Option<Route>>,
    ) {
        let rim = center[0] - 18;
        if fresh {
            self.born = a.turn_no;
            self.traffic = 0;
            self.phase =
                if remaining < 370 || self.last_try.is_some_and(|last| expedition - last < 3) {
                    Phase::Patrol
                } else {
                    Phase::Assess
                };
        }
        let depth = |p| rim - radius(p, center);
        if self.phase == Phase::Assess {
            self.traffic += a.enemy.iter().filter(|e| e.immunity_turns == 0).count() as u32;
            if a.turn_no.saturating_sub(self.born) >= 7 {
                let ready = a.mice.len() >= 5 && self.traffic <= 200;
                if ready {
                    self.last_try = Some(expedition);
                    self.attempts += 1;
                    self.started = a.turn_no;
                    self.phase = Phase::Probe;
                } else {
                    self.phase = Phase::Patrol;
                }
            }
        }
        if self.phase == Phase::Probe && a.turn_no.saturating_sub(self.started) >= 42 {
            let best = a.mice.iter().map(|m| depth(m.position)).max().unwrap_or(0);
            let followers = a.mice.iter().filter(|m| depth(m.position) >= 20).count();
            // Evaluate after 7 turns at the rim and 42 in the maze.
            // A deep lead or a healthy group that can follow it is promising.
            let health = a.mice.iter().map(|m| m.hp).sum::<i32>();
            if best >= 105 || (best >= 75 && health >= 420 && followers >= 3) {
                self.committed += 1;
                self.phase = Phase::Deliver;
            } else {
                self.returned += 1;
                self.phase = Phase::Patrol;
            }
        }
        for m in &a.mice {
            let role = roles.get_mut(&m.id).unwrap();
            let reachable = distance(m.position, center) <= m.speed.saturating_mul(remaining);
            *role = match self.phase {
                Phase::Probe | Phase::Deliver if reachable => Some(Route::Standard),
                // Route back through known corridors. A mouse already at the
                // rim remains with Customs, even if a dash takes it off-ring.
                _ if role.is_some() && depth(m.position) > 3 => Some(Route::Rim),
                _ => None,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::MouseDto,
        convoy::{Convoy, Style},
        courier2::Courier2,
    };
    const C: P2 = [411; 2];

    fn frame(turn: u32, depths: &[i32], hp: i32) -> Arena {
        Arena {
            round_id: "one".into(),
            turn_no: turn,
            mice: depths
                .iter()
                .enumerate()
                .map(|(i, d)| MouseDto {
                    id: format!("m{i}"),
                    position: [411 + i as i32, 18 + d],
                    speed: 5,
                    hp,
                    facing: "down".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn probe() -> Convoy {
        let mut bot = Convoy::new(Style::Switch);
        bot.assign(&frame(100, &[0; 7], 100), C, 801);
        assert!(bot.roster.values().all(Option::is_none));
        bot.assign(&frame(107, &[0; 7], 100), C, 794);
        assert_eq!(bot.probe_counts(), Some([1, 0, 0]));
        bot
    }

    #[test]
    fn commits_on_depth_or_group_condition_at_fiftieth_turn() {
        for (depths, hp, commit) in [
            ([105, 0, 0, 0, 0, 0, 0], 40, true),
            ([75, 20, 20, 0, 0, 0, 0], 60, true),
            ([75, 20, 20, 0, 0, 0, 0], 59, false),
            ([75, 20, 0, 0, 0, 0, 0], 100, false),
        ] {
            let mut bot = probe();
            bot.assign(&frame(148, &depths, hp), C, 753);
            assert_eq!(bot.probe_counts(), Some([1, 0, 0]));
            bot.assign(&frame(149, &depths, hp), C, 752);
            assert_eq!(
                bot.probe_counts(),
                Some([1, commit as u32, (!commit) as u32])
            );
            bot.assign(&frame(150, &[120; 7], 100), C, 751);
            assert_eq!(bot.roster["m0"] == Some(Route::Standard), commit);
        }
    }

    #[test]
    fn rejection_routes_back_and_does_not_reopen_on_the_rim() {
        let mut bot = probe();
        bot.assign(&frame(149, &[25, 2, 1], 90), C, 752);
        assert_eq!(bot.roster["m0"], Some(Route::Rim));
        assert_eq!(bot.roster["m1"], None);
        bot.assign(&frame(150, &[2, 1, 1], 90), C, 751);
        bot.assign(&frame(151, &[9, 1, 1], 90), C, 750);
        assert!(bot.roster.values().all(Option::is_none));

        let mut a = frame(149, &[8], 90);
        a.cells = (18..=33).map(|y| [411, y]).collect();
        let cmd = Courier2::default().plan(&a, [823; 2], &[], |_| Some(Route::Rim));
        assert_eq!(cmd.mice[0].path.as_ref().unwrap().last(), Some(&[411, 21]));
    }

    #[test]
    fn waits_two_squads_and_resets_on_round_change() {
        let mut bot = probe();
        for (i, t) in [200, 300, 400].into_iter().enumerate() {
            bot.assign(&Arena::default(), C, 901 - t);
            bot.assign(&frame(t, &[0; 7], 100), C, 901 - t);
            bot.assign(&frame(t + 7, &[0; 7], 100), C, 894 - t);
            assert_eq!(bot.selector.attempts, if i < 2 { 1 } else { 2 });
        }
        let mut next = frame(1, &[0; 7], 100);
        next.round_id = "two".into();
        bot.decide(&next, [823; 2], 900);
        assert_eq!(bot.probe_counts(), Some([0, 0, 0]));
    }

    #[test]
    fn depleted_or_late_squads_stay_in_pvp() {
        for (count, left) in [(7, 369), (4, 500)] {
            let mut bot = Convoy::new(Style::Switch);
            for t in 0..=8 {
                bot.assign(&frame(t + 1, &[0; 7][..count], 100), C, left - t);
            }
            assert!(bot.roster.values().all(Option::is_none));
            assert_eq!(bot.probe_counts(), Some([0, 0, 0]));
        }
    }
}
