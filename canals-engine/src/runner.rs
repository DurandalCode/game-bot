//! In-process logical-time runner: one plan per bot per tick, no network deadline. Used for
//! fast series and benchmarks.

use crate::bots::SimpleBot;
use crate::engine::Engine;
use crate::model::Plan;
use crate::rules::CanalsRules;
use crate::scenario::Scenario;
use serde_json::{json, Value};
use std::io::Write;
use std::time::Instant;

pub struct RunStats {
    pub tick_us: Vec<f64>,
    pub step_us: Vec<f64>,
    pub final_scores: Vec<(String, i64)>,
}

pub fn run_logical(sc: Scenario, bots: &mut [SimpleBot], out_dir: Option<&str>) -> (Engine, RunStats) {
    let rules = CanalsRules { p: sc.params.clone() };
    let mut eng = Engine::new(sc, Box::new(rules), "logical");
    let n = eng.world.players.len();
    let mut tick_us = Vec::new();
    let mut step_us = Vec::new();
    let mut streams: Vec<Vec<Value>> = vec![Vec::new(); n];
    while !eng.finished() {
        let t0 = Instant::now();
        let t = eng.world.tick;
        let mut plans: Vec<Option<Plan>> = vec![None; n];
        let contract = eng.current_contract();
        for i in 0..n {
            let o = eng.observe(i);
            let p = bots[i].plan(&o);
            if out_dir.is_some() {
                streams[i].push(json!({"tick": t, "observation": o, "plan": p}));
            }
            eng.log.accept("logical_accept", &eng.world.players[i].clone(), t, &p, None, contract);
            plans[i] = Some(p);
        }
        let order: Vec<usize> = (0..n).collect();
        let s0 = Instant::now();
        eng.step(&plans, &order, (0.0, 0.0));
        step_us.push(s0.elapsed().as_secs_f64() * 1e6);
        tick_us.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    if let Some(dir) = out_dir {
        write_outputs(&eng, dir, &streams);
    }
    let final_scores = eng.world.players.iter().cloned().zip(eng.world.points.iter().copied()).collect();
    (eng, RunStats { tick_us, step_us, final_scores })
}

pub fn write_outputs(eng: &Engine, dir: &str, streams: &[Vec<Value>]) {
    std::fs::create_dir_all(format!("{dir}/players")).unwrap();
    let seed = eng.scenario.seed;
    std::fs::write(format!("{dir}/seed-{seed}.json"), serde_json::to_vec(&eng.log.to_value()).unwrap()).unwrap();
    std::fs::write(format!("{dir}/arbiter-{seed}.json"), serde_json::to_vec(&eng.arbiter.v).unwrap()).unwrap();
    for (i, s) in streams.iter().enumerate() {
        if s.is_empty() {
            continue;
        }
        let mut f = std::fs::File::create(format!("{dir}/players/{}.jsonl", eng.world.players[i])).unwrap();
        for line in s {
            writeln!(f, "{}", line).unwrap();
        }
    }
}
