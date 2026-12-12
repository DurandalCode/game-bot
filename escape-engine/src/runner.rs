//! Logical local match: generated map, N teams with local policies.
//! Writes per-team journals in the shadow's plain format
//! (`{"arena": <what /api/arena would return>, "command": <POST /api/move>}`),
//! so the shadow can be checked against ground truth.
use crate::api::Command;
use crate::bots::{decide, Policy};
use crate::engine::World;
use crate::map::generate;
use crate::model::Rng;
use crate::obs::observe;
use crate::params::Params;
use serde_json::{json, Value};
use std::io::Write;

pub struct MatchOut {
    pub report: Value,
    pub journals: Vec<Vec<String>>,
}

pub fn play(p: &Params, seed: u64, policies: &[Policy], record: bool) -> MatchOut {
    let mut rng = Rng::new(seed);
    let w0 = generate(p, &mut rng);
    let mut w = World::new(p.clone(), w0.grid, seed ^ 0xA5A5, format!("local-{seed}"));
    for (q, n) in w0.coins {
        w.coins.insert(q, n);
    }
    for (q, n) in w0.cheese {
        w.cheese.insert(q, n);
    }
    for (q, it) in w0.items {
        w.items.entry(q).or_insert([0; 4])[it.idx()] += 1;
    }
    w.traps = w0.traps;
    w.balls = w0.balls;
    for (i, pol) in policies.iter().enumerate() {
        let t = w.add_team(&format!("team-{i}"), pol.name());
        if !w.spawn(t) {
            w.teams[t].respawn_at = Some(0);
        }
    }
    w.refresh_vision();
    let exit = w.grid.center;
    let exit_field = w.grid.bfs(&[exit]);
    let mut journals = vec![Vec::new(); policies.len()];
    let started = std::time::Instant::now();
    while w.turn < p.turns {
        let mut cmds = Vec::with_capacity(policies.len());
        for (t, pol) in policies.iter().enumerate() {
            let c = decide(&w, t, *pol, &exit_field);
            if record {
                let arena = observe(&w, t);
                let command = Command { round_id: Some(w.round_id.clone()), turn_no: Some(w.turn), mice: c.mice.clone(), recall: c.recall, change_respawn: false };
                journals[t].push(json!({"arena": arena, "command": command}).to_string());
            }
            cmds.push(Some(c));
        }
        w.step(&cmds);
    }
    w.finish();
    if record {
        for t in 0..policies.len() {
            journals[t].push(json!({"arena": observe(&w, t)}).to_string());
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let mut teams: Vec<Value> = w
        .teams
        .iter()
        .map(|t| {
            json!({"team": t.id, "policy": t.name, "score": t.score, "kills": t.kills, "lost": t.lost,
                   "distance": t.distance, "evacuated": t.evacuated, "coins": t.coins_delivered,
                   "penalties": t.penalties, "expeditions": t.expedition, "ring_best": t.ring_best,
                   "ball_deaths": t.ball_deaths})
        })
        .collect();
    // official order: score desc, kills desc, lost asc, distance asc
    teams.sort_by(|a, b| {
        b["score"].as_i64().cmp(&a["score"].as_i64())
            .then(b["kills"].as_i64().cmp(&a["kills"].as_i64()))
            .then(a["lost"].as_i64().cmp(&b["lost"].as_i64()))
            .then(a["distance"].as_i64().cmp(&b["distance"].as_i64()))
    });
    for (i, t) in teams.iter_mut().enumerate() {
        t["place"] = json!(i + 1);
    }
    MatchOut {
        report: json!({"diagnostic": "omniscient local policies (collector/raider/idle) on a generated map; engine check only, not an estimate for our strategies",
                       "seed": seed, "turns": p.turns, "map_radius": p.map_radius, "elapsed_s": elapsed,
                       "ms_per_turn": elapsed * 1000.0 / p.turns.max(1) as f64, "teams": teams}),
        journals,
    }
}

pub fn write_journals(dir: &std::path::Path, out: &MatchOut) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (t, rows) in out.journals.iter().enumerate() {
        let f = std::fs::File::create(dir.join(format!("team-{t}.jsonl.gz")))?;
        let mut gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
        for r in rows {
            writeln!(gz, "{r}")?;
        }
        gz.finish()?;
    }
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(&out.report).unwrap())
}
