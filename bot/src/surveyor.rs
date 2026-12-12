//! Wire adapter for the Surveyor, Pack, Ring and CustomsV2 policies benchmarked in escape-bench.

use crate::policy::{Plan, Policy, Status, Turn};
use escape_bench::{
    api::Arena,
    customs_v2::{CustomsV2, Variant},
    pack, surveyor,
};
use serde_json::{json, Value};
use std::{sync::Mutex, time::Duration};

const ROUND_TURNS: u64 = 900;
const FIRST_TURN: u64 = 1;

#[derive(Default)]
pub struct Surveyor {
    session: Mutex<Session>,
}

#[derive(Default)]
struct Session {
    policy: Controller,
    last_frame: Option<(String, u32, Option<String>)>,
}

enum Controller {
    Surveyor(Box<surveyor::Policy>),
    Pack(pack::Patrol),
    Ring(pack::Patrol),
    Customs(Box<CustomsV2>, Variant),
}

impl Default for Controller {
    fn default() -> Self {
        Self::Surveyor(Box::default())
    }
}

impl Surveyor {
    pub fn customs2() -> Self {
        Self::customs(Variant::Customs2)
    }

    pub fn customs21() -> Self {
        Self::customs(Variant::Customs21)
    }

    fn customs(variant: Variant) -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Customs(Box::default(), variant),
                last_frame: None,
            }),
        }
    }

    pub fn ring() -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Ring(pack::Patrol::default()),
                last_frame: None,
            }),
        }
    }

    pub fn pack() -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Pack(pack::Patrol::default()),
                last_frame: None,
            }),
        }
    }
}

fn arena(state: &Value) -> Option<Arena> {
    let round = state.get("roundId")?.as_str()?;
    if round.is_empty() || u32::try_from(state.get("turnNo")?.as_u64()?).is_err() {
        return None;
    }

    // The test API sends resource positions without a pile size.
    // Preserve explicit counts when present and assume one otherwise.
    let mut wire = state.clone();
    for kind in ["coins", "cheese"] {
        if let Some(piles) = wire.get_mut(kind).and_then(Value::as_array_mut) {
            for pile in piles.iter_mut().filter_map(Value::as_array_mut) {
                if pile.len() == 2 {
                    pile.push(json!(1));
                }
            }
        }
    }
    if let Some(moves) = wire.get_mut("moves").and_then(Value::as_array_mut) {
        for result in moves.iter_mut().filter_map(Value::as_object_mut) {
            // An omitted alive flag is insufficient to identify an evacuation.
            result.entry("alive").or_insert(Value::Bool(true));
        }
    }
    serde_json::from_value(wire).ok()
}

impl Policy for Surveyor {
    fn normalize_strategy(&self, candidate: &Value) -> Result<Value, String> {
        let config = candidate
            .as_object()
            .ok_or("DatsEscape strategy must be a JSON object")?;
        if config
            .keys()
            .any(|key| !matches!(key.as_str(), "round_turns" | "first_turn"))
        {
            return Err("DatsEscape strategy accepts only round_turns and first_turn".into());
        }
        let round_turns = config
            .get("round_turns")
            .map_or(Some(ROUND_TURNS), Value::as_u64);
        let round_turns = round_turns
            .filter(|turns| (1..=u64::from(u32::MAX)).contains(turns))
            .ok_or("round_turns must be a positive 32-bit integer")?;
        let first_turn = config
            .get("first_turn")
            .map_or(Some(FIRST_TURN), Value::as_u64);
        let first_turn = first_turn
            .filter(|turn| *turn <= 1)
            .ok_or("first_turn must be 0 or 1")?;
        Ok(json!({ "round_turns": round_turns, "first_turn": first_turn }))
    }

    fn turn(&self, state: &Value, strategy: &Value) -> Turn {
        let frame = arena(state);
        let wait_label = if frame.is_some() {
            "wait"
        } else {
            "invalid_observation"
        };
        let action = frame.and_then(|arena| {
            let mut session = self.session.lock().unwrap();
            if let Some((round, turn, action)) = session.last_frame.as_ref() {
                if *round == arena.round_id {
                    if *turn == arena.turn_no {
                        return action.clone();
                    }
                    if arena.turn_no < *turn {
                        return None;
                    }
                }
            }
            let total = strategy["round_turns"].as_u64().unwrap_or(ROUND_TURNS);
            let first = strategy["first_turn"].as_u64().unwrap_or(FIRST_TURN);
            let elapsed = u64::from(arena.turn_no).saturating_sub(first);
            let remaining = total.saturating_sub(elapsed) as u32;
            let action = if remaining > 0 {
                let size = || {
                    state
                        .get("size")
                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                };
                let command = match &mut session.policy {
                    Controller::Surveyor(p) => p.decide(&arena, remaining),
                    Controller::Pack(p) => p.decide(&arena, remaining),
                    Controller::Ring(p) => p.ring(&arena, size()),
                    Controller::Customs(p, variant) => p.run(&arena, size(), *variant),
                };
                if command.recall {
                    Some(json!({"mice": command.mice, "recall": true}).to_string())
                } else if command.mice.is_empty() {
                    None
                } else {
                    Some(json!({"mice": command.mice}).to_string())
                }
            } else {
                None
            };
            session.last_frame = Some((arena.round_id, arena.turn_no, action.clone()));
            action
        });
        Turn {
            should_submit: action.is_some(),
            fallback: action.unwrap_or_else(|| wait_label.into()),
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

    fn status(&self, state: &Value) -> Status {
        Status {
            points: state["score"].clone(),
            ..Status::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(round: &str, turn: u32) -> Value {
        json!({
            "roundId": round, "turnNo": turn, "nextTurnIn": 1.0,
            "mice": [{"id":"m1", "position":[5,9], "facing":"up", "hp":100, "speed":5}],
            "walls": [[4,9],[6,9]], "cells": [[5,9],[5,8],[5,7],[5,6],[5,5]],
            "cheese": [[5,6]], "coins": [[5,7], [5,8,3]]
        })
    }

    #[test]
    fn ring_uses_server_size_and_falls_back_to_pack_without_it() {
        let mut state = frame("ring", 10);
        state["mice"] = json!([
            {"id":"m1","position":[411,15],"facing":"down","hp":100,"speed":5},
            {"id":"m2","position":[400,15],"facing":"down","hp":100,"speed":5},
            {"id":"m3","position":[420,15],"facing":"down","hp":100,"speed":5}
        ]);
        state["cells"] = json!([
            [411, 15],
            [411, 16],
            [411, 17],
            [411, 18],
            [411, 19],
            [411, 20],
            [400, 15],
            [420, 15]
        ]);
        let config = json!({});
        let regular = Surveyor::pack().turn(&state, &config).fallback;
        assert_eq!(Surveyor::ring().turn(&state, &config).fallback, regular);
        state["size"] = json!([823, 823]);
        let ring = Surveyor::ring().turn(&state, &config).fallback;
        assert_ne!(ring, regular);
        let cmd: Value = serde_json::from_str(&ring).unwrap();
        assert_eq!(
            cmd["mice"][0]["path"],
            json!([[411, 16], [411, 17], [411, 18], [411, 19]])
        );
    }

    #[test]
    fn customs_accepts_live_size_and_repeated_frames() {
        for policy in [Surveyor::customs2(), Surveyor::customs21()] {
            check_customs_frames(policy);
        }
    }

    fn check_customs_frames(policy: Surveyor) {
        let mut state = frame("customs2", 40);
        state["size"] = json!([823, 823]);
        state["enemy"] =
            json!([{"id":"other","position":[5,7],"facing":"up","hp":30,"seenBy":["m1"]}]);
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let cmd = policy.turn(&state, &config);
        assert!(cmd.should_submit);
        assert_eq!(cmd.fallback, policy.turn(&state, &config).fallback);
        assert_eq!(
            serde_json::from_str::<Value>(&cmd.fallback).unwrap()["mice"][0]["target"],
            "other"
        );
        assert!(!policy.turn(&frame("customs2", 39), &config).should_submit);
        assert!(
            !policy
                .turn(&json!({"roundId":"new","turnNo":1}), &config)
                .should_submit
        );
    }

    #[test]
    fn pack_attacks_then_recalls_and_skips_empty_frames() {
        let policy = Surveyor::pack();
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let mut state = frame("pack", 4);
        state["enemy"] = json!([{"id":"e","position":[5,7],"facing":"up","hp":30,"seenBy":["m1"]}]);
        let turn = policy.turn(&state, &config);
        assert!(turn.should_submit);
        assert_eq!(policy.turn(&state, &config).fallback, turn.fallback);
        let cmd: Value = serde_json::from_str(&turn.fallback).unwrap();
        assert_eq!(cmd["mice"][0]["target"], "e");
        assert_eq!(cmd["mice"][0]["path"], json!([[5, 8], [5, 7]]));
        let recall = policy.turn(&frame("pack", 5), &config);
        assert!(recall.should_submit);
        assert_eq!(
            serde_json::from_str::<Value>(&recall.fallback).unwrap(),
            json!({"recall":true,"mice":[]})
        );
        assert!(
            !policy
                .turn(&json!({"roundId":"pack","turnNo":6}), &config)
                .should_submit
        );
    }

    #[test]
    fn delegates_to_the_bench_policy_and_keeps_round_state() {
        let policy = Surveyor::default();
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let mut reference = surveyor::Policy::default();
        for (round, turn) in [("r1", 1), ("r1", 2), ("r2", 1)] {
            let state = frame(round, turn);
            let observation = arena(&state).unwrap();
            assert_eq!(
                serde_json::to_value(&observation.cheese).unwrap(),
                json!([[5, 6, 1]])
            );
            assert_eq!(
                serde_json::to_value(&observation.coins).unwrap(),
                json!([[5, 7, 1], [5, 8, 3]])
            );
            let expected = reference.decide(&observation, 901 - turn);
            let issued = policy.turn(&state, &config);
            assert!(issued.should_submit);
            let command: Value = serde_json::from_str(&issued.fallback).unwrap();
            assert_eq!(command, json!({"mice": expected.mice}));
            assert_eq!(policy.turn(&state, &config).fallback, issued.fallback);
        }
        assert!(!policy.turn(&frame("r2", 901), &config).should_submit);
        assert!(!policy.turn(&frame("r2", 900), &config).should_submit);
    }

    #[test]
    fn handles_reports_without_an_alive_flag_and_checks_config() {
        let mut state = frame("r1", 2);
        state["moves"] = json!([{"mouseId":"other","completed":true,"position":[5,9]}]);
        assert!(arena(&state).unwrap().moves[0].alive);
        assert!(arena(&json!({"roundId":"r","turnNo":-1})).is_none());
        let policy = Surveyor::default();
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let rejected = policy.turn(&json!({"roundId":"r","turnNo":-1}), &config);
        assert!(!rejected.should_submit);
        assert_eq!(rejected.fallback, "invalid_observation");
        for config in [
            json!({"first_turn": 2}),
            json!({"round_turns": 0}),
            json!({"analyzer": "hybrid"}),
        ] {
            assert!(policy.normalize_strategy(&config).is_err());
        }
    }
}
