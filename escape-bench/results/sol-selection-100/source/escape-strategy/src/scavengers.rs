//! Scavenging routes priced by expected recovery and safe delivery.

use std::collections::HashSet;

use crate::{Kind, Mouse, OptionPath, Plan, State};

pub fn analyze(state: &State) -> Plan {
    let mut exits = vec![None; state.mice.len()];
    let mut pickups = Vec::new();
    for (index, route) in state.options.iter().enumerate() {
        let Some(mouse) = state.mice.get(route.mouse) else {
            continue;
        };
        let utility = evaluate(mouse, route, state.remaining);
        if utility <= 0.0 {
            continue;
        }
        if route.kind == Kind::Exit {
            let exit = &mut exits[route.mouse];
            if exit.is_none_or(|(_, previous)| utility > previous) {
                *exit = Some((index, utility));
            }
        } else {
            pickups.push((index, utility));
        }
    }

    // Prioritize the benefit over banking now when several mice want the same pickup.
    let mut candidates: Vec<_> = pickups
        .into_iter()
        .filter_map(|(index, utility)| {
            let mouse = state.options[index].mouse;
            let gain = utility - exits[mouse].map_or(0.0, |(_, value)| value);
            (gain > 0.0).then_some((index, utility, gain))
        })
        .collect();
    candidates
        .sort_unstable_by(|left, right| right.2.total_cmp(&left.2).then(left.0.cmp(&right.0)));

    let mut reserved = HashSet::new();
    let mut assignments = exits;
    let mut picked_up = vec![false; state.mice.len()];
    for (index, utility, _) in candidates {
        let route = &state.options[index];
        if !picked_up[route.mouse] && reserved.insert(route.target) {
            picked_up[route.mouse] = true;
            assignments[route.mouse] = Some((index, utility));
        }
    }

    let mut plan = Plan::default();
    for (index, utility) in assignments.into_iter().flatten() {
        plan.choices.push(index);
        plan.utility += utility;
    }
    plan
}

fn evaluate(mouse: &Mouse, route: &OptionPath, remaining: i32) -> f64 {
    if mouse.hp <= 0 || route.turns < 0 || !route.risk.is_finite() {
        return 0.0;
    }
    let travel = route.turns.max(1);
    if travel > remaining {
        return 0.0;
    }

    let risk = route.risk.clamp(0.0, 1.0);
    let coins = mouse.coins.max(0);
    let room = f64::from((mouse.capacity() - coins).max(0));
    let banked_value = 1.0 + 15.0 * f64::from(coins);
    let fragility = f64::from(100 - mouse.hp.min(100)) / 20.0;
    let survival_cost = 2.0 + fragility;

    if route.kind == Kind::Exit {
        return (banked_value * (1.0 - risk) - survival_cost * risk) / f64::from(travel);
    }

    let onward = route.onward.max(0);
    if onward > remaining - travel {
        return 0.0;
    }
    let cheese_room = mouse.cheese < if mouse.belt { 4 } else { 2 };
    let healing_value = if cheese_room { 1.5 + fragility } else { 0.0 };
    let value = match route.kind {
        Kind::Bag => {
            // A positive amount is a hint. With hidden contents, start from a
            // modest coin prior and allow for cheese or a useful equipment slot.
            let expected_coins = 0.9 + 0.5 * f64::from(route.amount.clamp(0, 7));
            let gear_slots = [mouse.boots, mouse.belt, mouse.armor, mouse.cap]
                .iter()
                .filter(|&&equipped| !equipped)
                .count();
            let estimated_age = f64::from(route.age.max(0)) + f64::from(travel - 1);
            let available = 0.8 / (1.0 + 0.16 * estimated_age);
            available
                * (15.0 * expected_coins.min(room) + 0.25 * healing_value + 0.8 * gear_slots as f64)
        }
        Kind::Coins => 15.0 * f64::from(route.amount.max(0)).min(room),
        Kind::Cheese if route.amount > 0 => healing_value,
        Kind::Boots if !mouse.boots => 5.0,
        Kind::Belt if !mouse.belt => 3.0,
        Kind::Armor if !mouse.armor => 3.0,
        Kind::Cap if !mouse.cap => 3.0,
        Kind::Frontier if room > 0.0 && remaining - travel - onward >= 2 => 1.5,
        _ => return 0.0,
    };
    let pace = f64::from(travel) + 0.65 * f64::from(onward);
    (value * (1.0 - risk) - (banked_value + survival_cost) * risk) / pace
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

    fn option(mouse: usize, x: i32, kind: Kind) -> OptionPath {
        OptionPath {
            mouse,
            target: (x, 0),
            kind,
            amount: 0,
            turns: 1,
            onward: 1,
            risk: 0.0,
            age: 0,
        }
    }

    #[test]
    fn fresh_unknown_bag_is_worth_collecting_over_an_old_rich_hint() {
        let mut stale = option(0, 1, Kind::Bag);
        stale.age = 40;
        stale.amount = 7;
        let mut threatened = option(0, 3, Kind::Bag);
        threatened.amount = 7;
        threatened.risk = 0.9;
        let state = State {
            remaining: 10,
            mice: vec![mouse(0)],
            options: vec![stale, option(0, 2, Kind::Bag), threatened],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![1]);
    }

    #[test]
    fn reserves_contested_coordinates_across_pickup_types() {
        let mut coins = option(1, 1, Kind::Coins);
        coins.amount = 3;
        let state = State {
            remaining: 10,
            mice: vec![mouse(0), mouse(0)],
            options: vec![option(0, 1, Kind::Bag), coins, option(0, 2, Kind::Bag)],
            ..State::default()
        };
        let plan = analyze(&state);
        assert_eq!(plan.choices, vec![2, 1]);
        assert!(plan.utility.is_finite() && plan.utility > 0.0);
    }

    #[test]
    fn favors_banking_loaded_mice_and_does_not_reserve_shared_exit() {
        let state = State {
            remaining: 3,
            mice: vec![mouse(5), mouse(4), mouse(0)],
            options: vec![
                option(0, 1, Kind::Bag),
                option(1, 1, Kind::Bag),
                option(0, 0, Kind::Exit),
                option(1, 0, Kind::Exit),
                option(2, 1, Kind::Bag),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![2, 3, 4]);
    }

    #[test]
    fn skips_detours_past_the_deadline_and_options_with_unknown_risk() {
        let mut distant = option(0, 2, Kind::Bag);
        distant.onward = i32::MAX;
        let mut uncertain = option(0, 3, Kind::Bag);
        uncertain.risk = f64::NAN;
        let state = State {
            remaining: 2,
            mice: vec![mouse(0)],
            options: vec![distant, uncertain, option(7, 4, Kind::Bag)],
            ..State::default()
        };
        let plan = analyze(&state);
        assert!(plan.choices.is_empty());
        assert_eq!(plan.utility, 0.0);
    }
}
