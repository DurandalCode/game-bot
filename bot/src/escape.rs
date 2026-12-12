//! DatsEscape policy: adapts `/api/arena` snapshots to `escape_strategy::layer` and
//! turns its orders into the `/api/move` body.
//!
//! Wire format (confirmed against the test server on 2026-12-11):
//! move `{"id", "path": [[x,y],..]}`, turn `{"id", "facing": "up|right|down|left"}`,
//! dash `{"id", "target": enemyId, "path": [..], "boost": true}`, heal `{"id", "heal": n}`.

use crate::policy::{Plan, Policy, Turn};
use escape_strategy::layer::{
    Action, Ally, Ball, Dir, Enemy, Landmark, LandmarkReport, MoveEvidence, Observation, Resource,
    Stationary, Terrain, Trigger, Visible, WorldModel,
};
use std::collections::HashMap;
use escape_strategy::{Mouse, Pos, ANALYZERS};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

const DEFAULT_ROUND_TURNS: i64 = 900;

#[derive(Default)]
pub struct Escape {
    world: Mutex<WorldModel>,
    /// Last (round, turn) and the action decided for it, so a repeated call is idempotent.
    last: Mutex<Option<(String, i64, Option<String>, Value)>>,
    /// Paths ordered on the given turn, used to read the server's `moves` report next turn.
    sent: Mutex<(i64, HashMap<String, Vec<Pos>>)>,
}

fn pos(v: &Value) -> Option<Pos> {
    Some((v.get(0)?.as_i64()? as i32, v.get(1)?.as_i64()? as i32))
}

fn dir(v: &Value) -> Option<Dir> {
    Some(match v.as_str()? {
        "up" => Dir::Up,
        "right" => Dir::Right,
        "down" => Dir::Down,
        "left" => Dir::Left,
        _ => return None,
    })
}

fn dir_name(d: Dir) -> &'static str {
    match d {
        Dir::Up => "up",
        Dir::Right => "right",
        Dir::Down => "down",
        Dir::Left => "left",
    }
}

fn int(v: &Value) -> i32 {
    v.as_i64().unwrap_or(0) as i32
}

fn positions(v: &Value) -> Vec<Pos> {
    v.as_array().map(|a| a.iter().filter_map(pos).collect()).unwrap_or_default()
}

fn resource(name: &str) -> Option<Resource> {
    Some(match name {
        "coins" | "coin" => Resource::Coins,
        "cheese" => Resource::Cheese,
        "boots" => Resource::Boots,
        "belt" => Resource::Belt,
        "armor" => Resource::Armor,
        "cap" => Resource::Cap,
        _ => return None,
    })
}

/// Converts one arena snapshot. Fields not yet seen on the server are read defensively.
pub fn observation(
    state: &Value,
    round_turns: i64,
    sent: &(i64, HashMap<String, Vec<Pos>>),
) -> Option<Observation> {
    let turn = state["turnNo"].as_i64()?;
    let prev = (turn - 1) as i32;
    let mut moves = Vec::new();
    let mut landmarks = Vec::new();
    if sent.0 == turn - 1 {
        for m in state["moves"].as_array().into_iter().flatten() {
            let Some(path) = m["mouseId"].as_str().and_then(|id| sent.1.get(id)) else { continue };
            let steps = (m["steps"].as_u64().unwrap_or(0) as usize).min(path.len());
            let crossed = path[..steps].to_vec();
            if m["completed"] == true {
                moves.push(MoveEvidence { turn: prev, crossed, confirmed_wall: None });
                continue;
            }
            let Some(&blocked) = path.get(steps) else { continue };
            match m["reason"].as_str() {
                Some("spawn") => {
                    landmarks.push(LandmarkReport { turn: prev, pos: blocked, landmark: Landmark::Spawn });
                    moves.push(MoveEvidence { turn: prev, crossed, confirmed_wall: None });
                }
                Some("wall") | Some("border") => {
                    moves.push(MoveEvidence { turn: prev, crossed, confirmed_wall: Some(blocked) })
                }
                _ => {}
            }
        }
    }
    let mut visible: Vec<Visible> = Vec::new();
    for p in positions(&state["cells"]) {
        visible.push(Visible::passage(p));
    }
    for p in positions(&state["walls"]) {
        visible.push(Visible::cell(p, Terrain::Wall));
    }
    for (key, terrain) in [("exits", Terrain::Exit), ("spawns", Terrain::Spawn)] {
        for p in positions(&state[key]) {
            visible.retain(|c| c.pos != p);
            visible.push(Visible::cell(p, terrain));
        }
    }
    if let Some(p) = pos(&state["exit"]) {
        visible.retain(|c| c.pos != p);
        visible.push(Visible::cell(p, Terrain::Exit));
    }
    for key in ["items", "loot", "resources"] {
        for item in state[key].as_array().into_iter().flatten() {
            let Some(p) = pos(&item["position"]) else { continue };
            let Some(kind) = item["type"].as_str().or(item["kind"].as_str()).and_then(resource) else { continue };
            let amount = item["amount"].as_i64().or(item["count"].as_i64()).unwrap_or(1) as i32;
            match visible.iter_mut().find(|c| c.pos == p) {
                Some(cell) => cell.loot.push((kind, amount)),
                None => {
                    let mut cell = Visible::passage(p);
                    cell.loot.push((kind, amount));
                    visible.push(cell);
                }
            }
        }
    }
    for p in positions(&state["cheese"]) {
        match visible.iter_mut().find(|c| c.pos == p) {
            Some(cell) => cell.loot.push((Resource::Cheese, 1)),
            None => {
                let mut cell = Visible::passage(p);
                cell.loot.push((Resource::Cheese, 1));
                visible.push(cell);
            }
        }
    }
    for p in state["bags"].as_array().into_iter().flatten().filter_map(|b| pos(&b["position"]).or_else(|| pos(b))) {
        match visible.iter_mut().find(|c| c.pos == p) {
            Some(cell) => cell.bag = true,
            None => visible.push(Visible { bag: true, ..Visible::passage(p) }),
        }
    }
    let mice = state["mice"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["hp"].as_i64().unwrap_or(1) > 0)
        .filter_map(|m| {
            let equipment = &m["equipment"];
            Some(Ally {
                mouse: Mouse {
                    id: m["id"].as_str()?.to_owned(),
                    pos: pos(&m["position"])?,
                    hp: int(&m["hp"]),
                    coins: int(&m["pocket"]["coins"]),
                    cheese: int(&m["pocket"]["cheese"]),
                    boots: int(&equipment["boots"]) > 0,
                    belt: int(&equipment["belt"]) > 0,
                    armor: int(&equipment["armor"]) > 0,
                    cap: int(&equipment["cap"]) > 0,
                },
                facing: dir(&m["facing"]).unwrap_or(Dir::Up),
                dash_ready: m["dashCooldown"].as_i64().map(|c| c <= 0),
            })
        })
        .collect();
    let enemies = [&state["enemy"], &state["enemies"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|e| {
            Some(Enemy {
                id: e["id"].as_str()?.to_owned(),
                pos: pos(&e["position"])?,
                facing: dir(&e["facing"]).unwrap_or(Dir::Up),
                hp: int(&e["hp"]),
                coins: int(&e["pocket"]["coins"]),
                seen_by: e["seenBy"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default(),
                immune: e["immunityTurns"].as_i64().map(|t| t > 0),
            })
        })
        .collect();
    let traps: Vec<&Value> = state["traps"].as_array().into_iter().flatten().collect();
    let triggers = traps
        .iter()
        .filter(|t| t["active"] == false)
        .filter_map(|t| {
            let trap = match t["type"].as_str()? {
                "hatch" => Stationary::Hatch,
                "teleport" => Stationary::Teleport,
                _ => return None,
            };
            Some(Trigger { pos: pos(&t["position"])?, trap, turn: prev })
        })
        .collect();
    let balls = state["balls"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(traps.iter().copied().filter(|t| t["type"] == "ball"))
        .enumerate()
        .filter_map(|(i, b)| {
            Some(Ball {
                id: b["id"].as_str().map_or_else(|| i.to_string(), str::to_owned),
                pos: pos(&b["position"])?,
                direction: dir(&b["direction"]).or_else(|| dir(&b["facing"])),
            })
        })
        .collect();
    Some(Observation {
        round_id: state["roundId"].as_str().unwrap_or_default().to_owned(),
        turn: turn as i32,
        remaining: (round_turns - turn + 1).max(1) as i32,
        score: state["score"].as_i64().unwrap_or(0) as i32,
        mice,
        visible,
        enemies,
        balls,
        triggers,
        moves,
        landmarks,
        ..Default::default()
    })
}

/// One mouse command, or None for "wait".
pub fn command(mouse_id: &str, action: &Action) -> Option<Value> {
    let path = |p: &[Pos]| Value::from(p.iter().map(|&(x, y)| json!([x, y])).collect::<Vec<_>>());
    match action {
        Action::Wait => None,
        Action::Turn(d) => Some(json!({"id": mouse_id, "facing": dir_name(*d)})),
        Action::Move(p) if p.is_empty() => None,
        Action::Move(p) => Some(json!({"id": mouse_id, "path": path(p)})),
        Action::Dash { target, path: p, boost } => {
            let mut c = json!({"id": mouse_id, "target": target, "path": path(p)});
            if *boost {
                c["boost"] = json!(true);
            }
            Some(c)
        }
    }
}

impl Escape {
    fn analyzer(strategy: &Value) -> escape_strategy::Analyzer {
        let name = strategy["analyzer"].as_str().unwrap_or("hybrid");
        ANALYZERS.iter().find(|(n, _)| *n == name).map_or(escape_strategy::hybrid::analyze, |(_, a)| *a)
    }

    /// Returns the `/api/move` body for this snapshot (None: nothing to send) and metrics.
    fn decide(&self, state: &Value, strategy: &Value) -> (Option<String>, Value) {
        let round = state["roundId"].as_str().unwrap_or_default().to_owned();
        let turn = state["turnNo"].as_i64().unwrap_or(-1);
        let mut last = self.last.lock().unwrap();
        if let Some((r, t, action, metrics)) = last.as_ref() {
            if *r == round && *t == turn {
                return (action.clone(), metrics.clone());
            }
        }
        let round_turns = strategy["round_turns"].as_i64().unwrap_or(DEFAULT_ROUND_TURNS);
        let Some(obs) = observation(state, round_turns, &self.sent.lock().unwrap()) else {
            return (None, json!({"error": "unreadable arena snapshot"}));
        };
        let analyze = Self::analyzer(strategy);
        let result = self.world.lock().unwrap().step(obs, analyze);
        let (action, metrics) = match result {
            Err(ignored) => (None, json!({"ignored": format!("{ignored:?}")})),
            Ok(decision) => {
                let paths = decision
                    .orders
                    .iter()
                    .filter_map(|o| match &o.action {
                        Action::Move(p) | Action::Dash { path: p, .. } => Some((o.mouse_id.clone(), p.clone())),
                        _ => None,
                    })
                    .collect();
                *self.sent.lock().unwrap() = (turn, paths);
                let mice: Vec<Value> =
                    decision.orders.iter().filter_map(|o| command(&o.mouse_id, &o.action)).collect();
                let metrics = json!({
                    "options": decision.state.options.len(),
                    "choices": decision.plan.choices.len(),
                    "utility": decision.plan.utility,
                    "orders": decision.orders.len(),
                    "commands": mice.len(),
                });
                ((!mice.is_empty()).then(|| json!({ "mice": mice }).to_string()), metrics)
            }
        };
        *last = Some((round, turn, action.clone(), metrics.clone()));
        (action, metrics)
    }
}

impl Policy for Escape {
    fn normalize_strategy(&self, candidate: &Value) -> Result<Value, String> {
        let mut strategy = if candidate.is_object() { candidate.clone() } else { json!({}) };
        let name = strategy["analyzer"].as_str().unwrap_or("hybrid").to_owned();
        if !ANALYZERS.iter().any(|(n, _)| *n == name) {
            let known: Vec<_> = ANALYZERS.iter().map(|(n, _)| *n).collect();
            return Err(format!("unknown analyzer {name}; use one of {known:?}"));
        }
        strategy["analyzer"] = json!(name);
        Ok(strategy)
    }

    fn turn(&self, state: &Value, strategy: &Value) -> Turn {
        let (action, _) = self.decide(state, strategy);
        Turn {
            should_submit: action.is_some(),
            fallback: action.unwrap_or_else(|| "wait".into()),
            candidates: vec![],
            safe_actions: vec![],
        }
    }

    fn search_budget(&self, _strategy: &Value) -> Duration {
        Duration::ZERO
    }

    fn plan(&self, _state: &Value, _strategy: &Value, _budget: Duration) -> Option<Plan> {
        None
    }

    fn review_metrics(&self, state: &Value, strategy: &Value, _recent: &[Value]) -> Value {
        self.decide(state, strategy).1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_snapshot_produces_valid_move_body() {
        let state = json!({
            "roundId": "r1", "turnNo": 1, "nextTurnIn": 1.0,
            "mice": [{"id": "m1", "position": [5, 9], "facing": "up", "hp": 100, "speed": 5,
                      "immunityTurns": 0, "dashCooldown": 0, "pocket": {"cheese": 0, "coins": 0},
                      "equipment": {"boots": 0, "belt": 0, "armor": 0, "cap": 0}}],
            "walls": [[4, 9], [6, 9]],
            "cells": [[5, 8], [5, 7], [5, 6], [5, 5], [5, 9]]
        });
        let policy = Escape::default();
        let strategy = policy.normalize_strategy(&json!({})).unwrap();
        let none = (0, HashMap::new());
        assert_eq!(observation(&state, 900, &none).unwrap().remaining, 900);
        let turn = policy.turn(&state, &strategy);
        assert_eq!(turn.fallback, policy.turn(&state, &strategy).fallback, "repeat call is idempotent");
        if turn.should_submit {
            let body: Value = serde_json::from_str(&turn.fallback).unwrap();
            for m in body["mice"].as_array().unwrap() {
                assert_eq!(m["id"], "m1");
                assert!(m.get("path").is_some() || m.get("facing").is_some() || m.get("target").is_some());
            }
        }
    }

    #[test]
    fn commands_use_server_field_names() {
        assert_eq!(command("a", &Action::Turn(Dir::Left)).unwrap(), json!({"id": "a", "facing": "left"}));
        assert_eq!(command("a", &Action::Wait), None);
        let dash = Action::Dash { target: "e".into(), path: vec![(1, 0), (2, 0)], boost: true };
        assert_eq!(command("a", &dash).unwrap(), json!({"id": "a", "target": "e", "path": [[1, 0], [2, 0]], "boost": true}));
    }
}
