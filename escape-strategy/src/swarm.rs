//! Independent collectors with shared reservations for loot and exploration.

use std::collections::HashSet;

use crate::{Kind, Mouse, OptionPath, Plan, State};

pub fn analyze(s: &State) -> Plan {
    let mut candidates: Vec<_> = s
        .options
        .iter()
        .enumerate()
        .filter_map(|(index, path)| {
            let mouse = s.mice.get(path.mouse)?;
            let utility = evaluate(mouse, path, s.remaining);
            (utility > 0.0).then_some((index, utility))
        })
        .collect();
    candidates.sort_unstable_by(|&(left, left_value), &(right, right_value)| {
        right_value.total_cmp(&left_value).then(left.cmp(&right))
    });

    let mut assigned = vec![false; s.mice.len()];
    let mut reserved = HashSet::new();
    let mut plan = Plan::default();
    for (index, utility) in candidates {
        let path = &s.options[index];
        if assigned[path.mouse] {
            continue;
        }
        if !matches!(path.kind, Kind::Exit | Kind::Enemy) && !reserved.insert(path.target) {
            continue;
        }
        assigned[path.mouse] = true;
        plan.choices.push(index);
        plan.utility += utility;
    }
    plan
}

fn evaluate(mouse: &Mouse, path: &OptionPath, remaining: i32) -> f64 {
    let travel = path.turns.max(1);
    if mouse.hp <= 0 || travel > remaining || !path.risk.is_finite() {
        return 0.0;
    }
    let risk = path.risk.clamp(0.0, 1.0);
    let age = f64::from(path.age.max(0));
    let coins = mouse.coins.max(0);
    let room = mouse.capacity().saturating_sub(coins).max(0);
    let cargo = 1.0 + 15.0 * f64::from(coins);
    let travel = f64::from(travel);

    if path.kind == Kind::Exit {
        return (cargo * (1.0 - risk) - 2.0 * risk) / travel;
    }

    let onward = f64::from(path.onward.max(0));
    let trip = travel + onward;
    let slack = f64::from(remaining) - trip;
    if slack < 0.0 {
        return 0.0;
    }

    let value = match path.kind {
        Kind::Coins => 15.0 * f64::from(path.amount.clamp(0, room)),
        Kind::Bag => 8.0 * f64::from(path.amount.max(1).min(room)),
        Kind::Cheese if mouse.cheese < if mouse.belt { 4 } else { 2 } => {
            if mouse.hp <= 50 {
                7.0
            } else {
                2.5
            }
        }
        Kind::Boots if !mouse.boots => 7.0,
        Kind::Belt if !mouse.belt => 4.0,
        Kind::Armor if !mouse.armor => 3.0,
        Kind::Cap if !mouse.cap => 3.5,
        Kind::Frontier if room > 0 && slack >= 2.0 => 2.8,
        _ => return 0.0,
    };
    let freshness = 1.0 / (1.0 + 0.08 * age);
    let time_cost = travel + 0.4 * onward;
    let carried_coin_penalty = f64::from(coins) * (0.25 * travel + 5.0 / (slack + 1.0));
    (value * freshness * (1.0 - risk) - cargo * risk - carried_coin_penalty) / time_cost
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(coins: i32) -> Mouse {
        Mouse {
            hp: 100,
            coins,
            ..Mouse::default()
        }
    }

    fn path(mouse: usize, target: i32, kind: Kind, amount: i32) -> OptionPath {
        OptionPath {
            mouse,
            target: (target, 0),
            kind,
            amount,
            turns: 1,
            onward: 1,
            risk: 0.0,
            age: 0,
        }
    }

    #[test]
    fn assigns_contested_loot_once_and_uses_fallbacks() {
        let s = State {
            remaining: 20,
            mice: vec![mouse(0), mouse(0), mouse(0)],
            options: vec![
                path(0, 0, Kind::Coins, 3),
                path(1, 0, Kind::Coins, 4),
                path(0, 1, Kind::Coins, 2),
                path(2, 1, Kind::Frontier, 0),
                path(2, 2, Kind::Frontier, 0),
            ],
            ..State::default()
        };
        let plan = analyze(&s);
        assert_eq!(plan.choices, vec![1, 2, 4]);
        assert!(plan.utility.is_finite() && plan.utility > 0.0);
    }

    #[test]
    fn carries_full_loads_to_shared_exit() {
        let s = State {
            remaining: 3,
            mice: vec![mouse(5), mouse(5)],
            options: vec![
                path(0, 0, Kind::Coins, 5),
                path(0, 1, Kind::Exit, 0),
                path(1, 1, Kind::Exit, 0),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&s).choices, vec![1, 2]);
    }

    #[test]
    fn skips_pickups_without_a_return_route_and_invalid_options() {
        let mut distant = path(0, 0, Kind::Coins, 5);
        distant.onward = 2;
        let mut unknown_risk = path(0, 1, Kind::Coins, 5);
        unknown_risk.risk = f64::NAN;
        let s = State {
            remaining: 2,
            mice: vec![mouse(0)],
            options: vec![distant, unknown_risk, path(1, 2, Kind::Coins, 5)],
            ..State::default()
        };
        assert!(analyze(&s).choices.is_empty());
    }
}
