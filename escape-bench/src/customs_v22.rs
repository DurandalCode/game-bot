//! Opt-in Customs 2.2 experiments. No World state or opponent observations.
use crate::{api::P2, customs_genome::Genome, customs_v2::CustomsV2, model::Dir};
use std::collections::HashSet;

#[derive(Clone, Copy, Default)]
pub(crate) struct Tactics {
    pub evade: bool,
    pub support: bool,
}

fn experiment_50() -> Genome {
    Genome {
        chase_hp: 70,
        stand_off: 2,
        traffic_weight: 24,
        floor_turns: 24,
        immune_min_damage: 50,
        ..Genome::default()
    }
}

impl CustomsV2 {
    pub fn customs22() -> Self {
        Self::with_tactics(
            experiment_50(),
            Tactics {
                support: true,
                ..Default::default()
            },
        )
    }

    pub(crate) fn trial(name: &str) -> Option<Self> {
        let mut genes = Genome::default();
        let mut tactics = Tactics::default();
        match name {
            "evade22" => tactics.evade = true,
            "support22" => tactics.support = true,
            "immune22" => genes.immune_min_damage = 50,
            "experiment-50" => genes = experiment_50(),
            "all22" => {
                tactics = Tactics {
                    evade: true,
                    support: true,
                };
                genes.immune_min_damage = 50;
            }
            _ => return None,
        }
        Some(Self::with_tactics(genes, tactics))
    }
}

/// A helper's last step determines the next dash direction. Prefer a
/// reachable, unoccupied landing behind the predicted target. This does
/// not authorize a dash: personal visibility is checked on the next frame.
pub(crate) fn setup(
    q: P2,
    prev: P2,
    target: P2,
    facing: Dir,
    cells: &HashSet<P2>,
    busy: &HashSet<P2>,
) -> u32 {
    let step = (q[0] - prev[0], q[1] - prev[1]);
    let end = [target[0] - step.0, target[1] - step.1];
    let (x, y) = (end[0] - q[0], end[1] - q[1]);
    if x * step.0 + y * step.1 < 0
        || x.abs() + y.abs() > 8
        || !cells.contains(&end)
        || busy.contains(&end)
    {
        return 0;
    }
    if facing.delta() == step {
        700
    } else {
        360
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Arena, MouseDto};

    #[test]
    fn experiment_matches_saved_genome() {
        let data: serde_json::Value = serde_json::from_str(include_str!(
            "../results/customs-genome/balance-7x8/experiment-50.json"
        ))
        .unwrap();
        let bot = CustomsV2::trial("experiment-50").unwrap();
        assert_eq!(serde_json::to_value(bot.genome()).unwrap(), data["genome"]);
        assert_eq!(CustomsV2::customs22().genome(), bot.genome());
    }

    #[test]
    fn helper_requires_a_forward_free_landing() {
        let bonus = |target, busy: &HashSet<P2>| {
            setup(
                [2, 0],
                [1, 0],
                target,
                Dir::Right,
                &HashSet::from([[4, 0], [0, 0], [14, 0]]),
                busy,
            )
        };
        assert_eq!(bonus([5, 0], &HashSet::new()), 700);
        assert_eq!(bonus([5, 0], &HashSet::from([[4, 0]])), 0);
        assert_eq!(bonus([1, 0], &HashSet::new()), 0);
        assert_eq!(bonus([15, 0], &HashSet::new()), 0);
        assert_eq!(bonus([6, 0], &HashSet::new()), 0);
    }

    #[test]
    fn immune_trial_keeps_lethal_dash_and_resets_round_memory() {
        let mut a = Arena {
            round_id: "a".into(),
            turn_no: 30,
            mice: vec![MouseDto {
                id: "m".into(),
                hp: 100,
                position: [410, 18],
                facing: "right".into(),
                immunity_turns: 4,
                ..Default::default()
            }],
            enemy: vec![MouseDto {
                id: "e".into(),
                hp: 100,
                position: [414, 18],
                facing: "left".into(),
                seen_by: Some(vec!["m".into()]),
                ..Default::default()
            }],
            cells: (409..418).map(|x| [x, 18]).collect(),
            ..Default::default()
        };
        let mut bot = CustomsV2::trial("immune22").unwrap();
        assert!(bot.decide(&a, Some([823; 2])).recall);
        a.enemy[0].hp = 20;
        a.turn_no += 1;
        assert_eq!(
            bot.decide(&a, Some([823; 2])).mice[0].target.as_deref(),
            Some("e")
        );
        a.round_id = "b".into();
        a.turn_no = 1;
        a.enemy[0].hp = 100;
        assert!(bot.decide(&a, Some([823; 2])).recall);
    }
}
