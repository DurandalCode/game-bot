//! Pick up exposed cargo and take likely finishing hits along the navigation route.
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    engine::TeamCmd,
    navigator::Navigator,
    params::Params,
};
use std::collections::{HashMap, HashSet};

const GENES: [i32; 6] = [4, 1, 10, 3, 0, 6];
const VARIANT: u8 = 2;

#[derive(Default)]
pub struct Policy {
    navigator: Navigator,
    round: String,
    exit: Option<P2>,
}

impl Policy {
    pub fn decide(&mut self, a: &Arena, remaining: u32) -> TeamCmd {
        if self.round != a.round_id {
            self.round.clone_from(&a.round_id);
            self.exit = None;
        }
        for result in &a.moves {
            if !result.alive
                && result.completed
                && result.reason.is_empty()
                && matches!(result.action.as_str(), "move" | "dash")
            {
                self.exit = Some(result.position);
            }
        }

        let mut cmd = self.navigator.decide_variant(a, GENES, remaining, VARIANT);
        if !cmd.recall && (!a.enemy.is_empty() || !a.bags.is_empty()) {
            apply_opportunity(
                a,
                remaining,
                self.exit.or_else(|| self.navigator.probe_position()),
                &mut cmd,
            );
        }
        cmd
    }
}

struct Opportunity<'a> {
    order: usize,
    transit: usize,
    target: Option<&'a MouseDto>,
    value: i64,
}

fn apply_opportunity(a: &Arena, remaining: u32, destination: Option<P2>, cmd: &mut TeamCmd) {
    let rules = Params::default();
    let mice: HashMap<_, _> = a.mice.iter().map(|m| (m.id.as_str(), m)).collect();
    let visible: HashSet<_> = a.cells.iter().copied().collect();
    let walls: HashSet<_> = a.walls.iter().copied().collect();
    let occupied: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
    let reserved: HashSet<_> = cmd
        .mice
        .iter()
        .filter_map(|order| order.path.as_ref()?.last().copied())
        .collect();
    let coins: HashMap<_, _> = a
        .coins
        .iter()
        .map(|p| (p.position, p.amount_or_one() as i32))
        .collect();
    let mut best: Option<Opportunity<'_>> = None;

    for (index, order) in cmd.mice.iter().enumerate() {
        let Some(mouse) = mice.get(order.id.as_str()) else {
            continue;
        };
        if order.heal.is_some() {
            continue;
        }
        let path = order.path.as_deref().unwrap_or_default();
        let end = path.last().copied().unwrap_or(mouse.position);
        let cap = rules.carry_coins
            + if mouse.equipment.belt > 0 {
                rules.belt_bonus
            } else {
                0
            };
        let room = cap.saturating_sub(mouse.pocket.coins);
        let end_coins = coins.get(&end).copied().unwrap_or(0).min(room as i32);
        let dash_range = rules.dash_range
            + if mouse.equipment.boots > 0 {
                rules.boots_bonus
            } else {
                0
            };
        let mut previous = mouse.position;
        for (transit, stop) in std::iter::once(mouse.position)
            .chain(path.iter().copied())
            .enumerate()
        {
            if (transit > 0
                && (!visible.contains(&stop)
                    || walls.contains(&stop)
                    || distance(previous, stop) != 1))
                || a.trap_events.iter().any(|event| {
                    event.position == stop && matches!(event.kind.as_str(), "hatch" | "teleport")
                })
                || ball_risk(a, stop, rules.ball_speed)
            {
                break;
            }
            previous = stop;
            let lost_steps = path.len() - transit;
            if lost_steps > 2
                || (transit > 0 && occupied.contains(&stop))
                || (lost_steps > 0 && reserved.contains(&stop))
                || (lost_steps > 0 && (destination == Some(end) || remaining <= 8))
            {
                continue;
            }

            let stop_coins = coins.get(&stop).copied().unwrap_or(0).min(room as i32);
            let travel_cost = 4 * lost_steps as i64 + 9 * i64::from(end_coins - stop_coins).max(0);
            let mut consider = |target, value| {
                if value > 0 && best.as_ref().is_none_or(|old| value > old.value) {
                    best = Some(Opportunity {
                        order: index,
                        transit,
                        target,
                        value,
                    });
                }
            };

            if transit > 0 && room > 0 && lost_steps > 0 && mouse.pocket.coins < GENES[3] as u32 {
                for bag in a.bags.iter().filter(|bag| bag.position == stop) {
                    let pickup = if bag.coins > 0 {
                        12 * i64::from(bag.coins.min(room - stop_coins as u32))
                    } else if room >= 2 && lost_steps == 1 {
                        // The wire observation usually reports only the bag position.
                        7
                    } else {
                        0
                    };
                    consider(None, pickup - travel_cost);
                }
            }

            if transit > dash_range
                || remaining <= 12
                || mouse.hp <= 50
                || mouse.dash_cooldown != 0
                || mouse.immunity_turns != 0
                || mouse.pocket.coins >= GENES[3] as u32
                || destination == Some(stop)
            {
                continue;
            }
            let Some([dx, dy]) = direction(&mouse.facing) else {
                continue;
            };
            let target_pos = [stop[0] + dx, stop[1] + dy];
            if walls.contains(&target_pos) {
                continue;
            }
            for enemy in a.enemy.iter().filter(|enemy| enemy.position == target_pos) {
                if enemy.immunity_turns > 0
                    || enemy.equipment.armor > 0
                    || enemy.pocket.cheese > 0
                    || enemy.hp <= 0
                    || !enemy
                        .seen_by
                        .as_ref()
                        .is_some_and(|ids| ids.contains(&mouse.id))
                {
                    continue;
                }

                // An enemy can turn before impacts. Count orientation-dependent
                // finishes only when enough cargo is at stake to justify the risk.
                let Some(enemy_direction) = direction(&enemy.facing) else {
                    continue;
                };
                let expected_damage = if enemy_direction == [dx, dy] {
                    rules.dmg_back
                } else if enemy_direction == [-dx, -dy] {
                    rules.dmg_front
                } else {
                    rules.dmg_side
                };
                if enemy.hp > expected_damage
                    || (enemy.hp > rules.dmg_front && enemy.pocket.coins < 2)
                {
                    continue;
                }
                let cargo = i64::from(enemy.pocket.coins.min(rules.carry_coins + rules.belt_bonus));
                let uncertainty = if enemy.hp > rules.dmg_front { 8 } else { 0 };
                consider(Some(enemy), 2 + 7 * cargo - uncertainty - travel_cost);
            }
        }
    }

    if let Some(opportunity) = best {
        let order: &mut MouseCmd = &mut cmd.mice[opportunity.order];
        let path = order.path.get_or_insert_with(Vec::new);
        path.truncate(opportunity.transit);
        if let Some(target) = opportunity.target {
            path.push(target.position);
            order.target = Some(target.id.clone());
            order.facing = None;
        }
    }
}

fn direction(facing: &str) -> Option<P2> {
    match facing {
        "up" => Some([0, -1]),
        "right" => Some([1, 0]),
        "down" => Some([0, 1]),
        "left" => Some([-1, 0]),
        _ => None,
    }
}

fn distance([x, y]: P2, [u, v]: P2) -> u32 {
    x.abs_diff(u).saturating_add(y.abs_diff(v))
}

fn ball_risk(a: &Arena, p: P2, speed: usize) -> bool {
    a.traps.iter().any(|ball| {
        if !ball.active || ball.kind != "ball" {
            return false;
        }
        let [x, y] = ball.position;
        let delta = match direction(&ball.facing) {
            Some([0, _]) if p[0] == x => p[1].abs_diff(y),
            Some([_, 0]) if p[1] == y => p[0].abs_diff(x),
            Some(_) => return false,
            None => distance(p, ball.position),
        };
        // Include both directions because the turn may start with a bounce.
        delta as usize <= speed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{BagDto, BallDto, Pocket};

    fn scene() -> (Arena, TeamCmd) {
        let a = Arena {
            mice: vec![MouseDto {
                id: "our".into(),
                facing: "right".into(),
                hp: 100,
                speed: 5,
                ..MouseDto::default()
            }],
            enemy: vec![MouseDto {
                id: "their".into(),
                position: [3, 1],
                facing: "right".into(),
                hp: 45,
                pocket: Pocket {
                    coins: 3,
                    cheese: 0,
                },
                seen_by: Some(vec!["our".into()]),
                ..MouseDto::default()
            }],
            cells: vec![[0, 0], [1, 0], [2, 0], [2, 1], [3, 1], [2, 2]],
            ..Arena::default()
        };
        let cmd = TeamCmd {
            mice: vec![MouseCmd {
                id: "our".into(),
                path: Some(vec![[1, 0], [2, 0], [2, 1], [2, 2]]),
                ..MouseCmd::default()
            }],
            ..TeamCmd::default()
        };
        (a, cmd)
    }

    #[test]
    fn finishing_dash_keeps_bent_transit_and_uses_facing_on_final_edge() {
        let (a, mut cmd) = scene();
        apply_opportunity(&a, 100, None, &mut cmd);
        assert_eq!(cmd.mice[0].target.as_deref(), Some("their"));
        assert_eq!(cmd.mice[0].path, Some(vec![[1, 0], [2, 0], [2, 1], [3, 1]]));
    }

    #[test]
    fn adjacent_finisher_can_replace_a_scan_and_preserves_a_heal() {
        let (mut a, mut cmd) = scene();
        a.enemy[0].position = [1, 0];
        cmd.mice[0].path = None;
        cmd.mice[0].facing = Some("down".into());
        apply_opportunity(&a, 100, None, &mut cmd);
        assert_eq!(cmd.mice[0].path, Some(vec![[1, 0]]));
        assert_eq!(cmd.mice[0].target.as_deref(), Some("their"));
        assert_eq!(cmd.mice[0].facing, None);

        cmd.mice[0] = MouseCmd {
            id: "our".into(),
            heal: Some(1),
            ..MouseCmd::default()
        };
        let original = cmd.mice.clone();
        apply_opportunity(&a, 100, None, &mut cmd);
        assert_eq!(cmd.mice, original);
    }

    #[test]
    fn preserves_navigation_when_the_hit_is_unreliable() {
        for failure in 0..7 {
            let (mut a, mut cmd) = scene();
            match failure {
                0 => a.enemy[0].equipment.armor = 1,
                1 => a.enemy[0].immunity_turns = 1,
                2 => a.enemy[0].seen_by = Some(vec!["other".into()]),
                3 => a.enemy[0].pocket.cheese = 1,
                4 => a.mice[0].dash_cooldown = 1,
                5 => a.mice[0].pocket.coins = 3,
                _ => a.cells.retain(|p| *p != [2, 0]),
            }
            let original = cmd.mice.clone();
            apply_opportunity(&a, 100, None, &mut cmd);
            assert_eq!(cmd.mice, original, "failure case {failure}");
        }
    }

    #[test]
    fn leaves_reserved_endpoints_and_dangerous_cells_alone() {
        let (mut a, mut cmd) = scene();
        cmd.mice.push(MouseCmd {
            id: "friend".into(),
            path: Some(vec![[2, 1]]),
            ..MouseCmd::default()
        });
        let original = cmd.mice.clone();
        apply_opportunity(&a, 100, None, &mut cmd);
        assert_eq!(cmd.mice, original);

        cmd.mice.pop();
        a.traps.push(BallDto {
            kind: "ball".into(),
            position: [2, 4],
            facing: "down".into(),
            active: true,
        });
        apply_opportunity(&a, 100, None, &mut cmd);
        assert_eq!(cmd.mice, original[..1]);
    }

    #[test]
    fn stops_to_pick_up_cargo_and_preserves_a_known_destination() {
        let (mut a, mut cmd) = scene();
        a.enemy.clear();
        a.bags.push(BagDto {
            position: [2, 1],
            ..BagDto::default()
        });
        let original = cmd.mice.clone();
        apply_opportunity(&a, 100, Some([2, 2]), &mut cmd);
        assert_eq!(cmd.mice, original);
        apply_opportunity(&a, 100, None, &mut cmd);
        assert_eq!(cmd.mice[0].path, Some(vec![[1, 0], [2, 0], [2, 1]]));
        assert_eq!(cmd.mice[0].target, None);
    }

    #[test]
    fn uses_exact_navigator_v2_fallback_without_tactical_opportunities() {
        let (mut a, _) = scene();
        a.enemy.clear();
        let fallback = Navigator::default().decide_variant(&a, GENES, 100, VARIANT);
        let actual = Policy::default().decide(&a, 100);
        assert_eq!(actual.mice, fallback.mice);
        assert_eq!(actual.recall, fallback.recall);
    }
}
