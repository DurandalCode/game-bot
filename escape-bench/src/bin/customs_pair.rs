//! Offline paired comparison. Policies only receive Arena observations.
use escape_bench::{
    api::Arena,
    engine::{TeamCmd, World},
    map::generate,
    model::Rng,
    navigator::{
        tactics::{Customs, HitAndLoot},
        Navigator,
    },
    obs::observe,
    opportunist,
    params::Params,
};
use serde::Serialize;
use std::cmp::Reverse;

const GENES: [i32; 6] = [4, 1, 10, 3, 0, 6];
type Policy = Box<dyn FnMut(&Arena, u32) -> TeamCmd>;

fn navigator() -> Policy {
    let mut nav = Navigator::default();
    Box::new(move |a, remaining| nav.decide_variant(a, GENES, remaining, 2))
}

fn policies(seat: usize, treatment: bool) -> Vec<Policy> {
    let player = if treatment {
        let mut customs = Customs::default();
        Box::new(move |a: &Arena, remaining| customs.decide(a, remaining)) as Policy
    } else {
        navigator()
    };
    let mut hit = HitAndLoot::default();
    let mut raider = opportunist::Policy::default();
    let mut policies = vec![
        navigator(),
        Box::new(move |a, remaining| hit.decide(a, remaining)),
        navigator(),
        Box::new(move |a, remaining| raider.decide(a, remaining)),
        navigator(),
        navigator(),
    ];
    policies.insert(seat, player);
    policies
}

fn setup(seed: u64, cooldown: u32) -> World {
    let p = Params {
        dash_cooldown: cooldown,
        ..Params::default()
    };
    let g = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p, g.grid, seed ^ 42341, format!("customs-{seed}"));
    w.coins.extend(g.coins);
    w.cheese.extend(g.cheese);
    w.traps = g.traps;
    w.balls = g.balls;
    for (pos, item) in g.items {
        w.items.entry(pos).or_insert([0; 4])[item.idx()] += 1;
    }
    for i in 0..7 {
        let name = format!("t{i}");
        let team = w.add_team(&name, &name);
        if !w.spawn(team) {
            w.teams[team].respawn_at = Some(0);
        }
    }
    w.refresh_vision();
    w
}

#[derive(Default, Serialize)]
struct Results {
    score: i64,
    place: usize,
    delivered_coins: u32,
    kills: u32,
    losses: u32,
    active_mouse_turns: usize,
    attempts: u32,
    damaging_dashes: u32,
    credited_interceptions: u32,
    interceptions_with_pickup: u32,
}

fn play(mut w: World, seat: usize, treatment: bool) -> Results {
    let mut result = Results::default();
    let mut policies = policies(seat, treatment);
    while w.turn < w.p.turns {
        let mut attempted = Vec::new();
        let cmds: Vec<_> = policies
            .iter_mut()
            .enumerate()
            .map(|(i, policy)| {
                let a = observe(&w, i);
                let cmd = policy(&a, w.p.turns - w.turn);
                if i == seat {
                    result.active_mouse_turns += a.mice.len();
                    for order in &cmd.mice {
                        if let Some(target) = &order.target {
                            attempted.push((order.id.clone(), target.clone()));
                        }
                    }
                }
                Some(cmd)
            })
            .collect();
        let first_event = w.events.len();
        w.step(&cmds);
        let events = &w.events[first_event..];
        for (attacker, target) in attempted {
            result.attempts += 1;
            let Some(hit) = events
                .iter()
                .find(|e| e.kind == "hit" && e.team == seat && e.mouse == attacker && e.value > 0)
            else {
                continue;
            };
            result.damaging_dashes += 1;
            if events.iter().any(|e| {
                e.kind == "death" && e.mouse == target && e.pos == hit.pos && e.value == seat as i64
            }) {
                result.credited_interceptions += 1;
                // The policy sends an empty collector. Positive end-of-turn cargo
                // at the drop cell proves pickup, though bags can coalesce.
                if w.on_map(seat)
                    .any(|i| w.mice[i].pos == hit.pos && w.mice[i].coins > 0)
                {
                    result.interceptions_with_pickup += 1;
                }
            }
        }
    }
    w.finish();
    let rank = |i: usize| {
        let t = &w.teams[i];
        (t.score, t.kills, Reverse(t.lost), Reverse(t.distance))
    };
    result.place = 1 + (0..w.teams.len()).filter(|&i| rank(i) > rank(seat)).count();
    let t = &w.teams[seat];
    result.score = t.score;
    result.delivered_coins = t.coins_delivered;
    result.kills = t.kills;
    result.losses = t.lost;
    result
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 3, "usage: customs_pair SEED SEAT COOLDOWN");
    let seed = args[0].parse().unwrap();
    let seat = args[1].parse().unwrap();
    let cooldown = args[2].parse().unwrap();
    assert!(seat < 7 && matches!(cooldown, 2 | 4));
    let w = setup(seed, cooldown);
    let baseline = play(w.clone(), seat, false);
    let customs = play(w, seat, true);
    println!(
        "{}",
        serde_json::json!({
            "seed": seed,
            "seat": seat,
            "cooldown": cooldown,
            "baseline": baseline,
            "customs": customs,
        })
    );
}
