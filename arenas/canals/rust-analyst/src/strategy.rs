use serde_json::{json, Value};
use crate::numeric::{RULES, MAXIMUMS};
use std::collections::VecDeque;
use std::io;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::thread;
use std::time::Instant;

pub const MAX_DEPTH: u64 = 8;
pub const MAX_WIDTH: u64 = 40;
pub const MAX_BUDGET_MS: f64 = 45.0;
pub const MAX_WORKERS: u64 = 4;
pub const MAX_EVIDENCE: usize = 240;

pub struct SelectorSettings {
    pub window: usize,
    pub confirmations: usize,
    pub decay: f64,
    pub switch_margin: f64,
    pub switch_cooldown: usize,
}

fn integer(value: &Value, default: u64, min: u64, max: u64) -> u64 {
    value.as_u64().unwrap_or(default).clamp(min, max)
}

fn number(value: &Value, default: f64, min: f64, max: f64) -> f64 {
    value.as_f64().unwrap_or(default).clamp(min, max)
}

impl SelectorSettings {
    pub fn from_json(value: &Value) -> Self {
        Self {
            window: integer(&value["window"], 5, 2, 32) as usize,
            confirmations: integer(&value["confirmations"], 2, 2, 8) as usize,
            decay: number(&value["decay"], 0.25, 0.0, 1.0),
            switch_margin: number(&value["switch_margin"], 0.04, 0.0, 1.0),
            switch_cooldown: integer(&value["switch_cooldown"], 4, 1, 100) as usize,
        }
    }

    fn json(&self) -> Value {
        json!({
            "window": self.window, "confirmations": self.confirmations, "decay": self.decay,
            "switch_margin": self.switch_margin, "switch_cooldown": self.switch_cooldown,
        })
    }
}

#[derive(Clone, Copy)]
struct Sample {
    tick: u64,
    planning_ms: f64,
    budget_ms: f64,
    reached_horizon: bool,
    budget_hit: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReviewId {
    tick: u64,
    revision: u64,
}

struct ReviewRequest {
    id: ReviewId,
    strategy: Value,
    since: u64,
    samples: Vec<Sample>,
    rule_changes: Vec<u64>,
    base_decay: f64,
    context: Value,
}

struct ReviewReply {
    id: ReviewId,
    patch: Value,
    evidence: Value,
    elapsed_ms: f64,
}

pub struct MetaStrategy {
    pub config: Value,
    pub selector: SelectorSettings,
    last_review: u64,
    samples: VecDeque<Sample>,
    rule_changes: VecDeque<u64>,
    base_decay: f64,
    requests: SyncSender<ReviewRequest>,
    replies: Receiver<ReviewReply>,
    pending: Option<ReviewId>,
    worker_available: bool,
}

impl MetaStrategy {
    pub fn new(config: Value) -> io::Result<Self> {
        Self::with_worker(config, ReviewRequest::evaluate)
    }

    pub fn with_model(config: Value, python: String, model: String) -> io::Result<Self> {
        Self::with_worker(config, move |request| request.evaluate_model(&python, &model))
    }

    fn with_worker(
        mut config: Value, evaluate: impl Fn(ReviewRequest) -> ReviewReply + Send + 'static,
    ) -> io::Result<Self> {
        let (requests, jobs) = mpsc::sync_channel(1);
        let (completed, replies) = mpsc::sync_channel(1);
        thread::Builder::new().name("strategy-review".into()).spawn(move || {
            while let Ok(job) = jobs.recv() {
                let started = Instant::now();
                let mut reply = evaluate(job);
                reply.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                if completed.send(reply).is_err() {
                    break;
                }
            }
        })?;
        let search = &config["search"];
        let analysis = &config["analysis"];
        let selector = SelectorSettings::from_json(&analysis["selector"]);
        let search = json!({
            "depth": integer(&search["depth"], 4, 1, MAX_DEPTH),
            "width": integer(&search["width"], 25, 1, MAX_WIDTH),
            "budget_ms": number(&search["budget_ms"], 20.0, 0.001, MAX_BUDGET_MS),
            "workers": integer(&search["workers"], 1, 1, MAX_WORKERS),
        });
        config["analysis"] = json!({
            "review_every": integer(&analysis["review_every"], 120, 1, 1000),
            "evidence_window": integer(&analysis["evidence_window"], 32, 4, MAX_EVIDENCE as u64),
            "selector": selector.json(),
        });
        config["search"] = search;
        let base_decay = selector.decay;
        Ok(Self {
            config, selector, last_review: 0, samples: VecDeque::new(), rule_changes: VecDeque::new(),
            base_decay, requests, replies, pending: None, worker_available: true,
        })
    }

    pub fn planning_input(&self, state: &Value, strategy: &Value, remaining_ms: f64) -> (Value, f64) {
        let search = &self.config["search"];
        let budget = search["budget_ms"].as_f64().unwrap().min(remaining_ms - 6.0);
        (json!({
            "state": state, "strategy": strategy, "depth": search["depth"], "width": search["width"],
            "budget_us": (budget * 1000.0) as u64, "workers": search["workers"],
        }), budget)
    }

    pub fn record_search(&mut self, tick: u64, search: &Value, planning_ms: f64, budget_ms: f64) {
        self.samples.push_back(Sample {
            tick, planning_ms, budget_ms, reached_horizon: search["stop_reason"] == "horizon",
            budget_hit: search["stop_reason"] == "time_budget",
        });
        if self.samples.len() > MAX_EVIDENCE {
            self.samples.pop_front();
        }
    }

    pub fn record_rule_change(&mut self, tick: u64) {
        if self.rule_changes.back() != Some(&tick) {
            self.rule_changes.push_back(tick);
        }
        if self.rule_changes.len() > MAX_EVIDENCE {
            self.rule_changes.pop_front();
        }
    }

    pub fn pending_tick(&self) -> Option<u64> {
        self.pending.map(|id| id.tick)
    }

    pub fn schedule(&mut self, tick: u64, revision: u64, strategy: &Value, context: impl FnOnce() -> Value) -> bool {
        let analysis = &strategy["analysis"];
        if !self.worker_available || self.pending.is_some()
            || tick - self.last_review < analysis["review_every"].as_u64().unwrap()
        {
            return false;
        }
        let since = tick.saturating_sub(analysis["evidence_window"].as_u64().unwrap()).max(self.last_review);
        let id = ReviewId { tick, revision };
        let request = ReviewRequest {
            id, strategy: strategy.clone(), since, base_decay: self.base_decay,
            samples: self.samples.iter().copied().filter(|sample| sample.tick >= since).collect(),
            rule_changes: self.rule_changes.iter().copied().filter(|&observed| observed >= since).collect(),
            context: context(),
        };
        match self.requests.try_send(request) {
            Ok(()) => {
                self.pending = Some(id);
                self.last_review = tick;
                true
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.worker_available = false;
                false
            }
            Err(mpsc::TrySendError::Full(_)) => false,
        }
    }

    pub fn poll(&mut self, tick: u64, revision: u64, finished: bool, latest_numeric: &[Option<i64>; 4]) -> Option<Value> {
        let id = self.pending?;
        let reply = match self.replies.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Empty) if !finished => return None,
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.worker_available = false;
                None
            }
        };
        self.pending = None;
        Some(self.resolve(id, reply, tick, revision, finished, latest_numeric))
    }

    fn resolve(
        &mut self, id: ReviewId, reply: Option<ReviewReply>, tick: u64, revision: u64, finished: bool,
        latest_numeric: &[Option<i64>; 4],
    ) -> Value {
        let disposition = match &reply {
            _ if finished => "match_finished",
            None => "worker_disconnected",
            Some(reply) if reply.id != id => "unexpected_reply",
            Some(_) if id.revision != revision => "stale_revision",
            Some(reply) if reply.evidence["passed"] == false => "model_rejected",
            Some(reply) if RULES.iter().zip(latest_numeric).any(|(&rule, value)| {
                reply.evidence["numeric_updates"][rule].as_i64().is_some_and(|update| Some(update) != *value)
            }) => "stale_evidence",
            Some(reply) if reply.patch.as_object().is_some_and(|patch| patch.is_empty()) => "kept",
            Some(reply) if self.apply_patch(&reply.patch) => "applied",
            Some(_) => "invalid_patch",
        };
        let mut report = json!({
            "tick": tick, "requested_tick": id.tick, "base_revision": id.revision,
            "revision_at_boundary": revision, "disposition": disposition,
        });
        if let Some(reply) = reply {
            report["worker_ms"] = json!(reply.elapsed_ms);
            report["patch"] = reply.patch;
            report["evidence"] = reply.evidence;
        }
        report
    }

    fn apply_patch(&mut self, patch: &Value) -> bool {
        let Some(fields) = patch.as_object() else { return false; };
        for (field, value) in fields {
            let valid = match field.as_str() {
                "depth" => value.as_u64().is_some_and(|depth| (1..=MAX_DEPTH).contains(&depth)),
                "width" => value.as_u64().is_some_and(|width| (1..=MAX_WIDTH).contains(&width)),
                "budget_ms" => value.as_f64().is_some_and(|amount| 0.0 < amount && amount <= MAX_BUDGET_MS),
                "workers" => value.as_u64().is_some_and(|count| (1..=MAX_WORKERS).contains(&count)),
                "decay" => value.as_f64().is_some_and(|decay| 0.0 < decay && decay <= 1.0),
                "review_every" => value.as_u64().is_some_and(|ticks| (1..=1000).contains(&ticks)),
                "evidence_window" => value.as_u64().is_some_and(|size| (4..=MAX_EVIDENCE as u64).contains(&size)),
                "mode" => matches!(value.as_str(), Some("balanced" | "safe" | "greedy")),
                "reward_weight" | "collision_weight" | "mobility_weight" => {
                    value.as_f64().is_some_and(|weight| (0.0..=10.0).contains(&weight))
                }
                "rule_estimates" => valid_estimates(value),
                _ => false,
            };
            if !valid {
                return false;
            }
        }
        for (field, value) in fields {
            match field.as_str() {
                "decay" => {
                    self.selector.decay = value.as_f64().unwrap();
                    self.config["analysis"]["selector"]["decay"] = value.clone();
                }
                "depth" | "width" | "budget_ms" | "workers" => self.config["search"][field] = value.clone(),
                "review_every" | "evidence_window" => self.config["analysis"][field] = value.clone(),
                _ => self.config[field] = value.clone(),
            }
        }
        true
    }
}

fn valid_estimates(value: &Value) -> bool {
    let Some(estimates) = value.as_array() else { return false; };
    if estimates.len() > RULES.len() + 1 {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    estimates.iter().all(|estimate| {
        let rule = estimate["rule"].as_str().unwrap_or_default();
        seen.insert(rule) && (
            if rule == "horizontal_wrap" {
                estimate["value"].is_boolean()
            } else {
                RULES.iter().position(|&name| name == rule).is_some_and(|index| {
                    let minimum = i64::from(rule != "collision_penalty");
                    estimate["value"].as_i64().is_some_and(|amount| (minimum..=MAXIMUMS[index]).contains(&amount))
                })
            }
        )
    })
}

impl ReviewRequest {
    fn evaluate_model(self, python: &str, model: &str) -> ReviewReply {
        let reply = crate::model::analyze(python, model, &self.context).unwrap_or_else(|_| json!({
            "patch": {}, "evidence": {"model": model, "passed": false, "failure": "model_worker_failed"},
        }));
        ReviewReply { id: self.id, patch: reply["patch"].clone(), evidence: reply["evidence"].clone(), elapsed_ms: 0.0 }
    }

    fn evaluate(self) -> ReviewReply {
        let hits = self.samples.iter().filter(|sample| sample.budget_hit).count();
        let headroom = self.samples.iter().filter(|sample| {
            sample.reached_horizon && sample.planning_ms < sample.budget_ms * 0.5
        }).count();
        let mut reasons = Vec::new();
        let mut patch = json!({});
        let search = &self.strategy["search"];
        let depth = search["depth"].as_u64().unwrap();
        let width = search["width"].as_u64().unwrap();
        if self.samples.len() >= 4 {
            if hits * 4 >= self.samples.len() {
                if width > 4 {
                    patch["width"] = json!((width * 3 / 4).max(4));
                    reasons.push("reduced_width_after_search_budget_hits");
                } else if depth > 1 {
                    patch["depth"] = json!(depth - 1);
                    reasons.push("reduced_depth_after_search_budget_hits");
                }
            } else if headroom * 4 >= self.samples.len() * 3 && depth < MAX_DEPTH {
                patch["depth"] = json!(depth + 1);
                reasons.push("increased_depth_with_measured_headroom");
            }
        }
        let decay = if self.rule_changes.is_empty() { self.base_decay } else { (self.base_decay * 2.0).min(1.0) };
        if self.strategy["analysis"]["selector"]["decay"].as_f64() != Some(decay) {
            patch["decay"] = json!(decay);
            let reason = if self.rule_changes.is_empty() { "restored_estimator_decay" } else { "increased_decay_after_rule_measurement_changed" };
            reasons.push(reason);
        }
        if self.context["rust_estimates"].is_array() && self.context["rust_estimates"] != self.strategy["rule_estimates"] {
            patch["rule_estimates"] = self.context["rust_estimates"].clone();
            reasons.push("used_estimator_with_lowest_recent_error");
        }

        ReviewReply { id: self.id, patch, elapsed_ms: 0.0, evidence: json!({
            "reasons": reasons, "evidence_since_tick": self.since,
            "search_samples": self.samples.len(), "search_budget_hits": hits,
            "search_with_headroom": headroom, "rule_change_ticks": self.rule_changes,
        }) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn start(meta: &mut MetaStrategy, tick: u64, revision: u64) {
        let active = meta.config.clone();
        meta.schedule(tick, revision, &active, || Value::Null);
    }

    fn resolve(meta: &mut MetaStrategy, tick: u64, revision: u64) -> Value {
        // Waiting for the reply is only allowed in this test helper.
        let reply = meta.replies.recv_timeout(Duration::from_secs(2)).unwrap();
        let id = meta.pending.take().unwrap();
        meta.resolve(id, Some(reply), tick, revision, false, &[None; 4])
    }

    #[test]
    fn search_settings_and_selector_decay_follow_recent_measurements() {
        let mut meta = MetaStrategy::new(json!({"analysis": {"review_every": 6, "evidence_window": 6}})).unwrap();
        for tick in 0..6 {
            meta.record_search(tick, &json!({"stop_reason": "horizon"}), 1.0, 10.0);
        }
        meta.record_rule_change(4);
        start(&mut meta, 5, 1);
        assert!(meta.pending_tick().is_none());
        start(&mut meta, 6, 1);
        let review = resolve(&mut meta, 7, 1);
        assert_eq!(review["disposition"], "applied");
        assert_eq!(review["evidence"]["search_with_headroom"], 6);
        assert_eq!(meta.config["search"]["depth"], 5);
        assert_eq!(meta.config["analysis"]["selector"]["decay"], 0.5);
        for tick in 6..12 {
            meta.record_search(tick, &json!({"stop_reason": "time_budget"}), 10.0, 10.0);
        }
        start(&mut meta, 12, 2);
        let review = resolve(&mut meta, 13, 2);
        assert_eq!(review["evidence"]["search_budget_hits"], 6);
        assert_eq!(meta.config["search"]["width"], 18);
        assert_eq!(meta.config["analysis"]["selector"]["decay"], 0.25);
    }

    #[test]
    fn delayed_review_leaves_ticks_free_and_cannot_change_a_newer_revision() {
        let (release, wait) = mpsc::channel();
        let (started, running) = mpsc::channel();
        let mut meta = MetaStrategy::with_worker(json!({"analysis": {"review_every": 4}}), move |request| {
            started.send(request.id.tick).unwrap();
            wait.recv().unwrap();
            request.evaluate()
        }).unwrap();
        for tick in 0..4 {
            meta.record_search(tick, &json!({"stop_reason": "horizon"}), 1.0, 10.0);
        }
        start(&mut meta, 4, 1);
        assert_eq!(running.recv_timeout(Duration::from_secs(2)).unwrap(), 4);
        for tick in 5..10 {
            assert!(meta.poll(tick, 1, false, &[None; 4]).is_none());
            start(&mut meta, tick, 1);
            assert_eq!(meta.pending_tick(), Some(4));
            assert_eq!(meta.config["search"]["depth"], 4);
        }
        release.send(()).unwrap();
        let review = resolve(&mut meta, 10, 2);
        assert_eq!(review["disposition"], "stale_revision");
        assert_eq!(review["patch"]["depth"], 5);
        assert_eq!(meta.config["search"]["depth"], 4);
    }

    #[test]
    fn model_patch_is_atomic_and_older_rule_evidence_cannot_overwrite_a_fresh_measurement() {
        let mut meta = MetaStrategy::new(json!({})).unwrap();
        let id = ReviewId { tick: 30, revision: 1 };
        let patch = json!({
            "depth": 6, "mode": "safe", "rule_estimates": [{"rule": "regular_reward", "value": 4}],
        });
        let reply = ReviewReply {
            id, patch: patch.clone(), elapsed_ms: 2_000.0,
            evidence: json!({"passed": true, "numeric_updates": {"regular_reward": 4}}),
        };
        let report = meta.resolve(id, Some(reply), 34, 1, false, &[Some(2), None, None, None]);
        assert_eq!(report["disposition"], "stale_evidence");
        assert_eq!(meta.config["search"]["depth"], 4);
        assert!(!meta.apply_patch(&json!({"workers": 8, "width": 10})));
        assert_eq!(meta.config["search"]["width"], 25);
        assert!(meta.apply_patch(&patch));
        assert_eq!(meta.config["search"]["depth"], 6);
        assert_eq!(meta.config["mode"], "safe");
    }
}
