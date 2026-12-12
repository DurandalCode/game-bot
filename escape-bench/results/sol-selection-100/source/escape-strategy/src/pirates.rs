use crate::{Kind, Mouse, OptionPath, Plan, State};

const COIN_POINTS: f64 = 15.0;
const TURN_DISCOUNT: f64 = 0.88;

fn utility(state: &State, mouse: &Mouse, path: &OptionPath) -> f64 {
    let risk = if path.risk.is_finite() {
        path.risk.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let travel = path.turns.max(0);
    // A dash ends next to the target. Allow a turn to collect the dropped bag.
    let pickup_turn = i32::from(path.kind == Kind::Enemy);
    let arrive = travel.saturating_add(pickup_turn);
    let onward = path.onward.max(0);
    let finish = if path.kind == Kind::Exit {
        travel
    } else {
        arrive.saturating_add(onward)
    };
    if state.remaining <= 0 || finish > state.remaining {
        return 0.0;
    }

    let cargo = f64::from(mouse.coins.max(0)) * COIN_POINTS;
    let room = mouse.capacity().saturating_sub(mouse.coins.max(0)).max(0);
    let amount = path.amount.max(0);
    let age = path.age.max(0);
    let freshness = TURN_DISCOUNT.powi(age);
    let discount = TURN_DISCOUNT.powi(finish);
    let points = match path.kind {
        Kind::Exit => cargo + 1.0,
        Kind::Coins => cargo + f64::from(amount.min(room)) * COIN_POINTS * freshness,
        Kind::Bag => {
            // Bags conceal their contents. An unknown bag is worth a speculative coin.
            cargo + f64::from(amount.max(1).min(room)) * COIN_POINTS * 0.60 * freshness
        }
        Kind::Enemy if path.age == 0 && amount > 0 => {
            // Enemy options expose coins but no combat stats. Discount uncertain
            // kills and looting, especially if we need time to reach the target.
            let health = f64::from(mouse.hp.clamp(0, 100)) / 100.0;
            let capture = (0.25 + 0.35 * health + if mouse.armor { 0.10 } else { 0.0 })
                * 0.60_f64.powi(travel);
            let recoverable = f64::from(amount.min(room)) * COIN_POINTS;
            // A small credit reflects denied enemy score even when the bag is contested.
            let denial = f64::from(amount.min(7)) * COIN_POINTS * 0.10;
            cargo + capture * (recoverable + denial + 1.0)
        }
        Kind::Enemy => return 0.0,
        Kind::Cheese if mouse.cheese < if mouse.belt { 4 } else { 2 } => {
            cargo + if mouse.hp <= 50 { 10.0 } else { 4.0 }
        }
        Kind::Boots if !mouse.boots => cargo + 9.0,
        Kind::Belt if !mouse.belt => cargo + if room == 0 { 10.0 } else { 5.0 },
        Kind::Armor if !mouse.armor => cargo + 7.0,
        Kind::Cap if !mouse.cap => cargo + 5.0,
        Kind::Frontier => cargo + if room > 0 { 6.0 } else { 2.0 },
        _ => return 0.0,
    };
    let loss_penalty = (f64::from(state.score.max(0)) * 0.005).ceil();
    discount * (1.0 - risk) * points - risk * (cargo + loss_penalty) - 0.5 * f64::from(travel)
}

fn reserves(kind: Kind) -> bool {
    !matches!(kind, Kind::Enemy | Kind::Exit)
}

pub fn analyze(state: &State) -> Plan {
    let mut candidates = vec![Vec::new(); state.mice.len()];
    for (index, path) in state.options.iter().enumerate() {
        if let Some(mouse) = state.mice.get(path.mouse).filter(|mouse| mouse.hp > 0) {
            let value = utility(state, mouse, path);
            if value > 0.0 {
                candidates[path.mouse].push((index, value));
            }
        }
    }

    for options in &mut candidates {
        options.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }

    let mut reserved = std::collections::HashSet::new();
    let mut plan = Plan::default();
    loop {
        // Give priority to a mouse that loses the most if it has to take its
        // next available option. Two paths to the same reserved cell count as one.
        let mut next = None;
        let mut best_gap = -1.0;
        for (mouse, options) in candidates.iter().enumerate() {
            let mut available = options.iter().copied().filter(|(index, _)| {
                let path = &state.options[*index];
                !reserves(path.kind) || !reserved.contains(&path.target)
            });
            let Some((index, value)) = available.next() else {
                continue;
            };
            let path = &state.options[index];
            let alternative = available
                .find(|(other, _)| {
                    let other = &state.options[*other];
                    !reserves(path.kind) || !reserves(other.kind) || other.target != path.target
                })
                .map_or(0.0, |(_, value)| value);
            // Shared exits and enemies do not block anyone else's alternatives.
            let gap = if reserves(path.kind) {
                value - alternative
            } else {
                value
            };
            if gap > best_gap {
                best_gap = gap;
                next = Some((mouse, index, value));
            }
        }
        let Some((mouse, index, value)) = next else {
            break;
        };
        candidates[mouse].clear();
        let path = &state.options[index];
        if reserves(path.kind) {
            reserved.insert(path.target);
        }
        plan.choices.push(index);
        plan.utility += value;
    }
    plan.choices
        .sort_unstable_by_key(|index| state.options[*index].mouse);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(mouse: usize, kind: Kind, amount: i32) -> OptionPath {
        OptionPath {
            mouse,
            target: (3, 5),
            kind,
            amount,
            turns: 0,
            onward: 2,
            risk: 0.0,
            age: 0,
        }
    }

    fn state(options: Vec<OptionPath>) -> State {
        State {
            remaining: 50,
            mice: vec![
                Mouse {
                    hp: 100,
                    ..Mouse::default()
                };
                2
            ],
            options,
            ..State::default()
        }
    }

    #[test]
    fn loaded_visible_target_beats_small_pickup_and_can_be_shared() {
        let s = state(vec![
            path(0, Kind::Coins, 1),
            path(0, Kind::Enemy, 5),
            path(1, Kind::Enemy, 5),
        ]);
        assert_eq!(analyze(&s).choices, vec![1, 2]);
    }

    #[test]
    fn stale_risky_distant_and_empty_targets_lose_to_pickup() {
        let pickup = path(0, Kind::Coins, 1);
        let enemy = path(0, Kind::Enemy, 5);
        for target in [
            OptionPath {
                age: 1,
                ..enemy.clone()
            },
            OptionPath {
                risk: 0.95,
                ..enemy.clone()
            },
            OptionPath {
                turns: 5,
                ..enemy.clone()
            },
            OptionPath { amount: 0, ..enemy },
        ] {
            assert_eq!(
                analyze(&state(vec![target, pickup.clone()])).choices,
                vec![1]
            );
        }
    }

    #[test]
    fn loaded_mouse_takes_exit_even_with_enemy_nearby() {
        let mut s = state(vec![path(0, Kind::Enemy, 7), path(0, Kind::Exit, 0)]);
        s.mice[0].coins = 5;
        s.remaining = 1;
        assert_eq!(analyze(&s).choices, vec![1]);
        s.remaining = 50;
        assert_eq!(analyze(&s).choices, vec![1]);
    }

    #[test]
    fn interception_requires_time_to_pick_up_and_evacuate() {
        let mut s = state(vec![path(0, Kind::Enemy, 5)]);
        s.remaining = 2;
        assert!(analyze(&s).choices.is_empty());
        s.remaining = 3;
        assert_eq!(analyze(&s).choices, vec![0]);
    }

    #[test]
    fn contested_loot_goes_to_mouse_without_an_alternative() {
        let s = state(vec![
            path(0, Kind::Coins, 5),
            path(0, Kind::Enemy, 4),
            path(1, Kind::Coins, 4),
        ]);
        assert_eq!(analyze(&s).choices, vec![1, 2]);
    }
}
