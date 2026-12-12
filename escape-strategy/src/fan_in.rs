use crate::{distance, Kind, Mouse, OptionPath, Plan, State};

struct Candidate<'a> {
    index: usize,
    path: &'a OptionPath,
    eta: i32,
    converging: bool,
    utility: f64,
}

pub fn analyze(state: &State) -> Plan {
    let candidates: Vec<_> = state
        .options
        .iter()
        .enumerate()
        .filter_map(|(index, path)| {
            let mouse = state.mice.get(path.mouse)?;
            candidate(state, index, mouse, path)
        })
        .collect();
    let mut selected: Vec<&Candidate<'_>> = Vec::new();
    let mut assigned = vec![false; state.mice.len()];
    let mut plan = Plan::default();

    loop {
        let mut best = None;
        let mut best_utility = 0.0;
        for option in &candidates {
            if assigned[option.path.mouse] {
                continue;
            }
            let Some(utility) = marginal_utility(option, &selected) else {
                continue;
            };
            if utility > best_utility {
                best = Some(option);
                best_utility = utility;
            }
        }
        let Some(option) = best else {
            break;
        };
        assigned[option.path.mouse] = true;
        plan.choices.push(option.index);
        plan.utility += best_utility;
        selected.push(option);
    }

    plan
}

fn candidate<'a>(
    state: &State,
    index: usize,
    mouse: &Mouse,
    path: &'a OptionPath,
) -> Option<Candidate<'a>> {
    let travel = path.turns.max(1);
    let eta = if path.kind == Kind::Exit {
        travel
    } else {
        travel.saturating_add(path.onward.max(0))
    };
    if mouse.hp <= 0 || travel > state.remaining {
        return None;
    }

    let coins = mouse.coins.clamp(0, mouse.capacity());
    let space = mouse.capacity() - coins;
    let load = f64::from(coins) / f64::from(mouse.capacity());
    let slack = state.remaining.saturating_sub(eta);
    let time_pressure = if slack <= 3 {
        f64::from(4 - slack.max(0)) / 4.0
    } else {
        0.0
    };
    let survival = if path.risk.is_finite() {
        1.0 - path.risk.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let age = f64::from(path.age.max(0));
    let freshness = 1.0 / (1.0 + 0.08 * age);
    let amount = path.amount.max(0);
    let pickup = amount.min(space);
    let discount = 1.0 + 0.28 * f64::from(travel - 1);

    let value = match path.kind {
        Kind::Exit => {
            (1.0 + 15.0 * f64::from(coins)) * (0.32 + 0.68 * load + 0.7 * time_pressure) / discount
        }
        Kind::Coins if pickup > 0 && eta <= state.remaining => {
            (15.0 * f64::from(pickup) + 1.5 * f64::from(coins)) * freshness
                / (discount + 0.23 * f64::from(path.onward.max(0)))
        }
        Kind::Bag if eta <= state.remaining => {
            (4.0 + 9.0 * f64::from(pickup)) * (1.0 - 0.7 * load) * freshness
                / (discount + 0.16 * f64::from(path.onward.max(0)))
        }
        Kind::Frontier if eta < state.remaining => {
            (10.0 + f64::from(amount.min(10)) * 0.5)
                * (1.0 - 0.85 * load)
                * (1.0 - 0.65 * time_pressure)
                / discount
        }
        Kind::Cheese if mouse.cheese < 2 + i32::from(mouse.belt) * 2 => {
            (3.0 + f64::from(100 - mouse.hp.clamp(0, 100)) * 0.12) * freshness / discount
        }
        Kind::Boots if !mouse.boots => 12.0 * freshness / discount,
        Kind::Belt if !mouse.belt => (5.0 + 5.0 * load) * freshness / discount,
        Kind::Armor if !mouse.armor => 5.0 * freshness / discount,
        Kind::Cap if !mouse.cap => 6.0 * freshness / discount,
        Kind::Enemy => f64::from(amount.min(1)) * freshness * (1.0 - load) / discount,
        _ => return None,
    };
    // A detour should leave time for a mouse to bank its existing cargo.
    if path.kind != Kind::Exit && coins > 0 && eta > state.remaining {
        return None;
    }
    let utility = value * survival;
    (utility > 0.0).then_some(Candidate {
        index,
        path,
        eta,
        converging: path.kind == Kind::Exit && (coins > 0 || time_pressure > 0.0)
            || path.kind == Kind::Coins && coins + pickup == mouse.capacity(),
        utility,
    })
}

fn marginal_utility(option: &Candidate<'_>, selected: &[&Candidate<'_>]) -> Option<f64> {
    let mut nearby = 0.0;
    let mut staggered = 0.0;
    let mut exit_conflicts = 0;
    for other in selected {
        let gap = distance(option.path.target, other.path.target);
        if exclusive(option.path.kind) && exclusive(other.path.kind) {
            if gap == 0 {
                return None;
            }
            // Prefer a distinct branch while keeping useful nearby resources available.
            nearby += (1.0 - f64::from(gap) / 8.0).max(0.0);
        }
        if option.converging && other.converging {
            let turn_gap = option.eta.abs_diff(other.eta);
            if turn_gap == 1 {
                staggered += 0.12;
            }
        }
        // The server resolves endpoint conflicts before evacuating either mouse.
        if gap == 0
            && option.path.kind == Kind::Exit
            && other.path.kind == Kind::Exit
            && option.eta == other.eta
        {
            exit_conflicts += 1;
        }
    }
    Some(
        option.utility * (1.0 + f64::min(staggered, 0.24))
            / (1.0 + 0.45 * nearby + 0.18 * f64::from(exit_conflicts)),
    )
}

fn exclusive(kind: Kind) -> bool {
    !matches!(kind, Kind::Enemy | Kind::Exit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn mouse(coins: i32) -> Mouse {
        Mouse {
            hp: 100,
            coins,
            ..Mouse::default()
        }
    }

    fn option(mouse: usize, target: (i32, i32), kind: Kind, turns: i32) -> OptionPath {
        OptionPath {
            mouse,
            target,
            kind,
            amount: 0,
            turns,
            onward: 0,
            risk: 0.0,
            age: 0,
        }
    }

    #[test]
    fn scatters_equal_frontiers_and_reserves_resources_across_kinds() {
        let state = State {
            remaining: 25,
            mice: vec![mouse(0), mouse(0), mouse(0)],
            options: vec![
                option(0, (0, 0), Kind::Boots, 1),
                option(1, (0, 0), Kind::Frontier, 1),
                option(1, (2, 0), Kind::Frontier, 1),
                option(1, (20, 0), Kind::Frontier, 1),
                option(2, (21, 0), Kind::Frontier, 1),
                option(2, (-20, 0), Kind::Frontier, 1),
            ],
            ..State::default()
        };

        assert_eq!(analyze(&state).choices, vec![0, 3, 5]);
    }

    #[test]
    fn loaded_mice_share_an_exit_while_an_empty_mouse_explores() {
        let state = State {
            remaining: 20,
            mice: vec![mouse(5), mouse(4), mouse(0)],
            options: vec![
                option(0, (0, 0), Kind::Exit, 2),
                option(1, (0, 0), Kind::Exit, 2),
                option(2, (0, 0), Kind::Exit, 2),
                option(0, (18, 0), Kind::Frontier, 1),
                option(2, (18, 0), Kind::Frontier, 1),
            ],
            ..State::default()
        };

        assert_eq!(analyze(&state).choices, vec![0, 1, 4]);
    }

    #[test]
    fn staggers_arrivals_when_two_routes_reach_the_same_exit() {
        let mut earlier_exit = option(1, (0, 0), Kind::Exit, 2);
        earlier_exit.risk = 0.24;
        let state = State {
            remaining: 20,
            mice: vec![mouse(5), mouse(4)],
            options: vec![
                option(0, (0, 0), Kind::Exit, 3),
                earlier_exit,
                option(1, (0, 0), Kind::Exit, 3),
            ],
            ..State::default()
        };

        let earlier = candidate(&state, 1, &state.mice[1], &state.options[1]).unwrap();
        let same_turn = candidate(&state, 2, &state.mice[1], &state.options[2]).unwrap();
        assert!(same_turn.utility > earlier.utility);
        assert_eq!(analyze(&state).choices, vec![0, 1]);
    }

    #[test]
    fn banks_coins_before_the_deadline_and_ignores_invalid_options() {
        let mut coins = option(0, (2, 0), Kind::Coins, 1);
        coins.amount = 5;
        coins.onward = 2;
        let mut unsafe_exit = option(1, (0, 0), Kind::Exit, 1);
        unsafe_exit.risk = f64::NAN;
        let state = State {
            remaining: 2,
            mice: vec![mouse(1), mouse(0)],
            options: vec![
                coins,
                option(0, (0, 0), Kind::Exit, 2),
                option(0, (0, 0), Kind::Exit, 3),
                option(10, (0, 0), Kind::Exit, 1),
                unsafe_exit,
            ],
            ..State::default()
        };

        let plan = analyze(&state);
        assert_eq!(plan.choices, vec![1]);
        assert!(plan.utility.is_finite());
    }

    #[test]
    fn multiple_mice_can_choose_the_same_enemy() {
        let mut attack = option(0, (2, 0), Kind::Enemy, 1);
        attack.amount = 1;
        let mut follow = attack.clone();
        follow.mouse = 1;
        let state = State {
            remaining: 10,
            mice: vec![mouse(0), mouse(0)],
            options: vec![attack, follow],
            ..State::default()
        };

        assert_eq!(
            analyze(&state).choices.into_iter().collect::<BTreeSet<_>>(),
            BTreeSet::from([0, 1])
        );
    }
}
