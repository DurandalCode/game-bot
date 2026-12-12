//! Tempo: plan the whole expedition as one trip.
//!
//! The squad only respawns after its last mouse has left the map, so what an
//! expedition costs is its makespan: the finish turn of the slowest mouse.
//! A mouse that would finish before that anyway has slack and may collect for
//! free; anything that pushes the makespan out is charged at the squad's point
//! rate (points per turn the team is earning). Decisions are re-made every turn
//! from fresh options, so the greedy one-step assignment chains naturally.
//!
//! Before the exit is known the squad spreads out over distinct frontiers and
//! only takes loot that is almost on the way.
use escape_strategy::{Kind, Mouse, OptionPath, Plan, State};
use std::collections::HashSet;

pub const COIN: f64 = 15.0;
/// Prior point rate of a fresh squad, points per turn (10 mice, a few coins,
/// trips of ~80 turns). Replaced by the observed rate once the team scores.
pub const PRIOR_RATE: f64 = 4.0;
/// Points per newly visible cell when scouting for loot with a known exit.
pub const FRONTIER_POINTS: f64 = 0.25;

pub fn analyze(s: &State) -> Plan {
    let all: Vec<usize> = (0..s.mice.len()).collect();
    gather(s, &all, &mut HashSet::new())
}

/// Squad point rate used to price extra makespan.
pub fn rate(s: &State) -> f64 {
    let seen = f64::from(s.score) / f64::from(s.turn.max(1));
    seen.max(PRIOR_RATE)
}

pub fn alive(m: &Mouse) -> bool {
    m.hp > 0
}

pub fn exit_of(s: &State, mouse: usize) -> Option<(usize, &OptionPath)> {
    s.options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.mouse == mouse && o.kind == Kind::Exit)
        .min_by_key(|(_, o)| o.turns)
}

pub fn exit_known(s: &State) -> bool {
    s.options.iter().any(|o| o.kind == Kind::Exit)
}

/// Points a mouse gains by ending its move on this option's target, before
/// time and risk. Coins only count if they can still be banked.
pub fn gain(m: &Mouse, o: &OptionPath, s: &State) -> f64 {
    let room = (m.capacity() - m.coins).max(0);
    let turns_left = s.remaining - o.turns;
    let can_bank = o.onward < turns_left;
    match o.kind {
        Kind::Coins if can_bank => COIN * f64::from(o.amount.min(room)),
        // a bag of a fallen mouse: contents hidden, assume a couple of coins
        Kind::Bag if can_bank && room > 0 => COIN * 2.0_f64.min(f64::from(room)),
        Kind::Cheese if m.cheese < 2 => 4.0,
        // boots make every later route ~30% shorter, a belt adds two coin slots
        Kind::Boots if !m.boots && s.remaining > 120 => 25.0,
        Kind::Belt if !m.belt && room <= 2 && can_bank => 20.0,
        Kind::Armor if !m.armor => 6.0,
        Kind::Cap if !m.cap => 6.0,
        // new view while the exit is known: chance to spot coins worth taking
        Kind::Frontier if can_bank && room > 0 => FRONTIER_POINTS * f64::from(o.amount),
        _ => 0.0,
    }
}

/// Assign options to the mice in `squad` with makespan-aware greedy selection.
/// `reserved` holds loot coordinates already taken by another role.
pub fn gather(s: &State, squad: &[usize], reserved: &mut HashSet<(i32, i32)>) -> Plan {
    let mut plan = Plan::default();
    if s.remaining <= 0 {
        return plan;
    }
    let squad: Vec<usize> = squad.iter().copied().filter(|&i| alive(&s.mice[i])).collect();
    if squad.is_empty() {
        return plan;
    }
    if !exit_known(s) {
        return explore(s, &squad, reserved);
    }
    let rho = rate(s);
    // Baseline finish of each mouse = straight home.
    let home: Vec<Option<(usize, i32)>> = squad
        .iter()
        .map(|&i| exit_of(s, i).map(|(k, o)| (k, o.turns)))
        .collect();
    let mut finish: Vec<i32> = home
        .iter()
        .map(|h| h.map_or(s.remaining, |(_, t)| t))
        .collect();
    let mut choice: Vec<Option<usize>> = vec![None; squad.len()];
    // Mice that must leave now: full, or the round ends before a detour pays.
    let mut locked = vec![false; squad.len()];
    for (j, &i) in squad.iter().enumerate() {
        let m = &s.mice[i];
        if let Some((k, t)) = home[j] {
            let full = m.coins >= m.capacity();
            let late = t + 2 >= s.remaining;
            let fragile = m.hp <= 30 && m.coins > 0;
            if full || late || fragile {
                choice[j] = Some(k);
                locked[j] = true;
            }
        }
    }
    // Greedy improvement rounds: give each round's best detour to its mouse.
    loop {
        let makespan = *finish.iter().max().unwrap_or(&0);
        let mut best: Option<(f64, usize, usize, i32)> = None;
        for (j, &i) in squad.iter().enumerate() {
            if locked[j] || choice[j].is_some_and(|k| s.options[k].kind != Kind::Exit) {
                continue;
            }
            let m = &s.mice[i];
            for (k, o) in s.options.iter().enumerate() {
                if o.mouse != i || o.kind == Kind::Exit || o.kind == Kind::Enemy {
                    continue;
                }
                if reserved.contains(&o.target) {
                    continue;
                }
                let g = gain(m, o, s);
                if g <= 0.0 {
                    continue;
                }
                let f = o.turns + o.onward;
                if f + 1 >= s.remaining {
                    continue;
                }
                // other mice's makespan if this one changes its finish
                let others = finish
                    .iter()
                    .enumerate()
                    .filter(|&(x, _)| x != j)
                    .map(|(_, &v)| v)
                    .max()
                    .unwrap_or(0);
                let new_span = others.max(f);
                let extra = (new_span - makespan).max(0) as f64;
                let at_stake = COIN * f64::from(m.coins) + 1.0;
                let value = g * (1.0 - o.risk) - o.risk * at_stake - rho * extra
                    // tie-break toward short legs so plans stay robust to replans
                    - 0.05 * f64::from(o.turns);
                if value > 0.0 && best.as_ref().is_none_or(|b| value > b.0) {
                    best = Some((value, j, k, f));
                }
            }
        }
        let Some((_, j, k, f)) = best else { break };
        reserved.insert(s.options[k].target);
        choice[j] = Some(k);
        finish[j] = f;
    }
    // Everyone else goes home: an idle mouse only stretches the makespan.
    for (j, c) in choice.iter_mut().enumerate() {
        if c.is_none() {
            *c = home[j].map(|(k, _)| k);
        }
    }
    plan.choices = choice.into_iter().flatten().collect();
    plan.utility = plan.choices.len() as f64;
    plan
}

/// Exit unknown: one frontier per mouse, maximise new view per turn, grab loot
/// that costs at most one extra turn.
fn explore(s: &State, squad: &[usize], reserved: &mut HashSet<(i32, i32)>) -> Plan {
    let mut plan = Plan::default();
    // Assign globally best (mouse, option) pairs first so scouts fan out.
    let mut cand: Vec<(f64, usize, usize)> = vec![];
    for &i in squad {
        let m = &s.mice[i];
        for (k, o) in s.options.iter().enumerate() {
            if o.mouse != i {
                continue;
            }
            let t = f64::from(o.turns.max(1));
            let v = match o.kind {
                Kind::Frontier => f64::from(o.amount) / t,
                Kind::Coins | Kind::Bag | Kind::Boots | Kind::Belt | Kind::Cheese
                | Kind::Armor | Kind::Cap
                    if o.turns <= 2 =>
                {
                    // a cell of view is worth ~1 point; loot nearby is worth its points
                    gain(m, o, s) / t
                }
                _ => 0.0,
            };
            let v = v * (1.0 - o.risk);
            if v > 0.0 {
                cand.push((v, i, k));
            }
        }
    }
    cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
    let mut used = HashSet::new();
    for (_, i, k) in cand {
        let o = &s.options[k];
        if used.contains(&i) || reserved.contains(&o.target) {
            continue;
        }
        used.insert(i);
        reserved.insert(o.target);
        plan.choices.push(k);
    }
    plan.utility = plan.choices.len() as f64;
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mouse(id: &str, coins: i32) -> Mouse {
        Mouse { id: id.into(), hp: 100, coins, ..Default::default() }
    }
    fn opt(mouse: usize, target: (i32, i32), kind: Kind, amount: i32, turns: i32, onward: i32) -> OptionPath {
        OptionPath { mouse, target, kind, amount, turns, onward, risk: 0.0, age: 0 }
    }

    #[test]
    fn slack_mouse_collects_while_slow_one_goes_home() {
        // mouse 0 is far from the exit (10 turns); mouse 1 is close (2 turns).
        let s = State {
            turn: 100,
            remaining: 500,
            score: 400,
            mice: vec![mouse("a", 3), mouse("b", 0)],
            options: vec![
                opt(0, (0, 0), Kind::Exit, 1, 10, 0),
                opt(1, (0, 0), Kind::Exit, 1, 2, 0),
                // detour for b finishing at turn 8 < makespan 10: free
                opt(1, (5, 5), Kind::Coins, 2, 4, 4),
                // detour for a that adds 20 turns of makespan for 1 coin: refused
                opt(0, (9, 9), Kind::Coins, 1, 15, 15),
            ],
        };
        let p = analyze(&s);
        assert!(p.choices.contains(&0));
        assert!(p.choices.contains(&2));
        assert!(!p.choices.contains(&3));
    }

    #[test]
    fn full_mouse_leaves_and_no_detour_past_round_end() {
        let s = State {
            turn: 880,
            remaining: 20,
            score: 0,
            mice: vec![mouse("a", 5), mouse("b", 0)],
            options: vec![
                opt(0, (0, 0), Kind::Exit, 1, 3, 0),
                opt(0, (1, 1), Kind::Coins, 5, 1, 3),
                opt(1, (0, 0), Kind::Exit, 1, 5, 0),
                opt(1, (2, 2), Kind::Coins, 5, 10, 12),
            ],
        };
        let p = analyze(&s);
        assert_eq!(p.choices, vec![0, 2]);
    }

    #[test]
    fn explores_distinct_frontiers_without_exit() {
        let s = State {
            turn: 3,
            remaining: 800,
            score: 0,
            mice: vec![mouse("a", 0), mouse("b", 0)],
            options: vec![
                opt(0, (5, 0), Kind::Frontier, 30, 2, 9),
                opt(1, (5, 0), Kind::Frontier, 30, 2, 9),
                opt(1, (0, 5), Kind::Frontier, 20, 2, 9),
            ],
        };
        let p = analyze(&s);
        assert_eq!(p.choices.len(), 2);
        let targets: HashSet<_> = p.choices.iter().map(|&k| s.options[k].target).collect();
        assert_eq!(targets.len(), 2);
    }
}
