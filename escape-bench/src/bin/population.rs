//! One budgeted full game; JSON to stdout. Only the match referee sees World.
use escape_bench::{
    adapter::{command, Session},
    api::{Arena, MouseCmd},
    engine::{TeamCmd, World},
    expedition::{Expedition, Profile},
    map::generate,
    model::Rng,
    navigator::Navigator,
    obs::observe,
    params::Params,
};
use escape_strategy::{layer::WorldModel, pairs};
use serde_json::json;
use std::time::Instant;
fn quant(mut t: Vec<u64>) -> [u64; 4] {
    if t.is_empty() {
        return [0; 4];
    }
    t.sort_unstable();
    [
        t.iter().sum::<u64>() / t.len() as u64,
        t[(t.len() - 1) / 2],
        t[(t.len() * 95).div_ceil(100) - 1],
        t[(t.len() * 99).div_ceil(100) - 1],
    ]
}
type Alternative = Box<dyn FnMut(&Arena, u32, i64) -> TeamCmd>;
fn alternative(name: &str) -> Alternative {
    macro_rules! policy {
        ($t:ty) => {{
            let mut p = <$t>::default();
            Box::new(move |a: &Arena, n: u32, _: i64| p.decide(a, n)) as Alternative
        }};
    }
    match name {
        "v2" => {
            let mut p = Navigator::default();
            Box::new(move |a, n, _| p.decide_variant(a, [4, 1, 10, 3, 0, 6], n, 2))
        }
        "courier-trail" => policy!(escape_bench::navigator::tactics::CourierTrail),
        "exit-queue" => policy!(escape_bench::navigator::tactics::ExitQueue),
        "hit-and-loot" => policy!(escape_bench::navigator::tactics::HitAndLoot),
        "score-risk" => {
            let mut p = escape_bench::navigator::tactics::ScoreRisk::default();
            Box::new(move |a, n, score| p.decide(a, n, score))
        }
        "customs" => policy!(escape_bench::navigator::tactics::Customs),
        "teleport-scout" => policy!(escape_bench::navigator::tactics::TeleportScout),
        "relay" => policy!(escape_bench::relay::Policy),
        "pack" => policy!(escape_bench::pack::Patrol),
        "surveyor" => policy!(escape_bench::surveyor::Policy),
        "adaptive" => policy!(escape_bench::adaptive::Policy),
        "opportunist" => policy!(escape_bench::opportunist::Policy),
        _ => panic!("unknown policy {name}"),
    }
}
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert!(matches!(args.len(), 6 | 7));
    let named = args.len() == 7;
    let params = if named { &args[2..2] } else { &args[2..] };
    let seed: u64 = args[0].parse().unwrap();
    let rot: usize = args[1].parse().unwrap();
    let configs: Vec<Profile> = params
        .iter()
        .map(|s| {
            s.split('@')
                .next()
                .unwrap()
                .split(',')
                .map(|x| x.parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        })
        .collect();
    let variants: Vec<u8> = params
        .iter()
        .map(|s| s.split_once('@').map_or(0, |(_, v)| v.parse().unwrap()))
        .collect();
    assert!(variants.iter().all(|v| *v <= 4));
    let p = Params::default();
    let wall = Instant::now();
    let g = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p.clone(), g.grid, seed ^ 42341, format!("ga-{seed}"));
    w.coins.extend(g.coins);
    w.cheese.extend(g.cheese);
    w.traps = g.traps;
    w.balls = g.balls;
    for (q, it) in g.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1;
    }
    let mut players = vec![];
    let mut names = vec![];
    let mut alternatives: Vec<Option<Alternative>> = Vec::new();
    for i in 0..7 {
        let id = if i < 5 { (i + rot) % 5 } else { i };
        let name = match id {
            0..=4 if named => args[id + 2].clone(),
            4 => "free-scout".into(),
            5 => "pairs".into(),
            6 => "raider".into(),
            _ => args[id + 2].clone(),
        };
        alternatives.push((named && id < 5).then(|| alternative(&name)));
        names.push(name.clone());
        let t = w.add_team(&format!("t{i}"), &name);
        if !w.spawn(t) {
            w.teams[t].respawn_at = Some(0);
        }
        players.push((
            id,
            Session::default(),
            WorldModel::default(),
            Expedition::default(),
            Navigator::default(),
            [None; 4],
            0usize,
            Vec::<u64>::new(),
            0u32,
        ));
    }
    w.refresh_vision();
    let mut ticks = vec![];
    let mut judge = vec![];
    let mut obs_us = vec![];
    while w.turn < p.turns {
        let tick = Instant::now();
        let mut cmds = vec![];
        let mut obs_time = 0;
        for (i, (id, sess, wm, ex, nav, events, _, decisions, live_frames)) in
            players.iter_mut().enumerate()
        {
            let tm = Instant::now();
            let a = observe(&w, i);
            obs_time += tm.elapsed().as_micros() as u64;
            let center = [w.grid.center.0, w.grid.center.1]; // telemetry only
            if events[0].is_none() && a.cells.contains(&center) {
                events[0] = Some(w.turn);
            }
            if events[1].is_none()
                && a.mice.iter().any(|m| {
                    m.position[0].abs_diff(center[0]) + m.position[1].abs_diff(center[1]) <= 5
                })
            {
                events[1] = Some(w.turn);
            }
            let tm = Instant::now();
            let rem = p.turns - w.turn;
            let mut c = match *id {
                0..=4 if named => alternatives[i].as_mut().unwrap()(&a, rem, w.teams[i].score),
                0..=3 => nav.decide_variant(&a, configs[*id], rem, variants[*id]),
                4 => ex.decide(&a, [0, 60, 16, 3, 18, 0], rem),
                5 => {
                    let f = sess.frame(&a, rem as i32, w.teams[i].score as i32);
                    command(wm.step(f, pairs::analyze).unwrap().orders)
                }
                _ => ex.decide(&a, [2, 55, 7, 3, 10, 0], rem),
            };
            if !named && *id < 4 && events[3].is_none() && nav.probe_position() == Some(center) {
                events[3] = Some(w.turn);
            }
            if *id == 6 {
                raid(&a, &mut c);
            }
            let us = tm.elapsed().as_micros() as u64;
            if !a.mice.is_empty() {
                *live_frames += 1;
                decisions.push(us);
            }
            cmds.push(Some(c));
        }
        obs_us.push(obs_time);
        let tm = Instant::now();
        w.step(&cmds);
        judge.push(tm.elapsed().as_micros() as u64);
        for (i, t) in w.teams.iter().enumerate() {
            if t.evacuated > 0 {
                players[i].5[2].get_or_insert(w.turn - 1);
            }
            players[i].6 += t
                .last_moves
                .iter()
                .filter(|r| r.reason == "invalid")
                .count();
        }
        ticks.push(tick.elapsed().as_micros() as u64);
    }
    w.finish();
    let mut teams = vec![];
    for (i, (_, _, _, _, _, events, invalid, dc, live)) in players.into_iter().enumerate() {
        let t = &w.teams[i];
        teams.push(json!({"seat":i,"profile":names[i],"score":t.score,"coins":t.coins_delivered,"evac":t.evacuated,"losses":t.lost,"kills":t.kills,"first_seen":events[0],"first_close":events[1],"first_evac":events[2],"first_probe_on_exit":events[3],"invalid":invalid,"think_us":quant(dc),"live_frames":live}));
    }
    println!(
        "{}",
        json!({"seed":seed,"rotation":rot,"elapsed_ms":wall.elapsed().as_millis(),"turn_us":quant(ticks),"engine_us":quant(judge),"observe_us":quant(obs_us),"teams":teams})
    );
}
// Fixed opportunistic rival uses only personal sight and unobstructed straight-line dashes.
fn raid(a: &Arena, c: &mut TeamCmd) {
    for m in &a.mice {
        if m.dash_cooldown != 0 {
            continue;
        }
        let [dx, dy] = match m.facing.as_str() {
            "right" => [1, 0],
            "up" => [0, -1],
            "left" => [-1, 0],
            _ => [0, 1],
        };
        let mut path = vec![];
        for k in 1..=9 {
            let q = [m.position[0] + k * dx, m.position[1] + k * dy];
            if !a.cells.contains(&q) {
                break;
            }
            path.push(q);
            if let Some(e) = a.enemy.iter().find(|e| {
                e.position == q
                    && e.immunity_turns == 0
                    && e.seen_by.as_ref().is_some_and(|ids| ids.contains(&m.id))
            }) {
                c.mice.retain(|v| v.id != m.id);
                c.mice.push(MouseCmd {
                    id: m.id.clone(),
                    path: Some(path),
                    target: Some(e.id.clone()),
                    ..Default::default()
                });
                break;
            }
        }
    }
}
