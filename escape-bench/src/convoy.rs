//! Customs 2.4 holds the rim while scouts and a carrier explore the centre.
//! All roles see only the squad's observation. Only this coordinator can recall.
use crate::{
    api::{Arena, MouseCmd, MouseDto, P2},
    courier2::{Courier2, Route},
    customs_v2::CustomsV2,
    engine::TeamCmd,
};
use std::collections::HashMap;
mod switch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Balanced,
    Fast,
    Pulse,
    Raid,
    Wave,
    Switch,
}

impl Style {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "convoy" => Some(Self::Balanced),
            "convoy-fast" => Some(Self::Fast),
            "convoy-pulse" => Some(Self::Pulse),
            "convoy-raid" => Some(Self::Raid),
            "convoy-wave" => Some(Self::Wave),
            "convoy-switch" => Some(Self::Switch),
            _ => None,
        }
    }
}

// A dash path includes the enemy as its last coordinate.
fn landing(cmd: &MouseCmd) -> Option<P2> {
    let path = cmd.path.as_ref()?;
    let i = path
        .len()
        .checked_sub(1 + usize::from(cmd.target.is_some()))?;
    Some(path[i])
}

#[derive(Default)]
pub struct Convoy {
    style: Style,
    round: String,
    size: P2,
    customs: CustomsV2,
    courier: Courier2,
    // The map lasts the round. Roles last one expedition, even after casualties.
    roster: HashMap<String, Option<Route>>,
    expedition: u32,
    exit_seen: bool,
    expanded: bool,
    selector: switch::Switch,
}

fn distance(q: P2, center: P2) -> u32 {
    q[0].abs_diff(center[0]) + q[1].abs_diff(center[1])
}

impl Convoy {
    pub fn new(style: Style) -> Self {
        Self {
            style,
            customs: CustomsV2::customs24(),
            ..Self::default()
        }
    }

    /// Attempts, continued probes, and rejected probes. A squad may be lost before evaluation.
    pub fn probe_counts(&self) -> Option<[u32; 3]> {
        let s = &self.selector;
        (self.style == Style::Switch).then_some([s.attempts, s.committed, s.returned])
    }

    fn assign(&mut self, a: &Arena, center: P2, remaining: u32) {
        let d = |m: &MouseDto| distance(m.position, center);
        self.exit_seen |= a.cells.contains(&center) || a.moves.iter().any(|r| r.position == center);
        if a.mice.is_empty() {
            self.roster.clear();
            return;
        }
        let fresh = a.mice.iter().all(|m| !self.roster.contains_key(&m.id));
        self.roster
            .retain(|id, _| a.mice.iter().any(|m| &m.id == id));
        if fresh {
            self.expedition += 1;
            self.expanded = false;
        }
        if self.style == Style::Switch {
            for m in &a.mice {
                self.roster.entry(m.id.clone()).or_default();
            }
            self.selector.update(
                a,
                center,
                remaining,
                self.expedition,
                fresh,
                &mut self.roster,
            );
            return;
        }
        if fresh {
            let mut mice = a.mice.iter().collect::<Vec<_>>();
            mice.sort_by_key(|m| (d(m), &m.id));
            // Do not send a new expedition if even a direct run would be too late.
            let enough_time = mice
                .iter()
                .any(|m| d(m) <= m.speed.saturating_mul(remaining));
            let interval = match self.style {
                Style::Balanced | Style::Fast => 1,
                Style::Pulse | Style::Raid => 3,
                Style::Wave => 4,
                Style::Switch => unreachable!(),
            };
            let explore = enough_time && (self.exit_seen || (self.expedition - 1) % interval == 0);
            for (i, m) in mice.into_iter().enumerate() {
                let role = if !explore {
                    None
                } else if self.style == Style::Wave {
                    Some(Route::Standard)
                } else {
                    match i {
                        0 | 1 if i + 1 < a.mice.len().min(3) => Some(Route::Scout),
                        0..=2 => Some(Route::Carrier),
                        _ => None,
                    }
                };
                self.roster.insert(m.id.clone(), role);
            }
        }
        for m in &a.mice {
            self.roster.entry(m.id.clone()).or_default();
        }
        if self.exit_seen && !self.expanded {
            self.expanded = true;
            let mut candidates: Vec<_> = a
                .mice
                .iter()
                .filter(|m| {
                    self.roster[&m.id].is_none() && d(m) <= m.speed.saturating_mul(remaining)
                })
                .collect();
            candidates.sort_by_key(|m| (std::cmp::Reverse(m.pocket.coins), d(m), &m.id));
            for m in candidates.into_iter().take(2) {
                self.roster.insert(m.id.clone(), Some(Route::Carrier));
            }
        }
        if !self.roster.values().any(|r| *r == Some(Route::Carrier)) {
            if let Some(m) = a
                .mice
                .iter()
                .filter(|m| self.roster[&m.id] == Some(Route::Scout))
                .min_by_key(|m| (std::cmp::Reverse(m.pocket.coins), d(m), &m.id))
            {
                self.roster.insert(m.id.clone(), Some(Route::Carrier));
            }
        }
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
        if self.round != a.round_id || self.size != size {
            *self = Self {
                round: a.round_id.clone(),
                size,
                ..Self::new(self.style)
            };
        }
        let center = size.map(|v| v / 2);
        self.assign(a, center, remaining);
        // On raid turns empty-handed runners may also take an immediate
        // attack on the rim. They never pursue at the expense of exploration.
        let overlay = matches!(self.style, Style::Raid | Style::Wave | Style::Switch);
        let mut guards = a.clone();
        let mut occupied = Vec::new();
        guards.mice.retain(|m| {
            let guard = self.roster[&m.id].is_none()
                || (overlay
                    && m.pocket.coins == 0
                    && (m.position[0] - center[0]).pow(2) + (m.position[1] - center[1]).pow(2)
                        >= (center[0] - 28).max(0).pow(2));
            if !guard {
                occupied.push(m.position);
            }
            guard
        });
        let mut cmd = self.customs.detachment(&guards, size, |c| {
            (self.roster[&c.id].is_none() || c.target.is_some())
                && landing(c).is_none_or(|q| !occupied.contains(&q))
        });
        let reserved = cmd.mice.iter().filter_map(landing).collect::<Vec<_>>();
        let runners = self.courier.plan(a, size, &reserved, |m| {
            if cmd.mice.iter().any(|c| c.id == m.id) {
                None
            } else {
                self.roster[&m.id]
            }
        });
        if (1..=2).contains(&a.mice.len())
            && remaining > 15
            && !cmd.mice.iter().any(|c| c.target.is_some())
            && !a.mice.iter().any(|m| {
                let d = distance(m.position, center);
                self.roster[&m.id].is_some_and(|r| r != Route::Rim)
                    && d <= m.speed.saturating_mul(remaining)
                    && (!matches!(self.style, Style::Fast | Style::Pulse)
                        || d <= size[0] as u32 / 4
                        || m.pocket.coins > 0)
            })
        {
            return TeamCmd {
                recall: true,
                ..Default::default()
            };
        }
        cmd.mice.extend(runners.mice);
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Pile;
    use std::collections::HashSet;

    fn team() -> Arena {
        let mut a = Arena {
            round_id: "r1".into(),
            turn_no: 1,
            ..Default::default()
        };
        for x in 47..=53 {
            let position = [x, 6];
            a.mice.push(MouseDto {
                id: format!("m{x}"),
                position,
                hp: 100,
                speed: 5,
                facing: "down".into(),
                ..Default::default()
            });
            a.cells.extend((6..=12).map(|y| [x, y]));
        }
        a
    }

    fn counts(bot: &Convoy) -> [usize; 3] {
        let mut result = [0; 3];
        for role in bot.roster.values() {
            result[match role {
                None => 0,
                Some(Route::Scout) => 1,
                Some(Route::Carrier) => 2,
                _ => panic!("expected a split expedition"),
            }] += 1;
        }
        result
    }

    #[test]
    fn roles_stick_to_ids_and_exit_reassigns_two_guards_only_once() {
        let mut bot = Convoy::default();
        let mut a = team();
        let cmd = bot.decide(&a, [101; 2], 900);
        assert!(!cmd.recall);
        assert_eq!(counts(&bot), [4, 2, 1]);
        let before = bot.roster.clone();
        a.mice.reverse();
        a.turn_no += 1;
        bot.decide(&a, [101; 2], 899);
        assert_eq!(before, bot.roster);
        a.cells.push([50; 2]);
        for t in 3..=4 {
            a.turn_no = t;
            bot.decide(&a, [101; 2], 901 - t);
            assert_eq!(counts(&bot), [2, 2, 3]);
        }
        a.cells.pop();
        a.round_id = "r2".into();
        bot.decide(&a, [101; 2], 900);
        assert_eq!(counts(&bot), [4, 2, 1]);
        assert!(!bot.exit_seen);
    }

    #[test]
    fn no_partial_recall_and_a_scout_takes_over_lost_cargo_role() {
        let mut bot = Convoy::new(Style::Fast);
        let mut a = team();
        bot.decide(&a, [101; 2], 900);
        a.mice
            .retain(|m| matches!(m.id.as_str(), "m47" | "m48" | "m50"));
        a.turn_no += 1;
        let cmd = bot.decide(&a, [101; 2], 899);
        assert!(!cmd.recall);
        assert_eq!(counts(&bot), [2, 0, 1]);
        a.mice.retain(|m| m.id == "m50");
        a.mice[0].pocket.coins = 4;
        a.turn_no += 1;
        assert!(!bot.decide(&a, [101; 2], 898).recall);
        a.mice[0].pocket.coins = 0;
        a.turn_no += 1;
        let cmd = bot.decide(&a, [101; 2], 897);
        assert!(cmd.recall && cmd.mice.is_empty());
    }

    #[test]
    fn pulse_counts_squads_not_empty_turns_and_skips_late_runs() {
        let mut bot = Convoy::new(Style::Pulse);
        let a = team();
        for n in 1..=4 {
            bot.assign(&a, [50; 2], 900);
            assert_eq!(
                counts(&bot),
                if n == 1 || n == 4 {
                    [4, 2, 1]
                } else {
                    [7, 0, 0]
                }
            );
            for _ in 0..3 {
                bot.assign(&Arena::default(), [50; 2], 900);
            }
        }
        let mut late = Convoy::default();
        late.assign(&a, [50; 2], 2);
        assert_eq!(counts(&late), [7, 0, 0]);
    }

    #[test]
    fn carrier_collects_on_the_way_and_respects_reserved_endpoints() {
        let mut a = team();
        a.mice.retain(|m| m.id == "m50");
        a.cells = (6..=50).map(|y| [50, y]).collect();
        a.coins.push(Pile::at(50, 9));
        let mut planner = Courier2::default();
        let cmd = planner.plan(&a, [101; 2], &[], |_| Some(Route::Carrier));
        assert_eq!(landing(&cmd.mice[0]), Some([50, 9]));
        a.turn_no += 1;
        let cmd = planner.plan(&a, [101; 2], &[[50, 9], [50, 11]], |_| Some(Route::Carrier));
        assert_eq!(landing(&cmd.mice[0]), Some([50, 10]));
    }

    #[test]
    fn raid_can_dash_without_a_second_order_or_conflicting_landing() {
        let mut a = team();
        a.enemy.push(MouseDto {
            id: "enemy".into(),
            position: [50, 9],
            hp: 20,
            facing: "down".into(),
            seen_by: Some(vec!["m50".into()]),
            ..Default::default()
        });
        let mut bot = Convoy::new(Style::Raid);
        let cmd = bot.decide(&a, [101; 2], 900);
        let hit = cmd.mice.iter().find(|c| c.id == "m50").unwrap();
        assert_eq!(hit.target.as_deref(), Some("enemy"));
        assert_eq!(landing(hit), Some([50, 8]));
        let mut ids = HashSet::new();
        assert!(cmd.mice.iter().all(|c| ids.insert(&c.id)));
        let mut ends = HashSet::new();
        for m in &a.mice {
            let q = cmd
                .mice
                .iter()
                .find(|c| c.id == m.id)
                .and_then(landing)
                .unwrap_or(m.position);
            assert!(ends.insert(q));
        }
    }
}
