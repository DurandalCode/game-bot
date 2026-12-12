//! Bounty: an ambush at the exit.
//!
//! Every team carries its coins to the same cell, and a visible enemy shows its
//! exact cargo. Dashes resolve before normal movement, so an enemy standing
//! within dash range of the exit at the start of a turn is hit before it can
//! evacuate. A mouse killed by hits drops everything in a bag on its cell, and
//! that bag lies right next to the exit.
//!
//! Roles once the exit is known: up to HUNTERS mice (the ones with the least
//! cargo) loiter near the exit and strike enemies by value (cargo first), two
//! hunters on one target when possible so a single turn can kill; they pick up
//! bags and leave together with the gatherers. Everyone else runs Tempo.
//! Before the exit is known everybody explores (Tempo's exploration).
use crate::tempo::{self, alive, exit_known, exit_of, COIN};
use escape_strategy::{Kind, Plan, State};
use std::collections::{HashMap, HashSet};

pub const HUNTERS: usize = 3;
/// A hunter counts as on post when the exit is this many turns away or less.
pub const POST: i32 = 1;
/// Stop hunting when the round is about to end.
pub const LAST_CALL: i32 = 25;

pub fn analyze(s: &State) -> Plan {
    let living: Vec<usize> = (0..s.mice.len()).filter(|&i| alive(&s.mice[i])).collect();
    if living.is_empty() || s.remaining <= 0 {
        return Plan::default();
    }
    if !exit_known(s) {
        return tempo::analyze(s);
    }
    // Hunters: emptiest pockets, healthiest first. Keep one gatherer at least.
    let mut order = living.clone();
    order.sort_by_key(|&i| (s.mice[i].coins, -s.mice[i].hp, i));
    let n = HUNTERS.min(living.len().saturating_sub(1));
    let mut hunters: Vec<usize> = order
        .into_iter()
        .filter(|&i| s.mice[i].hp > 40 && s.mice[i].coins < s.mice[i].capacity())
        .take(n)
        .collect();
    let hunting = s.remaining > LAST_CALL;
    if !hunting {
        hunters.clear();
    }
    let gatherers: Vec<usize> = living.iter().copied().filter(|i| !hunters.contains(i)).collect();

    let mut plan = Plan::default();
    let mut busy: HashSet<usize> = HashSet::new();
    let mut reserved: HashSet<(i32, i32)> = HashSet::new();

    // 1. Strikes. Any mouse may take a ready dash on a loaded enemy; hunters
    //    also take dashes on empty ones (a kill is still a point).
    let mut strikes: Vec<(f64, usize, usize)> = vec![];
    for (k, o) in s.options.iter().enumerate() {
        if o.kind != Kind::Enemy || o.age != 0 {
            continue;
        }
        let m = &s.mice[o.mouse];
        if !alive(m) {
            continue;
        }
        let hunter = hunters.contains(&o.mouse);
        let dash = o.turns <= 1;
        let cargo = f64::from(o.amount.max(0));
        // a gatherer with cargo only fights when the prize clearly outweighs it
        if !hunter && (!dash || cargo < 2.0 || m.coins > 2) {
            continue;
        }
        if hunter && !dash && o.turns > 3 {
            continue;
        }
        let prize = COIN * cargo + 1.0;
        let exposure = COIN * f64::from(m.coins) + 1.0 + if m.armor { 0.0 } else { 8.0 };
        let v = prize * (1.0 - o.risk) - o.risk * exposure + if dash { 5.0 } else { 0.0 }
            - 2.0 * f64::from(o.turns);
        if v > 0.0 {
            strikes.push((v, o.mouse, k));
        }
    }
    strikes.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
    // Focus fire: at most two strikers per enemy; a second striker gets a bonus.
    let mut per_target: HashMap<(i32, i32), u32> = HashMap::new();
    for (_, i, k) in strikes {
        if busy.contains(&i) {
            continue;
        }
        let t = s.options[k].target;
        let c = per_target.entry(t).or_insert(0);
        if *c >= 2 {
            continue;
        }
        *c += 1;
        busy.insert(i);
        plan.choices.push(k);
    }

    // 2. Bags near the exit belong to the nearest free hunter (else anyone free).
    let mut bags: Vec<(i32, usize, usize)> = s
        .options
        .iter()
        .enumerate()
        .filter(|(_, o)| o.kind == Kind::Bag && !busy.contains(&o.mouse))
        .filter(|(_, o)| {
            let m = &s.mice[o.mouse];
            alive(m) && m.coins < m.capacity() && o.turns + o.onward + 1 < s.remaining
        })
        .map(|(k, o)| (o.turns + if hunters.contains(&o.mouse) { 0 } else { 3 }, o.mouse, k))
        .filter(|&(t, _, _)| t <= 6)
        .collect();
    bags.sort();
    for (_, i, k) in bags {
        let t = s.options[k].target;
        if busy.contains(&i) || reserved.contains(&t) {
            continue;
        }
        busy.insert(i);
        reserved.insert(t);
        plan.choices.push(k);
    }

    // 3. Gatherers: makespan-aware collection, minus busy mice.
    let free_gatherers: Vec<usize> = gatherers.iter().copied().filter(|i| !busy.contains(i)).collect();
    let g = tempo::gather(s, &free_gatherers, &mut reserved);
    // When will the gatherers be done? Hunters leave with them.
    let gather_span = g
        .choices
        .iter()
        .map(|&k| s.options[k].turns + s.options[k].onward)
        .max()
        .unwrap_or(0);
    plan.choices.extend(g.choices);

    // 4. Idle hunters: get on post near the exit, then wait (no order = wait).
    for &i in &hunters {
        if busy.contains(&i) {
            continue;
        }
        let Some((exit_k, exit_o)) = exit_of(s, i) else { continue };
        let m = &s.mice[i];
        // Squad is done gathering (or the hunter is full): leave with them.
        let leave = gather_span <= exit_o.turns
            || m.coins >= m.capacity()
            || exit_o.turns + 2 >= s.remaining - LAST_CALL;
        if leave {
            plan.choices.push(exit_k);
            continue;
        }
        if exit_o.turns <= POST {
            continue; // on post: wait and watch
        }
        // Move toward the post along any option that lands close to the exit,
        // preferring loot on the way.
        let step = s
            .options
            .iter()
            .enumerate()
            .filter(|(_, o)| o.mouse == i && o.kind != Kind::Exit && o.kind != Kind::Enemy)
            .filter(|(_, o)| !reserved.contains(&o.target) && o.onward <= POST + 1)
            .min_by_key(|(_, o)| (o.turns, -o.amount));
        match step {
            Some((k, o)) => {
                reserved.insert(o.target);
                plan.choices.push(k);
            }
            // nothing lands near the exit yet: walk toward it, but this would
            // evacuate on arrival, so only when it is still far
            None if exit_o.turns > POST + 1 => plan.choices.push(exit_k),
            None => {}
        }
    }
    plan.utility = plan.choices.len() as f64;
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use escape_strategy::{Mouse, OptionPath};
    fn mouse(id: &str, coins: i32) -> Mouse {
        Mouse { id: id.into(), hp: 100, coins, ..Default::default() }
    }
    fn opt(mouse: usize, target: (i32, i32), kind: Kind, amount: i32, turns: i32, onward: i32) -> OptionPath {
        OptionPath { mouse, target, kind, amount, turns, onward, risk: 0.0, age: 0 }
    }

    #[test]
    fn two_hunters_focus_the_loaded_enemy() {
        let mut mice: Vec<_> = (0..5).map(|i| mouse(&i.to_string(), 0)).collect();
        mice[4].coins = 4;
        let mut options = vec![];
        for i in 0..5 {
            options.push(opt(i, (0, 0), Kind::Exit, 1, 1, 0));
        }
        // enemy with 5 coins dashable by mice 0,1,2; an empty one by mouse 3
        for i in 0..3 {
            options.push(opt(i, (3, 3), Kind::Enemy, 5, 1, 1));
        }
        options.push(opt(3, (7, 7), Kind::Enemy, 0, 1, 1));
        let s = State { turn: 300, remaining: 500, score: 100, mice, options };
        let p = analyze(&s);
        let on_loaded = p.choices.iter().filter(|&&k| s.options[k].target == (3, 3)).count();
        assert_eq!(on_loaded, 2);
    }

    #[test]
    fn explores_like_tempo_without_exit() {
        let s = State {
            turn: 1,
            remaining: 800,
            score: 0,
            mice: vec![mouse("a", 0)],
            options: vec![opt(0, (5, 0), Kind::Frontier, 30, 2, 9)],
        };
        assert_eq!(analyze(&s).choices, vec![0]);
    }
}
