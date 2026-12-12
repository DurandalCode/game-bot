//! claude-league TURNS FIRST_SEED MAPS [ROTATIONS]
//! Every map is played ROTATIONS times with the start order shifted, so each
//! policy gets different spawn slots on the same map. All of
//! escape_strategy::ANALYZERS plus Claude's analyzers play together; each team
//! gets only its own Arena through the layer (no true map).
use escape_claude::{
    adapter::{command, Session},
    engine::World,
    map::generate,
    model::Rng,
    obs::observe,
    params::Params,
    CLAUDE,
};
use escape_strategy::{layer::WorldModel, Analyzer, ANALYZERS};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let turns = args.first().map_or(900, |s| s.parse::<u32>().unwrap());
    let start = args.get(1).map_or(1, |s| s.parse::<u64>().unwrap());
    let maps = args.get(2).map_or(1, |s| s.parse::<u64>().unwrap());
    let rots = args.get(3).map_or(1, |s| s.parse::<usize>().unwrap());
    // probe: every team gets the same exit finder (frontier scouting + 3x3 plaza probes)
    let probing = args.get(4).is_some_and(|s| s == "probe");
    let p = Params { turns, ..Default::default() };
    let base: Vec<(&str, Analyzer)> = ANALYZERS.iter().chain(CLAUDE.iter()).copied().collect();
    let n = base.len();
    println!("seed,rot,policy,score,coins,evacuated,lost,kills,rank");
    let mut total: BTreeMap<&str, (i64, u32, u32, u32, u32, u32)> = BTreeMap::new();
    for seed in start..start + maps {
        for r in 0..rots {
            let mut roster = base.clone();
            roster.rotate_left((r * n / rots.max(1)) % n);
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
            for (i, (name, _)) in roster.iter().enumerate() {
                let t = w.add_team(&format!("team-{i}"), name);
                assert!(w.spawn(t));
                players.push((Session::default(), WorldModel::default(), escape_claude::probe::Probe::default()));
            }
            w.refresh_vision();
            while w.turn < p.turns {
                let mut cmds = vec![];
                for (i, (session, world, probe)) in players.iter_mut().enumerate() {
                    let a = observe(&w, i);
                    let frame = session.frame(&a, (p.turns - w.turn) as i32, w.teams[i].score as i32);
                    let d = world
                        .step(frame, |s| {
                            let plan = roster[i].1(s);
                            if probing { escape_claude::adapter::scout(s, plan) } else { plan }
                        })
                        .unwrap();
                    let mut cmd = command(d.orders);
                    if probing && world.exit().is_none() {
                        probe.apply(&a, &mut cmd);
                    }
                    cmds.push(Some(cmd));
                }
                w.step(&cmds);
            }
            w.finish();
            let mut scores: Vec<i64> = w.teams.iter().map(|t| t.score).collect();
            scores.sort_unstable_by(|a, b| b.cmp(a));
            for t in &w.teams {
                let rank = scores.iter().position(|&s| s == t.score).unwrap() + 1;
                println!(
                    "{seed},{r},{},{},{},{},{},{},{rank}",
                    t.name, t.score, t.coins_delivered, t.evacuated, t.lost, t.kills
                );
                let e = total.entry(roster.iter().find(|x| x.0 == t.name).unwrap().0).or_default();
                e.0 += t.score;
                e.1 += t.coins_delivered;
                e.2 += t.lost;
                e.3 += t.kills;
                e.4 += rank as u32;
                e.5 += 1;
            }
        }
    }
    eprintln!("policy        games  avg_score  avg_coins  avg_lost  avg_kills  avg_rank");
    let mut rows: Vec<_> = total.into_iter().collect();
    rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for (name, (s, c, l, k, r, g)) in rows {
        let g = g as f64;
        eprintln!(
            "{name:<12} {g:>6} {:>10.1} {:>10.1} {:>9.2} {:>10.2} {:>9.2}",
            s as f64 / g,
            c as f64 / g,
            l as f64 / g,
            k as f64 / g,
            r as f64 / g
        );
    }
}
