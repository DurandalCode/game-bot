//! Evaluate one policy against the rim crowd. The default is the Surveyor control.
//!
//! Competitors receive their own arena observation, public board dimensions and
//! remaining turns. Map generation and unobserved cell contents stay with the referee.
//!
//!   server_profile [--profile test-server] [--seed N] [--turns N]
//!                  [--crowd N] [--aggression P] [--depth N]
//!                  [--surveyors N] [--policy surveyor|courier|courier2|convoy|convoy-fast|convoy-pulse|convoy-raid|convoy-wave|convoy-switch|cartographer|caravan|economist|economist-pvp|atlas-raid|atlas-rescue|tide-cash|tide-finale|tide-weak|tide-paid|tide-bank|tide-early|tide-route|tide-supply|tide-open|tide-route310|tide-open310|tide-gate|tide-medic|tide-shelter|tide-trace|tide-window|tide-guide|tide-screen|tide-guard|tide-near|tide-freight25|tide-first|tide-rich|tide-cache|tide-stock|tide-lane|tide-march|tide-drive|tide-express|tide-clinic|tide-basket|tide-column|tide-sustain|tide-prospect|tide-topup|tide-cove|tide-haven|tide-ferry|tide-late|tide-orbit|tide-freight|tide-flow|tide-cure|tide-phase|tide-peek|tide-prism|tide-relay|tide-salvage|switch24|adaptive|customs24|customs25|customs26|customs27|customs28|customs21|rush] [--journal PATH]
//!
//! JSON to stdout. `--journal` writes the first evaluated team's frames and
//! commands in the format of the live raw journal (one GET /api/arena line
//! with the response body, one POST /api/move line per sent command), so
//! server_calibration.py measures the local and the live game the same way.
mod crowd;

use escape_bench::{
    api::{Arena, Command},
    convoy::{Convoy, Style},
    courier::Courier,
    courier2::Courier2,
    customs_v2::{CustomsV2, Variant},
    engine::{TeamCmd, World},
    hybrid::{Hybrid, Mode},
    map::generate,
    model::Rng,
    obs::observe,
    params::Params,
    surveyor,
};
use serde_json::json;
use std::io::Write;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut profile = "test-server".to_string();
    let (mut seed, mut turns, mut crowd_n, mut aggression, mut depth, mut surveyors) = (1u64, None, 100usize, 0.3f64, 30u32, 1usize);
    let mut policy_name = String::from("surveyor");
    let mut journal: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--policy" => policy_name = v,
            "--profile" => profile = v,
            "--seed" => seed = v.parse().expect("seed"),
            "--turns" => turns = Some(v.parse().expect("turns")),
            "--crowd" => crowd_n = v.parse().expect("crowd"),
            "--aggression" => aggression = v.parse().expect("aggression"),
            "--depth" => depth = v.parse().expect("depth"),
            "--surveyors" => surveyors = v.parse().expect("surveyors"),
            "--journal" => journal = Some(v),
            other => panic!("unknown argument {other}"),
        }
        i += 2;
    }
    let mut p = Params::profile(&profile).expect("profile: local-123, test-server or test-server-911");
    if let Some(t) = turns {
        p.turns = t;
    }
    let started = Instant::now();
    let w0 = generate(&p, &mut Rng::new(seed));
    let mut w = World::new(p.clone(), w0.grid, seed ^ 0xA5A5, format!("{profile}-{seed}"));
    w.coins.extend(w0.coins);
    w.cheese.extend(w0.cheese);
    for (q, it) in w0.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1;
    }
    w.traps = w0.traps;
    w.balls = w0.balls;
    let n = surveyors + crowd_n;
    let size = [w.grid.w, w.grid.h];
    type Decide = Box<dyn FnMut(&Arena, u32) -> TeamCmd>;
    let mut policies: Vec<Decide> = (0..surveyors).map(|_| -> Decide {
        match policy_name.as_str() {
            "surveyor" => {
                let mut bot = surveyor::Policy::default();
                Box::new(move |a, left| bot.decide(a, left))
            }
            "courier" => {
                let mut bot = Courier::default();
                Box::new(move |a, _| bot.decide(a, size))
            }
            "courier2" => {
                let mut bot = Courier2::default();
                Box::new(move |a, _| bot.decide(a, size))
            }
            "customs21" => {
                let mut bot = CustomsV2::default();
                Box::new(move |a, _| bot.run(a, Some(size), Variant::Customs21))
            }
            "rush" => {
                let mut bot = Hybrid::default();
                Box::new(move |a, left| bot.decide(a, left, size[0], Mode::Rush))
            }
            name if matches!(name, "customs24" | "customs25" | "customs26" | "customs27" | "customs28") || escape_bench::lineup::EXPERIMENTS.contains(&name) => {
                let mut bot = escape_bench::lineup::Bot::by_name(name).unwrap();
                Box::new(move |a, left| bot.decide(a, left, size[0]))
            }
            other => {
                let style = Style::named(other).unwrap_or_else(|| panic!("unknown policy {other}"));
                let mut bot = Convoy::new(style);
                Box::new(move |a, left| bot.decide(a, size, left))
            }
        }
    }).collect();
    let mut closest = vec![None; surveyors];
    for t in 0..n {
        let name = if t < surveyors { policy_name.as_str() } else { "crowd" };
        let id = w.add_team(&format!("team-{t}"), name);
        if !w.spawn(id) {
            w.teams[id].respawn_at = Some(0);
        }
    }
    w.refresh_vision();
    let mut crowd = crowd::Crowd::new(&w, depth, aggression, seed ^ 0xC0FFEE);
    let crowd_teams: Vec<usize> = (surveyors..n).collect();
    let mut out = journal.map(|path| std::io::BufWriter::new(std::fs::File::create(path).expect("journal")));
    let mut first_evac = vec![None::<u32>; surveyors];
    let mut decide_us = Vec::new();
    while w.turn < p.turns {
        let mut cmds: Vec<Option<TeamCmd>> = vec![None; n];
        for (t, policy) in policies.iter_mut().enumerate() {
            let a = observe(&w, t);
            let remaining = p.turns - w.turn;
            let clock = Instant::now();
            let cmd = policy(&a, remaining);
            decide_us.push(clock.elapsed().as_micros() as u64);
            if t == 0 {
                if let Some(f) = out.as_mut() {
                    let mut frame = serde_json::to_value(&a).unwrap();
                    frame["size"] = json!(size);
                    let get = json!({"method": "GET", "path": "/api/arena", "status": 200, "ts": w.turn, "response": frame.to_string()});
                    writeln!(f, "{get}").unwrap();
                    if !cmd.mice.is_empty() || cmd.recall {
                        let body = json!({"roundId": w.round_id, "turnNo": w.turn, "mice": cmd.mice, "recall": cmd.recall});
                        let post = json!({"method": "POST", "path": "/api/move", "status": 200, "ts": w.turn, "request": body.to_string(), "response": "{\"code\":0,\"errors\":[]}"});
                        writeln!(f, "{post}").unwrap();
                    }
                }
            }
            for m in &a.mice {
                let distance = w.grid.dist_c((m.position[0], m.position[1])).round() as i32;
                closest[t] = Some(closest[t].unwrap_or(distance).min(distance));
            }
            if policy_name == "surveyor" {
                // Preserve the original calibration runner's direct step for its control.
                cmds[t] = Some(cmd);
            } else if !cmd.mice.is_empty() || cmd.recall {
                let request = Command { mice: cmd.mice, recall: cmd.recall, ..Default::default() };
                let (reply, accepted) = w.submit(t, &request);
                assert!(reply.errors.is_empty(), "rejected command: {:?}", reply.errors);
                cmds[t] = accepted;
            }
        }
        crowd.decide(&w, &crowd_teams, &mut cmds);
        w.step(&cmds);
        for (t, first) in first_evac.iter_mut().enumerate() {
            if w.teams[t].evacuated > 0 {
                first.get_or_insert(w.turn);
            }
        }
    }
    w.finish();
    let team = |t: usize| {
        let x = &w.teams[t];
        json!({"team": x.id, "policy": x.name, "score": x.score, "evacuated": x.evacuated, "coins_delivered": x.coins_delivered,
               "lost": x.lost, "kills": x.kills, "penalties": x.penalties, "expeditions": x.expedition, "ball_deaths": x.ball_deaths})
    };
    let crowd_sum = |f: fn(&escape_bench::engine::Team) -> i64| crowd_teams.iter().map(|&t| f(&w.teams[t])).sum::<i64>();
    decide_us.sort_unstable();
    let report = json!({
        "profile": profile, "seed": seed, "turns": p.turns, "crowd": crowd_n, "aggression": aggression, "depth": depth,
        "spawn_zones": w.grid.spawns.len(), "size": [w.grid.w, w.grid.h],
        (policy_name): (0..surveyors).map(|t| { let mut v = team(t); v["first_evac_turn"] = json!(first_evac[t]); v["closest"] = json!(closest[t]); v }).collect::<Vec<_>>(),
        "crowd_total": {"score": crowd_sum(|x| x.score), "evacuated": crowd_sum(|x| x.evacuated as i64), "lost": crowd_sum(|x| x.lost as i64),
                        "kills": crowd_sum(|x| x.kills as i64), "coins_delivered": crowd_sum(|x| x.coins_delivered as i64)},
        "decide_us_p50": decide_us.get(decide_us.len() / 2), "elapsed_s": started.elapsed().as_secs_f64(),
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
