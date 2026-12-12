use std::collections::{HashMap, HashSet};

use crate::{Kind, Mouse, OptionPath, Plan, State};

const COIN_POINTS: f64 = 15.0;
const LOSS_RATE: f64 = 0.005;

pub fn analyze(state: &State) -> Plan {
    if state.remaining <= 0 {
        return Plan::default();
    }
    let analyzers = [
        crate::swarm::analyze,
        crate::pairs::analyze,
        crate::convoy::analyze,
        crate::fan_in::analyze,
        crate::speedrun::analyze,
        crate::pirates::analyze,
        crate::scavengers::analyze,
    ];
    select(state, analyzers.into_iter().map(|analyze| analyze(state)))
}

fn select(state: &State, candidates: impl IntoIterator<Item = Plan>) -> Plan {
    let mut best = Plan::default();
    for mut candidate in candidates {
        if let Some(value) = score_plan(state, &candidate) {
            if value > best.utility {
                candidate.utility = value;
                best = candidate;
            }
        }
    }
    best
}

fn score_plan(state: &State, plan: &Plan) -> Option<f64> {
    let mut assigned = HashSet::new();
    let mut reserved = HashSet::new();
    let mut attackers = HashMap::new();
    for &index in &plan.choices {
        let path = state.options.get(index)?;
        let mouse = state.mice.get(path.mouse)?;
        if mouse.hp <= 0
            || !(0..=state.remaining).contains(&path.turns)
            || (path.kind != Kind::Exit && path.onward < 0)
            || !(0.0..=1.0).contains(&path.risk)
            || !assigned.insert(path.mouse)
        {
            return None;
        }
        match path.kind {
            Kind::Enemy if path.age != 0 => return None,
            Kind::Enemy => *attackers.entry(path.target).or_insert(0_u32) += 1,
            Kind::Exit => {}
            _ if !reserved.insert(path.target) => return None,
            _ => {}
        }
    }

    // Score each action against waiting, which contributes zero. Summing
    // contributions keeps a profitable assignment from lowering a plan's
    // score merely by adding a mouse or extending an unrelated route.
    Some(
        plan.choices
            .iter()
            .map(|&index| {
                let path = &state.options[index];
                let competitors = attackers.get(&path.target).copied().unwrap_or(1);
                score_path(state, &state.mice[path.mouse], path, competitors)
            })
            .sum(),
    )
}

fn discount(turns: i32) -> f64 {
    1.0 / (1.0 + 0.15 * f64::from(turns))
}

fn score_path(state: &State, mouse: &Mouse, path: &OptionPath, competitors: u32) -> f64 {
    let coins = mouse.coins.max(0);
    let room = (mouse.capacity() - coins).max(0);
    let amount = path.amount.max(0);
    let travel = path.turns;
    let finish = match path.kind {
        Kind::Exit => travel,
        Kind::Enemy => travel.saturating_add(1).saturating_add(path.onward),
        _ => travel.saturating_add(path.onward),
    };
    let freshness = discount(path.age.max(0));
    let survival = 1.0 - path.risk;
    let capture = (0.25 + 0.35 * f64::from(mouse.hp.min(100)) / 100.0) * 0.60_f64.powi(travel)
        / f64::from(competitors);

    let pickup = match path.kind {
        Kind::Coins => f64::from(amount.min(room)),
        Kind::Bag => 0.55 * f64::from(amount.max(1).min(room)),
        Kind::Enemy => capture * f64::from(amount.min(room)),
        _ => 0.0,
    };
    let cargo = COIN_POINTS * f64::from(coins);
    let evacuation = if finish <= state.remaining {
        let confidence = match path.kind {
            Kind::Exit => 1.0,
            Kind::Frontier | Kind::Enemy => 0.50,
            _ => 0.75,
        };
        confidence * discount(finish) * (1.0 + cargo + COIN_POINTS * pickup * freshness)
    } else {
        0.0
    };

    let turns_after_arrival = state.remaining - travel;
    let local_value = match path.kind {
        Kind::Frontier => 2.0 + 3.0 * f64::from(amount) / (5.0 + f64::from(amount)),
        Kind::Cheese if mouse.cheese < if mouse.belt { 4 } else { 2 } => {
            if mouse.hp <= 50 {
                4.0
            } else {
                1.5
            }
        }
        Kind::Boots if !mouse.boots => 4.0,
        Kind::Belt if !mouse.belt => 2.0,
        Kind::Armor if !mouse.armor => 2.5,
        Kind::Cap if !mouse.cap => 2.0,
        _ => 0.0,
    };
    let future_use = f64::from(turns_after_arrival.min(5)) / 5.0;
    let immediate_value = if path.kind == Kind::Enemy {
        capture
    } else {
        0.0
    };
    // Use the marginal loss rate. Rounding applies to the whole expedition,
    // whose prior losses and eventual final score are unknown here.
    let loss_penalty = LOSS_RATE * f64::from(state.score.max(0));
    survival
        * (evacuation + discount(travel) * (local_value * future_use * freshness + immediate_value))
        - path.risk * (loss_penalty + cargo)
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
            amount: 0,
            turns,
            onward,
            risk: 0.0,
            age: 0,
        }
    }

    fn state(options: Vec<OptionPath>) -> State {
        State {
            remaining: 20,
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

    fn plan(choices: &[usize], utility: f64) -> Plan {
        Plan {
            choices: choices.to_vec(),
            utility,
        }
    }

    #[test]
    fn useful_assignments_beat_inactivity_regardless_of_analyzer_utility() {
        let s = state(vec![
            path(0, (0, 0), Kind::Exit, 1, 0),
            path(1, (0, 0), Kind::Exit, 5, 0),
        ]);
        let best = select(
            &s,
            [
                plan(&[], f64::INFINITY),
                plan(&[0], 10.0),
                plan(&[0, 1], -10.0),
            ],
        );
        assert_eq!(best.choices, vec![0, 1]);
        assert!(best.utility.is_finite() && best.utility > 0.0);
    }

    #[test]
    fn cargo_deadline_and_loss_penalty_can_change_the_choice() {
        let mut s = state(vec![
            path(0, (0, 0), Kind::Exit, 2, 0),
            OptionPath {
                amount: 5,
                risk: 0.1,
                ..path(0, (1, 0), Kind::Coins, 1, 2)
            },
        ]);
        let candidates = [plan(&[0], 0.0), plan(&[1], 0.0)];
        assert_eq!(select(&s, candidates.clone()).choices, vec![1]);

        s.mice[0].coins = 5;
        assert_eq!(select(&s, candidates.clone()).choices, vec![0]);

        s.mice[0].coins = 0;
        s.score = 100_000;
        assert_eq!(select(&s, candidates.clone()).choices, vec![0]);

        s.score = 0;
        s.remaining = 2;
        assert_eq!(select(&s, candidates).choices, vec![0]);
    }

    #[test]
    fn values_reachable_exploration_with_unknown_exit() {
        let s = state(vec![path(0, (1, 1), Kind::Frontier, 2, 30)]);
        let best = select(&s, [plan(&[0], 0.0)]);
        assert_eq!(best.choices, vec![0]);
        assert!(best.utility > 0.0);
    }

    #[test]
    fn ignores_invalid_plans_and_can_skip_a_certain_loss() {
        let s = state(vec![
            OptionPath {
                risk: 1.0,
                ..path(0, (0, 0), Kind::Exit, 1, 0)
            },
            path(0, (1, 1), Kind::Frontier, 1, 3),
            path(1, (1, 1), Kind::Coins, 1, 3),
        ]);
        let best = select(
            &s,
            [
                plan(&[0], 1_000.0),
                plan(&[1, 2], 1_000.0),
                plan(&[1, 1], 1_000.0),
                plan(&[usize::MAX], 1_000.0),
                plan(&[1], 0.0),
            ],
        );
        assert_eq!(best.choices, vec![1]);
        assert!(select(&s, [plan(&[0], 1_000.0)]).choices.is_empty());
    }
}
