//! Directed mutations of the frozen 2.4 policy, combined by a bit mask.
//! Each bit changes a separate group of parameters. No changes to legality.
use crate::{
    api::{MouseDto, P2},
    customs_survival24::clear,
    customs_v2::CustomsV2,
    model::Dir,
};
use std::collections::HashSet;

impl CustomsV2 {
    /// Winner of the second 7x8 mutation trial. Preserve the 2.4 genome.
    pub fn customs25() -> Self {
        Self::from_mask25(128)
    }

    pub(crate) fn trial25(name: &str) -> Option<Self> {
        let mask: u16 = name.strip_prefix("m25-")?.parse().ok()?;
        let immunity_bits = 16 | 256;
        if !(1..=511).contains(&mask) || mask & immunity_bits == immunity_bits {
            return None;
        }
        Some(Self::from_mask25(mask))
    }

    fn from_mask25(mask: u16) -> Self {
        Self::customs24().mutate24(|w| {
            let g = &mut w.genes;
            if mask & 1 != 0 {
                // Retry a wounded target from farther away.
                g.chase_range = 21;
                g.mark_turns = 8;
                g.chase_hp = 90;
            }
            if mask & 2 != 0 {
                // Third helper, longer interception lead.
                g.pursuers = 3;
                g.lead_steps = 4;
                g.stand_off = 3;
            }
            if mask & 4 != 0 {
                // Let the squad follow local contact clusters off the ring.
                g.traffic_weight = 36;
                g.ring_slack = 3;
                g.ring_penalty = 42;
            }
            if mask & 8 != 0 {
                // Save a ready dash on a cheap frontal hit.
                g.min_damage = 30;
            }
            if mask & 16 != 0 {
                // Spend protection only for projected finishes.
                g.immune_min_damage = 51;
                g.risk_percent = 220;
            }
            if mask & 32 != 0 {
                // Prepare oblique strikes in addition to straight rear attacks.
                w.opts23.approach = true;
            }
            if mask & 64 != 0 {
                // Keep cooling mice from claiming a pursuit assignment.
                w.opts23.recover = true;
            }
            w.close25 = mask & 128 != 0;
            if mask & 256 != 0 {
                // Allow a side hit while immune, keeping the frontal threshold.
                g.immune_min_damage = 30;
            }
        })
    }
}

/// Prefer a move that brings a visible enemy into dash range with a usable
/// landing and line of sight. The next frame must still authorize the dash.
pub(crate) fn contact(
    enemies: &[MouseDto],
    m: &MouseDto,
    q: P2,
    prev: P2,
    cells: &HashSet<P2>,
    busy: &HashSet<P2>,
    multiple: bool,
) -> u32 {
    let open = |p| p == m.position || (cells.contains(&p) && !busy.contains(&p));
    let step = (q[0] - prev[0], q[1] - prev[1]);
    let reach = 8 + 3 * i32::from(m.pocket.cheese > 0) + 2 * i32::from(m.equipment.boots > 0);
    let mut count = 0;
    let mut best = 0;
    for e in enemies {
        if e.immunity_turns > 1 || e.equipment.armor > 0 {
            continue;
        }
        let dx = e.position[0] - q[0];
        let dy = e.position[1] - q[1];
        let distance = (dx - step.0).abs() + (dy - step.1).abs();
        if distance > reach + 6 || dx * step.0 + dy * step.1 < 0 {
            continue;
        }
        let end = [e.position[0] - step.0, e.position[1] - step.1];
        if (q != end && !open(end)) || !clear(q, e.position, open) {
            continue;
        }
        let Some(dir) = Dir::parse(&e.facing) else {
            continue;
        };
        let damage = if dir.delta() == step {
            50
        } else if dir.opposite().delta() == step {
            20
        } else {
            30
        };
        let value = if distance <= reach {
            count += 1;
            180 + 6 * (damage - 20)
                + 480 * i32::from(damage >= e.hp)
                + 100 * i32::from(e.dash_cooldown > 1)
        } else {
            22 * (reach + 7 - distance)
        };
        best = best.max(value as u32);
    }
    best + match (multiple, count) {
        (true,2) => 115,
        (true,3..) => 170,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Arena;

    #[test]
    fn masks_keep_the_parent_and_reject_conflicting_immunity() {
        let parent = CustomsV2::customs24().genome();
        let child = CustomsV2::trial25("m25-259").unwrap().genome();
        assert_eq!(child.chase_range, 21);
        assert_eq!(child.pursuers, 3);
        assert_eq!(child.immune_min_damage, 30);
        assert_eq!(child.traffic_weight, parent.traffic_weight);
        assert_eq!(parent.immune_min_damage, 50);
        for n in ["m25-0", "m25-272", "m25-512", "m25-a", "other"] {
            assert!(CustomsV2::trial25(n).is_none());
        }
    }

    #[test]
    fn named_policy_and_selected_mutation_keep_contact_across_rounds() {
        let cells = (396..=427).map(|x| [x, 18]).collect();
        let mut a = Arena {
            round_id: "one".into(),
            turn_no: 77,
            cells,
            mice: [410, 420, 425]
                .map(|x| MouseDto {
                    id: x.to_string(),
                    position: [x, 18],
                    hp: 100,
                    facing: "left".into(),
                    dash_cooldown: 1,
                    speed: 5,
                    ..Default::default()
                })
                .to_vec(),
            enemy: vec![MouseDto {
                id: "target".into(),
                position: [399, 18],
                facing: "up".into(),
                hp: 100,
                seen_by: Some(vec!["410".into()]),
                ..Default::default()
            }],
            ..Default::default()
        };
        let end = |bot: &mut CustomsV2, a: &Arena| {
            let cmd = bot.decide(a, Some([823; 2]));
            let scout = cmd.mice.iter().find(|c| c.id == "410").unwrap();
            *scout.path.as_ref().unwrap().last().unwrap()
        };
        let mut named = CustomsV2::customs25();
        let mut trial = CustomsV2::trial25("m25-128").unwrap();
        let mut parent = CustomsV2::customs24();
        for id in ["one", "two"] {
            a.round_id = id.into();
            let p = end(&mut named, &a);
            assert_eq!(p, end(&mut trial, &a));
            assert!(p[0] <= 408);
            assert!(end(&mut parent, &a)[0] > 410);
            a.turn_no = 1;
        }
    }

    #[test]
    fn approaching_requires_a_free_landing_and_visible_corridor() {
        let mut a = Arena::default();
        let m = MouseDto {
            position: [1, 1],
            ..Default::default()
        };
        let cells = (0..20).map(|x| [x, 1]).collect();
        let mut e = MouseDto {
            position: [11, 1],
            facing: "right".into(),
            hp: 50,
            ..Default::default()
        };
        let score =
            |a: &Arena, x, busy: &HashSet<P2>| contact(&a.enemy, &m, [x, 1], [x - 1, 1], &cells, busy, false);
        a.enemy.push(e.clone());
        let busy = HashSet::new();
        assert!(score(&a, 2, &busy) > score(&a, 1, &busy));
        assert!(score(&a, 1, &busy) > 0);
        for x in [6, 10] {
            assert_eq!(score(&a, 2, &HashSet::from([[x, 1]])), 0);
        }
        e.immunity_turns = 2;
        a.enemy[0] = e;
        assert_eq!(score(&a, 2, &busy), 0);
        a.enemy[0].immunity_turns = 0;
        a.enemy[0].position = [1, 1];
        assert_eq!(score(&a, 2, &busy), 0);
    }
}
