//! Allocate dashes jointly. Each target pays out once, so a helper that is
//! unnecessary for the projected finish is free to hit a different enemy.
use crate::{
    api::{Arena, MouseCmd, P2},
    customs_genome::Genome,
    customs_v21::landing_risk,
    engine::TeamCmd,
    hunt::route,
    model::Dir,
    params::Params,
};
use std::collections::HashSet;

struct Dash {
    target: usize,
    end: P2,
    damage: i32,
    min_damage: i32,
    memory: bool,
    fragile: bool,
    cost: [i32; 2],
    cmd: MouseCmd,
}

#[derive(Clone, Copy)]
struct Prey {
    hp: i32,
    armor: bool,
    cooling: bool,
    pressure: bool,
    stationary: bool,
    value: i32,
}

impl Prey {
    fn after(mut self, dash: &Dash) -> Option<(Self, i32)> {
        if self.hp <= 0 {
            return None;
        }
        let damage = if self.armor { 0 } else { dash.damage };
        let lethal = damage >= self.hp;
        // Only a projected finish can override the immunity threshold
        // or use a corridor remembered from an earlier observation.
        if !lethal && (damage < dash.min_damage || dash.memory) {
            return None;
        }
        self.armor = false;
        self.hp -= damage;
        let value = if lethal {
            // A ready enemy might dash out of the landing line.
            750 + if self.cooling {
                65 + 150 * i32::from(self.pressure)
            } else {
                0
            }
        } else {
            145 - self.hp
                + if self.cooling {
                    8 + 48 * i32::from(self.pressure)
                } else {
                    0
                }
        };
        // Credit a predicted stationary target once, regardless of assists.
        let value = value + i32::from(self.stationary) * if lethal { 75 } else { 35 };
        // Discount the current target value, not the path cost. A helper
        // bringing the target to 50 HP or below then recovers the discount.
        let value = value - 90 * i32::from(dash.fragile && self.hp > 50);
        let gain = value - self.value - dash.cost[usize::from(lethal)];
        self.value = value;
        Some((self, gain))
    }
}

struct Search<'a> {
    prey: Vec<Prey>,
    choices: Vec<&'a Dash>,
    best: Vec<&'a Dash>,
    best_score: i32,
    budget: usize,
}

impl<'a> Search<'a> {
    fn visit(&mut self, rows: &'a [Vec<Dash>], score: i32) {
        if self.budget == 0 {
            return;
        }
        self.budget -= 1;
        if score > self.best_score {
            self.best_score = score;
            self.best.clone_from(&self.choices);
        }
        let Some((row, rest)) = rows.split_first() else {
            return;
        };
        for dash in row {
            if self.budget == 0 {
                return;
            }
            let before = self.prey[dash.target];
            let Some((after, gain)) = before.after(dash) else {
                continue;
            };
            if self.choices.iter().any(|d| d.end == dash.end) {
                continue;
            }
            self.prey[dash.target] = after;
            self.choices.push(dash);
            self.visit(rest, score + gain);
            self.choices.pop();
            self.prey[dash.target] = before;
        }
        // Holding this mouse back can save a dash for a higher-value target.
        self.visit(rest, score);
    }
}

pub(crate) fn engage(
    a: &Arena,
    c: &mut TeamCmd,
    cells: &HashSet<P2>,
    remembered: &HashSet<P2>,
    genes: &Genome,
    pressure: bool,
    opts: crate::customs_v27::Options,
) {
    if c.recall || a.enemy.is_empty() {
        return;
    }
    let p = Params::default();
    let busy: HashSet<_> = a.mice.iter().chain(&a.enemy).map(|m| m.position).collect();
    let mut rows = Vec::new();
    for m in a.mice.iter().filter(|m| m.dash_cooldown == 0) {
        let Some(dir) = Dir::parse(&m.facing) else {
            continue;
        };
        let (dx, dy) = dir.delta();
        let boots = if m.equipment.boots > 0 {
            p.boots_bonus
        } else {
            0
        };
        let normal = p.dash_range + boots;
        let limit = if m.pocket.cheese >= p.dash_boost_cost {
            p.dash_boosted_range + boots
        } else {
            normal
        };
        let min_damage = if m.immunity_turns > 0 {
            genes.min_damage.max(genes.immune_min_damage)
        } else {
            genes.min_damage
        } as i32;
        let mut row = Vec::new();
        for (i, e) in a.enemy.iter().enumerate() {
            if e.hp <= 0
                || e.immunity_turns > 0
                || !e.seen_by.as_ref().is_some_and(|ids| ids.contains(&m.id))
            {
                continue;
            }
            let Some(facing) = Dir::parse(&e.facing) else {
                continue;
            };
            let end = [e.position[0] - dx, e.position[1] - dy];
            if (end != m.position && busy.contains(&end))
                || end[0].abs_diff(m.position[0]) + end[1].abs_diff(m.position[1]) > limit as u32
            {
                continue;
            }
            let damage = if dir == facing {
                p.dmg_back
            } else if dir == facing.opposite() {
                p.dmg_front
            } else {
                p.dmg_side
            };
            let (path, memory) =
                if let Some(path) = route(cells, m.position, end, e.position, limit) {
                    (path, false)
                } else if let Some(path) = route(remembered, m.position, end, e.position, limit) {
                    (path, true)
                } else {
                    continue;
                };
            let boost = path.len() - 1 > normal;
            let cost = [false, true].map(|lethal| {
                let risk = landing_risk(a, i, end, dir, m.hp, lethal, &p)
                    * genes.risk_percent as i32
                    / 100;
                risk + 5 + path.len() as i32 + 5 * i32::from(boost) + 10 * i32::from(memory)
            });
            let min_damage = if opts.open
                && (1..=3).contains(&m.immunity_turns)
                && damage < min_damage
                && damage < e.hp
                && !memory
                && crate::customs_open27::safe_target(a, e, &busy)
            {
                genes.min_damage.max(20) as i32
            } else {
                min_damage
            };
            let fragile = opts.fragile
                && a.mice.len() > 2
                && (m.hp <= 20
                    || (m.hp <= 50
                        && !a.mice.iter().any(|o| {
                            o.id != m.id
                                && o.position[0].abs_diff(end[0]) + o.position[1].abs_diff(end[1])
                                    <= 9
                        })));
            row.push(Dash {
                target: i,
                end,
                damage,
                min_damage,
                memory,
                fragile,
                cost,
                cmd: MouseCmd {
                    id: m.id.clone(),
                    target: Some(e.id.clone()),
                    path: Some(path),
                    boost,
                    ..Default::default()
                },
            });
        }
        if !row.is_empty() {
            // Visit obvious solo finishes first if a dense fight hits the cap.
            row.sort_by_key(|d| {
                let e = &a.enemy[d.target];
                (
                    d.damage < e.hp || e.equipment.armor > 0,
                    e.hp - d.damage + d.cost[0],
                )
            });
            rows.push(row);
        }
    }
    // Let an unprotected ally lead before a protected mouse finishes.
    rows.sort_by_key(|row| (row[0].min_damage, row.len()));
    let mut search = Search {
        prey: a
            .enemy
            .iter()
            .enumerate()
            .map(|(i, e)| Prey {
                hp: e.hp,
                armor: e.equipment.armor > 0,
                cooling: e.dash_cooldown > 0,
                pressure,
                stationary: opts.stationary
                    && e.dash_cooldown == 0
                    && rows.iter().flatten().any(|d| d.target == i)
                    && crate::customs_open27::safe_target(a, e, &busy),
                value: 0,
            })
            .collect(),
        choices: Vec::new(),
        best: Vec::new(),
        best_score: 0,
        budget: 4096,
    };
    search.visit(&rows, 0);
    c.mice.extend(search.best.iter().map(|d| d.cmd.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MouseDto;

    fn mouse(id: &str, position: P2, facing: &str, hp: i32) -> MouseDto {
        MouseDto {
            id: id.into(),
            position,
            facing: facing.into(),
            hp,
            ..Default::default()
        }
    }

    fn scene() -> Arena {
        let mut a = Arena {
            mice: vec![
                mouse("a", [410, 18], "right", 100),
                mouse("b", [414, 15], "down", 100),
            ],
            enemy: vec![
                mouse("shared", [414, 18], "right", 80),
                mouse("other", [412, 20], "right", 60),
            ],
            cells: (409..=418)
                .flat_map(|x| (14..=22).map(move |y| [x, y]))
                .collect(),
            ..Default::default()
        };
        a.enemy[0].seen_by = Some(vec!["a".into(), "b".into()]);
        a.enemy[1].seen_by = Some(vec!["a".into()]);
        a
    }

    fn run(a: &Arena) -> TeamCmd {
        let cells = a.cells.iter().copied().collect();
        let mut c = TeamCmd::default();
        let genes = Genome {
            immune_min_damage: 50,
            ..Genome::default()
        };
        engage(a, &mut c, &cells, &cells, &genes, false, Default::default());
        c
    }

    #[test]
    fn fragile_guard_uses_landing_distance_and_preserves_small_squads() {
        let mut a = scene();
        a.enemy.truncate(1);
        a.enemy[0].facing = "left".into();
        a.enemy[0].hp = 100;
        a.enemy[0].seen_by = Some(vec!["a".into()]);
        a.mice[0].hp = 20;
        let guarded = |a: &Arena| {
            let cells = a.cells.iter().copied().collect();
            let mut c = TeamCmd::default();
            let opts = crate::customs_v27::Options {
                fragile: true,
                ..Default::default()
            };
            engage(a, &mut c, &cells, &cells, &Genome::default(), false, opts);
            c.mice.len()
        };
        assert_eq!(guarded(&a), 1);
        a.mice.push(mouse("c", [430, 18], "left", 100));
        assert_eq!(run(&a).mice.len(), 1);
        assert_eq!(guarded(&a), 0);
        a.mice[0].hp = 50;
        a.mice[1].position = [422, 18]; // Nine steps from the landing at [413, 18].
        assert_eq!(guarded(&a), 1);
        a.mice[1].position = [423, 18];
        assert_eq!(guarded(&a), 0);
        a.mice[0].hp = 51;
        assert_eq!(guarded(&a), 1);
    }

    #[test]
    fn joint_attack_recovers_the_fragile_discount_at_fifty_hp() {
        let prey = Prey {
            hp: 100,
            armor: false,
            cooling: false,
            pressure: true,
            stationary: false,
            value: 0,
        };
        let strike = |damage, fragile| Dash {
            target: 0,
            end: [0, 0],
            damage,
            min_damage: 0,
            memory: false,
            fragile,
            cost: [12, 8],
            cmd: MouseCmd::default(),
        };
        let (base, first) = prey.after(&strike(20, false)).unwrap();
        let (guard, discounted) = prey.after(&strike(20, true)).unwrap();
        assert_eq!(discounted, first - 90);
        let (base, second) = base.after(&strike(30, false)).unwrap();
        let (guard, helper) = guard.after(&strike(30, true)).unwrap();
        assert_eq!(guard.hp, 50);
        assert_eq!(discounted + helper, first + second);
        let (_, finish) = base.after(&strike(50, false)).unwrap();
        let (_, guarded_finish) = guard.after(&strike(50, true)).unwrap();
        assert_eq!(discounted + helper + guarded_finish, first + second + finish);
    }

    #[test]
    fn joint_finish_beats_two_unfinished_targets() {
        let mut a = scene();
        a.mice[1].immunity_turns = 3;
        // The protected side attack is allowed only after the rear attack.
        let c = run(&a);
        assert_eq!(c.mice.len(), 2);
        assert_eq!(c.mice[0].id, "a");
        assert!(c.mice.iter().all(|m| m.target.as_deref() == Some("shared")));
        a.enemy[0].equipment.armor = 1;
        assert!(run(&a).mice.iter().all(|m| m.id != "b"));
    }

    #[test]
    fn split_finishes_and_require_personal_visibility() {
        let mut a = scene();
        a.enemy[0].hp = 30;
        a.enemy[1].hp = 50;
        let c = run(&a);
        assert_eq!(c.mice.len(), 2);
        assert!(c
            .mice
            .iter()
            .any(|m| m.id == "a" && m.target.as_deref() == Some("other")));
        assert!(c
            .mice
            .iter()
            .any(|m| m.id == "b" && m.target.as_deref() == Some("shared")));
        a.enemy[1].immunity_turns = 1;
        a.enemy[0].seen_by = Some(vec!["a".into()]);
        let c = run(&a);
        assert_eq!(c.mice.len(), 1);
        assert_eq!(c.mice[0].id, "a");
        a.mice[0].dash_cooldown = 1;
        assert!(run(&a).mice.is_empty());
    }

    #[test]
    fn same_facing_cannot_share_the_landing() {
        let mut a = scene();
        a.mice[1].facing = "right".into();
        a.enemy.truncate(1);
        assert_eq!(run(&a).mice.len(), 1);
    }
}
