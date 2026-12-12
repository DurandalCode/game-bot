//! The game loop: observe → choose a move within the deadline → one command per tick.
//!
//! The loop never waits for an analyst. Reviews are handed to the control interface as cases and
//! their results are checked at the next turn boundary against the round and the active revision.

use crate::contract::{Contract, Observation, Reconciled, Submit};
use crate::core::{Core, PendingReview};
use crate::store::{self, Replay};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Settings {
    /// Time kept for sending the command after the planner returns.
    pub send_margin: Duration,
    pub observe_wait: Duration,
    pub review_every: i64,
    pub review_timeout: Duration,
    pub faults: Faults,
    /// Stop after taking this many turns (live runs only bound by it when set).
    pub max_turns: Option<u64>,
}

#[derive(Default)]
pub struct Faults {
    pub planner_fail_at: Option<i64>,
    pub crash_after_send_at: Option<i64>,
    pub stop_before_report: bool,
}

impl Faults {
    /// Test-only fault injection: `planner_fail@T,crash_after_send@T,stop_before_report`.
    pub fn parse(spec: &str) -> Faults {
        let mut faults = Faults::default();
        for item in spec.split(',').map(str::trim).filter(|item| !item.is_empty()) {
            let (name, tick) = item.split_once('@').map_or((item, None), |(n, t)| (n, t.parse().ok()));
            match name {
                "planner_fail" => faults.planner_fail_at = tick,
                "crash_after_send" => faults.crash_after_send_at = tick,
                "stop_before_report" => faults.stop_before_report = true,
                _ => eprintln!("ignoring unknown fault {item}"),
            }
        }
        faults
    }
}

struct Awaiting {
    round_id: String,
    tick: i64,
    action: String,
    revision: u64,
    strategy: Value,
    state: Value,
    uncertain: bool,
}

pub struct Game {
    core: Arc<Core>,
    contract: Box<dyn Contract>,
    settings: Settings,
    highest_sent: BTreeMap<String, i64>,
    finished_rounds: Vec<Value>,
    last_seen: i64,
    awaiting: Option<Awaiting>,
    recent: VecDeque<Value>,
    planning_samples: VecDeque<Value>,
    last_review_turn: Option<String>,
    last_review_tick: i64,
    last_mismatch: Option<Value>,
    last_public_rule_revision: Option<Value>,
    round_accepted: u64,
    round_sends: u64,
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

impl Game {
    pub fn new(core: Arc<Core>, contract: Box<dyn Contract>, settings: Settings, replay: Replay) -> Game {
        Game {
            core, contract, settings,
            highest_sent: replay.highest_sent,
            finished_rounds: replay.finished_rounds,
            last_seen: -1,
            awaiting: None,
            recent: VecDeque::with_capacity(240),
            planning_samples: VecDeque::with_capacity(240),
            last_review_turn: None,
            last_review_tick: 0,
            last_mismatch: None,
            last_public_rule_revision: None,
            round_accepted: replay.accepted as u64,
            round_sends: replay.sends as u64,
        }
    }

    fn set_status(&self, status: &str) {
        self.core.shared().status = status.to_string();
        self.core.signal.notify_all();
    }

    /// Block while paused. Returns false when a stop was requested.
    fn wait_ready(&self) -> bool {
        let mut shared = self.core.shared();
        while shared.paused && !shared.stop {
            shared = self.core.signal.wait_timeout(shared, Duration::from_millis(200))
                .map(|(guard, _)| guard).unwrap_or_else(|p| p.into_inner().0);
        }
        !shared.stop
    }

    pub fn run(&mut self) -> Result<String, String> {
        let mut failures = 0;
        let mut taken: u64 = 0;
        // On the official server a pause only stops commands: observing, and so recording, continues.
        let official = self.contract.name() == "datsescape";
        let outcome = loop {
            let stop = if official { self.core.shared().stop } else { !self.wait_ready() };
            if stop {
                break "stopped";
            }
            let observation = match self.contract.observe(self.last_seen, self.settings.observe_wait) {
                Ok(observation) => {
                    failures = 0;
                    observation
                }
                Err(error) => {
                    failures += 1;
                    self.core.log("observation_error", json!({
                        "consecutive_failures": failures, "error": error.to_string(),
                    }));
                    // The official server may be unavailable between rounds: keep recording until stopped.
                    if failures % 20 == 0 {
                        eprintln!("observation failed {failures} times in a row: {error}");
                        if !official {
                            self.set_status("failed");
                            return Err(format!("observation failed {failures} times: {error}"));
                        }
                    }
                    std::thread::sleep(Duration::from_millis(if official { 500 } else { 50 }));
                    continue;
                }
            };
            if observation.tick < self.last_seen && observation.round_id == self.current_round() {
                continue;
            }
            self.on_observation(&observation);
            if observation.finished {
                self.finish_round(&observation)?;
                break "finished";
            }
            self.last_seen = observation.tick;
            if official {
                let shared = self.core.shared();
                if shared.stop {
                    break "stopped";
                }
                if shared.paused {
                    continue;
                }
            } else if !self.wait_ready() {
                break "stopped";
            }
            let sent = self.highest_sent.get(&observation.round_id).copied().unwrap_or(-1);
            if observation.tick <= sent {
                // Recovery: a command for this turn was sent (maybe before a restart). Never repeat it.
                continue;
            }
            self.take_turn(observation);
            taken += 1;
            if self.settings.max_turns.is_some_and(|max| taken >= max) {
                break "turn_limit";
            }
        };
        Ok(outcome.to_string())
    }

    fn current_round(&self) -> String {
        self.core.shared().round_id.clone().unwrap_or_default()
    }

    fn on_observation(&mut self, observation: &Observation) {
        let previous_round = {
            let mut shared = self.core.shared();
            let previous = shared.round_id.replace(observation.round_id.clone());
            shared.tick = observation.tick;
            let status = self.core.policy.status(&observation.state);
            shared.points = status.points;
            shared.scores = status.scores;
            shared.collisions = status.collisions;
            previous
        };
        if previous_round.as_deref().is_some_and(|round| round != observation.round_id) {
            self.recent.clear();
            self.planning_samples.clear();
            self.last_review_tick = 0;
            self.last_mismatch = None;
        }
        self.reconcile(observation);
        let revision = self.core.policy.rule_revision(&observation.state);
        if !revision.is_null() && self.last_public_rule_revision.as_ref().is_some_and(|last| *last != revision) {
            self.core.shared().review_requested = true;
        }
        self.last_public_rule_revision = Some(revision);
    }

    /// Record the outcome of the previous command from this observation. For a command whose reply
    /// was lost, ask the contract what the arbiter shows; the command is never sent again.
    fn reconcile(&mut self, observation: &Observation) {
        let Some(prior) = self.awaiting.take() else { return };
        if observation.round_id == prior.round_id && observation.tick <= prior.tick && !observation.finished {
            self.awaiting = Some(prior);
            return;
        }
        if prior.uncertain {
            let verdict = if observation.round_id == prior.round_id {
                self.contract.reconcile(prior.tick, &prior.action, Some(observation))
            } else {
                Reconciled::AdvancedUnknown
            };
            let last_action = observation.last.as_ref().filter(|last| last.tick == prior.tick).map(|l| l.action.clone());
            let result = match verdict {
                Reconciled::Accepted => "accepted",
                Reconciled::NotAccepted => "not_accepted",
                Reconciled::AdvancedUnknown => "uncertain_advanced",
                Reconciled::Open => "uncertain_open",
            };
            if verdict == Reconciled::Accepted {
                self.core.shared().counts.accepted += 1;
                self.round_accepted += 1;
            }
            self.core.log_with("reconciled", json!({
                "round_id": prior.round_id, "tick": prior.tick, "action": prior.action, "result": result,
                "arbiter_tick": observation.tick, "applied_action": last_action,
            }), true);
        }
        let Some(last) = observation.last.as_ref().filter(|last| last.tick == prior.tick) else { return };
        if observation.round_id != prior.round_id {
            return;
        }
        let mismatch = self.record_outcome(&prior.state, &prior.strategy, prior.revision, prior.tick, &last.action, Some(&last.outcome));
        self.core.log("turn_outcome", json!({
            "round_id": prior.round_id, "tick": prior.tick, "strategy_revision": prior.revision,
            "action": last.action, "outcome": last.outcome, "rule_mismatch": mismatch,
        }));
    }

    fn record_outcome(&mut self, state: &Value, strategy: &Value, revision: u64, tick: i64, action: &str,
                      outcome: Option<&Value>) -> Value {
        let mismatch = outcome.and_then(|outcome| self.core.policy.mismatch(state, strategy, action, outcome));
        if let Some(found) = &mismatch {
            let mut shared = self.core.shared();
            shared.counts.rule_mismatches += 1;
            if self.last_mismatch.as_ref() != Some(found) {
                shared.review_requested = shared.analyst_enabled;
                self.last_mismatch = Some(found.clone());
            }
        }
        let mut row = self.core.policy.outcome_evidence(state, outcome);
        row.insert("id".into(), json!(format!("turn:{tick}")));
        row.insert("action".into(), json!(action));
        row.insert("strategy_revision".into(), json!(revision));
        row.insert("confirmed".into(), json!(outcome.is_some()));
        row.insert("rule_mismatch".into(), json!(mismatch));
        let row = Value::Object(row);
        if self.recent.back().is_some_and(|last| last["id"] == row["id"]) {
            self.recent.pop_back();
        }
        if self.recent.len() >= 240 {
            self.recent.pop_front();
        }
        self.recent.push_back(row);
        mismatch.unwrap_or(Value::Null)
    }

    fn plan(&mut self, observation: &Observation, strategy: &Value, fallback: &str) -> (String, Value, bool) {
        let remaining = observation.remaining().saturating_sub(self.settings.send_margin);
        let policy_budget = self.core.policy.search_budget(strategy);
        if policy_budget.is_zero() {
            return (fallback.to_string(), Value::Null, true);
        }
        let budget = policy_budget.min(remaining);
        if budget.is_zero() {
            return (fallback.to_string(), json!({"action": fallback, "depth_reached": 0, "expanded_states": 0,
                "stop_reason": "time_budget", "workers_used": 1}), true);
        }
        if self.settings.faults.planner_fail_at == Some(observation.tick) {
            return (fallback.to_string(), Value::Null, false);
        }
        match catch_unwind(AssertUnwindSafe(|| self.core.policy.plan(&observation.state, strategy, budget))) {
            Ok(Some(plan)) => (plan.action, plan.metrics, true),
            _ => (fallback.to_string(), Value::Null, false),
        }
    }

    fn take_turn(&mut self, observation: Observation) {
        let boundary = self.turn_boundary(&observation);
        let revision = self.core.revisions().current();
        let strategy = &revision.strategy;
        let started = Instant::now();
        let turn = self.core.policy.turn(&observation.state, strategy);
        if let Some((mode, policy)) = self.core.policy.take_round_policy() {
            self.core.log_with("round_policy", json!({
                "round_id": observation.round_id, "tick": observation.tick,
                "mode": mode, "policy": policy,
            }), true);
        }
        let fallback = turn.fallback;
        let candidates = turn.candidates;
        let mut action = fallback.clone();
        let mut search = Value::Null;
        let mut planner_ok = true;
        if turn.should_submit {
            let (planned, result, ok) = self.plan(&observation, strategy, &fallback);
            planner_ok = ok;
            if turn.safe_actions.contains(&planned) {
                action = planned;
            }
            search = result;
        }
        let planning_ms = started.elapsed().as_secs_f64() * 1000.0;
        {
            let mut shared = self.core.shared();
            let c = &mut shared.counts;
            c.turns += 1;
            if !planner_ok {
                c.planner_failures += 1;
            }
            if action == fallback && (!planner_ok || search["stop_reason"] == "time_budget") {
                c.fallback_moves += 1;
            }
            c.search_expanded_states += search["expanded_states"].as_u64().unwrap_or(0);
            c.search_budget_hits += (search["stop_reason"] == "time_budget") as u64;
            if turn.should_submit {
                shared.planning_ms.push(planning_ms);
            }
        }
        if !planner_ok {
            self.core.log("planner_fallback", json!({
                "round_id": observation.round_id, "tick": observation.tick, "action": action,
                "elapsed_ms": round3(planning_ms),
                "injected": self.settings.faults.planner_fail_at == Some(observation.tick),
            }));
        }
        if self.planning_samples.len() >= 240 {
            self.planning_samples.pop_front();
        }
        self.planning_samples.push_back(json!({
            "tick": observation.tick, "strategy_revision": revision.number, "planning_ms": round3(planning_ms),
            "search": search,
        }));

        let mut send_ms = Value::Null;
        let mut submit_detail = Value::Null;
        let mut submit_outcome = Value::Null;
        let mut remaining_at_send = Value::Null;
        let submission = if !turn.should_submit {
            "skipped_wait".to_string()
        } else if observation.remaining().is_zero() {
            self.core.shared().counts.deadline_missed += 1;
            "deadline_missed".to_string()
        } else {
            remaining_at_send = json!(round3(observation.remaining().as_secs_f64() * 1000.0));
            // Write-ahead: after a crash this record prevents a second command for the turn.
            self.core.log_with("send", json!({
                "round_id": observation.round_id, "tick": observation.tick, "action": action,
                "strategy_revision": revision.number,
            }), true);
            self.highest_sent.insert(observation.round_id.clone(), observation.tick);
            self.core.shared().counts.sends += 1;
            self.round_sends += 1;
            let sent_at = Instant::now();
            let mut result = self.contract.submit(&observation, &action, observation.remaining());
            if let Submit::NotSent { error } = &result {
                // Provably never reached the server: one more attempt is safe if time allows.
                self.core.log("send_retry", json!({"round_id": observation.round_id, "tick": observation.tick, "error": error}));
                if !observation.remaining().is_zero() {
                    result = self.contract.submit(&observation, &action, observation.remaining());
                }
            }
            send_ms = json!(round3(sent_at.elapsed().as_secs_f64() * 1000.0));
            if self.settings.faults.crash_after_send_at == Some(observation.tick) {
                eprintln!("fault injection: exiting after sending tick {}", observation.tick);
                std::process::exit(75);
            }
            let mut shared = self.core.shared();
            match result {
                Submit::Accepted { outcome } => {
                    submit_outcome = outcome.unwrap_or(Value::Null);
                    shared.counts.accepted += 1;
                    self.round_accepted += 1;
                    "accepted".to_string()
                }
                Submit::Rejected { reason, consumed: Some(true), status } => {
                    submit_detail = json!({"http_status": status});
                    shared.counts.accepted += 1;
                    self.round_accepted += 1;
                    format!("already_accepted:{reason}")
                }
                Submit::Rejected { reason, status, .. } => {
                    submit_detail = json!({"http_status": status});
                    shared.counts.rejected += 1;
                    format!("rejected:{reason}")
                }
                Submit::NotSent { error } => {
                    submit_detail = json!({"error": error});
                    "not_sent".to_string()
                }
                Submit::Unknown { error } => {
                    submit_detail = json!({"error": error});
                    shared.counts.unconfirmed_moves += 1;
                    "unconfirmed".to_string()
                }
            }
        };
        self.awaiting = Some(Awaiting {
            round_id: observation.round_id.clone(), tick: observation.tick, action: action.clone(),
            revision: revision.number, strategy: strategy.clone(), state: observation.state.clone(),
            uncertain: submission == "unconfirmed",
        });
        let mismatch = self.record_outcome(&observation.state, strategy, revision.number, observation.tick, &action, None);
        self.core.log_with("turn", json!({
            "bot_id": "player", "round_id": observation.round_id, "tick": observation.tick,
            "turn_id": observation.turn_id(), "strategy_revision": revision.number, "strategy": strategy,
            "observation": observation.state, "candidates": candidates, "action": action,
            "planning_ms": round3(planning_ms), "one_step_action": fallback, "search": search,
            "review_pending": boundary.review_pending, "submission": submission, "submission_detail": submit_detail, "outcome": submit_outcome,
            "rule_mismatch": mismatch, "frame": null, "send_ms": send_ms, "remaining_ms_at_send": remaining_at_send,
        }), submission == "unconfirmed");
    }

    fn finish_round(&mut self, observation: &Observation) -> Result<(), String> {
        let already = self.finished_rounds.iter().any(|row| row["round_id"] == observation.round_id.as_str());
        if !already {
            let record = json!({
                "round_id": observation.round_id, "tick": observation.tick, "observation": observation.state,
                "points": self.core.policy.status(&observation.state).points, "accepted": self.round_accepted, "sends": self.round_sends,
            });
            self.core.log_with("round_finished", record.clone(), true);
            self.finished_rounds.push(record);
            let marker = self.core.paths.file(".fault-stop-before-report");
            if self.settings.faults.stop_before_report && !marker.exists() {
                let _ = std::fs::write(&marker, "once\n");
                self.core.log_with("injected_stop_before_report", json!({"round_id": observation.round_id}), true);
                eprintln!("fault injection: exiting before the report");
                std::process::exit(75);
            }
        }
        store::build_report(&self.core.paths, &self.finished_rounds).map_err(|e| e.to_string())?;
        self.core.log("report_rebuilt", json!({"rounds": self.finished_rounds.len(), "round_already_journaled": already}));
        Ok(())
    }
}

struct Boundary {
    review_pending: bool,
}

impl Game {
    /// Everything that may change the strategy happens here, before the move is chosen.
    fn turn_boundary(&mut self, observation: &Observation) -> Boundary {
        self.accept_reviews(observation);
        let revision = self.core.revisions().current();
        let mut shared = self.core.shared();
        if let Some(pending) = &shared.pending {
            if pending.started.elapsed() > self.settings.review_timeout {
                let pending = shared.pending.take().unwrap();
                shared.counts.reviews += 1;
                shared.counts.review_errors += 1;
                drop(shared);
                self.core.log("review_result", json!({
                    "bot_id": "player", "round_id": pending.round_id, "tick": observation.tick,
                    "requested_tick": pending.tick, "strategy_revision": pending.revision,
                    "disposition": "error:TimeoutError", "elapsed_seconds": pending.started.elapsed().as_secs_f64(),
                    "response": null, "model": null, "input_tokens": 0, "output_tokens": 0,
                }));
                shared = self.core.shared();
            }
        }
        let review_pending = shared.pending.is_some();
        if !shared.analyst_enabled || shared.pending.is_some() {
            return Boundary { review_pending };
        }
        let cadence = revision.strategy["analysis"]["review_every"].as_i64().unwrap_or(self.settings.review_every);
        let scheduled = if revision.strategy["analysis"]["review_every"].as_i64().is_some() {
            observation.tick - self.last_review_tick >= cadence
        } else {
            observation.tick > 0 && cadence > 0 && observation.tick % cadence == 0
        };
        if self.last_review_turn.as_deref() == Some(observation.turn_id().as_str()) || !(shared.review_requested || scheduled) {
            return Boundary { review_pending };
        }
        shared.next_review_id += 1;
        let id = shared.next_review_id;
        drop(shared);
        let case = self.make_case(observation, revision.number, &revision.strategy, id);
        self.last_review_turn = Some(observation.turn_id());
        self.last_review_tick = observation.tick;
        self.core.log("review_requested", json!({
            "bot_id": "player", "round_id": observation.round_id, "tick": observation.tick,
            "strategy_revision": revision.number, "review_id": id, "case": case,
        }));
        let mut shared = self.core.shared();
        shared.review_requested = false;
        shared.pending = Some(PendingReview {
            id, round_id: observation.round_id.clone(), tick: observation.tick, revision: revision.number,
            public_rule_revision: self.core.policy.rule_revision(&observation.state), case, started: Instant::now(),
            handed_out: false,
        });
        self.core.signal.notify_all();
        Boundary { review_pending: false }
    }

    fn make_case(&self, observation: &Observation, revision: u64, strategy: &Value, id: u64) -> Value {
        let state = &observation.state;
        let window = strategy["analysis"]["evidence_window"].as_u64().unwrap_or(20) as usize;
        let recent: Vec<Value> = self.recent.iter().rev().take(window).rev().cloned().collect();
        let summary_id = format!("summary:{}", observation.tick);
        let metrics = self.core.policy.review_metrics(state, strategy, &recent);
        let mut evidence = serde_json::Map::new();
        evidence.insert(summary_id.clone(), metrics.clone());
        evidence.insert(format!("observation:{}", observation.tick), state.clone());
        for row in &recent {
            evidence.insert(row["id"].as_str().unwrap_or("").to_string(), row.clone());
        }
        let samples: Vec<Value> = self.planning_samples.iter().rev().take(window).rev().cloned().collect();
        json!({
            "review_id": id, "round_id": observation.round_id, "tick": observation.tick,
            "strategy_revision": revision, "strategy": strategy, "summary_id": summary_id, "metrics": metrics,
            "planning_context": {"remaining_ms": observation.remaining().as_secs_f64() * 1000.0, "recent": samples},
            "evidence": evidence,
        })
    }

    /// Check review results against the round, public rules and active revision, as `Match._accept_review`.
    fn accept_reviews(&mut self, observation: &Observation) {
        loop {
            let (result, pending) = {
                let mut shared = self.core.shared();
                let Some(result) = shared.review_results.pop_front() else { return };
                let matches = shared.pending.as_ref().is_some_and(|p| Some(p.id) == result["review_id"].as_u64());
                if !matches {
                    drop(shared);
                    self.core.log("review_result", json!({"disposition": "unknown_review", "review_id": result["review_id"]}));
                    continue;
                }
                (result, shared.pending.take().unwrap())
            };
            let decision = &result["decision"];
            let current = self.core.revisions().current();
            let evidence_ok = decision["evidence"].as_array().is_some_and(|refs| {
                !refs.is_empty() && refs.iter().all(|r| r.as_str().is_some_and(|key| pending.case["evidence"].get(key).is_some()))
            });
            let mut error = false;
            let disposition = if let Some(failure) = result["error"].as_str() {
                error = true;
                format!("error:{failure}")
            } else if pending.round_id != observation.round_id {
                "stale_round".into()
            } else if pending.public_rule_revision != self.core.policy.rule_revision(&observation.state) {
                "stale_public_rules".into()
            } else if current.number != pending.revision {
                "stale_revision".into()
            } else if !evidence_ok {
                error = true;
                "invalid_evidence".into()
            } else if decision["strategy"].is_null() || decision["decision"] != "replace" {
                "kept".into()
            } else {
                match self.core.policy.normalize_strategy(&decision["strategy"]) {
                    Ok(normalized) if normalized == current.strategy => "unchanged_parameters".into(),
                    Ok(normalized) => {
                        let reason = decision["reason"].as_str().unwrap_or("analyst");
                        match self.core.replace(pending.revision, &normalized, "analyst", reason) {
                            Ok(_) => "applied".into(),
                            Err(crate::core::ReplaceError::Stale(_)) => "stale_revision".into(),
                            Err(_) => { error = true; "invalid_strategy".into() }
                        }
                    }
                    Err(_) => { error = true; "invalid_strategy".into() }
                }
            };
            let elapsed = result["elapsed_seconds"].as_f64().unwrap_or(pending.started.elapsed().as_secs_f64());
            {
                let mut shared = self.core.shared();
                let c = &mut shared.counts;
                c.reviews += 1;
                c.review_errors += error as u64;
                c.review_seconds += elapsed;
                c.input_tokens += result["input_tokens"].as_u64().unwrap_or(0);
                c.output_tokens += result["output_tokens"].as_u64().unwrap_or(0);
            }
            if !result["verification"].is_null() {
                self.core.log("review_verification", json!({
                    "bot_id": "player", "round_id": pending.round_id, "tick": observation.tick,
                    "requested_tick": pending.tick, "strategy_revision": pending.revision,
                    "model": result["model"], "verification": result["verification"],
                }));
            }
            self.core.log("review_result", json!({
                "bot_id": "player", "round_id": pending.round_id, "tick": observation.tick,
                "requested_tick": pending.tick, "strategy_revision": pending.revision, "review_id": pending.id,
                "disposition": disposition, "elapsed_seconds": elapsed,
                "response": if decision.is_null() { Value::Null } else { decision.clone() }, "model": result["model"],
                "input_tokens": result["input_tokens"].as_u64().unwrap_or(0),
                "output_tokens": result["output_tokens"].as_u64().unwrap_or(0),
            }));
        }
    }
}
