//! Replays recorded Python journals through the Rust engine and compares
//! every transition.
//!
//! Three journal shapes are recognised:
//! * `experiment` — runner journals (`artifacts/snake-full-stack/*-runs`):
//!   initial world + seats + per-tick actions/outcomes. The world is
//!   regenerated from the seed with the Python-compatible RNG, checked against
//!   `initial_world`, then every tick is advanced with the logged actions and
//!   the outcomes are compared field by field.
//! * `live` — `game-bot live-match` `match.jsonl.gz` (and Rust arena logs):
//!   per tick the full world, every player observation, applied commands,
//!   targets, collision causes and outcomes are compared.
//! * `run` — `game-bot run` `.game-bot/matches/*.jsonl`: per tick the world
//!   frame, the player observation, all actions and outcomes are compared.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{bail, Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

use crate::geom::{add, direction, parse_point};
use crate::journal::read_lines;
use crate::mechanic::{MatchConfig, RuleChange};
use crate::snake::SnakeGame;

#[derive(Default, Debug)]
pub struct Tally {
    pub ticks: u64,
    pub transitions: u64,
    pub collisions: u64,
    pub rewards: u64,
    pub respawns: u64,
    pub wraps: u64,
    pub redirects: u64,
    pub rule_activations: u64,
    pub observations: u64,
    pub worlds: u64,
    pub mismatches: Vec<Value>,
    pub field_mismatches: BTreeMap<String, u64>,
}

impl Tally {
    fn mismatch(&mut self, field: &str, detail: Value) {
        *self.field_mismatches.entry(field.to_string()).or_default() += 1;
        if self.mismatches.len() < 20 {
            let mut d = detail;
            d["field"] = json!(field);
            self.mismatches.push(d);
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ticks": self.ticks, "transitions": self.transitions, "collisions": self.collisions,
            "rewards": self.rewards, "respawns": self.respawns, "wraps": self.wraps,
            "redirects": self.redirects, "rule_activations": self.rule_activations,
            "observations_compared": self.observations, "worlds_compared": self.worlds,
            "mismatch_count": self.field_mismatches.values().sum::<u64>(),
            "mismatch_fields": self.field_mismatches, "first_mismatches": self.mismatches,
        })
    }
}

fn outcome_fields(t: &mut Tally, tick: u64, bot: &str, ours: &Value, theirs: &Value) {
    for key in ["collision", "reward", "respawned", "points_delta", "head"] {
        if ours[key] != theirs[key] {
            t.mismatch(
                key,
                json!({"tick": tick, "bot": bot, "rust": ours[key], "python": theirs[key]}),
            );
        }
    }
}

fn count_events(
    t: &mut Tally,
    game_before: &Value,
    actions: &IndexMap<String, String>,
    outcomes: &IndexMap<String, Value>,
) {
    for (bot, o) in outcomes {
        t.transitions += 1;
        if o["collision"] == json!(true) {
            t.collisions += 1;
        }
        if o["reward"].as_i64().unwrap_or(0) != 0 {
            t.rewards += 1;
        }
        if o["respawned"] == json!(true) {
            t.respawns += 1;
        }
        let action = actions[bot].as_str();
        if let (Some(d), Some(head), Some(after)) = (
            direction(action),
            parse_point(&game_before["snakes"][bot]["body"][0]),
            parse_point(&o["head"]),
        ) {
            let nominal = add(head, d);
            if nominal != after {
                let wrapped = (0..2).any(|i| (nominal[i] - after[i]).abs() > 1);
                if wrapped {
                    t.wraps += 1;
                } else {
                    t.redirects += 1;
                }
            }
        }
    }
}

fn map_size(v: &Value) -> Option<[i32; 3]> {
    parse_point(v)
}

fn rule_changes_from(events: &[Value]) -> Vec<RuleChange> {
    events
        .iter()
        .map(|e| RuleChange {
            effective_tick: e["effective_tick"].as_u64().unwrap_or(0) as u32,
            changes: e["changes"].as_object().cloned().unwrap_or_default(),
            visibility: e["visibility"].as_str().unwrap_or("hidden").to_string(),
            reason: e["reason"].as_str().unwrap_or("").to_string(),
        })
        .collect()
}

fn compare_world(t: &mut Tally, tick: u64, ours: &Value, theirs: &Value) {
    t.worlds += 1;
    let mut keys: Vec<&String> = theirs
        .as_object()
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    keys.retain(|k| *k != "obstacles_static");
    for k in keys {
        if ours.get(k.as_str()) != theirs.get(k.as_str()) {
            t.mismatch(&format!("world.{k}"), json!({"tick": tick}));
        }
    }
}

/// Replay a journal (auto-detected shape). `seed` is only needed for `run` logs,
/// which do not record it.
pub fn replay_file(path: &Path, seed: Option<i128>) -> Result<Value> {
    let rows: Vec<Value> = read_lines(path)?.collect::<Result<_>>()?;
    let first = rows.first().context("empty journal")?;
    if first["event"] == "match_started" && first.get("initial_world").is_some() {
        replay_experiment(path, &rows)
    } else if first["event"] == "match_started" && first.get("profiles").is_some() {
        replay_live(path, &rows)
    } else if rows.iter().any(|r| r["event"] == "turn") {
        replay_run(path, &rows, seed)
    } else {
        bail!("unrecognised journal {}", path.display())
    }
}

fn finish(path: &Path, kind: &str, layout: &str, initial: bool, t: Tally, extra: Value) -> Value {
    let mut v = json!({"file": path.to_string_lossy(), "kind": kind, "layout": layout,
        "initial_world_reproduced": initial});
    if let Value::Object(m) = t.to_json() {
        v.as_object_mut().unwrap().extend(m);
    }
    if let Value::Object(m) = extra {
        v.as_object_mut().unwrap().extend(m);
    }
    v
}

fn replay_experiment(path: &Path, rows: &[Value]) -> Result<Value> {
    let start = &rows[0];
    let world = &start["initial_world"];
    let seats: Vec<String> = start["seats"]
        .as_array()
        .context("seats")?
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect();
    let size = map_size(&world["size"]).context("size")?;
    let mut options = Map::new();
    let layout = match size {
        [16, 16, 6] => {
            let spawns: Map<String, Value> = seats
                .iter()
                .map(|n| (n.clone(), world["snakes"][n]["body"][0].clone()))
                .collect();
            options.insert("spawns".into(), Value::Object(spawns));
            "py-arena"
        }
        [32, 32, 8] => "py-shared",
        [64, 64, 12] => "py-large",
        other => bail!("no Python layout for size {other:?}"),
    };
    options.insert("layout".into(), json!(layout));
    options.insert("rules".into(), world["rules"].clone());
    let changes: Vec<Value> = rows
        .iter()
        .filter(|r| r["event"] == "private_rule_change")
        .cloned()
        .collect();
    options.insert(
        "schedule".into(),
        serde_json::to_value(rule_changes_from(&changes))?,
    );
    let seed = start["seed"].as_i64().context("seed")? as i128;
    let config = MatchConfig {
        match_id: start["id"].as_str().unwrap_or("replay").into(),
        seed,
        turns: start["turns"].as_u64().context("turns")? as u32,
        participants: seats.clone(),
        options,
    };
    let mut game = SnakeGame::create(&config)?;
    let mut t = Tally::default();
    let ours = game.snapshot_json(true);
    let initial = ["obstacles", "food", "snakes", "size"]
        .iter()
        .all(|k| ours[*k] == world[*k]);
    if !initial {
        for k in ["obstacles", "food", "snakes"] {
            if ours[k] != world[k] {
                t.mismatch(&format!("initial.{k}"), json!({}));
            }
        }
        return Ok(finish(path, "experiment", layout, false, t, json!({})));
    }
    for row in rows.iter().filter(|r| r["event"] == "tick") {
        let tick = row["tick"].as_u64().unwrap_or(0);
        let logged = row["actions"].as_object().context("actions")?;
        let actions: IndexMap<String, String> = seats
            .iter()
            .map(|n| (n.clone(), logged[n].as_str().unwrap_or("wait").to_string()))
            .collect();
        let before = game.snapshot_json(false);
        let changed_before = game.rule_revision;
        let res = game.advance(&actions)?;
        if game.rule_revision != changed_before {
            t.rule_activations += 1;
        }
        t.ticks += 1;
        count_events(&mut t, &before, &actions, &res.outcomes);
        for (bot, ours) in &res.outcomes {
            outcome_fields(&mut t, tick, bot, ours, &row["outcomes"][bot]);
        }
    }
    let mut extra = json!({});
    if let Some(standing) = rows
        .iter()
        .find(|r| r["event"] == "match_finished")
        .and_then(|r| r["standing"].as_array())
    {
        let mut agree = 0;
        for s in standing {
            let name = s["name"].as_str().unwrap_or("");
            match game.snake(name) {
                Some(snake)
                    if json!(snake.points) == s["points"]
                        && json!(snake.collisions) == s["collisions"] =>
                {
                    agree += 1
                }
                _ => t.mismatch("final_standing", json!({"bot": name, "python": s})),
            }
        }
        extra = json!({"final_standings_agree": agree, "final_standings_total": standing.len()});
    }
    Ok(finish(path, "experiment", layout, true, t, extra))
}

fn live_options(start: &Value) -> Result<(Map<String, Value>, String)> {
    if let Some(options) = start.get("engine_options").and_then(Value::as_object) {
        let layout = options
            .get("layout")
            .and_then(Value::as_str)
            .unwrap_or("sparse")
            .to_string();
        return Ok((options.clone(), layout));
    }
    let size = map_size(&start["map"]).context("map")?;
    if size != [32, 32, 8] {
        bail!("live journal without engine_options must be a 32×32×8 Python live match");
    }
    let mut o = Map::new();
    o.insert("layout".into(), json!("py-shared"));
    o.insert("rule_scenario".into(), start["rule_scenario"].clone());
    o.insert("shuffle_rules".into(), start["rules_shuffled"].clone());
    Ok((o, "py-shared".into()))
}

fn replay_live(path: &Path, rows: &[Value]) -> Result<Value> {
    let start = &rows[0];
    let names: Vec<String> = start["profiles"]
        .as_object()
        .context("profiles")?
        .keys()
        .cloned()
        .collect();
    let (options, layout) = live_options(start)?;
    let config = MatchConfig {
        match_id: start["id"].as_str().unwrap_or("replay").into(),
        seed: start["seed"].as_i64().context("seed")? as i128,
        turns: start["turns"].as_u64().context("turns")? as u32,
        participants: names.clone(),
        options,
    };
    let mut game = SnakeGame::create(&config)?;
    let mut t = Tally::default();
    let mut initial = None;
    let static_obstacles = start
        .get("static")
        .and_then(|s| s.get("obstacles"))
        .cloned();
    if let Some(obstacles) = &static_obstacles {
        if game.snapshot_json(true)["obstacles"] != *obstacles {
            t.mismatch("static.obstacles", json!({}));
        }
    }
    for row in rows.iter().filter(|r| r["event"] == "tick") {
        let tick = row["tick"].as_u64().unwrap_or(0);
        game.activate_rules_public();
        game.observed_tick = game.tick as i64;
        let with_static = row["world"].get("obstacles").is_some();
        let ours = game.snapshot_json(with_static);
        if initial.is_none() {
            initial = Some(ours == row["world"]);
        }
        compare_world(&mut t, tick, &ours, &row["world"]);
        if let Some(obs) = row["observations"].as_object() {
            for (bot, theirs) in obs {
                t.observations += 1;
                if game.observe_json(bot) != *theirs {
                    t.mismatch("observation", json!({"tick": tick, "bot": bot}));
                }
            }
        }
        let applied: IndexMap<String, String> = names
            .iter()
            .map(|n| {
                (
                    n.clone(),
                    row["applied"][n].as_str().unwrap_or("wait").to_string(),
                )
            })
            .collect();
        let revision = game.rule_revision;
        let res = game.advance(&applied)?;
        if game.rule_revision != revision
            || row["world"]["rule_change"]["effective_tick"].as_u64() == Some(tick)
        {
            t.rule_activations += 1;
        }
        t.ticks += 1;
        count_events(&mut t, &ours, &applied, &res.outcomes);
        for (bot, o) in &res.outcomes {
            outcome_fields(&mut t, tick, bot, o, &row["outcomes"][bot]);
        }
        for key in ["targets", "collision_causes"] {
            if res.extra[key] != row[key] {
                t.mismatch(
                    key,
                    json!({"tick": tick, "rust": res.extra[key], "python": row[key]}),
                );
            }
        }
    }
    if let Some(fin) = rows.iter().find(|r| r["event"] == "match_finished") {
        let with_static = fin["world"].get("obstacles").is_some();
        compare_world(
            &mut t,
            game.tick as u64,
            &game.snapshot_json(with_static),
            &fin["world"],
        );
    }
    Ok(finish(
        path,
        "live",
        &layout,
        initial.unwrap_or(false),
        t,
        json!({}),
    ))
}

const SEATS16: [[i32; 3]; 4] = crate::snake::geometry::SEATS16;

fn replay_run(path: &Path, rows: &[Value], seed: Option<i128>) -> Result<Value> {
    let turns: Vec<&Value> = rows.iter().filter(|r| r["event"] == "turn").collect();
    let first = turns.first().context("no turns")?;
    let world0 = &first["frame"]["world"];
    let names: Vec<String> = world0["snakes"]
        .as_object()
        .context("snakes")?
        .keys()
        .cloned()
        .collect();
    let player = parse_point(&world0["snakes"]["player"]["body"][0]).context("player start")?;
    let seat = (0..4)
        .find(|s| SEATS16[*s] == player)
        .context("unknown seat")?;
    let total = turns.len() as u32;
    let tiles = turns
        .iter()
        .find_map(|r| r["observation"].get("tiles"))
        .cloned();
    let motion = tiles.map(|t| {
        if t[0].get("clock").is_some() {
            "movement-compound"
        } else {
            "movement"
        }
    });
    let announced = turns.iter().any(|r| {
        r["observation"]["public_rule_revision"]
            .as_i64()
            .unwrap_or(0)
            > 0
    });
    let hidden = turns
        .iter()
        .any(|r| r["frame"]["world"]["rule_revision"].as_i64().unwrap_or(0) > 0);
    let scenario = if announced {
        "announced"
    } else if hidden {
        "hidden"
    } else {
        "fixed"
    };
    let mut options = Map::new();
    options.insert("layout".into(), json!("py-arena"));
    options.insert("seat".into(), json!(seat));
    options.insert("rule_scenario".into(), json!(scenario));
    if let Some(m) = motion {
        options.insert("motion".into(), json!(m));
    }
    let candidates: Vec<i128> = match seed {
        Some(s) => vec![s],
        None => (0..=1000).collect(),
    };
    let mut chosen = None;
    for s in candidates {
        let config = MatchConfig {
            match_id: "replay".into(),
            seed: s,
            turns: total,
            participants: names.clone(),
            options: options.clone(),
        };
        let game = SnakeGame::create(&config)?;
        let ours = game.snapshot_json(true);
        if ours["obstacles"] == world0["obstacles"] && ours["food"] == world0["food"] {
            chosen = Some((s, game));
            break;
        }
    }
    let Some((seed, mut game)) = chosen else {
        let mut t = Tally::default();
        t.mismatch(
            "initial.world",
            json!({"note": "no seed in 0..=1000 reproduces the first frame"}),
        );
        return Ok(finish(path, "run", "py-arena", false, t, json!({})));
    };
    let mut t = Tally::default();
    for row in turns {
        let tick = row["tick"].as_u64().unwrap_or(0);
        game.activate_rules_public();
        game.observed_tick = game.tick as i64;
        let ours = game.snapshot_json(true);
        compare_world(&mut t, tick, &ours, &row["frame"]["world"]);
        t.observations += 1;
        if game.observe_json("player") != row["observation"] {
            t.mismatch("observation", json!({"tick": tick, "bot": "player"}));
        }
        let mut actions: IndexMap<String, String> = IndexMap::new();
        for n in &names {
            let a = if n == "player" {
                row["action"].as_str().unwrap_or("wait").to_string()
            } else {
                row["frame"]["opponents"][n]["action"]
                    .as_str()
                    .unwrap_or("wait")
                    .to_string()
            };
            actions.insert(n.clone(), a);
        }
        let revision = game.rule_revision;
        let res = game.advance(&actions)?;
        if game.rule_revision != revision
            || row["frame"]["world"]["rule_change"]["effective_tick"].as_u64() == Some(tick)
        {
            t.rule_activations += 1;
        }
        t.ticks += 1;
        count_events(&mut t, &ours, &actions, &res.outcomes);
        let theirs: HashMap<String, Value> = row["frame"]["outcomes"]
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        for (bot, o) in &res.outcomes {
            outcome_fields(&mut t, tick, bot, o, &theirs[bot]);
        }
    }
    Ok(finish(
        path,
        "run",
        "py-arena",
        true,
        t,
        json!({"seed": seed as i64, "seat": seat, "rule_scenario": scenario, "motion": motion}),
    ))
}
