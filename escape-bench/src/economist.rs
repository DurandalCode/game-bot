//! Commit one new squad to a risky run only when the observed PvP pace falls behind.
//! A completed dash is an opportunity, never treated as proof of a kill.
use crate::{
    api::{Arena, P2},
    convoy::{Convoy, Style},
    customs_genome::Genome,
    customs_v2::{CustomsV2, Variant},
    engine::TeamCmd,
};

#[derive(Default)]
pub struct Economist {
    round: Option<(String, P2)>,
    previous: Option<u32>,
    squad: Vec<String>,
    active: u32,
    completed: u32,
    customs: CustomsV2,
    rescue: Option<Convoy>,
    spent: bool,
    counts: [u32; 3],
}

impl Economist {
    // Measured in completed dashes per 100 active turns of the whole team.
    const CUTOFF: u32 = 60;

    /// Standalone control for paired comparisons against the same PvP parameters.
    pub fn pvp_control() -> CustomsV2 {
        // Fixed PvP baseline from the post-balance experiment-50 candidate.
        let genes = Genome {
            chase_hp: 70,
            stand_off: 2,
            floor_turns: 24,
            immune_min_damage: 50,
            traffic_weight: 24,
            ..Default::default()
        };
        CustomsV2::with_genome(genes)
    }

    /// The probe may end early if the squad is lost.
    pub fn probe_counts(&self) -> Option<[u32; 3]> {
        Some(self.counts)
    }

    fn behind(&self, remaining: u32) -> bool {
        !self.spent
            && remaining >= 370
            && self.active >= 180
            && self.completed * 100 < self.active * Self::CUTOFF
    }

    pub fn decide(&mut self, a: &Arena, size: P2, remaining: u32) -> TeamCmd {
        if remaining == 0
            || size.iter().any(|v| !(3..=2048).contains(v))
            || a.mice
                .iter()
                .any(|m| (0..2).any(|i| !(0..size[i]).contains(&m.position[i])))
        {
            return TeamCmd::default();
        }
        if self
            .round
            .as_ref()
            .is_none_or(|(id, board)| *id != a.round_id || *board != size)
        {
            *self = Self {
                round: Some((a.round_id.clone(), size)),
                customs: Self::pvp_control(),
                ..Default::default()
            };
        }
        if self.previous.and_then(|t| t.checked_add(1)) == Some(a.turn_no) && !self.squad.is_empty()
        {
            self.active += 1;
            self.completed += a
                .moves
                .iter()
                .filter(|r| r.action == "dash" && r.completed && self.squad.contains(&r.mouse_id))
                .count() as u32;
        }
        self.previous = Some(a.turn_no);
        let fresh = !a.mice.is_empty() && a.mice.iter().all(|m| !self.squad.contains(&m.id));
        if fresh || a.mice.is_empty() {
            self.rescue = None;
            if fresh && a.mice.len() >= 5 && self.behind(remaining) {
                self.spent = true;
                self.rescue = Some(Convoy::new(Style::Switch));
            }
        }
        self.squad.clear();
        self.squad.extend(a.mice.iter().map(|m| m.id.clone()));
        if let Some(rescue) = &mut self.rescue {
            let cmd = rescue.decide(a, size, remaining);
            self.counts = rescue.probe_counts().unwrap_or_default();
            cmd
        } else {
            self.customs.run(a, Some(size), Variant::Customs21)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{MouseDto, MoveResult};

    fn frame(turn: u32, base: u32) -> Arena {
        Arena {
            round_id: "r1".into(),
            turn_no: turn,
            mice: (0..7)
                .map(|k| MouseDto {
                    id: format!("{}-{}", base, k),
                    position: [k + 407, 12],
                    speed: 5,
                    hp: 100,
                    facing: "down".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn pvp_control_matches_saved_experiment() {
        let config: serde_json::Value = serde_json::from_str(include_str!(
            "../results/customs-genome/balance-7x8/experiment-50.json"
        ))
        .unwrap();
        assert_eq!(
            serde_json::to_value(Economist::pvp_control().genome()).unwrap(),
            config["genome"]
        );
    }

    #[test]
    fn threshold_is_strict_and_requires_time() {
        let mut policy = Economist::default();
        policy.active = 200;
        policy.completed = 2 * Economist::CUTOFF;
        assert!(!policy.behind(600));
        policy.completed -= 1;
        assert!(policy.behind(370));
        assert!(!policy.behind(369));
        policy.active = 179;
        policy.completed = 0;
        assert!(!policy.behind(600));
    }

    #[test]
    fn only_observed_results_of_previous_squad_count() {
        let mut policy = Economist::default();
        policy.decide(&frame(1, 1), [823; 2], 900);
        let mut a = frame(2, 1);
        for (id, completed, action) in [
            ("1-0", true, "dash"),
            ("1-1", false, "dash"),
            ("1-2", true, "move"),
            ("other", true, "dash"),
        ] {
            a.moves.push(MoveResult {
                mouse_id: id.into(),
                completed,
                action: action.into(),
                ..Default::default()
            });
        }
        policy.decide(&a, [823; 2], 899);
        policy.decide(&a, [823; 2], 899);
        a.turn_no = 5;
        policy.decide(&a, [823; 2], 896);
        assert_eq!((policy.active, policy.completed), (1, 1));
    }

    #[test]
    fn switches_once_on_fresh_squad_and_keeps_counters_until_next_round() {
        let mut policy = Economist::default();
        policy.decide(&frame(1, 1), [823; 2], 900);
        policy.active = 180;
        policy.decide(&frame(2, 1), [823; 2], 899);
        assert!(!policy.spent);
        policy.decide(&frame(3, 2), [823; 2], 898);
        assert!(policy.spent && policy.rescue.is_some());
        policy.decide(&frame(10, 2), [823; 2], 891);
        assert_eq!(policy.probe_counts(), Some([1, 0, 0]));
        policy.decide(&frame(11, 3), [823; 2], 890);
        assert!(policy.rescue.is_none());
        assert_eq!(policy.probe_counts(), Some([1, 0, 0]));
        let mut next = frame(1, 4);
        next.round_id = "r2".into();
        policy.decide(&next, [823; 2], 900);
        assert!(!policy.spent);
        assert_eq!(policy.probe_counts(), Some([0; 3]));
    }
}
