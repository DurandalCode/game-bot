//! `canals` CLI: replay, fit, play, serve, live, bench.

use canals_engine::bots::SimpleBot;
use canals_engine::engine::Observation;
use canals_engine::model::{Kind, Pos};
use canals_engine::replay::{load, replay_loaded, ReplayResult};
use canals_engine::rules::{CanalsParams, Durability};
use canals_engine::runner::run_logical;
use canals_engine::scenario::Scenario;
use canals_engine::server::{Arena, Clock};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn arg<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).map(|s| s.as_str())
}
fn flag(args: &[String], key: &str) -> bool {
    args.iter().any(|a| a == key)
}
fn files(args: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    let mut skip = false;
    for a in args.iter().skip(2) {
        if skip { skip = false; continue; }
        if a.starts_with("--") { skip = !matches!(a.as_str(), "--summary-only"); continue; }
        v.push(a.clone());
    }
    v
}
fn params(args: &[String]) -> CanalsParams {
    match arg(args, "--params") {
        Some(p) => serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap(),
        None => CanalsParams::default(),
    }
}
fn size(s: &str) -> (i32, i32) {
    let mut it = s.split('x');
    (it.next().unwrap().parse().unwrap(), it.next().unwrap().parse().unwrap())
}
fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM")).map(|l| l.split_whitespace().nth(1).unwrap().parse().unwrap()))
        .unwrap_or(0)
}
fn pct(v: &mut Vec<f64>, q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() { return 0.0; }
    v[((v.len() - 1) as f64 * q).round() as usize]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("replay") => cmd_replay(&args),
        Some("fit") => cmd_fit(&args),
        Some("play") => cmd_play(&args),
        Some("live") => cmd_live(&args),
        Some("serve") => cmd_serve(&args),
        Some("bench") => cmd_bench(&args),
        Some("params") => println!("{}", serde_json::to_string_pretty(&CanalsParams::default()).unwrap()),
        _ => {
            eprintln!("usage: canals <replay|fit|play|live|serve|bench|params> ...  (see README.md)");
            std::process::exit(2);
        }
    }
}

fn cmd_replay(args: &[String]) {
    let p = params(args);
    let fs = files(args);
    let res: Vec<ReplayResult> = fs.par_iter().map(|f| {
        let l = load(f, &p).unwrap_or_else(|e| panic!("{f}: {e}"));
        replay_loaded(f, &l, &p)
    }).collect();
    let mut tot = (0usize, 0usize);
    for r in &res {
        tot.0 += r.matched_ticks;
        tot.1 += r.ticks;
        if !flag(args, "--summary-only") {
            println!("{:<62} seed {:>5} {:>6.1}% ticks ({}/{}) first_div {:>4} outcomes {} {}",
                r.file, r.seed, 100.0 * r.matched_ticks as f64 / r.ticks as f64, r.matched_ticks, r.ticks,
                r.first_divergence.map(|x| x.to_string()).unwrap_or("-".into()),
                if r.outcomes_match { "same" } else { "DIFF" },
                if r.exact_start { "" } else { "(start reconstructed)" });
        }
    }
    println!("TOTAL {:.2}% ticks matched ({}/{}) over {} journals", 100.0 * tot.0 as f64 / tot.1.max(1) as f64, tot.0, tot.1, res.len());
    if let Some(out) = arg(args, "--json") {
        std::fs::write(out, serde_json::to_vec_pretty(&res).unwrap()).unwrap();
    }
}

/// Global fit of the durability model over every journal: maximise the number of matched
/// ticks summed over all journals (no per-seed tuning; one parameter set for everything).
fn cmd_fit(args: &[String]) {
    let base = params(args);
    let fs = files(args);
    let loaded: Vec<_> = fs.iter().map(|f| (f.clone(), load(f, &base).unwrap())).collect();
    let mut grid = Vec::new();
    let idle = [(0i64, 0i64, 0i64), (1, 0, 1), (1, 0, 2), (1, 0, 3), (1, 2, 2), (1, 4, 2), (1, 6, 1), (1, 8, 1), (1, 4, 3), (1, 10, 0), (1, 12, 0)];
    let phase = [(0i64, 12i64), (1, 4), (1, 6), (1, 12)];
    for hp_base in [2i64, 3, 4, 5, 6, 8] {
        for hp_per_a in [0i64, 1] {
            for cap_extra in [0i64, 4, 12] {
                for heal in [0i64, 1, 2, 3] {
                    for damage in [1i64, 2, 3, 4] {
                        for (idle_wear, gb, ga) in idle {
                            for (pw, pp) in phase {
                                if 2 * damage < hp_base + hp_per_a * 3 { continue; }
                                grid.push(Durability {
                                    hp_base, hp_per_a, cap_base: hp_base + cap_extra, cap_per_a: hp_per_a, heal, damage,
                                    idle_wear, idle_grace_base: gb, idle_grace_per_a: ga,
                                    phase_wear: pw, phase_period: pp, phase_offset: 0,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    eprintln!("fit: {} candidates × {} journals", grid.len(), loaded.len());
    let mut scored: Vec<(usize, usize, Durability)> = grid.par_iter().map(|d| {
        let mut p = base.clone();
        p.durability = d.clone();
        let mut m = 0;
        let mut cells = 0;
        for (f, l) in &loaded {
            let r = replay_loaded(f, l, &p);
            m += r.matched_ticks;
            cells += r.cells_matched;
        }
        (m, cells, d.clone())
    }).collect();
    scored.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    let total: usize = loaded.iter().map(|(_, l)| l.log["frames"].as_array().unwrap().len()).sum();
    for (m, c, d) in scored.iter().take(15) {
        println!("{:.3}% ticks, {} cells  {}", 100.0 * *m as f64 / total as f64, c, serde_json::to_string(d).unwrap());
    }
    if let Some(out) = arg(args, "--out") {
        let mut p = base.clone();
        p.durability = scored[0].2.clone();
        std::fs::write(out, serde_json::to_string_pretty(&p).unwrap()).unwrap();
    }
}

fn scenario_from_args(args: &[String]) -> Scenario {
    let (w, h) = size(arg(args, "--size").unwrap_or("24x18"));
    let n: usize = arg(args, "--players").unwrap_or("11").parse().unwrap();
    let seed: u64 = arg(args, "--seed").unwrap_or("101").parse().unwrap();
    let turns: u32 = arg(args, "--turns").unwrap_or("180").parse().unwrap();
    let names = SimpleBot::roster(n).into_iter().map(|b| b.name).collect();
    let mut sc = Scenario::generated(seed, w, h, names, turns, !flag(args, "--stable"));
    sc.params = params(args);
    if let Some(c) = arg(args, "--relay-cap") {
        sc.params.relay_cap = c.parse().unwrap();
    }
    if let Some(ms) = arg(args, "--tick-ms") {
        sc.tick_ms = ms.parse().unwrap();
    }
    sc.rotate_spawns((seed % n as u64) as usize);
    sc
}

fn cmd_play(args: &[String]) {
    let sc = scenario_from_args(args);
    let n = sc.players.len();
    let mut bots = SimpleBot::roster(n);
    for b in bots.iter_mut() { b.max_relays = sc.params.relay_cap; }
    let (_eng, st) = run_logical(sc, &mut bots, arg(args, "--out"));
    let mut fs = st.final_scores.clone();
    fs.sort_by_key(|x| -x.1);
    for (i, (n, p)) in fs.iter().enumerate() {
        println!("{:>2}. {:<24} {}", i + 1, n, p);
    }
}

fn cmd_bench(args: &[String]) {
    let t0 = Instant::now();
    let sc = scenario_from_args(args);
    let n = sc.players.len();
    let mut eng = canals_engine::engine::Engine::new(sc.clone(), Box::new(canals_engine::rules::CanalsRules { p: sc.params.clone() }), "logical");
    let create_ms = t0.elapsed().as_secs_f64() * 1e3;
    let rss_after_create = peak_rss_kb();
    drop(eng);
    let mut bots = SimpleBot::roster(n);
    for b in bots.iter_mut() { b.max_relays = sc.params.relay_cap; }
    let t1 = Instant::now();
    let (e2, st) = run_logical(sc, &mut bots, None);
    eng = e2;
    let total_ms = t1.elapsed().as_secs_f64() * 1e3;
    let mut tick = st.tick_us.clone();
    let mut step = st.step_us.clone();
    let out = json!({
        "size": eng.world.terrain.size(), "players": n, "turns": eng.scenario.turns, "relay_cap": eng.scenario.params.relay_cap,
        "world_create_ms": create_ms,
        "peak_rss_kb_after_create": rss_after_create,
        "peak_rss_kb": peak_rss_kb(),
        "world_heap_bytes_est": eng.world.heap_bytes(),
        "relays_at_end": eng.world.relays.len(),
        "match_ms": total_ms,
        "tick_us_p50": pct(&mut tick, 0.5), "tick_us_p95": pct(&mut tick, 0.95), "tick_us_max": pct(&mut tick, 1.0),
        "engine_step_us_p50": pct(&mut step, 0.5), "engine_step_us_p95": pct(&mut step, 0.95), "engine_step_us_max": pct(&mut step, 1.0),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

/// Minimal HTTP player: polls the arena, sends one plan per published tick.
fn http_player(addr: String, token: String, mut bot: SimpleBot, go: Arc<std::sync::Barrier>) -> Value {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_millis(250)).build();
    for _ in 0..20 {
        if agent.get(&format!("{addr}/api/logs")).set("X-Auth-Token", &token).call().is_ok() { break; }
    }
    go.wait();
    let mut last_tick: i64 = -1;
    let (mut sent, mut errors, mut misses, mut net_errors) = (0u32, 0u32, 0u32, 0u32);
    let mut lat = Vec::new();
    loop {
        let r = agent.get(&format!("{addr}/api/arena")).set("X-Auth-Token", &token).call();
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                net_errors += 1; eprintln!("{}: net error {e}", bot.name);
                if net_errors > 50 { eprintln!("{}: giving up: {e}", bot.name); break; }
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        let v: Value = r.into_json().unwrap();
        let tick = v["turnNo"].as_i64().unwrap();
        if tick >= v["turns"].as_i64().unwrap() { break; }
        if tick == last_tick {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        if last_tick >= 0 && tick > last_tick + 1 {
            misses += (tick - last_tick - 1) as u32;
        }
        last_tick = tick;
        let field = if v.get("relays").is_some() { "relays" } else { "sites" };
        let own: Vec<(Pos, i64)> = v[field].as_array().unwrap().iter().map(|x| ((x["position"][0].as_i64().unwrap() as i32, x["position"][1].as_i64().unwrap() as i32), x["hp"].as_i64().unwrap())).collect();
        let pos = |x: &Value| (x["position"][0].as_i64().unwrap() as i32, x["position"][1].as_i64().unwrap() as i32);
        let o = Observation {
            tick: tick as u32,
            size: (v["size"][0].as_i64().unwrap() as i32, v["size"][1].as_i64().unwrap() as i32),
            player: bot.name.clone(),
            home: (v["home"][0].as_i64().unwrap() as i32, v["home"][1].as_i64().unwrap() as i32),
            points: v["points"].as_i64().unwrap(),
            charge: v["charge"].as_i64().unwrap(),
            contract_field: if field == "relays" { "relays" } else { "sites" },
            own,
            enemy: v["enemy"].as_array().unwrap().iter().map(pos).collect(),
            frontier: v["frontier"].as_array().unwrap().iter().map(|x| (pos(x), if x["kind"] == "clay" { Kind::Clay } else { Kind::Chalk })).collect(),
            ledger: serde_json::from_value(v["ledger"].clone()).unwrap_or_default(),
        };
        let p = bot.plan(&o);
        let mut body = json!({"tick": tick, "action": p.action});
        if let Some(at) = p.at { body["at"] = json!([at.0, at.1]); }
        let t0 = Instant::now();
        let resp = agent.post(&format!("{addr}/api/command")).set("X-Auth-Token", &token).send_json(body);
        lat.push(t0.elapsed().as_secs_f64() * 1e3);
        sent += 1;
        if let Ok(r) = resp {
            let rv: Value = r.into_json().unwrap();
            if !rv["errors"].as_array().map_or(true, |e| e.is_empty()) { errors += 1; }
        } else { errors += 1; }
    }
    json!({"bot": bot.name, "sent": sent, "errors": errors, "missed_ticks": misses, "net_errors": net_errors, "post_ms_p95": pct(&mut lat, 0.95)})
}

fn cmd_live(args: &[String]) {
    let sc = scenario_from_args(args);
    let turns = sc.turns;
    let clock = if flag(args, "--logical") { Clock::Logical } else { Clock::Real };
    let n = sc.players.len();
    let (arena, creds) = Arena::new(sc, clock);
    let arena = Arc::new(arena);
    let (addr, workers) = arena.serve(arg(args, "--port").unwrap_or("0").parse().unwrap(), 16);
    eprintln!("arena on {addr}, {n} players, {turns} ticks, clock {:?}", clock);
    // warm up one keep-alive connection per client before the timer starts
    let bots = SimpleBot::roster(n);
    let mut hs = Vec::new();
    let go = Arc::new(std::sync::Barrier::new(n + 1));
    for (bot, (_, tok)) in bots.into_iter().zip(creds) {
        let a = addr.clone();
        let b = go.clone();
        hs.push(std::thread::spawn(move || http_player(a, tok, bot, b)));
    }
    go.wait();
    let a2 = arena.clone();
    let t0 = Instant::now();
    let ticker = std::thread::spawn(move || a2.tick_loop(Duration::from_millis(2000)));
    ticker.join().unwrap();
    let wall = t0.elapsed().as_secs_f64();
    let reports: Vec<Value> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    for w in workers { let _ = w.join(); }
    let g = arena.shared.0.lock().unwrap();
    let frames = &g.eng.log.frames;
    let full = frames.iter().filter(|f| f["accepted"].as_array().unwrap().len() == n).count();
    let mut late: Vec<f64> = frames.iter().filter_map(|f| f["close_lateness_ms"].as_f64()).collect();
    let summary = json!({
        "clock": format!("{:?}", clock), "turns": turns, "players": n, "wall_s": wall,
        "ticks_with_all_plans": full, "accepted_total": g.accepted_total, "possible": turns as usize * n,
        "rejections": g.rejections, "close_lateness_ms_p95": pct(&mut late, 0.95), "close_lateness_ms_max": pct(&mut late, 1.0),
        "final_scores": g.eng.log.to_value()["final_scores"], "bots": reports,
    });
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    if let Some(dir) = arg(args, "--out") {
        canals_engine::runner::write_outputs(&g.eng, dir, &g.streams);
        std::fs::write(format!("{dir}/live-summary.json"), serde_json::to_vec_pretty(&summary).unwrap()).unwrap();
    }
}

fn cmd_serve(args: &[String]) {
    let sc = scenario_from_args(args);
    let clock = if flag(args, "--logical") { Clock::Logical } else { Clock::Real };
    let (arena, creds) = Arena::new(sc, clock);
    let arena = Arc::new(arena);
    let (addr, workers) = arena.serve(arg(args, "--port").unwrap_or("8080").parse().unwrap(), 8);
    let tokens: BTreeMap<String, String> = creds.into_iter().collect();
    println!("{}", json!({"addr": addr, "tokens": tokens}));
    arena.tick_loop(Duration::from_secs(3600));
    for w in workers { let _ = w.join(); }
    if let Some(dir) = arg(args, "--out") {
        let g = arena.shared.0.lock().unwrap();
        canals_engine::runner::write_outputs(&g.eng, dir, &g.streams);
    }
}
