use std::collections::HashSet;

use crate::{distance, Kind, Mouse, OptionPath, Plan, State};

/// Selects a lead route and assigns nearby, similarly paced routes to the rest of the squad.
pub fn analyze(state: &State) -> Plan {
    let mut routes = vec![Vec::new(); state.mice.len()];
    let mut anchors = Vec::new();
    for (index, route) in state.options.iter().enumerate() {
        let Some(mouse) = state.mice.get(route.mouse) else {
            continue;
        };
        if mouse.hp <= 0
            || route.turns < 0
            || route.turns > state.remaining
            || route.kind == Kind::Enemy
        {
            continue;
        }
        let value = route_value(mouse, route, state.remaining);
        routes[route.mouse].push((index, value));
        if value > 0.0 && matches!(route.kind, Kind::Frontier | Kind::Exit) {
            anchors.push((index, value));
        }
    }

    // Use observed supply routes as rally points when no onward route is known.
    if anchors.is_empty() {
        anchors.extend(
            routes
                .iter()
                .flatten()
                .copied()
                .filter(|&(_, value)| value > 0.0),
        );
    }

    let mut best = Plan::default();
    for (index, value) in anchors {
        let candidate = form_convoy(state, &routes, index, value);
        if candidate.utility > best.utility {
            best = candidate;
        }
    }
    best
}

fn form_convoy(
    state: &State,
    routes: &[Vec<(usize, f64)>],
    leader_index: usize,
    leader_value: f64,
) -> Plan {
    let leader = &state.options[leader_index];
    let lead_mouse = &state.mice[leader.mouse];
    let mut plan = Plan {
        choices: vec![leader_index],
        utility: leader_value + f64::from(lead_mouse.hp.clamp(0, 100)) * 0.02,
    };
    let mut reserved = HashSet::new();
    if reserves_target(leader.kind) {
        reserved.insert(leader.target);
    }

    let mut followers: Vec<_> = (0..state.mice.len())
        .filter(|&index| index != leader.mouse && state.mice[index].hp > 0)
        .collect();
    // Give the furthest followers first pick of supplies en route.
    followers
        .sort_by_key(|&index| std::cmp::Reverse(distance(state.mice[index].pos, lead_mouse.pos)));
    for index in followers {
        let mouse = &state.mice[index];
        let wait_value = -0.75 * turns_between(mouse, mouse.pos, leader.target).min(8.0);
        let mut best_value = wait_value;
        let mut best_index = None;
        for &(route_index, value) in &routes[index] {
            let route = &state.options[route_index];
            if reserves_target(route.kind) && reserved.contains(&route.target) {
                continue;
            }

            // Estimate when the follower could rejoin the leader's target and penalize
            // both lateral separation and arriving after the lead mouse.
            let separation = turns_between(mouse, route.target, leader.target);
            let delay = (f64::from(route.turns) + separation - f64::from(leader.turns)).max(0.0);
            let cohesion = if route.kind == Kind::Exit {
                // A mouse that has evacuated cannot fall behind.
                0.0
            } else {
                1.5 * separation + 2.0 * delay
            };
            let adjusted = value - cohesion;
            if adjusted > best_value {
                best_value = adjusted;
                best_index = Some(route_index);
            }
        }

        plan.utility += best_value - wait_value;
        if let Some(route_index) = best_index {
            let route = &state.options[route_index];
            plan.choices.push(route_index);
            if reserves_target(route.kind) {
                reserved.insert(route.target);
            }
        }
    }
    plan
}

fn turns_between(mouse: &Mouse, from: crate::Pos, to: crate::Pos) -> f64 {
    f64::from(distance(from, to)) / f64::from(mouse.speed())
}

fn reserves_target(kind: Kind) -> bool {
    !matches!(kind, Kind::Enemy | Kind::Exit)
}

fn route_value(mouse: &Mouse, route: &OptionPath, remaining: i32) -> f64 {
    let free_capacity = mouse.capacity().saturating_sub(mouse.coins).max(0);
    let collectible = f64::from(route.amount.clamp(0, free_capacity));
    let travel = f64::from(route.turns);
    let onward = f64::from(route.onward.max(0));
    let can_bank = travel + onward <= f64::from(remaining);
    let value = match route.kind {
        Kind::Exit => 13.0 + 5.0 * f64::from(mouse.coins.max(0)),
        Kind::Frontier => 7.0,
        Kind::Coins if can_bank => 4.0 * collectible,
        Kind::Bag if can_bank => 3.0 + 2.0 * collectible,
        Kind::Cheese if mouse.hp <= 50 && mouse.cheese == 0 => 6.0,
        Kind::Boots if !mouse.boots => 7.0,
        Kind::Belt if !mouse.belt => 4.0,
        Kind::Armor if !mouse.armor => 5.0,
        Kind::Cap if !mouse.cap => 5.0,
        _ => 0.0,
    };
    let risk = if route.risk.is_finite() {
        route.risk.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let loss =
        12.0 + 3.0 * f64::from(mouse.coins.max(0)) + f64::from(100 - mouse.hp.clamp(0, 100)) * 0.06;
    // An uncertain distance to the exit must not rule out every frontier.
    if route.kind == Kind::Frontier {
        return (value - loss * risk) / (1.0 + travel + 0.35 * onward);
    }
    value - travel - 0.35 * onward - loss * risk - 0.25 * f64::from(route.age.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pos;

    fn mouse(pos: Pos) -> Mouse {
        Mouse {
            pos,
            hp: 100,
            ..Mouse::default()
        }
    }

    fn route(mouse: usize, target: Pos, kind: Kind, turns: i32) -> OptionPath {
        OptionPath {
            mouse,
            target,
            kind,
            amount: 3,
            turns,
            onward: 1,
            risk: 0.0,
            age: 0,
        }
    }

    #[test]
    fn prefers_a_coordinated_follower_route_over_a_late_detour() {
        let state = State {
            remaining: 20,
            mice: vec![mouse((5, 0)), mouse((0, 0))],
            options: vec![
                route(0, (10, 0), Kind::Frontier, 1),
                route(1, (10, 2), Kind::Coins, 2),
                route(1, (0, 15), Kind::Coins, 3),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![0, 1]);
    }

    #[test]
    fn reserves_coordinates_even_across_different_target_kinds() {
        let state = State {
            remaining: 20,
            mice: vec![mouse((5, 0)), mouse((0, 0))],
            options: vec![
                route(0, (10, 0), Kind::Frontier, 1),
                route(1, (10, 0), Kind::Coins, 2),
                route(1, (9, 0), Kind::Coins, 2),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![0, 2]);
    }

    #[test]
    fn allows_shared_exit_assignments() {
        let state = State {
            remaining: 5,
            mice: vec![mouse((3, 0)), mouse((5, 0))],
            options: vec![
                route(0, (0, 0), Kind::Exit, 1),
                route(1, (0, 0), Kind::Exit, 1),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![0, 1]);
    }

    #[test]
    fn skips_invalid_and_unprofitable_routes() {
        let mut risky = route(0, (3, 0), Kind::Frontier, 1);
        risky.risk = 1.0;
        let state = State {
            remaining: 1,
            mice: vec![mouse((0, 0)), Mouse::default()],
            options: vec![
                route(2, (0, 0), Kind::Exit, 1),
                route(1, (0, 0), Kind::Exit, 1),
                route(0, (10, 0), Kind::Exit, 2),
                risky,
            ],
            ..State::default()
        };
        let plan = analyze(&state);
        assert!(plan.choices.is_empty());
        assert_eq!(plan.utility, 0.0);
    }
}
