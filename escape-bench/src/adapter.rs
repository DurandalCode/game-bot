//! Simulator observations only. No World, Grid, RNG, or hidden loot.
use crate::{
    api::{Arena, MouseCmd},
    engine::TeamCmd,
};
use escape_strategy::{layer::*, Mouse, Pos};
use std::collections::BTreeMap;

fn dir(s: &str) -> Dir {
    match s {
        "right" => Dir::Right,
        "left" => Dir::Left,
        "down" => Dir::Down,
        "up" => Dir::Up,
        _ => panic!("invalid simulator facing {s}"),
    }
}
fn pos([x, y]: [i32; 2]) -> Pos {
    (x, y)
}

#[derive(Default)]
pub struct Session {
    round: Option<String>,
    active: bool,
    trip: u32,
}
impl Session {
    /// Feed sequential frames from the local engine, including respawn waits.
    pub fn frame(&mut self, a: &Arena, remaining: i32, score: i32) -> Observation {
        if self.round.as_ref() != Some(&a.round_id) {
            *self = Self {
                round: Some(a.round_id.clone()),
                ..Default::default()
            };
        }
        let spawn = !self.active && !a.mice.is_empty();
        self.active = !a.mice.is_empty();
        if spawn {
            self.trip += 1;
        }
        let turn = a.turn_no as i32;
        let mut tiles = BTreeMap::new();
        for &p in &a.cells {
            tiles.insert(p, Visible::passage(pos(p)));
        }
        for &p in &a.walls {
            tiles.insert(p, Visible::cell(pos(p), Terrain::Wall));
        }
        for (arr, r) in [(&a.coins, Resource::Coins), (&a.cheese, Resource::Cheese)] {
            for pile in arr {
                let [x, y] = pile.position;
                let n = pile.amount_or_one() as i32;
                if let Some(v) = tiles.get_mut(&[x, y]) {
                    v.loot.push((r, n));
                }
            }
        }
        for (arr, r) in [
            (&a.boots, Resource::Boots),
            (&a.belts, Resource::Belt),
            (&a.armors, Resource::Armor),
            (&a.caps, Resource::Cap),
        ] {
            for p in arr {
                if let Some(v) = tiles.get_mut(p) {
                    v.loot.push((r, 1));
                }
            }
        }
        for b in &a.bags {
            if let Some(v) = tiles.get_mut(&b.position) {
                v.bag = true;
            }
        }
        // A landmark from a past move does not extend the endpoint field of view.
        let mut landmarks = Vec::new();
        if spawn {
            landmarks.extend(a.mice.iter().map(|m| LandmarkReport {
                turn,
                pos: pos(m.position),
                landmark: Landmark::Spawn,
            }));
        }
        // Local engine convention. A truncated evacuation needs an explicit
        // engine outcome; a wall result alone cannot confirm evacuation.
        landmarks.extend(
            a.moves
                .iter()
                .filter(|m| !m.alive && m.completed && m.reason.is_empty())
                .map(|m| LandmarkReport {
                    turn: turn.saturating_sub(1),
                    pos: pos(m.position),
                    landmark: Landmark::Exit,
                }),
        );
        Observation {
            landmarks,
            round_id: a.round_id.clone(),
            trip_id: self.trip.to_string(),
            turn,
            score,
            remaining,
            visible: tiles.into_values().collect(),
            spawn_anchor: if spawn {
                Some(pos(a.mice[0].position))
            } else {
                None
            },
            mice: a
                .mice
                .iter()
                .map(|m| Ally {
                    mouse: Mouse {
                        id: m.id.clone(),
                        pos: pos(m.position),
                        hp: m.hp,
                        coins: m.pocket.coins as i32,
                        cheese: m.pocket.cheese as i32,
                        boots: m.equipment.boots > 0,
                        belt: m.equipment.belt > 0,
                        armor: m.equipment.armor > 0,
                        cap: m.equipment.cap > 0,
                    },
                    facing: dir(&m.facing),
                    dash_ready: Some(m.dash_cooldown == 0),
                })
                .collect(),
            enemies: a
                .enemy
                .iter()
                .map(|m| Enemy {
                    id: m.id.clone(),
                    pos: pos(m.position),
                    hp: m.hp,
                    coins: m.pocket.coins as i32,
                    seen_by: m.seen_by.clone().unwrap_or_default(),
                    facing: dir(&m.facing),
                    immune: Some(m.immunity_turns > 0),
                })
                .collect(),
            balls: a
                .traps
                .iter()
                .filter(|b| b.active && b.kind == "ball")
                .map(|b| Ball {
                    id: format!("{turn}-{:?}", b.position),
                    pos: pos(b.position),
                    direction: Some(dir(&b.facing)),
                })
                .collect(),
            triggers: a
                .trap_events
                .iter()
                .filter_map(|t| {
                    Some(Trigger {
                        pos: pos(t.position),
                        turn: turn - 1,
                        trap: match t.kind.as_str() {
                            "hatch" => Stationary::Hatch,
                            "teleport" => Stationary::Teleport,
                            _ => return None,
                        },
                    })
                })
                .collect(),
            moves: vec![],
        }
    }
}

pub fn command(orders: Vec<Order>) -> TeamCmd {
    let mut cmd = TeamCmd::default();
    for o in orders {
        let mut m = MouseCmd {
            id: o.mouse_id,
            ..Default::default()
        };
        match o.action {
            Action::Wait => continue,
            Action::Turn(d) => m.facing = Some(format!("{d:?}").to_lowercase()),
            Action::Move(path) => m.path = Some(path.into_iter().map(Into::into).collect()),
            Action::Dash {
                target,
                path,
                boost,
            } => {
                m.target = Some(target);
                m.boost = boost;
                m.path = Some(path.into_iter().map(Into::into).collect());
            }
        }
        cmd.mice.push(m);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{BagDto, MoveResult};
    #[test]
    fn bag_contents_are_private() {
        let mut a = Arena {
            cells: vec![[1, 2]],
            bags: vec![BagDto {
                position: [1, 2],
                coins: 7,
                ..Default::default()
            }],
            ..Default::default()
        };
        let visible = Session::default().frame(&a, 100, 0).visible;
        assert!(visible[0].bag && visible[0].loot.is_empty());
        a.bags[0].coins = 0;
        assert_eq!(
            Session::default().frame(&a, 100, 0).visible[0].loot,
            visible[0].loot
        );
    }
    #[test]
    fn distinguish_exit_from_death() {
        for (reason, terrain) in [
            ("dead", Terrain::Floor),
            ("recalled", Terrain::Floor),
            ("", Terrain::Exit),
        ] {
            let a = Arena {
                turn_no: 10,
                moves: vec![MoveResult {
                    position: [8, 9],
                    completed: true,
                    alive: false,
                    reason: reason.into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let frame = Session::default().frame(&a, 30, 0);
            assert!(frame.visible.is_empty());
            assert_eq!(
                frame.landmarks.iter().any(|r| r.pos == (8, 9)
                    && r.turn == 9
                    && matches!(r.landmark, Landmark::Exit)),
                terrain == Terrain::Exit
            );
        }
    }
}

/// Optional experiment. Fill idle slots with distinct exploration targets.
/// Stop when an exit is known or the round is about to end.
pub fn scout(s: &escape_strategy::State, mut plan: escape_strategy::Plan) -> escape_strategy::Plan {
    use escape_strategy::Kind;
    use std::collections::BTreeSet;
    if s.remaining < 3 || s.options.iter().any(|o| o.kind == Kind::Exit) {
        return plan;
    }
    let mut used = BTreeSet::new();
    let mut targets = BTreeSet::new();
    for &i in &plan.choices {
        let o = &s.options[i];
        used.insert(o.mouse);
        targets.insert(o.target);
    }
    let mut choices: Vec<_> = s
        .options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.kind == Kind::Frontier && o.turns < s.remaining && o.risk < 0.35)
        .collect();
    let value = |o: &escape_strategy::OptionPath| {
        f64::from(o.amount.max(1)) * (1. - o.risk) / f64::from(o.turns.max(1))
    };
    choices.sort_by(|(_, a), (_, b)| value(b).total_cmp(&value(a)));
    for (i, o) in choices {
        if !used.contains(&o.mouse) && targets.insert(o.target) {
            used.insert(o.mouse);
            plan.choices.push(i);
        }
    }
    plan
}
