//! Wire adapter for the Surveyor, Pack, Ring and CustomsV2 policies benchmarked in escape-bench.

use crate::policy::{Plan, Policy, Status, Turn};
use escape_bench::{
    api::Arena,
    convoy::{Convoy, Style},
    courier::Courier,
    courier2::Courier2,
    customs_genome::Genome,
    customs_v2::{CustomsV2, Variant},
    lineup::{Bot, EXPERIMENTS},
    pack, surveyor,
};
use serde_json::{json, Value};
use std::{sync::Mutex, time::Duration};

mod rotation;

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
    Customs22(Box<CustomsV2>),
    FrozenCustoms(Box<CustomsV2>),
    Courier(Box<Courier>),
    Courier2(Box<Courier2>),
    Convoy(Box<Convoy>),
    Experiment(Bot),
    Rotate(Box<rotation::Rotation>),
}

impl Default for Controller {
    fn default() -> Self {
        Self::Surveyor(Box::default())
    }
}

impl Surveyor {
    /// Explicit opt-ins only. Use exactly the implementation scored by arena.
    pub fn experiment(name: &str) -> Option<Self> {
        if !EXPERIMENTS.contains(&name) {
            return None;
        }
        Some(Self {
            session: Mutex::new(Session {
                policy: Controller::Experiment(Bot::by_name(name)?),
                last_frame: None,
            }),
        })
    }

    pub fn rotate25(events: &[Value]) -> Self {
        Self::rotate(events, rotation::Schedule::Rotate25)
    }

    pub fn rotate26(events: &[Value]) -> Self {
        Self::rotate(events, rotation::Schedule::Rotate26)
    }

    fn rotate(events: &[Value], schedule: rotation::Schedule) -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Rotate(Box::new(rotation::Rotation::restore(events, schedule))),
                last_frame: None,
            }),
        }
    }

    pub fn convoy(style: Style) -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Convoy(Box::new(Convoy::new(style))),
                last_frame: None,
            }),
        }
    }

    pub fn courier2() -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Courier2(Box::default()),
                last_frame: None,
            }),
        }
    }

    pub fn courier() -> Self {
        Self {
            session: Mutex::new(Session {
                policy: Controller::Courier(Box::default()),
                last_frame: None,
            }),
        }
    }

    pub fn customs2() -> Self {
        Self::customs(Variant::Customs2)
    }

    pub fn customs21() -> Self {
        Self::customs(Variant::Customs21)
    }

    pub fn customs22() -> Self {
        Self::frozen_customs(Controller::Customs22(Box::new(CustomsV2::customs22())))
    }

    pub fn customs23() -> Self {
        Self::frozen_customs(Controller::FrozenCustoms(Box::new(CustomsV2::customs23())))
    }

    pub fn customs24() -> Self {
        Self::frozen_customs(Controller::FrozenCustoms(Box::new(CustomsV2::customs24())))
    }

    pub fn customs25() -> Self {
        Self::frozen_customs(Controller::FrozenCustoms(Box::new(CustomsV2::customs25())))
    }

    pub fn customs26() -> Self {
        Self::frozen_customs(Controller::FrozenCustoms(Box::new(CustomsV2::customs26())))
    }

    pub fn customs27() -> Self {
        Self::frozen_customs(Controller::FrozenCustoms(Box::new(CustomsV2::customs27())))
    }

    pub fn customs28() -> Self {
        Self::frozen_customs(Controller::FrozenCustoms(Box::new(CustomsV2::customs28())))
    }

    fn frozen_customs(policy: Controller) -> Self {
        Self {
            session: Mutex::new(Session {
                policy,
                last_frame: None,
            }),
        }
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
    // Recent test-server frames omit active even on rolling balls. Treat
    // unknown activity as a threat, preserving explicit disarmed states.
    if let Some(traps) = wire.get_mut("traps").and_then(Value::as_array_mut) {
        for trap in traps.iter_mut().filter_map(Value::as_object_mut) {
            if trap.get("type").and_then(Value::as_str) == Some("ball") {
                trap.entry("active").or_insert(Value::Bool(true));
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
            .any(|key| !matches!(key.as_str(), "round_turns" | "first_turn" | "genome"))
        {
            return Err("unknown DatsEscape strategy field".into());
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
        let mut normalized = json!({ "round_turns": round_turns, "first_turn": first_turn });
        if let Some(value) = config.get("genome") {
            let genes = serde_json::from_value::<Genome>(value.clone())
                .map_err(|e| format!("invalid Customs genome: {e}"))?;
            match &self.session.lock().unwrap().policy {
                Controller::Customs(_, Variant::Customs21) => normalized["genome"] = json!(genes),
                // The JSON is an assertion for 2.2. Keep the same canonical strategy
                // and the support planner, including across saved revisions.
                Controller::Customs22(bot) if genes == bot.genome() => {}
                Controller::Customs22(_) => {
                    return Err("customs22 requires its built-in experiment-50 genome".into());
                }
                _ => return Err("genome requires customs21 or customs22".into()),
            }
        }
        Ok(normalized)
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
                    Controller::Courier(p) => p.decide(&arena, size()?),
                    Controller::Courier2(p) => p.decide(&arena, size()?),
                    controller @ (Controller::Experiment(_) | Controller::Rotate(_)) => {
                        let [w, h] = size()?;
                        if w != h || !(3..=2048).contains(&w) {
                            return None;
                        }
                        let bot = match controller {
                            Controller::Experiment(bot) => bot,
                            Controller::Rotate(rotation) => rotation.select(&arena.round_id)?,
                            _ => unreachable!(),
                        };
                        bot.decide(&arena, remaining, w)
                    }
                    Controller::Convoy(p) => p.decide(&arena, size()?, remaining),
                    Controller::Pack(p) => p.decide(&arena, remaining),
                    Controller::Ring(p) => p.ring(&arena, size()),
                    Controller::Customs22(p) | Controller::FrozenCustoms(p) => {
                        p.decide_timed(&arena, size(), remaining)
                    }
                    Controller::Customs(p, variant) => {
                        if *variant == Variant::Customs21 {
                            let genes = match strategy.get("genome") {
                                Some(v) => serde_json::from_value::<Genome>(v.clone()).ok()?,
                                None => Genome::default(),
                            };
                            // Do not mix observations between revisions. Repeated frames
                            // have already returned the cached order for this turn.
                            if p.genome() != genes {
                                **p = CustomsV2::with_genome(genes);
                            }
                        }
                        p.run(&arena, size(), *variant)
                    }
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

    fn take_round_policy(&self) -> Option<(&'static str, &'static str)> {
        match &mut self.session.lock().unwrap().policy {
            Controller::Rotate(rotation) => rotation.take_assignment(),
            _ => None,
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
    fn loaded_courier_ends_on_exit_and_reuses_the_order_for_duplicate_frames() {
        for policy in [Surveyor::courier(), Surveyor::courier2()] {
            check_courier_exit(policy);
        }
    }

    fn check_courier_exit(policy: Surveyor) {
        let mut state = frame("delivery", 10);
        state["size"] = json!([11, 11]);
        state["mice"][0]["pocket"] = json!({"coins": 4});
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let action = policy.turn(&state, &config);
        assert!(action.should_submit);
        assert_eq!(action.fallback, policy.turn(&state, &config).fallback);
        let cmd: Value = serde_json::from_str(&action.fallback).unwrap();
        assert_eq!(
            cmd["mice"][0]["path"],
            json!([[5, 8], [5, 7], [5, 6], [5, 5]])
        );
    }

    #[test]
    fn rotate25_keeps_rounds_across_retries_restarts_and_stale_frames() {
        let policy = Surveyor::rotate25(&[]);
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let state = |id, tick| {
            let mut s = frame(id, tick);
            s["size"] = json!([11, 11]);
            s
        };
        let mut invalid = state("bad", 10);
        invalid["size"] = json!([11, 10]);
        assert!(!policy.turn(&invalid, &config).should_submit);
        assert!(policy.take_round_policy().is_none());

        let a = state("a", 19);
        let b = state("b", 7);
        let first = policy.turn(&a, &config);
        assert_eq!(first.fallback, Surveyor::experiment("tide-drive").unwrap().turn(&a, &config).fallback);
        assert_eq!(policy.take_round_policy(), Some(("rotate25", "tide-drive")));
        assert_eq!(first.fallback, policy.turn(&a, &config).fallback);
        policy.turn(&state("a", 51), &config);
        assert!(policy.take_round_policy().is_none());
        let next = policy.turn(&b, &config);
        assert_eq!(next.fallback, Surveyor::customs25().turn(&b, &config).fallback);
        assert_eq!(policy.take_round_policy(), Some(("rotate25", "customs25")));

        let resumed = Surveyor::rotate25(&[
            json!({"event": "round_policy", "mode": "rotate25", "round_id": "a", "policy": "tide-drive"}),
            json!({"event": "round_policy", "mode": "rotate25", "round_id": "b", "policy": "customs25"}),
            json!({"event": "turn", "round_id": "unrelated"}),
        ]);
        assert_eq!(resumed.turn(&b, &config).fallback, next.fallback);
        assert!(resumed.take_round_policy().is_none());
        assert!(!resumed.turn(&a, &config).should_submit);
        assert!(resumed.take_round_policy().is_none());
        resumed.turn(&state("c", 1), &config);
        assert_eq!(resumed.take_round_policy(), Some(("rotate25", "tide-drive")));
    }

    #[test]
    fn rotate26_starts_with_customs_and_resumes_tide_without_advancing_twice() {
        let old = json!({"event":"round_policy","mode":"rotate25","round_id":"old","policy":"tide-drive"});
        let p = Surveyor::rotate26(std::slice::from_ref(&old));
        let config = p.normalize_strategy(&json!({})).unwrap();
        let state = |id, tick| {
            let mut s = frame(id, tick);
            s["size"] = json!([823, 823]);
            s
        };
        let a = state("a", 1);
        let b = state("b", 4);
        let first = p.turn(&a, &config);
        assert_eq!(first.fallback, Surveyor::customs26().turn(&a, &config).fallback);
        assert_eq!(p.take_round_policy(), Some(("rotate26", "customs26")));
        assert_eq!(first.fallback, p.turn(&a, &config).fallback);
        p.turn(&state("a", 600), &config);
        assert!(p.take_round_policy().is_none());
        let next = p.turn(&b, &config);
        assert_eq!(next.fallback, Surveyor::experiment("tide-drive26").unwrap().turn(&b, &config).fallback);
        assert_eq!(p.take_round_policy(), Some(("rotate26", "tide-drive26")));
        let resumed = Surveyor::rotate26(&[
            old,
            json!({"event":"round_policy","mode":"rotate26","round_id":"a","policy":"customs26"}),
            json!({"event":"round_policy","mode":"rotate26","round_id":"b","policy":"tide-drive26"}),
        ]);
        assert_eq!(resumed.turn(&b, &config).fallback, next.fallback);
        assert!(!resumed.turn(&a, &config).should_submit);
        assert!(resumed.take_round_policy().is_none());
        resumed.turn(&state("c", 1), &config);
        assert_eq!(resumed.take_round_policy(), Some(("rotate26", "customs26")));
    }

    #[test]
    fn experiments_use_the_same_turn_and_valid_dimensions() {
        for &name in EXPERIMENTS {
            let policy = Surveyor::experiment(name).unwrap();
            let config = policy.normalize_strategy(&json!({})).unwrap();
            let mut state = frame("test", 42);
            state["size"] = json!([823, 822]);
            assert!(!policy.turn(&state, &config).should_submit);
            state["size"] = json!([11, 11]);
            let command = policy.turn(&state, &config);
            assert!(command.should_submit);
            assert_eq!(command.fallback, policy.turn(&state, &config).fallback);
            state["turnNo"] = json!(41);
            assert!(!policy.turn(&state, &config).should_submit);
        }
        assert!(Surveyor::experiment("customs21").is_none());
        assert!(Surveyor::experiment("unknown").is_none());
    }

    #[test]
    fn convoy_reuses_the_order_and_requires_valid_dimensions() {
        let policy = Surveyor::convoy(Style::Balanced);
        let mut state = frame("convoy", 1);
        let config = policy.normalize_strategy(&json!({})).unwrap();
        assert!(!policy.turn(&state, &config).should_submit);
        state["size"] = json!([11, 11]);
        state["mice"][0]["pocket"] = json!({"coins":5});
        let action = policy.turn(&state, &config);
        assert!(action.should_submit);
        assert_eq!(action.fallback, policy.turn(&state, &config).fallback);
        let cmd: Value = serde_json::from_str(&action.fallback).unwrap();
        assert_eq!(
            cmd["mice"][0]["path"],
            json!([[5, 8], [5, 7], [5, 6], [5, 5]])
        );
        state["turnNo"] = json!(901);
        assert!(!policy.turn(&state, &config).should_submit);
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
        for policy in [
            Surveyor::customs2(),
            Surveyor::customs21(),
            Surveyor::customs22(),
            Surveyor::customs23(),
            Surveyor::customs24(),
            Surveyor::customs25(),
            Surveyor::customs26(),
            Surveyor::customs28(),
            Surveyor::customs27(),
        ] {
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
    fn customs22_accepts_only_its_exact_experiment_50_file() {
        let p = Surveyor::customs22();
        let mut saved: Value = serde_json::from_str(include_str!(
            "../../escape-bench/results/customs-genome/balance-7x8/experiment-50.json"
        ))
        .unwrap();
        assert_eq!(
            p.normalize_strategy(&saved).unwrap(),
            p.normalize_strategy(&json!({})).unwrap()
        );
        saved["first_turn"] = json!(0);
        saved["round_turns"] = json!(600);
        assert_eq!(
            p.normalize_strategy(&saved).unwrap(),
            json!({"first_turn": 0, "round_turns": 600})
        );
        saved["genome"]["immune_min_damage"] = json!(49);
        assert!(p.normalize_strategy(&saved).unwrap_err().contains("experiment-50"));
        assert!(Surveyor::customs21().normalize_strategy(&saved).is_ok());
        assert!(Surveyor::customs2().normalize_strategy(&saved).is_err());
    }

    #[test]
    fn frozen_customs_reset_and_check_personal_attack_and_team_recall() {
        for p in [
            Surveyor::customs22(),
            Surveyor::customs23(),
            Surveyor::customs24(),
            Surveyor::customs25(),
            Surveyor::customs26(),
            Surveyor::customs28(),
        ] {
            check_frozen_customs(p, false);
        }
        check_frozen_customs(Surveyor::customs27(), true);
    }

    #[test]
    #[ignore = "requires a local match journal in ESCAPE_JOURNAL"]
    fn customs28_matches_selected_arena_policy_on_recordings() {
        use std::io::{BufRead, BufReader};
        let f = std::fs::File::open(std::env::var("ESCAPE_JOURNAL").unwrap()).unwrap();
        let start = std::env::var("ESCAPE_START_ROUND").unwrap();
        let stop = std::env::var("ESCAPE_STOP_BEFORE_ROUND").unwrap();
        let selected = Surveyor::frozen_customs(Controller::Experiment(Bot::by_name("m28-7").unwrap()));
        let policy = Surveyor::customs28();
        let config = policy.normalize_strategy(&json!({})).unwrap();
        let mut frames = 0;
        let mut ended = false;
        for line in BufReader::new(f).lines() {
            let row: Value = serde_json::from_str(&line.unwrap()).unwrap();
            if row["event"] != "turn" {
                continue;
            }
            let a = &row["observation"];
            if a["roundId"] == stop {
                ended = true;
                break;
            }
            if frames == 0 && a["roundId"] != start {
                continue;
            }
            let x = policy.turn(a, &config);
            let y = selected.turn(a, &config);
            assert!(x.should_submit == y.should_submit && x.fallback == y.fallback,
                    "mismatch at frame {frames}");
            frames += 1;
        }
        assert!(frames > 0 && ended);
        println!("identical decisions on {frames} frames");
    }

    #[test]
    fn customs27_uses_public_time_for_last_six_turns() {
        let p = Surveyor::customs27();
        for first in [0, 1] {
            let config = p.normalize_strategy(&json!({"first_turn": first})).unwrap();
            let round = format!("end-{first}");
            for left in [7, 6, 1] {
                let mut a = frame(&round, first + 900 - left);
                a["size"] = json!([823, 823]);
                let cmd = p.turn(&a, &config);
                assert!(cmd.should_submit);
                assert_eq!(cmd.fallback, p.turn(&a, &config).fallback);
                let body: Value = serde_json::from_str(&cmd.fallback).unwrap();
                assert_eq!(body["recall"] == true, left > 6);
                assert_eq!(body["mice"].as_array().unwrap().len(), usize::from(left <= 6));
            }
        }
    }

    fn check_frozen_customs(p: Surveyor, delay: bool) {
        assert!(p.normalize_strategy(&json!({"genome": Genome::default()})).is_err());
        let config = p.normalize_strategy(&json!({})).unwrap();
        let mut a = frame("one", 90);
        a["size"] = json!([823, 823]);
        a["enemy"] = json!([{"id":"e","position":[5,7],"facing":"up","hp":30,"seenBy":["m1"]}]);
        let decide = |a: &Value| -> Value {
            serde_json::from_str(&p.turn(a, &config).fallback).unwrap()
        };
        let hit = decide(&a);
        assert_eq!(hit["mice"][0]["target"], "e");
        a["enemy"][0]["immunityTurns"] = json!(1);
        assert_eq!(decide(&a), hit);
        a["roundId"] = json!("two");
        a["turnNo"] = json!(1);
        let immune = decide(&a);
        assert_eq!(immune["recall"] == true, !delay);
        assert!(immune["mice"].as_array().unwrap().iter().all(|m| m["target"].is_null()));
        assert_eq!(decide(&a), immune);
        a["turnNo"] = json!(2);
        a["enemy"][0]["immunityTurns"] = json!(0);
        a["enemy"][0]["seenBy"] = json!(["m2"]);
        assert_eq!(decide(&a)["recall"], true);
        a["turnNo"] = json!(3);
        a["enemy"][0]["seenBy"] = json!(["m1"]);
        a["mice"][0]["dashCooldown"] = json!(1);
        let cooling = decide(&a);
        assert_eq!(cooling["recall"] == true, !delay);
        assert!(cooling["mice"].as_array().unwrap().iter().all(|m| m["target"].is_null()));
        a["enemy"] = json!([]);
        for n in 2..=7 {
            a["turnNo"] = json!(n + 2);
            a["mice"].as_array_mut().unwrap().push(json!({
                "id":format!("m{n}"),"position":[n+10,9],"facing":"up","hp":100,"speed":5
            }));
            let cmd = decide(&a);
            assert_eq!(cmd["recall"] == true, n == 2);
            assert_eq!(cmd["mice"].as_array().unwrap().len(), if n == 2 { 0 } else { n });
        }
    }

    #[test]
    fn genome_is_opt_in_for_customs21_and_applies_on_the_next_frame() {
        let policy = Surveyor::customs21();
        let config = json!({"genome": Genome::founders()[2]});
        assert!(Surveyor::customs2().normalize_strategy(&config).is_err());
        assert!(Surveyor::ring().normalize_strategy(&config).is_err());
        assert!(policy.normalize_strategy(&json!({"genome": {}})).is_err());
        let tuned = policy.normalize_strategy(&config).unwrap();
        let base = policy.normalize_strategy(&json!({})).unwrap();
        let mut state = frame("customs21", 1);
        state["size"] = json!([823, 823]);
        state["enemy"] =
            json!([{"id":"other","position":[5,7],"facing":"down","hp":100,"seenBy":["m1"]}]);
        let attack = policy.turn(&state, &base).fallback;
        assert!(attack.contains("other"));
        assert_eq!(policy.turn(&state, &tuned).fallback, attack);
        state["turnNo"] = json!(2);
        let recall = policy.turn(&state, &tuned).fallback;
        assert_eq!(
            serde_json::from_str::<Value>(&recall).unwrap()["recall"],
            true
        );
        state["turnNo"] = json!(3);
        assert_eq!(policy.turn(&state, &base).fallback, attack);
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
    fn only_a_ball_without_an_activity_flag_defaults_to_dangerous() {
        let mut state = frame("rolling", 1);
        state["traps"] = json!([
            {"position":[5,7],"type":"ball","facing":"down"},
            {"position":[7,5],"type":"ball","facing":"left","active":false},
            {"position":[7,8],"type":"ball","facing":"right","active":true},
            {"position":[6,5],"type":"hatch"}
        ]);
        let parsed = arena(&state).unwrap();
        let active: Vec<_> = parsed.traps.iter().map(|b| b.active).collect();
        assert_eq!(active, [true, false, true, false]);
        assert!(state["traps"][0].get("active").is_none());
    }

    #[test]
    fn topup_resets_the_search_deadline_for_a_respawned_mouse_with_the_same_id() {
        let policy = Surveyor::experiment("tide-topup").unwrap();
        let config = policy.normalize_strategy(&json!({})).unwrap();
        // One unexplored branch immediately next to the known exit.
        let mut state = json!({
            "roundId":"same", "size":[31,31], "cells":[[14,15],[15,15]],
            "walls":[[13,15],[14,16]],
            "mice":[{"id":"carrier","position":[14,15],"hp":100,"speed":8,"pocket":{"coins":2}}]
        });
        for i in 1..=4 {
            state["mice"].as_array_mut().unwrap().push(json!({
                "id":format!("other{i}"),"position":[i,1],"hp":100,"speed":8
            }));
        }
        let path = |turn: u32| {
            let mut s = state.clone();
            s["turnNo"] = json!(turn);
            let cmd: Value = serde_json::from_str(&policy.turn(&s, &config).fallback).unwrap();
            let mice = cmd["mice"].as_array().unwrap();
            mice.iter().find(|m| m["id"] == "carrier").unwrap()["path"].clone()
        };
        assert_eq!(path(1), json!([[14,14]]));
        assert_eq!(path(5), json!([[15,15]]));
        let empty = json!({"roundId":"same","turnNo":6,"size":[31,31]});
        assert!(!policy.turn(&empty, &config).should_submit);
        assert_eq!(path(12), json!([[14,14]]));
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
