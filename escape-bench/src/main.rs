mod probe;
use escape_bench::{
    adapter::{command, Session},
    engine::World,
    map::generate,
    model::Rng,
    obs::observe,
    params::Params,
};
use escape_strategy::{layer::WorldModel, ANALYZERS};
use std::collections::BTreeSet;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let turns = args.first().map_or(100, |s| s.parse::<u32>().unwrap());
    let start = args.get(1).map_or(1, |s| s.parse::<u64>().unwrap());
    let count = args.get(2).map_or(1, |s| s.parse::<u64>().unwrap());
    let probing = args.get(3).is_some_and(|s| s == "probe");
    let explore = probing || args.get(3).is_some_and(|s| s == "scout");
    let focus = args.get(4).map(String::as_str).unwrap_or("all");
    assert!(focus == "all" || ANALYZERS.iter().any(|(s, _)| *s == focus));
    let shift = args.get(5).map_or(0, |v| v.parse::<usize>().unwrap());
    let p = Params {
        turns,
        ..Default::default()
    };
    println!("seed,policy,score,coins,evacuated,lost,kills,distance,seen,invalid,exit_known,exit_seen,idle_turns,first_exit_seen,first_evac,first_exit_known");
    for seed in start..start + count {
        let mut roster = ANALYZERS.to_vec();
        let n = roster.len();
        roster.rotate_left(((seed as usize) % n + shift % n) % n);
        let g = generate(&p, &mut Rng::new(seed));
        let mut w = World::new(p.clone(), g.grid, seed ^ 0xA5A5, format!("local-{seed}"));
        w.coins.extend(g.coins);
        w.cheese.extend(g.cheese);
        for (q, it) in g.items {
            w.items.entry(q).or_insert([0; 4])[it.idx()] += 1;
        }
        w.traps = g.traps;
        w.balls = g.balls;
        let mut players = vec![];
        let mut milestones = vec![[None::<u32>; 3]; n];
        let mut probes: Vec<_> = (0..n).map(|_| probe::Probe::default()).collect();
        for (i, (name, _)) in roster.iter().enumerate() {
            let t = w.add_team(&format!("team-{i}"), name);
            assert!(w.spawn(t));
            players.push((
                Session::default(),
                WorldModel::default(),
                BTreeSet::new(),
                0usize,
                0usize,
            ));
        }
        w.refresh_vision();
        while w.turn < p.turns {
            let mut cmds = vec![];
            for (i, (session, world, seen, _, idle)) in players.iter_mut().enumerate() {
                let enabled = focus == "all" || roster[i].0 == focus;
                let a = observe(&w, i);
                seen.extend(a.cells.iter().copied());
                if seen.contains(&[w.grid.center.0, w.grid.center.1]) {
                    milestones[i][0].get_or_insert(w.turn);
                }
                let frame = session.frame(&a, (p.turns - w.turn) as i32, w.teams[i].score as i32);
                let d = world
                    .step(frame, |s| {
                        let plan = roster[i].1(s);
                        if enabled && explore {
                            escape_bench::adapter::scout(s, plan)
                        } else {
                            plan
                        }
                    })
                    .unwrap();
                if world.exit().is_some() {
                    milestones[i][2].get_or_insert(w.turn);
                }
                let mut cmd = command(d.orders);
                if enabled && probing && world.exit().is_none() {
                    probes[i].apply(&a, &mut cmd);
                }
                if !a.mice.is_empty() && cmd.mice.is_empty() {
                    *idle += 1;
                }
                cmds.push(Some(cmd));
            }
            w.step(&cmds);
            for (i, t) in w.teams.iter().enumerate() {
                if t.evacuated > 0 {
                    milestones[i][1].get_or_insert(w.turn - 1);
                }
                players[i].3 += t
                    .last_moves
                    .iter()
                    .filter(|r| r.reason == "invalid")
                    .count();
            }
        }
        w.finish();
        for (i, t) in w.teams.iter().enumerate() {
            let (_, world, seen, invalid, idle) = &players[i];
            let [view, evac, known] =
                milestones[i].map(|t| t.map_or_else(String::new, |v| v.to_string()));
            println!(
                "{seed},{},{},{},{},{},{},{},{},{invalid},{},{},{idle},{view},{evac},{known}",
                t.name,
                t.score,
                t.coins_delivered,
                t.evacuated,
                t.lost,
                t.kills,
                t.distance,
                seen.len(),
                world.exit().is_some(),
                seen.contains(&[w.grid.center.0, w.grid.center.1])
            );
        }
    }
}
