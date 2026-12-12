//! Replay of accepted plans from existing journals, from the same start state, and per-tick
//! comparison of points, charge, relay counts and outcomes.

use crate::engine::Engine;
use crate::journal::explicit_from_start;
use crate::model::{Kind, Plan, RuleValues};
use crate::rules::{CanalsParams, CanalsRules};
use crate::scenario::{Scenario, TerrainSpec};
use crate::terrain::Explicit;
use crate::model::Cell;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

pub fn load_json(path: &str) -> std::io::Result<Value> {
    let mut buf = Vec::new();
    std::fs::File::open(path)?.read_to_end(&mut buf)?;
    let text = if path.ends_with(".gz") {
        let mut s = String::new();
        flate2::read::GzDecoder::new(&buf[..]).read_to_string(&mut s)?;
        s
    } else {
        String::from_utf8(buf).unwrap()
    };
    Ok(serde_json::from_str(&text)?)
}

pub struct Loaded {
    pub scenario: Scenario,
    /// plans[tick][player]
    pub plans: Vec<Vec<Option<Plan>>>,
    pub accept_order: Vec<Vec<usize>>,
    /// true when the start state is in the journal; false when it was reconstructed
    pub exact_start: bool,
    pub unknown_cells: usize,
    pub log: Value,
}

fn schedule_of(v: &Value) -> BTreeMap<u32, BTreeMap<String, i64>> {
    let mut s = BTreeMap::new();
    if let Some(m) = v["schedule"].as_object() {
        for (k, ch) in m {
            let mut c = BTreeMap::new();
            for (kk, vv) in ch.as_object().unwrap() {
                c.insert(kk.clone(), vv.as_i64().unwrap());
            }
            s.insert(k.parse().unwrap(), c);
        }
    }
    s
}

fn plans_of(v: &Value, names: &[String], turns: usize) -> (Vec<Vec<Option<Plan>>>, Vec<Vec<usize>>) {
    let idx: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let mut plans = vec![vec![None; names.len()]; turns];
    let mut order = vec![Vec::new(); turns];
    for e in v["events"].as_array().unwrap() {
        let ev = e["event"].as_str().unwrap_or("");
        if ev != "http_accept" && ev != "logical_accept" {
            continue;
        }
        let t = e["tick"].as_u64().unwrap() as usize;
        let Some(&i) = idx.get(e["bot"].as_str().unwrap()) else { continue };
        if t < turns {
            if plans[t][i].is_none() {
                order[t].push(i);
            }
            plans[t][i] = serde_json::from_value(e["plan"].clone()).ok();
        }
    }
    // frames carry the true acceptance order when present
    if let Some(fr) = v["frames"].as_array() {
        for f in fr {
            let t = f["tick"].as_u64().unwrap() as usize;
            if t < turns {
                if let Some(acc) = f["accepted"].as_array() {
                    order[t] = acc.iter().filter_map(|n| idx.get(n.as_str().unwrap()).copied()).collect();
                }
            }
        }
    }
    (plans, order)
}

/// Load a journal with an explicit `start` (stack-*, manifest-*), or reconstruct the start of a
/// datssol `seed-*.json` (which has spawns but no terrain) from its own settlements.
pub fn load(path: &str, params: &CanalsParams) -> std::io::Result<Loaded> {
    let v = load_json(path)?;
    let turns = v["turns"].as_u64().unwrap() as usize;
    let schedule = schedule_of(&v);
    if v.get("start").is_some() {
        let st = &v["start"];
        let names: Vec<String> = st["players"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
        let homes = names.iter().map(|n| {
            let h = &st["home"][n];
            (h[0].as_i64().unwrap() as i32, h[1].as_i64().unwrap() as i32)
        }).collect();
        let mut rules: RuleValues = serde_json::from_value(st["rules"].clone()).unwrap();
        rules.contract = st["contract"].as_i64().unwrap_or(1);
        let terrain = explicit_from_start(st);
        let (plans, accept_order) = plans_of(&v, &names, turns);
        let n0 = &names[0];
        let sc = Scenario {
            match_id: v["match_id"].as_str().unwrap_or("replay").to_string(),
            seed: v["seed"].as_u64().unwrap_or(0),
            turns: turns as u32,
            tick_ms: v["tick_ms"].as_u64().unwrap_or(600),
            players: names.clone(),
            homes,
            start_charge: st["charge"][n0].as_i64().unwrap_or(10),
            start_points: st["points"][n0].as_i64().unwrap_or(0),
            initial_rules: rules,
            schedule,
            params: params.clone(),
            terrain: TerrainSpec::Explicit(terrain),
        };
        return Ok(Loaded { scenario: sc, plans, accept_order, exact_start: true, unknown_cells: 0, log: v });
    }
    // ---- datssol series journal: reconstruct the board from observations ----
    let names: Vec<String> = v["names"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    let homes: Vec<(i32, i32)> = names.iter().map(|n| {
        let h = &v["spawns"][n];
        (h[0].as_i64().unwrap() as i32, h[1].as_i64().unwrap() as i32)
    }).collect();
    let (plans, accept_order) = plans_of(&v, &names, turns);
    let (terrain, unknown) = reconstruct_terrain(&v, &names, &homes, &plans, &schedule);
    let sc = Scenario {
        match_id: format!("datssol-seed-{}", v["seed"]),
        seed: v["seed"].as_u64().unwrap_or(0),
        turns: turns as u32,
        tick_ms: v["tick_ms"].as_u64().unwrap_or(600),
        players: names,
        homes,
        start_charge: 10,
        start_points: 0,
        initial_rules: RuleValues::default(),
        schedule,
        params: params.clone(),
        terrain: TerrainSpec::Explicit(terrain),
    };
    Ok(Loaded { scenario: sc, plans, accept_order, exact_start: false, unknown_cells: unknown, log: v })
}

/// Infer cell kinds from the observed income: a tick where a player's relay count grows by
/// exactly the one link it made, with no rule change, reveals that cell's yield. Cells never
/// revealed are guessed as clay; `a` is unknown for every cell and set to 5 (journal mode).
fn reconstruct_terrain(
    v: &Value,
    names: &[String],
    homes: &[(i32, i32)],
    plans: &[Vec<Option<Plan>>],
    schedule: &BTreeMap<u32, BTreeMap<String, i64>>,
) -> (Explicit, usize) {
    let frames = v["frames"].as_array().unwrap();
    let mut cells: HashMap<(i32, i32), Cell> = HashMap::new();
    let mut known: HashMap<(i32, i32), bool> = HashMap::new();
    for h in homes {
        cells.insert(*h, Cell { kind: Kind::Clay, a: 6, b: 0 });
        known.insert(*h, true);
    }
    let mut rules = RuleValues::default();
    let mut prev_inc = vec![10i64; names.len()]; // tick 0: home + first link, handled below
    let mut prev_pts = vec![0i64; names.len()];
    let mut prev_rel = vec![1i64; names.len()];
    let mut prev_rules = rules.clone();
    for (t, f) in frames.iter().enumerate() {
        if let Some(ch) = schedule.get(&(t as u32)) {
            rules.apply(ch);
        }
        for (i, n) in names.iter().enumerate() {
            let pts = f["points"][n].as_i64().unwrap();
            let rel = f["relays"][n].as_i64().unwrap();
            let inc = pts - prev_pts[i];
            if let Some(Plan { action: crate::model::ActionKind::Link, at: Some(at) }) = plans[t][i] {
                let refused = f["refused"].as_array().unwrap().iter().any(|x| x == n)
                    || f["contested"].as_array().map_or(false, |a| a.iter().any(|x| x == n));
                if !refused {
                    cells.entry(at).or_insert(Cell { kind: Kind::Clay, a: 5, b: 0 });
                    let base = if t == 0 { rules.clay_yield } else { prev_inc[i] };
                    if rel == prev_rel[i] + 1 && rules == prev_rules {
                        let dy = inc - base;
                        let kind = if dy == rules.clay_yield { Some(Kind::Clay) } else if dy == rules.chalk_yield { Some(Kind::Chalk) } else { None };
                        if let Some(k) = kind {
                            cells.insert(at, Cell { kind: k, a: 5, b: 0 });
                            known.insert(at, true);
                        }
                    }
                }
            }
            prev_inc[i] = inc;
            prev_pts[i] = pts;
            prev_rel[i] = rel;
        }
        prev_rules = rules.clone();
    }
    let unknown = cells.keys().filter(|p| !known.contains_key(p)).count();
    let w = cells.keys().map(|p| p.0).max().unwrap_or(23).max(23) + 1;
    let h = cells.keys().map(|p| p.1).max().unwrap_or(17).max(17) + 1;
    (Explicit { w, h, cells }, unknown)
}

#[derive(Clone, Debug, Serialize)]
pub struct Mismatch {
    pub tick: u32,
    pub player: String,
    pub field: &'static str,
    pub journal: i64,
    pub engine: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReplayResult {
    pub file: String,
    pub seed: u64,
    pub exact_start: bool,
    pub unknown_cells: usize,
    pub ticks: usize,
    pub matched_ticks: usize,
    pub first_divergence: Option<u32>,
    pub cells_compared: usize,
    pub cells_matched: usize,
    pub final_journal: BTreeMap<String, i64>,
    pub final_engine: BTreeMap<String, i64>,
    pub outcomes_match: bool,
    pub first_mismatches: Vec<Mismatch>,
    pub engine_deaths: Vec<(u32, String, (i32, i32), &'static str)>,
}

fn ranks(m: &BTreeMap<String, i64>) -> BTreeMap<String, usize> {
    m.iter().map(|(k, v)| (k.clone(), 1 + m.values().filter(|x| *x > v).count())).collect()
}

pub fn replay(path: &str, params: &CanalsParams) -> std::io::Result<ReplayResult> {
    let l = load(path, params)?;
    Ok(replay_loaded(path, &l, params))
}

pub fn replay_loaded(path: &str, l: &Loaded, params: &CanalsParams) -> ReplayResult {
    let mut sc = l.scenario.clone();
    sc.params = params.clone();
    let names = sc.players.clone();
    let mut eng = Engine::new(sc, Box::new(CanalsRules { p: params.clone() }), "logical");
    let frames = l.log["frames"].as_array().unwrap();
    let mut matched = 0;
    let mut first = None;
    let (mut cc, mut cm) = (0, 0);
    let mut mism = Vec::new();
    let mut deaths = Vec::new();
    for (t, f) in frames.iter().enumerate() {
        let rep = eng.step(&l.plans[t], &l.accept_order[t], (0.0, 0.0));
        for d in &rep.deaths {
            deaths.push((t as u32, names[d.owner].clone(), d.at, d.cause));
        }
        let w = &eng.world;
        let counts = w.relay_counts();
        let mut ok = true;
        for (i, n) in names.iter().enumerate() {
            let mut cmp = |field: &'static str, j: Option<i64>, e: i64| {
                if let Some(j) = j {
                    cc += 1;
                    if j == e {
                        cm += 1;
                    } else {
                        ok = false;
                        if mism.len() < 12 {
                            mism.push(Mismatch { tick: t as u32, player: n.clone(), field, journal: j, engine: e });
                        }
                    }
                }
            };
            cmp("points", f["points"][n].as_i64(), w.points[i]);
            cmp("charge", f["charge"][n].as_i64(), w.charge[i]);
            cmp("relays", f.get("relays").and_then(|r| r[n].as_i64()), counts[i] as i64);
        }
        if ok {
            matched += 1;
        } else if first.is_none() {
            first = Some(t as u32);
        }
    }
    let fj: BTreeMap<String, i64> = names.iter().map(|n| (n.clone(), l.log["final_scores"][n].as_i64().unwrap_or(0))).collect();
    let fe: BTreeMap<String, i64> = names.iter().enumerate().map(|(i, n)| (n.clone(), eng.world.points[i])).collect();
    ReplayResult {
        file: path.rsplit('/').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/"),
        seed: l.scenario.seed,
        exact_start: l.exact_start,
        unknown_cells: l.unknown_cells,
        ticks: frames.len(),
        matched_ticks: matched,
        first_divergence: first,
        cells_compared: cc,
        cells_matched: cm,
        outcomes_match: ranks(&fj) == ranks(&fe),
        final_journal: fj,
        final_engine: fe,
        first_mismatches: mism,
        engine_deaths: deaths,
    }
}
