use std::collections::HashSet;

use crate::{distance, Kind, Mouse, OptionPath, Plan, Pos, State};

#[derive(Clone, Copy)]
struct Candidate {
    index: usize,
    value: f64,
    loss_cost: f64,
}

struct PairChoice {
    first: Candidate,
    second: Candidate,
    gain: f64,
}

pub fn analyze(s: &State) -> Plan {
    let mut candidates = vec![Vec::new(); s.mice.len()];
    for (index, option) in s.options.iter().enumerate() {
        let Some(mouse) = s.mice.get(option.mouse) else {
            continue;
        };
        if let Some((value, loss_cost)) = evaluate(s.remaining, mouse, option) {
            candidates[option.mouse].push(Candidate {
                index,
                value,
                loss_cost,
            });
        }
    }
    for options in &mut candidates {
        options.sort_by(|a, b| b.value.total_cmp(&a.value).then(a.index.cmp(&b.index)));
    }

    let mut claimed = HashSet::new();
    let mut assigned = vec![false; s.mice.len()];
    let mut plan = Plan::default();

    loop {
        let best_solo: Vec<_> = candidates
            .iter()
            .map(|options| {
                options
                    .iter()
                    .copied()
                    .find(|candidate| available(&s.options[candidate.index], &claimed))
                    .map_or(0.0, |candidate| candidate.value.max(0.0))
            })
            .collect();
        let mut best_pair: Option<PairChoice> = None;
        for (first_mouse, left) in candidates.iter().enumerate() {
            if assigned[first_mouse] {
                continue;
            }
            for (second_mouse, right) in candidates.iter().enumerate().skip(first_mouse + 1) {
                if assigned[second_mouse] {
                    continue;
                }
                let first = &s.mice[first_mouse];
                let second = &s.mice[second_mouse];
                let reach = first.speed().min(second.speed());
                let separation = distance(first.pos, second.pos);
                if separation > 2 * reach {
                    continue;
                }
                let baseline = best_solo[first_mouse] + best_solo[second_mouse];
                for &a in left {
                    let a_path = &s.options[a.index];
                    if !available(a_path, &claimed) {
                        continue;
                    }
                    for &b in right {
                        let b_path = &s.options[b.index];
                        if !available(b_path, &claimed)
                            || (exclusive(a_path)
                                && exclusive(b_path)
                                && a_path.target == b_path.target)
                        {
                            continue;
                        }
                        let support = coordination(a, a_path, b, b_path, reach, separation);
                        let gain = a.value + b.value + support - baseline;
                        if support > 0.0
                            && gain > 0.0
                            && best_pair.as_ref().is_none_or(|best| gain > best.gain)
                        {
                            best_pair = Some(PairChoice {
                                first: a,
                                second: b,
                                gain,
                            });
                        }
                    }
                }
            }
        }

        let Some(pair) = best_pair else {
            break;
        };
        let first = &s.options[pair.first.index];
        let second = &s.options[pair.second.index];
        plan.utility += best_solo[first.mouse] + best_solo[second.mouse] + pair.gain;
        for candidate in [pair.first, pair.second] {
            assign(s, candidate, &mut plan, &mut assigned, &mut claimed);
        }
    }

    let mut solo: Vec<_> = candidates.into_iter().flatten().collect();
    solo.sort_by(|a, b| b.value.total_cmp(&a.value).then(a.index.cmp(&b.index)));
    for candidate in solo {
        let option = &s.options[candidate.index];
        if candidate.value > 0.0 && !assigned[option.mouse] && available(option, &claimed) {
            plan.utility += candidate.value;
            assign(s, candidate, &mut plan, &mut assigned, &mut claimed);
        }
    }
    plan.choices
        .sort_unstable_by_key(|&index| s.options[index].mouse);
    plan
}

fn evaluate(remaining: i32, mouse: &Mouse, option: &OptionPath) -> Option<(f64, f64)> {
    let turns = option.turns.max(0).max(1);
    if mouse.hp <= 0 || turns > remaining || !option.risk.is_finite() {
        return None;
    }
    let coins = f64::from(mouse.coins.max(0));
    let onward = option.onward.max(0);
    let time_to_bank = turns.saturating_add(onward);
    let can_bank = time_to_bank <= remaining;

    let gross = match option.kind {
        Kind::Coins if can_bank => {
            let capacity = mouse.capacity() - mouse.coins.clamp(0, mouse.capacity());
            15.0 * f64::from(option.amount.clamp(0, capacity)) / (1.0 + 0.15 * f64::from(onward))
        }
        Kind::Coins => 0.0,
        Kind::Cheese => 3.0 + f64::from(100 - mouse.hp.min(100)) * 0.08,
        Kind::Boots if !mouse.boots => 7.0,
        Kind::Belt if !mouse.belt => 5.0,
        Kind::Armor if !mouse.armor => 6.0,
        Kind::Cap if !mouse.cap => 4.0,
        Kind::Bag => {
            if can_bank {
                7.0
            } else {
                2.0
            }
        }
        Kind::Frontier => 4.0,
        Kind::Enemy => {
            if mouse.armor {
                3.5
            } else {
                2.0
            }
        }
        Kind::Exit => 1.0 + coins * 15.0,
        _ => 0.0,
    };
    if gross == 0.0 {
        return None;
    }

    let age = f64::from(option.age.max(0));
    let freshness = match option.kind {
        Kind::Exit | Kind::Frontier => 1.0,
        Kind::Enemy => 1.0 / (1.0 + 0.9 * age),
        _ => 1.0 / (1.0 + 0.2 * age),
    };
    let reward = gross * freshness / (1.0 + 0.3 * f64::from(turns - 1));
    let vulnerability = 1.0 + f64::from(100 - mouse.hp.min(100)) / 100.0;
    let loss_cost = option.risk.clamp(0.0, 1.0) * (reward + coins * 3.0 + 4.0 * vulnerability);
    Some((reward - loss_cost, loss_cost))
}

fn coordination(
    a: Candidate,
    a_path: &OptionPath,
    b: Candidate,
    b_path: &OptionPath,
    reach: i32,
    separation: i32,
) -> f64 {
    let arrival_gap = a_path.turns.max(1).abs_diff(b_path.turns.max(1));
    let target_gap = distance(a_path.target, b_path.target);
    if arrival_gap > 1 || target_gap > reach {
        return 0.0;
    }
    let closeness = 1.0 / (1.0 + f64::from(separation + target_gap) / f64::from(reach));
    // Estimated benefit of staying close enough to respond to threats on either route.
    let cover = 0.25
        * (a.loss_cost * (1.0 - a_path.risk.clamp(0.0, 1.0))
            + b.loss_cost * (1.0 - b_path.risk.clamp(0.0, 1.0)));
    let alignment = match (a_path.kind, b_path.kind) {
        (Kind::Exit, Kind::Exit) => 0.5,
        (Kind::Enemy, Kind::Enemy) if a_path.target == b_path.target => 0.75,
        (Kind::Enemy, Kind::Enemy) => 0.0,
        (Kind::Enemy, _) | (_, Kind::Enemy) => 0.5,
        _ => 0.25,
    };
    (cover + alignment) * closeness / (1.0 + f64::from(arrival_gap))
}

fn exclusive(option: &OptionPath) -> bool {
    !matches!(option.kind, Kind::Enemy | Kind::Exit)
}

fn available(option: &OptionPath, claimed: &HashSet<Pos>) -> bool {
    !exclusive(option) || !claimed.contains(&option.target)
}

fn assign(
    s: &State,
    candidate: Candidate,
    plan: &mut Plan,
    assigned: &mut [bool],
    claimed: &mut HashSet<Pos>,
) {
    let option = &s.options[candidate.index];
    assigned[option.mouse] = true;
    if exclusive(option) {
        claimed.insert(option.target);
    }
    plan.choices.push(candidate.index);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(pos: Pos) -> Mouse {
        Mouse {
            pos,
            hp: 100,
            ..Mouse::default()
        }
    }

    fn path(mouse: usize, target: Pos, kind: Kind) -> OptionPath {
        OptionPath {
            mouse,
            target,
            kind,
            amount: 1,
            turns: 1,
            onward: 0,
            risk: 0.0,
            age: 0,
        }
    }

    #[test]
    fn pairs_change_when_mice_move_apart() {
        let mut state = State {
            remaining: 20,
            mice: vec![mouse((0, 0)), mouse((1, 0)), mouse((40, 0))],
            options: vec![
                path(0, (-5, 0), Kind::Frontier),
                path(0, (3, 0), Kind::Frontier),
                path(1, (4, 0), Kind::Frontier),
                path(2, (4, 1), Kind::Frontier),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![1, 2, 3]);
        state.mice[1].pos = (40, 0);
        state.mice[2].pos = (40, 1);
        assert_eq!(analyze(&state).choices, vec![0, 2, 3]);
    }

    #[test]
    fn reserves_loot_and_frontier_by_coordinate_but_can_share_exit() {
        let mut state = State {
            remaining: 20,
            mice: vec![mouse((0, 0)), mouse((1, 0))],
            options: vec![
                path(0, (4, 0), Kind::Coins),
                path(1, (4, 0), Kind::Frontier),
                path(1, (3, 0), Kind::Frontier),
            ],
            ..State::default()
        };
        assert_eq!(analyze(&state).choices, vec![0, 2]);
        state.options = vec![path(0, (4, 0), Kind::Exit), path(1, (4, 0), Kind::Exit)];
        let plan = analyze(&state);
        assert_eq!(plan.choices, vec![0, 1]);
        assert!(plan.utility > 2.0);
    }

    #[test]
    fn coordinated_attack_can_share_enemy_and_improve_utility() {
        let mut state = State {
            remaining: 20,
            mice: vec![mouse((0, 0)), mouse((1, 0))],
            options: vec![path(0, (4, 0), Kind::Enemy), path(1, (4, 0), Kind::Enemy)],
            ..State::default()
        };
        let plan = analyze(&state);
        assert_eq!(plan.choices, vec![0, 1]);
        assert!(plan.utility > 4.0);
        state.options[1].turns = 3;
        assert!(analyze(&state).utility < 4.0);
    }

    #[test]
    fn banks_coins_when_there_is_no_time_to_bank_more() {
        let mut carrier = mouse((0, 0));
        carrier.coins = 1;
        let mut state = State {
            remaining: 1,
            mice: vec![carrier],
            options: vec![
                path(0, (4, 0), Kind::Coins),
                path(0, (2, 0), Kind::Exit),
                path(9, (2, 0), Kind::Exit),
            ],
            ..State::default()
        };
        state.options[0].amount = 4;
        state.options[0].onward = 1;
        assert_eq!(analyze(&state).choices, vec![1]);
        state.remaining = 0;
        assert!(analyze(&state).choices.is_empty());
    }
}
