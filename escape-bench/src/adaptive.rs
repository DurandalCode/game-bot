//! Sol's standard search, with a round-scoped escalation when exploration stalls.
use crate::{
    api::{Arena, P2},
    engine::TeamCmd,
    navigator::Navigator,
};
use std::collections::{HashSet, VecDeque};

const GENES: [i32; 6] = [4, 1, 10, 3, 0, 6];
const STALL_WINDOW: usize = 16;
const MAX_NEW_FLOOR: usize = 6;
const MAX_NEW_ENDPOINTS: usize = 6;

#[derive(Default)]
pub struct Policy {
    navigator: Navigator,
    round: Option<String>,
    floor: HashSet<P2>,
    endpoints: HashSet<P2>,
    samples: VecDeque<Discovery>,
    split: bool,
    exit_found: bool,
}

struct Discovery {
    turn: u32,
    floor: usize,
    endpoints: usize,
}

impl Policy {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Self::default()
            };
        }

        if !self.split && !self.exit_found {
            self.exit_found = a.moves.iter().any(|outcome| {
                !outcome.alive
                    && outcome.completed
                    && outcome.reason.is_empty()
                    && matches!(outcome.action.as_str(), "move" | "dash")
            });
            if !self.exit_found {
                self.observe_search(a);
            }
        }

        // Stay in variant 3 after escalation. It inherits variant 2's probe
        // and evacuation behavior, and changing variants clears probe state.
        let variant = if self.split { 3 } else { 2 };
        self.navigator.decide_variant(a, GENES, remaining, variant)
    }

    fn observe_search(&mut self, a: &Arena) {
        self.floor.extend(a.cells.iter().copied());
        self.endpoints.extend(a.mice.iter().map(|m| m.position));
        if a.mice.len() < 2 || self.navigator.probe_position().is_some() {
            self.samples.clear();
            return;
        }

        if self.samples.back().is_some_and(|s| s.turn == a.turn_no) {
            self.samples.pop_back();
        }
        let current = Discovery {
            turn: a.turn_no,
            floor: self.floor.len(),
            endpoints: self.endpoints.len(),
        };
        if self.samples.len() == STALL_WINDOW + 1 {
            self.samples.pop_front();
        }
        self.split = self.samples.len() == STALL_WINDOW
            && self.samples.front().is_some_and(|first| {
                current.floor - first.floor <= MAX_NEW_FLOOR
                    && current.endpoints - first.endpoints <= MAX_NEW_ENDPOINTS
            });
        self.samples.push_back(current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MouseDto, MoveResult};

    fn frame() -> Arena {
        Arena {
            round_id: "one".into(),
            cells: vec![[0, 0], [1, 0]],
            mice: [[0, 0], [1, 0]]
                .into_iter()
                .enumerate()
                .map(|(i, position)| MouseDto {
                    id: i.to_string(),
                    position,
                    hp: 100,
                    speed: 5,
                    ..MouseDto::default()
                })
                .collect(),
            ..Arena::default()
        }
    }

    #[test]
    fn escalates_once_after_full_stall_window_and_resets_next_round() {
        let mut policy = Policy::default();
        let mut a = frame();
        for turn in 0..STALL_WINDOW as u32 {
            a.turn_no = turn;
            policy.decide(&a, 500);
            policy.decide(&a, 500);
            assert!(!policy.split);
        }
        a.turn_no += 1;
        policy.decide(&a, 500);
        assert!(policy.split);

        a.turn_no += 1;
        a.cells.extend((2..20).map(|x| [x, 0]));
        policy.decide(&a, 499);
        assert!(policy.split);

        a.round_id = "two".into();
        a.turn_no = 0;
        policy.decide(&a, 500);
        assert!(!policy.split);
        assert_eq!(policy.samples.len(), 1);
    }

    #[test]
    fn exploration_in_either_metric_prevents_escalation() {
        for reveal_cells in [false, true] {
            let mut policy = Policy::default();
            let mut a = frame();
            for turn in 0..2 * STALL_WINDOW as u32 {
                a.turn_no = turn;
                if reveal_cells {
                    a.cells.push([2 + turn as i32, 0]);
                } else {
                    a.mice[0].position = [0, turn as i32];
                }
                policy.decide(&a, 500);
                assert!(!policy.split);
            }
        }
    }

    #[test]
    fn active_probe_does_not_accumulate_stall_samples() {
        let mut policy = Policy::default();
        let mut a = frame();
        a.cells.extend((2..=30).map(|x| [x, 0]));
        a.cells.extend((28..=30).flat_map(|x| [[x, -1], [x, 1]]));
        policy.decide(&a, 500);
        assert_eq!(policy.navigator.probe_position(), Some([29, 0]));

        for turn in 1..=STALL_WINDOW as u32 {
            a.turn_no = turn;
            a.mice[1].position = [1 + turn as i32, 0];
            policy.decide(&a, 500);
            assert_eq!(policy.navigator.probe_position(), Some([29, 0]));
            assert!(policy.samples.is_empty());
            assert!(!policy.split);
        }
    }

    #[test]
    fn evacuation_ends_search_but_a_trap_death_does_not() {
        for (reason, splits) in [("", false), ("ball", true)] {
            let mut policy = Policy::default();
            let mut a = frame();
            a.moves.push(MoveResult {
                action: "move".into(),
                position: [10, 0],
                completed: true,
                reason: reason.into(),
                ..MoveResult::default()
            });
            for turn in 0..=STALL_WINDOW as u32 {
                a.turn_no = turn;
                policy.decide(&a, 500);
            }
            assert_eq!(policy.exit_found, !splits);
            assert_eq!(policy.split, splits);
        }
    }

    #[test]
    fn single_remaining_scout_restarts_the_window() {
        let mut policy = Policy::default();
        let mut a = frame();
        let companion = a.mice.pop().unwrap();
        for turn in 0..=STALL_WINDOW as u32 {
            a.turn_no = turn;
            policy.decide(&a, 500);
        }
        a.mice.push(companion);
        a.turn_no += 1;
        policy.decide(&a, 499);
        assert!(!policy.split);
        assert_eq!(policy.samples.len(), 1);
    }
}
