//! `report.json` for a snake match journal — a port of
//! `game_bot.live_report.summarize` (same keys, same order, same checks).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{bail, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

use crate::geom::{add, direction, parse_point};
use crate::journal::read_lines;

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

pub fn p95(values: &[f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    if values.len() == 1 {
        return json!(values[0]);
    }
    let mut data = values.to_vec();
    data.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = 100usize;
    let m = data.len() - 1;
    let (j, delta) = ((95 * m) / n, (95 * m) % n);
    let v = (data[j] * (n - delta) as f64 + data[j + 1] * delta as f64) / n as f64;
    json!(round3(v))
}

fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut d = values.to_vec();
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = d.len();
    Some(if n % 2 == 1 {
        d[n / 2]
    } else {
        (d[n / 2 - 1] + d[n / 2]) / 2.0
    })
}

#[derive(Default)]
struct Stats(HashMap<&'static str, i64>, Option<i64>);

impl Stats {
    fn add(&mut self, key: &'static str, v: i64) {
        *self.0.entry(key).or_default() += v;
    }
    fn get(&self, key: &str) -> i64 {
        self.0.get(key).copied().unwrap_or(0)
    }
}

pub fn summarize(path: &Path) -> Result<Value> {
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut first: Option<Value> = None;
    let mut finished: Option<Value> = None;
    let mut counts: IndexMap<String, Stats> = IndexMap::new();
    let mut ticks = 0u64;
    let (mut arrivals, mut overruns) = (Vec::new(), Vec::new());
    let mut reasons: IndexMap<String, i64> = IndexMap::new();
    let mut rejections: IndexMap<String, i64> = IndexMap::new();
    let mut examples = Map::new();
    let mut rule_changes = Vec::new();
    let mut exit_codes = Map::new();
    for row in read_lines(path)? {
        let row = row?;
        match row["event"].as_str().unwrap_or("") {
            "match_started" => {
                counts = row["profiles"]
                    .as_object()
                    .map(|p| p.keys().map(|k| (k.clone(), Stats::default())).collect())
                    .unwrap_or_default();
                first = Some(row);
            }
            "match_finished" => finished = Some(row),
            "worker_exit" => exit_codes = row["codes"].as_object().cloned().unwrap_or_default(),
            "move_rejected" => {
                let reason = row["reason"].as_str().unwrap_or("").to_string();
                *rejections.entry(reason.clone()).or_default() += 1;
                if let Some(s) = counts.get_mut(row["bot"].as_str().unwrap_or("")) {
                    let key: &'static str = match reason.as_str() {
                        "late" => "rejected_late",
                        "future" => "rejected_future",
                        "duplicate" => "rejected_duplicate",
                        "illegal" => "rejected_illegal",
                        _ => "rejected_malformed",
                    };
                    s.add(key, 1);
                }
                if reason == "late" && !examples.contains_key("late_command") {
                    examples.insert("late_command".into(), row.clone());
                }
            }
            "tick" => {
                let tick = row["tick"].as_u64().unwrap_or(u64::MAX);
                let applied: HashSet<&str> = row["applied"]
                    .as_object()
                    .map(|m| m.keys().map(String::as_str).collect())
                    .unwrap_or_default();
                let names: HashSet<&str> = counts.keys().map(String::as_str).collect();
                if tick != ticks || applied != names {
                    bail!("Tick {tick} is missing from the shared match log.");
                }
                let commands = row["commands"].as_object().cloned().unwrap_or_default();
                if commands
                    .values()
                    .any(|c| c["remaining_ms_at_receipt"].as_f64().unwrap_or(0.0) < 0.0)
                {
                    bail!("Tick {tick} accepted a command after the deadline.");
                }
                ticks += 1;
                overruns.push(row["close_overrun_ms"].as_f64().unwrap_or(0.0));
                let change = &row["world"]["rule_change"];
                if change.is_object() && change["effective_tick"].as_u64() == Some(tick) {
                    rule_changes.push(change.clone());
                }
                let missed: HashSet<&str> = row["missed"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let lives = first.as_ref().and_then(|f| f["lives"].as_i64());
                for (name, stats) in counts.iter_mut() {
                    let before = &row["world"]["snakes"][name];
                    let outcome = &row["outcomes"][name];
                    let alive = before["body"].as_array().is_some_and(|b| !b.is_empty());
                    stats.add("active_ticks", alive as i64);
                    stats.add("accepted", commands.contains_key(name) as i64);
                    stats.add("missed", missed.contains(name.as_str()) as i64);
                    stats.add("food_points", outcome["reward"].as_i64().unwrap_or(0));
                    let action = row["applied"][name].as_str().unwrap_or("wait");
                    if outcome["collision"].as_bool() == Some(true) {
                        let causes: Vec<Value> = row["collision_causes"]
                            .get(name)
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        for c in &causes {
                            *reasons
                                .entry(c.as_str().unwrap_or("").to_string())
                                .or_default() += 1;
                        }
                        let revision = row["world"]["rule_revision"].as_i64().unwrap_or(0);
                        stats.add(
                            if revision == 0 {
                                "before_change"
                            } else {
                                "after_change"
                            },
                            1,
                        );
                        let details = json!({"tick": tick, "bot": name, "action": action,
                            "target": row["targets"][name], "causes": causes});
                        if missed.contains(name.as_str())
                            && !examples.contains_key("fallback_collision")
                        {
                            examples.insert("fallback_collision".into(), details.clone());
                        }
                        if causes.iter().any(|c| c == "same_target")
                            && !examples.contains_key("simultaneous_target")
                        {
                            let target = &row["targets"][name];
                            let bots: Vec<&String> = row["targets"]
                                .as_object()
                                .map(|m| {
                                    m.iter()
                                        .filter(|(_, t)| *t == target)
                                        .map(|(b, _)| b)
                                        .collect()
                                })
                                .unwrap_or_default();
                            let mut d = details.clone();
                            d["bots"] = json!(bots);
                            examples.insert("simultaneous_target".into(), d);
                        }
                        if Some(before["collisions"].as_i64().unwrap_or(0) + 1) == lives {
                            stats.1 = Some(tick as i64);
                            if !examples.contains_key("elimination") {
                                examples.insert("elimination".into(), details);
                            }
                        }
                    }
                    if alive {
                        let target = parse_point(&row["targets"][name]);
                        let head = parse_point(&before["body"][0]);
                        if let (Some(target), Some(head), Some(d)) =
                            (target, head, direction(action))
                        {
                            let nominal = add(head, d);
                            if target != nominal {
                                stats.add("wrapped_moves", 1);
                                if outcome["collision"].as_bool() != Some(true) {
                                    stats.add("successful_wraps", 1);
                                    if !examples.contains_key("successful_wrap") {
                                        examples.insert(
                                            "successful_wrap".into(),
                                            json!({"tick": tick, "bot": name, "from": before["body"][0],
                                                "action": action, "nominal": nominal, "actual": target,
                                                "fallback": missed.contains(name.as_str())}),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    if let Some(command) = commands.get(name) {
                        arrivals.push(command["remaining_ms_at_receipt"].as_f64().unwrap_or(0.0));
                        let decision = &command["decision"];
                        stats.add(
                            "native_failures",
                            (decision["native_failure"].as_bool() == Some(true)) as i64,
                        );
                        let learned = &decision["learned"];
                        if !learned.is_null() && learned != &json!(false) && learned != &json!({}) {
                            stats.add("learned", 1);
                            if !examples.contains_key("learned_rule") {
                                examples.insert(
                                    "learned_rule".into(),
                                    json!({"tick": tick, "bot": name, "signal": learned}),
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let (Some(first), Some(finished)) = (first, finished) else {
        bail!("The live match log does not contain a complete match.");
    };
    if ticks != first["turns"].as_u64().unwrap_or(0) {
        bail!("The live match log does not contain a complete match.");
    }
    let names: HashSet<&str> = counts.keys().map(String::as_str).collect();
    let exits: HashSet<&str> = exit_codes.keys().map(String::as_str).collect();
    if names != exits || exit_codes.values().any(|c| c.as_i64() != Some(0)) {
        bail!("One or more live match workers failed to exit cleanly.");
    }
    let lives = first["lives"].as_i64().unwrap_or(0);
    let mut standings: Vec<Value> = counts
        .iter()
        .map(|(name, s)| {
            let snake = &finished["world"]["snakes"][name];
            let profile = &first["profiles"][name];
            let collisions = snake["collisions"].as_i64().unwrap_or(0);
            json!({
                "bot": name, "family": profile["family"], "points": snake["points"],
                "backend": profile.get("backend").cloned().unwrap_or(json!("python")),
                "model": profile.get("model").cloned().unwrap_or(Value::Null),
                "collisions": collisions, "lives_left": lives - collisions,
                "survived": collisions < lives,
                "on_board": snake["body"].as_array().is_some_and(|b| !b.is_empty()),
                "eliminated_tick": s.1,
                "active_ticks": s.get("active_ticks"), "accepted": s.get("accepted"), "missed": s.get("missed"),
                "food_points": s.get("food_points"), "before_change": s.get("before_change"),
                "after_change": s.get("after_change"), "wrapped_moves": s.get("wrapped_moves"),
                "successful_wraps": s.get("successful_wraps"), "learned": s.get("learned"),
                "rejected_late": s.get("rejected_late"), "native_failures": s.get("native_failures"),
            })
        })
        .collect();
    standings.sort_by(|a, b| {
        let key = |r: &Value| {
            (
                -r["points"].as_i64().unwrap_or(0),
                r["collisions"].as_i64().unwrap_or(0),
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| a["bot"].as_str().cmp(&b["bot"].as_str()))
    });
    for (rank, row) in standings.iter_mut().enumerate() {
        row["rank"] = json!(rank + 1);
    }
    let sum = |k: &str| {
        standings
            .iter()
            .map(|r| r[k].as_i64().unwrap_or(0))
            .sum::<i64>()
    };
    let count = |k: &str| {
        standings
            .iter()
            .filter(|r| r[k].as_bool() == Some(true))
            .count()
    };
    let report_file = directory.join("report.json");
    let change_tick = rule_changes
        .first()
        .map(|c| c["effective_tick"].clone())
        .unwrap_or(Value::Null);
    let report = json!({
        "match_id": first["id"], "seed": first["seed"], "map": first["map"], "bots": counts.len(),
        "turns": ticks, "tick_ms": first["tick_ms"], "elapsed_seconds": finished["elapsed_seconds"],
        "rule_scenario": first.get("rule_scenario").cloned().unwrap_or(Value::Null),
        "rules_shuffled": first.get("rules_shuffled").cloned().unwrap_or(json!(false)),
        "lives": first["lives"], "change_tick": change_tick, "rule_changes": rule_changes,
        "survivors": count("survived"), "on_board": count("on_board"),
        "commands_accepted": sum("accepted"), "commands_missing": sum("missed"),
        "rejected": rejections, "collision_causes": reasons,
        "collisions": sum("collisions"), "successful_wraps": sum("successful_wraps"),
        "learned_bots": standings.iter().filter(|r| r["learned"].as_i64().unwrap_or(0) > 0).map(|r| r["bot"].clone()).collect::<Vec<_>>(),
        "median_remaining_ms": median(&arrivals).map(round3),
        "close_overrun_p95_ms": p95(&overruns), "standings": standings,
        "target_bots": {}, "e2e_examples": examples,
        "log": path.to_string_lossy(), "report": report_file.to_string_lossy(),
    });
    std::fs::write(&report_file, serde_json::to_string_pretty(&report)? + "\n")?;
    Ok(report)
}
