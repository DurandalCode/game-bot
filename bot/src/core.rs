//! State shared by the game thread and the control server.

use crate::store::{Journal, Paths, Revision, Revisions};
use crate::policy::Policy;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

#[derive(Default)]
pub struct Counters {
    pub turns: u64,
    pub sends: u64,
    pub accepted: u64,
    pub rejected: u64,
    pub unconfirmed_moves: u64,
    pub deadline_missed: u64,
    pub fallback_moves: u64,
    pub planner_failures: u64,
    pub rule_mismatches: u64,
    pub strategy_changes: u64,
    pub reviews: u64,
    pub review_errors: u64,
    pub search_expanded_states: u64,
    pub search_budget_hits: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub review_seconds: f64,
}

pub struct PendingReview {
    pub id: u64,
    pub round_id: String,
    pub tick: i64,
    pub revision: u64,
    pub public_rule_revision: Value,
    pub case: Value,
    pub started: Instant,
    pub handed_out: bool,
}

pub struct Shared {
    pub status: String,
    pub stop: bool,
    pub paused: bool,
    pub round_id: Option<String>,
    pub tick: i64,
    pub points: Value,
    pub scores: Value,
    pub collisions: Value,
    pub counts: Counters,
    pub planning_ms: Vec<f64>,
    pub review_requested: bool,
    pub pending: Option<PendingReview>,
    pub review_results: VecDeque<Value>,
    pub next_review_id: u64,
    pub analyst_enabled: bool,
}

pub struct Core {
    pub match_id: String,
    pub contract: String,
    pub policy: Box<dyn Policy>,
    pub paths: Paths,
    pub control_token: String,
    pub journal: Mutex<Journal>,
    pub revisions: Mutex<Revisions>,
    pub shared: Mutex<Shared>,
    pub signal: Condvar,
}

#[derive(Debug)]
pub enum ReplaceError {
    Stale(u64),
    Invalid(String),
    Io(String),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere must not stop the control interface from reporting state.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Core {
    pub fn shared(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }

    pub fn journal(&self) -> MutexGuard<'_, Journal> {
        lock(&self.journal)
    }

    pub fn revisions(&self) -> MutexGuard<'_, Revisions> {
        lock(&self.revisions)
    }

    pub fn log(&self, event: &str, fields: Value) {
        self.log_with(event, fields, false);
    }

    pub fn log_with(&self, event: &str, fields: Value, durable: bool) {
        if let Err(error) = self.journal().log(event, fields, durable) {
            eprintln!("journal write failed: {error}");
        }
    }

    /// Store a new revision if `expected` is still current. The game thread reads the current
    /// revision once per turn, so the change takes effect at the next turn boundary.
    pub fn replace(&self, expected: u64, candidate: &Value, source: &str, reason: &str) -> Result<Revision, ReplaceError> {
        let normalized = self.policy.normalize_strategy(candidate).map_err(ReplaceError::Invalid)?;
        let revision = {
            let mut revisions = self.revisions();
            match revisions.replace(expected, normalized.clone(), source, reason) {
                Ok(Some(revision)) => revision,
                Ok(None) => return Err(ReplaceError::Stale(revisions.current().number)),
                Err(error) => return Err(ReplaceError::Io(error.to_string())),
            }
        };
        let (round_id, tick) = {
            let mut shared = self.shared();
            shared.counts.strategy_changes += 1;
            (shared.round_id.clone(), shared.tick)
        };
        self.log_with("strategy", json!({
            "bot_id": "player", "round_id": round_id, "tick": if round_id.is_some() { json!(tick) } else { Value::Null },
            "strategy_revision": revision.number, "parent_revision": expected, "strategy": normalized,
            "source": source, "reason": reason,
        }), true);
        Ok(revision)
    }

    pub fn summary(&self) -> Value {
        let shared = self.shared();
        summary(&shared, self.revisions().current().strategy["search"].is_object())
    }

    pub fn status(&self) -> Value {
        let revision = self.revisions().current();
        let shared = self.shared();
        json!({
            "match_id": self.match_id, "status": shared.status, "contract": self.contract,
            "pid": std::process::id(), "summary": summary(&shared, true),
            "review_pending": shared.pending.is_some() || shared.review_requested,
            "analyst_enabled": shared.analyst_enabled,
            "strategy_revision": revision.number, "strategy": revision.strategy,
        })
    }
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    // Same as Python statistics.quantiles(method="inclusive").
    let position = q * (sorted.len() - 1) as f64;
    let low = position.floor() as usize;
    let high = position.ceil() as usize;
    sorted[low] + (sorted[high] - sorted[low]) * (position - low as f64)
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

pub fn summary(shared: &Shared, _search: bool) -> Value {
    let mut sorted = shared.planning_ms.clone();
    sorted.sort_by(f64::total_cmp);
    let points = shared.points.as_i64().unwrap_or(0);
    let (mut higher, mut tied) = (0, 0);
    let mut have_scores = false;
    if let Some(scores) = shared.scores.as_object() {
        have_scores = !scores.is_empty();
        for score in scores.values().filter_map(Value::as_i64) {
            higher += (score > points) as i64;
            tied += (score == points) as i64;
        }
        // Our own score is in the board too.
        tied -= 1;
    }
    let c = &shared.counts;
    json!({
        "planner": "rust-beam",
        "planning_p50_ms": round3(percentile(&sorted, 0.5)),
        "planning_p95_ms": round3(percentile(&sorted, 0.95)),
        "planning_max_ms": round3(sorted.last().copied().unwrap_or(0.0)),
        "search_expanded_states": c.search_expanded_states,
        "search_budget_hits": c.search_budget_hits,
        "round_id": shared.round_id, "tick": shared.tick, "points": points,
        "place": if have_scores { json!(1.0 + higher as f64 + tied.max(0) as f64 / 2.0) } else { Value::Null },
        "win": have_scores && higher == 0 && tied <= 0,
        "scores": shared.scores, "collisions": shared.collisions,
        "turns": c.turns, "sends": c.sends, "accepted": c.accepted, "rejected": c.rejected,
        "deadline_missed": c.deadline_missed, "fallback_moves": c.fallback_moves,
        "planner_failures": c.planner_failures,
        "rule_mismatches": c.rule_mismatches, "unconfirmed_moves": c.unconfirmed_moves,
        "strategy_changes": c.strategy_changes, "reviews": c.reviews, "review_errors": c.review_errors,
        "review_seconds": round3(c.review_seconds),
        "input_tokens": c.input_tokens, "output_tokens": c.output_tokens,
    })
}
