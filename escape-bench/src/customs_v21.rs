//! Optional Customs 2.1 tactics. Only use information visible to the squad.
use crate::{
    api::{Arena, MouseDto, P2},
    model::Dir,
    params::Params,
};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct FloorMemory {
    last_seen: HashMap<P2, u32>,
}

impl FloorMemory {
    pub fn clear(&mut self) {
        self.last_seen.clear();
    }

    pub fn extend_ring(
        &mut self,
        now: u32,
        center: P2,
        radius: i32,
        cells: &HashSet<P2>,
        blocked: &HashSet<P2>,
        ttl: u32,
    ) -> HashSet<P2> {
        self.last_seen
            .retain(|q, t| now.saturating_sub(*t) <= ttl && !blocked.contains(q));
        for &q in cells {
            let r = ((q[0] - center[0]) as f64).hypot((q[1] - center[1]) as f64);
            if (r.round() as i32).abs_diff(radius) <= 2 && !blocked.contains(&q) {
                self.last_seen.insert(q, now);
            }
        }
        let mut extended = cells.clone();
        extended.extend(self.last_seen.keys().copied());
        extended
    }
}

// Only lead the backup. The primary keeps the last confirmed location.
// Require two straight steps, no recent dash and a visible continuation.
pub(crate) fn intercept(e: &MouseDto, facing: Dir, cells: &[P2], steps: u32) -> P2 {
    let Some([.., a, b, c]) = e.walked.as_deref() else {
        return e.position;
    };
    let (dx, dy) = facing.delta();
    if *c != e.position
        || e.dash_cooldown == 3
        || (b[0] - a[0], b[1] - a[1]) != (dx, dy)
        || (c[0] - b[0], c[1] - b[1]) != (dx, dy)
    {
        return e.position;
    }
    let mut q = e.position;
    for _ in 0..e.speed.min(steps) {
        let next = [q[0] + dx, q[1] + dy];
        if !cells.contains(&next) {
            break;
        }
        q = next;
    }
    q
}

// Approximate the next turn's exposure. Enemy vision and future positions
// are unknown, so a dangerous landing lowers priority but never vetoes a kill.
pub(crate) fn landing_risk(
    a: &Arena,
    target: usize,
    end: P2,
    facing: Dir,
    hp: i32,
    lethal: bool,
    rules: &Params,
) -> i32 {
    let mut damage = 0;
    for (i, e) in a.enemy.iter().enumerate() {
        if e.dash_cooldown > 1 || (lethal && i == target) {
            continue;
        }
        let Some(dir) = Dir::parse(&e.facing) else {
            continue;
        };
        let (dx, dy) = dir.delta();
        let x = end[0] - e.position[0];
        let y = end[1] - e.position[1];
        if x * dx + y * dy < 0 {
            continue;
        }
        let range = if e.pocket.cheese >= rules.dash_boost_cost {
            rules.dash_boosted_range
        } else {
            rules.dash_range
        } + if e.equipment.boots > 0 {
            rules.boots_bonus
        } else {
            0
        };
        if (x - dx).unsigned_abs() as usize + (y - dy).unsigned_abs() as usize > range {
            continue;
        }
        damage += if dir == facing {
            rules.dmg_back
        } else if dir == facing.opposite() {
            rules.dmg_front
        } else {
            rules.dmg_side
        };
    }
    damage.min(100) / 3 + if damage >= hp { 30 } else { 0 }
}

// Same evasive scoring as the 9231–9232 trial. Only used on regular moves.
pub(crate) fn exposure(enemies: &[MouseDto], hp: i32, q: P2, prev: P2) -> u32 {
    let step = (q[0] - prev[0], q[1] - prev[1]);
    enemies
        .iter()
        .filter(|e| e.dash_cooldown <= 1)
        .filter_map(|e| {
            let dx = q[0] - e.position[0];
            let dy = q[1] - e.position[1];
            let d = dx.abs() + dy.abs();
            if d > 9 {
                return None;
            }
            let (vx, vy) = Dir::parse(&e.facing)?.delta();
            let damage = if (vx, vy) == step {
                50
            } else if (-vx, -vy) == step {
                20
            } else {
                30
            };
            Some(
                (10 - d) as u32 * 32
                    + if dx * vx + dy * vy >= 0 {
                        if damage >= hp {
                            1050
                        } else {
                            340
                        }
                    } else {
                        0
                    },
            )
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        customs_v2::{CustomsV2, Variant},
        engine::TeamCmd,
        hunt::engage_with,
    };

    fn mouse(id: &str, position: P2, facing: &str) -> MouseDto {
        MouseDto {
            id: id.into(),
            position,
            facing: facing.into(),
            hp: 100,
            speed: 5,
            ..Default::default()
        }
    }

    fn passage() -> Arena {
        let mut enemy = mouse("runner", [641, 91], "down");
        enemy.hp = 30;
        enemy.dash_cooldown = 3;
        enemy.seen_by = Some(vec!["hunter".into()]);
        Arena {
            round_id: "21".into(),
            turn_no: 44,
            mice: vec![mouse("hunter", [641, 90], "right")],
            enemy: vec![enemy],
            cells: vec![[641, 90], [641, 91]],
            ..Default::default()
        }
    }

    fn with_memory() -> CustomsV2 {
        let mut previous = passage();
        previous.turn_no = 43;
        previous.enemy.clear();
        // Keep the expedition alive.
        previous
            .mice
            .extend([mouse("b", [640, 89], "up"), mouse("c", [642, 89], "up")]);
        previous.cells.extend([[640, 90], [640, 91]]);
        let mut bot = CustomsV2::default();
        bot.run(&previous, Some([823; 2]), Variant::Customs21);
        bot
    }

    #[test]
    fn round_21_turn_44_remembers_a_lethal_detour_only() {
        let mut a = passage();
        let size = Some([823; 2]);
        assert!(CustomsV2::default().decide(&a, size).recall);
        let cmd = with_memory().run(&a, size, Variant::Customs21);
        assert_eq!(cmd.mice[0].target.as_deref(), Some("runner"));
        assert_eq!(
            cmd.mice[0].path.as_deref(),
            Some([[640, 90], [640, 91], [641, 91]].as_slice())
        );
        a.enemy[0].hp = 31;
        assert!(with_memory().run(&a, size, Variant::Customs21).recall);
        a.enemy[0].hp = 30;
        a.enemy[0].equipment.armor = 1;
        assert!(with_memory().run(&a, size, Variant::Customs21).recall);
        a.enemy[0].equipment.armor = 0;
        a.enemy[0].seen_by = None;
        assert!(with_memory().run(&a, size, Variant::Customs21).recall);
    }

    #[test]
    fn memory_expires_and_does_not_cross_expeditions_or_rounds() {
        let mut a = passage();
        let size = Some([823; 2]);
        a.turn_no = 51;
        assert!(!with_memory().run(&a, size, Variant::Customs21).recall);
        a.turn_no = 52;
        assert!(with_memory().run(&a, size, Variant::Customs21).recall);
        let mut bot = with_memory();
        bot.run(
            &Arena {
                round_id: "21".into(),
                turn_no: 44,
                ..Default::default()
            },
            size,
            Variant::Customs21,
        );
        a.turn_no = 45;
        assert!(bot.run(&a, size, Variant::Customs21).recall);
        a.round_id = "22".into();
        a.turn_no = 1;
        assert!(with_memory().run(&a, size, Variant::Customs21).recall);
    }

    #[test]
    fn only_remember_ring_and_drop_blocked_spawn_entries() {
        let mut memory = FloorMemory::default();
        let center = [411; 2];
        let cells = HashSet::from([[411, 18], [411, 19], [411, 15], [411, 24]]);
        memory.extend_ring(1, center, 393, &cells, &HashSet::new(), 8);
        let next = memory.extend_ring(
            2,
            center,
            393,
            &HashSet::new(),
            &HashSet::from([[411, 19]]),
            8,
        );
        assert_eq!(next, HashSet::from([[411, 18]]));
    }

    #[test]
    fn lead_needs_straight_recent_steps_and_stops_before_unknown_floor() {
        let mut e = mouse("e", [9, 4], "right");
        let cells = [[10, 4], [11, 4], [12, 4]];
        assert_eq!(intercept(&e, Dir::Right, &cells, 2), e.position);
        e.walked = Some(vec![[7, 4], [8, 4], [9, 4]]);
        assert_eq!(intercept(&e, Dir::Right, &cells, 2), [11, 4]);
        assert_eq!(intercept(&e, Dir::Right, &cells[..1], 2), [10, 4]);
        assert_eq!(intercept(&e, Dir::Right, &cells[1..], 2), [9, 4]);
        e.dash_cooldown = 3;
        assert_eq!(intercept(&e, Dir::Right, &cells, 2), [9, 4]);
        e.dash_cooldown = 0;
        e.walked = Some(vec![[8, 3], [8, 4], [9, 4]]);
        assert_eq!(intercept(&e, Dir::Right, &cells, 2), [9, 4]);
    }

    #[test]
    fn risk_breaks_ties_but_a_lethal_hit_stays_first() {
        let mut e = mouse("safe", [3, 2], "right");
        e.seen_by = Some(vec!["h".into()]);
        e.dash_cooldown = 3;
        let mut other = e.clone();
        other.id = "risky".into();
        other.position = [3, 0];
        let mut a = Arena {
            mice: vec![mouse("h", [0, 0], "right")],
            enemy: vec![e, other, mouse("threat", [2, 1], "up")],
            ..Default::default()
        };
        let cells = (0..=3).flat_map(|x| (0..=2).map(move |y| [x, y])).collect();
        let choose = |a: &Arena, guard| {
            let mut c = TeamCmd::default();
            let genes = crate::customs_genome::Genome::default();
            engage_with(
                a,
                &mut c,
                false,
                &cells,
                None,
                if guard { Some(&genes) } else { None },
            );
            c.mice[0].target.clone().unwrap()
        };
        assert_eq!(choose(&a, false), "risky");
        assert_eq!(choose(&a, true), "safe");
        a.enemy[1].hp = 50;
        assert_eq!(choose(&a, true), "risky");
    }

    #[test]
    fn exposed_back_costs_more_and_slow_enemy_is_ignored() {
        let mut e = mouse("e", [0, 0], "right");
        let back = exposure(&[e.clone()], 50, [3, 0], [2, 0]);
        assert!(back > exposure(&[e.clone()], 50, [3, 0], [4, 0]));
        e.dash_cooldown = 2;
        assert_eq!(exposure(&[e], 50, [3, 0], [2, 0]), 0);
    }
}
