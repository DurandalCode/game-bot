//! Experimental 2.3 decisions based only on what the squad can see.
use crate::{
    api::{Arena, P2},
    customs_v2::CustomsV2,
    model::Dir,
};
use std::collections::HashSet;

#[derive(Default, Clone, Copy)]
pub(crate) struct Options {
    pub tempo: bool,
    pub recover: bool,
    pub approach: bool,
}

impl CustomsV2 {
    pub fn customs23() -> Self {
        Self::with_options23(Options {
            approach: true,
            ..Default::default()
        })
    }

    pub(crate) fn trial23(name: &str) -> Option<Self> {
        let mut opts = Options::default();
        match name {
            "tempo23" => opts.tempo = true,
            "recover23" => opts.recover = true,
            "approach23" => return Some(Self::customs23()),
            "all23" => {
                opts = Options {
                    tempo: true,
                    recover: true,
                    approach: true,
                }
            }
            _ => return None,
        }
        Some(Self::with_options23(opts))
    }
}

/// Estimate the strongest next attack when moving without a fixed pursuit.
/// Do not issue speculative dashes. Recheck personal visibility and route
/// on the next observation. The final step fixes the attack direction.
pub(crate) fn approach(a: &Arena, q: P2, prev: P2, cells: &HashSet<P2>, busy: &HashSet<P2>) -> u32 {
    let step = (q[0] - prev[0], q[1] - prev[1]);
    a.enemy
        .iter()
        .filter_map(|e| {
            if e.immunity_turns > 1 || e.equipment.armor > 0 {
                return None;
            }
            let (x, y) = (e.position[0] - q[0], e.position[1] - q[1]);
            let dist = x.abs() + y.abs();
            if !(1..=9).contains(&dist) || x * step.0 + y * step.1 <= 0 {
                return None;
            }
            let end = [e.position[0] - step.0, e.position[1] - step.1];
            if !cells.contains(&end) || busy.contains(&end) {
                return None;
            }
            let facing = Dir::parse(&e.facing)?;
            let damage = if facing.delta() == step {
                50
            } else if facing.opposite().delta() == step {
                20
            } else {
                30
            };
            let lethal = damage >= e.hp;
            Some(
                90 + if lethal { 470 } else { 0 }
                    + if damage == 50 { 230 } else { 0 }
                    + if e.dash_cooldown > 1 { 85 } else { 0 }
                    + 12 * (9 - dist) as u32,
            )
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MouseDto;

    fn scene() -> Arena {
        let mouse = |id: &str, x, hp, cd| MouseDto {
            id: id.into(),
            position: [x, 18],
            facing: "right".into(),
            seen_by: Some(vec!["hunter".into()]),
            speed: 5,
            hp,
            dash_cooldown: cd,
            ..Default::default()
        };
        Arena {
            turn_no: 10,
            round_id: "one".into(),
            cells: (400..=424).map(|x| [x, 18]).collect(),
            mice: vec![mouse("hunter", 410, 100, 0)],
            enemy: vec![mouse("ready", 413, 30, 0), mouse("cooling", 416, 50, 2)],
            ..Default::default()
        }
    }

    #[test]
    fn tempo_preserves_lethal_priority_visibility_and_new_round() {
        let mut a = scene();
        let pick = |bot: &mut CustomsV2, a: &Arena| {
            bot.decide(a, Some([823; 2])).mice[0]
                .target
                .clone()
                .unwrap()
        };
        assert_eq!(pick(&mut CustomsV2::customs22(), &a), "ready");
        let mut bot = CustomsV2::trial23("tempo23").unwrap();
        // The farther landing is exposed to 50 rear damage. Its risk cost
        // of 16 leaves 19 of the 35 bonus, below the near target's 20.
        assert_eq!(pick(&mut bot, &a), "ready");
        a.enemy[0].hp = 40;
        a.turn_no += 1;
        assert_eq!(pick(&mut CustomsV2::customs22(), &a), "ready");
        assert_eq!(pick(&mut bot, &a), "cooling");
        a.round_id = "two".into();
        a.turn_no = 1;
        assert_eq!(pick(&mut bot, &a), "cooling");
        a.enemy[1].hp = 70;
        a.turn_no += 1;
        assert_eq!(pick(&mut bot, &a), "ready");
        a.enemy[1].hp = 50;
        a.enemy[1].seen_by = None;
        a.turn_no += 1;
        assert_eq!(pick(&mut bot, &a), "ready");
    }

    #[test]
    fn approach_skips_occupied_and_protected_targets() {
        let mut a = scene();
        a.enemy.truncate(1);
        let cells = a.cells.iter().copied().collect();
        let value = |a: &Arena, busy: &HashSet<P2>| approach(a, [411, 18], [410, 18], &cells, busy);
        assert!(value(&a, &HashSet::new()) > 0);
        assert_eq!(value(&a, &HashSet::from([[412, 18]])), 0);
        a.enemy[0].immunity_turns = 2;
        assert_eq!(value(&a, &HashSet::new()), 0);
        a.enemy[0].immunity_turns = 1;
        assert!(value(&a, &HashSet::new()) > 0);
        a.enemy[0].equipment.armor = 1;
        assert_eq!(value(&a, &HashSet::new()), 0);
    }
}
