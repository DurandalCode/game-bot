//! Snake3D policy for the generic bot runner.

mod rules;
mod strategy;

use crate::policy::{Plan, Policy, Status, Turn};
use game_bot_rust_analyst::live;
use serde_json::{json, Map, Value};
use std::time::Duration;

pub use strategy::SearchSettings;

pub struct Snake {
    search: SearchSettings,
}

impl Snake {
    pub fn new(search: SearchSettings) -> Self {
        Self { search }
    }

    pub fn initial_strategy(&self, input: &Value) -> Result<Value, String> {
        let mut initial = self.normalize_strategy(input)?;
        if initial["search"].is_null() {
            let search = &self.search;
            initial["search"] = json!({
                "depth": search.depth, "width": search.width, "budget_ms": search.budget_ms, "workers": search.workers,
            });
            initial = self.normalize_strategy(&initial)?;
        }
        Ok(initial)
    }
}

impl Policy for Snake {
    fn normalize_strategy(&self, candidate: &Value) -> Result<Value, String> {
        strategy::normalize(candidate)
    }

    fn turn(&self, state: &Value, strategy: &Value) -> Turn {
        let (fallback, candidates) = rules::choose_move(state, strategy);
        let safe_actions = candidates
            .iter()
            .filter(|candidate| candidate["fatal"] == false)
            .filter_map(|candidate| candidate["action"].as_str().map(str::to_owned))
            .collect();
        Turn {
            fallback: fallback.to_string(),
            should_submit: fallback != "wait",
            candidates,
            safe_actions,
        }
    }

    fn search_budget(&self, strategy: &Value) -> Duration {
        Duration::from_secs_f64(
            strategy::search(strategy, &self.search).budget_ms.min(45.0) / 1000.0,
        )
    }

    fn plan(&self, state: &Value, strategy: &Value, budget: Duration) -> Option<Plan> {
        let settings = strategy::search(strategy, &self.search);
        let input = json!({
            "state": state, "strategy": strategy, "depth": settings.depth, "width": settings.width,
            "budget_us": budget.as_micros() as u64, "workers": settings.workers,
        });
        let metrics = live::plan(&input)?;
        Some(Plan {
            action: metrics["action"].as_str()?.to_owned(),
            metrics,
        })
    }

    fn status(&self, state: &Value) -> Status {
        Status {
            points: state["points"].clone(),
            scores: state["scores"].clone(),
            collisions: state["collisions"].clone(),
        }
    }

    fn rule_revision(&self, state: &Value) -> Value {
        state["public_rule_revision"].clone()
    }

    fn mismatch(
        &self,
        state: &Value,
        strategy: &Value,
        action: &str,
        outcome: &Value,
    ) -> Option<Value> {
        if action == "wait" || state["body"].as_array().is_none_or(|body| body.is_empty()) {
            return None;
        }
        rules::detect_mismatch(state, strategy, action, outcome)
    }

    fn outcome_evidence(&self, state: &Value, outcome: Option<&Value>) -> Map<String, Value> {
        let empty = Value::Null;
        let outcome = outcome.unwrap_or(&empty);
        Map::from_iter([
            (
                "points_delta".into(),
                json!(outcome["points_delta"].as_i64().unwrap_or(0)),
            ),
            (
                "collision".into(),
                json!(outcome["collision"].as_bool().unwrap_or(false)),
            ),
            (
                "respawned".into(),
                json!(outcome["respawned"].as_bool().unwrap_or(false)),
            ),
            ("scores".into(), state["scores"].clone()),
        ])
    }

    fn review_metrics(&self, state: &Value, strategy: &Value, recent: &[Value]) -> Value {
        let proven: Vec<&Value> = recent
            .iter()
            .filter(|row| row["confirmed"] == true)
            .collect();
        let player = state["bot_id"].as_str().unwrap_or("player");
        let points = state["points"].as_i64().unwrap_or(0);
        let rival_best = state["scores"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.as_str() != player)
            .filter_map(|(_, v)| v.as_i64())
            .max()
            .unwrap_or(points);
        let leader = |board: &Value| {
            board.as_object().and_then(|scores| {
                scores
                    .iter()
                    .max_by_key(|(_, v)| v.as_i64().unwrap_or(i64::MIN))
                    .map(|(k, _)| k.clone())
            })
        };
        let first_scores = recent
            .iter()
            .map(|row| &row["scores"])
            .find(|s| s.as_object().is_some_and(|o| !o.is_empty()));
        json!({
            "turns_remaining": state["turns_remaining"],
            "leader_gap": rival_best - points,
            "leader_changed": first_scores.is_some_and(|scores| leader(scores) != leader(&state["scores"])),
            "recent_points": proven.iter().map(|row| row["points_delta"].as_i64().unwrap_or(0)).sum::<i64>(),
            "recent_collisions": proven.iter().filter(|row| row["collision"] == true).count(),
            "recent_confirmed_turns": proven.len(),
            "rule_mismatches": proven.iter().filter(|row| !row["rule_mismatch"].is_null()).map(|row| {
                let mut signal = row["rule_mismatch"].clone();
                signal["id"] = row["id"].clone();
                signal
            }).collect::<Vec<_>>(),
            "reachable_high_value_reward": rules::candidates(state, strategy).iter()
                .any(|c| c.reward >= 2.0 && !c.fatal),
        })
    }
}
