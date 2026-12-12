//! Game-specific decisions for the reusable bot runner.

use serde_json::Value;
use std::time::Duration;

#[derive(Default)]
pub struct Status {
    pub points: Value,
    pub scores: Value,
    pub collisions: Value,
}

pub struct Turn {
    /// This is also the journal label when the policy elects to sit out.
    pub fallback: String,
    pub should_submit: bool,
    pub candidates: Vec<Value>,
    pub safe_actions: Vec<String>,
}

pub struct Plan {
    /// A command token interpreted by the selected transport adapter.
    pub action: String,
    pub metrics: Value,
}

pub trait Policy: Send + Sync {
    fn normalize_strategy(&self, candidate: &Value) -> Result<Value, String>;
    fn turn(&self, state: &Value, strategy: &Value) -> Turn;
    fn search_budget(&self, strategy: &Value) -> Duration;
    fn plan(&self, state: &Value, strategy: &Value, budget: Duration) -> Option<Plan>;

    /// A rotating policy can journal its choice once, before the first send.
    fn take_round_policy(&self) -> Option<(&'static str, &'static str)> {
        None
    }

    fn status(&self, _state: &Value) -> Status {
        Status::default()
    }

    fn rule_revision(&self, _state: &Value) -> Value {
        Value::Null
    }

    fn mismatch(
        &self,
        _state: &Value,
        _strategy: &Value,
        _action: &str,
        _outcome: &Value,
    ) -> Option<Value> {
        None
    }

    fn outcome_evidence(
        &self,
        _state: &Value,
        _outcome: Option<&Value>,
    ) -> serde_json::Map<String, Value> {
        serde_json::Map::new()
    }

    fn review_metrics(&self, _state: &Value, _strategy: &Value, _recent: &[Value]) -> Value {
        Value::Null
    }
}

/// Plays a user-supplied command while recording observations from an unfamiliar API.
pub struct Fixed;

impl Policy for Fixed {
    fn normalize_strategy(&self, strategy: &Value) -> Result<Value, String> {
        if strategy["action"]
            .as_str()
            .is_some_and(|action| !action.is_empty())
            || strategy["action"].is_object()
            || strategy["action"].is_array()
        {
            Ok(strategy.clone())
        } else {
            Err("fixed policy needs an action string, object or array in the strategy file".into())
        }
    }

    fn turn(&self, _state: &Value, strategy: &Value) -> Turn {
        let action = &strategy["action"];
        Turn {
            fallback: action
                .as_str()
                .map_or_else(|| action.to_string(), str::to_owned),
            should_submit: true,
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
            points: state["points"].clone(),
            ..Status::default()
        }
    }
}
