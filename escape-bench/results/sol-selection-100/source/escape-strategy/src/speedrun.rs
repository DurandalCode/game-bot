use std::collections::HashSet;

use crate::{Kind, Mouse, OptionPath, Plan, State};

const RESPAWN_TURNS: i32 = 5;
const MAX_PERSONAL_DELAY: i32 = 1;

fn evacuation_turns(path: &OptionPath) -> i32 {
    if path.kind == Kind::Exit {
        path.turns
    } else {
        path.turns.saturating_add(path.onward)
    }
}

fn pickup_value(mouse: &Mouse, path: &OptionPath) -> f64 {
    match path.kind {
        Kind::Coins | Kind::Bag => {
            let room = mouse.capacity().saturating_sub(mouse.coins).max(0);
            15.0 * f64::from(path.amount.clamp(0, room))
        }
        Kind::Cheese if mouse.hp < 100 && mouse.cheese == 0 => 2.0,
        Kind::Boots if !mouse.boots => 4.0,
        Kind::Belt if !mouse.belt && mouse.coins >= mouse.capacity() => 2.0,
        Kind::Armor if !mouse.armor => 1.0,
        Kind::Cap if !mouse.cap => 1.0,
        _ => 0.0,
    }
}

fn carried_points(mouse: &Mouse) -> f64 {
    1.0 + 15.0 * f64::from(mouse.coins.max(0))
}

pub fn analyze(s: &State) -> Plan {
    if s.remaining <= 0 {
        return Plan::default();
    }

    let mut routes = vec![Vec::new(); s.mice.len()];
    for (index, path) in s.options.iter().enumerate() {
        if path.mouse < s.mice.len()
            && s.mice[path.mouse].hp > 0
            && path.kind != Kind::Enemy
            && path.turns >= 0
            && (path.kind == Kind::Exit || path.onward >= 0)
            && (0.0..1.0).contains(&path.risk)
            && evacuation_turns(path) <= s.remaining
        {
            routes[path.mouse].push(index);
        }
    }

    // Prefer a route to the known exit. Use a frontier's estimate when no such route exists.
    let baselines: Vec<_> = routes
        .iter()
        .map(|options| {
            options.iter().copied().min_by(|&a, &b| {
                let a = &s.options[a];
                let b = &s.options[b];
                let rank = |path: &OptionPath| match path.kind {
                    Kind::Exit => 0,
                    Kind::Frontier => 1,
                    _ => 2,
                };
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| evacuation_turns(a).cmp(&evacuation_turns(b)))
                    .then_with(|| a.risk.total_cmp(&b.risk))
                    .then_with(|| a.age.cmp(&b.age))
            })
        })
        .collect();
    let squad_turns = baselines
        .iter()
        .flatten()
        .map(|&index| evacuation_turns(&s.options[index]))
        .max()
        .unwrap_or(0);

    let mut choices = vec![None; s.mice.len()];
    let mut candidates = Vec::new();
    for (mouse_index, baseline) in baselines.into_iter().enumerate() {
        let Some(baseline) = baseline else {
            continue;
        };
        let base = &s.options[baseline];
        let base_turns = evacuation_turns(base);
        let budget = squad_turns.min(base_turns.saturating_add(MAX_PERSONAL_DELAY));
        let mouse = &s.mice[mouse_index];
        let points = carried_points(mouse);
        if base.kind == Kind::Exit {
            choices[mouse_index] = Some(baseline);
        }

        for &index in &routes[mouse_index] {
            let path = &s.options[index];
            let turns = evacuation_turns(path);
            if path.kind == Kind::Exit || turns > budget {
                continue;
            }

            let pickup = pickup_value(mouse, path) / (1.0 + f64::from(path.age.max(0)) / 5.0);
            let delay = f64::from((turns - base_turns).max(0));
            let gain = (points + pickup) * (1.0 - path.risk) - points * (1.0 - base.risk) - delay;
            if base.kind == Kind::Exit && (pickup <= 0.0 || gain <= 0.0) {
                continue;
            }

            candidates.push((index, gain, turns));
        }
    }

    candidates.sort_by(|&(a, a_gain, a_turns), &(b, b_gain, b_turns)| {
        // A mouse with no direct exit needs the destination more than a mouse
        // that can fall back to its exit route.
        choices[s.options[a].mouse]
            .is_some()
            .cmp(&choices[s.options[b].mouse].is_some())
            .then_with(|| b_gain.total_cmp(&a_gain))
            .then_with(|| a_turns.cmp(&b_turns))
            .then_with(|| a.cmp(&b))
    });

    let mut claimed = HashSet::new();
    let mut assigned = vec![false; s.mice.len()];
    for (index, _, _) in candidates {
        let path = &s.options[index];
        if !assigned[path.mouse] && claimed.insert(path.target) {
            choices[path.mouse] = Some(index);
            assigned[path.mouse] = true;
        }
    }

    let choices: Vec<_> = choices.into_iter().flatten().collect();
    let expected_points: f64 = choices
        .iter()
        .map(|&index| {
            let path = &s.options[index];
            let mouse = &s.mice[path.mouse];
            (carried_points(mouse) + pickup_value(mouse, path)) * (1.0 - path.risk)
        })
        .sum();
    let utility = expected_points / f64::from(squad_turns.saturating_add(RESPAWN_TURNS));
    Plan { choices, utility }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pos;

    fn path(mouse: usize, target: Pos, kind: Kind, turns: i32, onward: i32) -> OptionPath {
        OptionPath {
            mouse,
            target,
            kind,
            amount: 3,
            turns,
            onward,
            risk: 0.0,
            age: 0,
        }
    }

    fn state(mice: usize, options: Vec<OptionPath>) -> State {
        State {
            remaining: 20,
            mice: vec![
                Mouse {
                    hp: 100,
                    ..Mouse::default()
                };
                mice
            ],
            options,
            ..State::default()
        }
    }

    #[test]
    fn uses_slack_to_collect_without_delaying_squad_exit() {
        let s = state(
            2,
            vec![
                path(0, (0, 0), Kind::Exit, 2, 0),
                path(0, (2, 1), Kind::Coins, 1, 2),
                path(0, (3, 1), Kind::Coins, 1, 3),
                path(1, (0, 0), Kind::Exit, 4, 0),
                path(1, (2, 2), Kind::Coins, 2, 3),
            ],
        );
        assert_eq!(analyze(&s).choices, vec![1, 3]);
    }

    #[test]
    fn reserves_pickups_but_allows_shared_exit() {
        let s = state(
            3,
            vec![
                path(0, (1, 0), Kind::Coins, 1, 2),
                path(0, (0, 0), Kind::Exit, 3, 0),
                path(1, (1, 0), Kind::Coins, 1, 2),
                path(1, (0, 0), Kind::Exit, 3, 0),
                path(2, (0, 0), Kind::Exit, 3, 0),
            ],
        );
        assert_eq!(analyze(&s).choices, vec![0, 3, 4]);
    }

    #[test]
    fn uses_frontier_estimates_and_respects_the_round_limit() {
        let mut s = state(
            1,
            vec![
                path(0, (0, 0), Kind::Exit, 7, 0),
                path(0, (1, 0), Kind::Frontier, 2, 4),
                path(0, (2, 0), Kind::Coins, 2, 5),
            ],
        );
        s.remaining = 6;
        assert_eq!(analyze(&s).choices, vec![1]);
        s.remaining = 5;
        assert!(analyze(&s).choices.is_empty());
    }

    #[test]
    fn prefers_a_required_frontier_over_an_optional_pickup() {
        let s = state(
            2,
            vec![
                path(0, (0, 0), Kind::Exit, 3, 0),
                path(0, (1, 0), Kind::Coins, 1, 2),
                path(1, (1, 0), Kind::Frontier, 1, 2),
            ],
        );
        assert_eq!(analyze(&s).choices, vec![0, 2]);
    }

    #[test]
    fn does_not_trade_a_full_load_for_a_risky_pickup() {
        let mut s = state(
            1,
            vec![
                path(0, (0, 0), Kind::Exit, 3, 0),
                path(0, (1, 0), Kind::Coins, 1, 2),
            ],
        );
        s.mice[0].coins = 4;
        s.options[1].risk = 0.25;
        assert_eq!(analyze(&s).choices, vec![0]);
        s.options[1].risk = 0.0;
        s.mice[0].coins = 5;
        assert_eq!(analyze(&s).choices, vec![0]);
    }
}
