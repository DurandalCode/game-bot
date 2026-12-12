//! Journals.
//!
//! * `MatchLog` — the analysis journal, field-compatible with the existing `seed-*.json` /
//!   `stack-*/*.json.gz` files (settings, schedule, per-tick frames, accepted plans, ledgers),
//!   so the earlier analysis keeps working.
//! * `ArbiterLog` — hidden facts only the arbiter knows: per-relay hp, deaths with causes, rule
//!   changes as they take effect.
//! * Player observation streams are written by the runners (`players/<name>.jsonl`), they hold
//!   exactly what each player was shown and what it answered.

use crate::engine::World;
use crate::model::{Plan, RuleValues};
use crate::rules::{LedgerEntry, StepReport};
use crate::scenario::Scenario;
use crate::terrain::{kind_str, Explicit, Terrain};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub struct MatchLog {
    pub root: Map<String, Value>,
    pub frames: Vec<Value>,
    pub events: Vec<Value>,
    names: Vec<String>,
}

fn per_player<T: Into<Value> + Copy>(names: &[String], v: &[T]) -> Value {
    let mut m = Map::new();
    for (n, x) in names.iter().zip(v) {
        m.insert(n.clone(), (*x).into());
    }
    Value::Object(m)
}

pub fn terrain_rows(t: &dyn Terrain, homes: &[(i32, i32)]) -> Vec<Value> {
    // For explicit terrains write every cell; for procedural ones only a window around homes
    // would be meaningful, so large boards write the generator spec instead (see `start.generator`).
    let (w, h) = t.size();
    let mut rows = Vec::new();
    if (w as i64) * (h as i64) <= 4096 {
        for y in 0..h {
            for x in 0..w {
                if let Some(c) = t.cell((x, y)) {
                    rows.push(json!([x, y, kind_str(c.kind), c.a, c.b]));
                }
            }
        }
    } else {
        let _ = homes;
    }
    rows
}

impl MatchLog {
    pub fn start(s: &Scenario, w: &World, clock: &str) -> MatchLog {
        let names = s.players.clone();
        let mut root = Map::new();
        root.insert("match_id".into(), json!(s.match_id));
        root.insert("seed".into(), json!(s.seed));
        root.insert("kind".into(), json!("canals-engine"));
        root.insert("tick_ms".into(), json!(s.tick_ms));
        root.insert("turns".into(), json!(s.turns));
        root.insert("clock".into(), json!(clock));
        root.insert("names".into(), json!(names));
        let mut spawns = Map::new();
        let mut home = Map::new();
        for (n, h) in names.iter().zip(&s.homes) {
            spawns.insert(n.clone(), json!([h.0, h.1]));
            home.insert(n.clone(), json!([h.0, h.1]));
        }
        root.insert("spawns".into(), Value::Object(spawns));
        let sched: Map<String, Value> = s.schedule.iter().map(|(t, c)| (t.to_string(), json!(c))).collect();
        root.insert("schedule".into(), Value::Object(sched));
        let rows = terrain_rows(w.terrain.as_ref(), &s.homes);
        let mut start = json!({
            "terrain": rows,
            "players": names,
            "home": home,
            "rules": {"clay_yield": s.initial_rules.clay_yield, "chalk_yield": s.initial_rules.chalk_yield, "link_cost": s.initial_rules.link_cost},
            "contract": s.initial_rules.contract,
            "charge": per_player(&names, &w.charge),
            "points": per_player(&names, &w.points),
            "size": [w.terrain.size().0, w.terrain.size().1],
        });
        if let crate::scenario::TerrainSpec::Procedural(p) = &s.terrain {
            start["generator"] = json!({"type": "procedural", "seed": p.seed, "w": p.w, "h": p.h,
                "canal_per_mille": p.canal_per_mille, "clay_per_mille": p.clay_per_mille});
        }
        root.insert("start".into(), start);
        MatchLog { root, frames: Vec::new(), events: Vec::new(), names }
    }

    pub fn frame(&mut self, t: u32, w: &World, rep: &StepReport, accepted: &[usize], timing: (f64, f64), clock: &str) {
        let counts: Vec<i64> = w.relay_counts().into_iter().map(|c| c as i64).collect();
        let name = |i: &usize| self.names[*i].clone();
        let mut f = json!({
            "tick": t,
            "accepted": accepted.iter().map(name).collect::<Vec<_>>(),
            "points": per_player(&self.names, &w.points),
            "charge": per_player(&self.names, &w.charge),
            "relays": per_player(&self.names, &counts),
            "refused": rep.refused.iter().map(name).collect::<Vec<_>>(),
            "contested": rep.contested.iter().map(name).collect::<Vec<_>>(),
        });
        if clock != "logical" {
            f["since_start_ms"] = json!(timing.0);
            f["close_lateness_ms"] = json!(timing.1);
        }
        self.frames.push(f);
    }

    pub fn accept(&mut self, kind: &str, bot: &str, tick: u32, plan: &Plan, remaining_ms: Option<f64>, contract: i64) {
        let mut e = json!({"event": kind, "bot": bot, "tick": tick, "contract_revision": contract,
                           "plan": serde_json::to_value(plan).unwrap()});
        if let Some(r) = remaining_ms {
            e["remaining_ms"] = json!(r);
        }
        self.events.push(e);
    }

    pub fn rejection(&mut self, bot: &str, tick: u32, submitted_tick: Option<i64>, status: &str) {
        self.events.push(json!({"event": "http_rejection", "bot": bot, "tick": tick,
                                "submitted_tick": submitted_tick, "status": status}));
    }

    pub fn ledger(&mut self, tick: u32, bot: &str, entries: &[LedgerEntry]) {
        self.events.push(json!({"event": "visible_ledger", "bot": bot, "tick": tick, "entries": entries}));
    }

    pub fn finish(&mut self, w: &World) {
        self.root.insert("final_scores".into(), per_player(&self.names, &w.points));
    }

    pub fn to_value(&self) -> Value {
        let mut r = self.root.clone();
        r.insert("frames".into(), Value::Array(self.frames.clone()));
        r.insert("events".into(), Value::Array(self.events.clone()));
        Value::Object(r)
    }
}

pub struct ArbiterLog {
    pub v: Value,
}

impl ArbiterLog {
    pub fn start(s: &Scenario, rules: &str) -> ArbiterLog {
        ArbiterLog {
            v: json!({"match_id": s.match_id, "seed": s.seed, "rules_impl": rules,
                      "params": s.params, "initial_rules": s.initial_rules,
                      "hidden_schedule": s.schedule, "rule_changes": [], "ticks": []}),
        }
    }
    pub fn rule_change(&mut self, t: u32, ch: &BTreeMap<String, i64>, now: &RuleValues) {
        self.v["rule_changes"].as_array_mut().unwrap().push(json!({"tick": t, "changes": ch, "rules": now}));
    }
    pub fn tick(&mut self, t: u32, w: &World, rep: &StepReport) {
        // compact: hp of every relay only every tick for small boards
        let mut relays: Vec<Value> = Vec::new();
        if w.relays.len() <= 400 {
            let mut v: Vec<_> = w.relays.iter().collect();
            v.sort_by_key(|(p, _)| (p.1, p.0));
            relays = v.into_iter().map(|(p, r)| json!([p.0, p.1, r.owner, r.hp])).collect();
        }
        self.v["ticks"].as_array_mut().unwrap().push(json!({
            "tick": t, "rules": w.rules, "deaths": rep.deaths,
            "invalid": rep.invalid.iter().map(|(i, why)| json!([w.players[*i], why])).collect::<Vec<_>>(),
            "relays": relays,
        }));
    }
}

pub fn explicit_from_start(start: &Value) -> Explicit {
    Explicit::from_rows(start["terrain"].as_array().map(|v| v.as_slice()).unwrap_or(&[]))
}
