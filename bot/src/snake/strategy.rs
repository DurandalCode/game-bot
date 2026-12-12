//! Strategy revisions as JSON with the Python `Strategy` schema (schema_version 1).
//!
//! Python validates strategies with pydantic before they reach the control interface; this module
//! repeats the checks that the Rust planner depends on and fills defaults so a partial strategy
//! from a file behaves like `Strategy.model_validate`.

use game_bot_rust_analyst::strategy::{MAX_BUDGET_MS, MAX_DEPTH, MAX_WIDTH, MAX_WORKERS};
use serde_json::{json, Map, Value};

const RULES: [(&str, i64, i64); 4] = [
    ("regular_reward", 1, 20), ("premium_reward", 1, 20), ("collision_penalty", 0, 20), ("respawn_delay", 1, 12),
];

pub fn defaults() -> Value {
    json!({
        "schema_version": 1, "mode": "balanced", "reward_weight": 1.0, "collision_weight": 2.0,
        "mobility_weight": 0.5, "rule_estimates": [], "reward_overrides": [], "motion_overrides": [],
        "search": null, "analysis": null,
    })
}

fn weight(value: &Value, name: &str) -> Result<(), String> {
    match value.as_f64() {
        Some(number) if (0.0..=10.0).contains(&number) => Ok(()),
        _ => Err(format!("{name} must be a number from 0 to 10")),
    }
}

/// Validate and complete a strategy. Returns the normalized JSON.
pub fn normalize(input: &Value) -> Result<Value, String> {
    let object = input.as_object().ok_or("strategy must be a JSON object")?;
    let mut strategy: Map<String, Value> = defaults().as_object().unwrap().clone();
    for (key, value) in object {
        if !strategy.contains_key(key) {
            return Err(format!("unknown strategy field {key}"));
        }
        strategy.insert(key.clone(), value.clone());
    }
    if strategy["schema_version"] != 1 {
        return Err("schema_version must be 1".into());
    }
    if !matches!(strategy["mode"].as_str(), Some("balanced" | "safe" | "greedy")) {
        return Err("mode must be balanced, safe or greedy".into());
    }
    for name in ["reward_weight", "collision_weight", "mobility_weight"] {
        weight(&strategy[name], name)?;
    }
    let estimates = strategy["rule_estimates"].as_array().ok_or("rule_estimates must be a list")?;
    if estimates.len() > 5 {
        return Err("at most 5 rule estimates".into());
    }
    let mut seen = Vec::new();
    for estimate in estimates {
        let rule = estimate["rule"].as_str().ok_or("rule estimate needs a rule")?;
        if seen.contains(&rule) {
            return Err("a strategy can estimate each rule only once".into());
        }
        seen.push(rule);
        if rule == "horizontal_wrap" {
            if !estimate["value"].is_boolean() {
                return Err("horizontal_wrap must be true or false".into());
            }
        } else {
            let (_, low, high) = RULES.iter().find(|(name, _, _)| *name == rule)
                .ok_or_else(|| format!("unknown rule {rule}"))?;
            match estimate["value"].as_i64() {
                Some(value) if (*low..=*high).contains(&value) && !estimate["value"].is_boolean() => {}
                _ => return Err(format!("{rule} must be an integer from {low} to {high}")),
            }
        }
    }
    for name in ["reward_overrides", "motion_overrides"] {
        if strategy[name].as_array().map_or(true, |items| !items.is_empty()) {
            return Err(format!("the native planner does not support {name}"));
        }
    }
    if !strategy["search"].is_null() {
        let search = strategy["search"].as_object().ok_or("search must be an object")?;
        let mut complete = json!({"depth": 4, "width": 25, "budget_ms": 20.0, "workers": 1});
        for (key, value) in search {
            if complete.get(key).is_none() {
                return Err(format!("unknown search field {key}"));
            }
            complete[key] = value.clone();
        }
        let depth = complete["depth"].as_u64().ok_or("search.depth must be an integer")?;
        let width = complete["width"].as_u64().ok_or("search.width must be an integer")?;
        let budget = complete["budget_ms"].as_f64().ok_or("search.budget_ms must be a number")?;
        let workers = complete["workers"].as_u64().ok_or("search.workers must be an integer")?;
        if !(1..=MAX_DEPTH).contains(&depth) || !(1..=MAX_WIDTH).contains(&width)
            || !(budget > 0.0 && budget <= MAX_BUDGET_MS) || !(1..=MAX_WORKERS).contains(&workers) {
            return Err("Rust search supports depth up to 8, width up to 40, a budget up to 45 ms and 4 workers".into());
        }
        strategy.insert("search".into(), complete);
    }
    if !strategy["analysis"].is_null() && !strategy["analysis"].is_object() {
        return Err("analysis must be an object".into());
    }
    Ok(Value::Object(strategy))
}

#[derive(Clone, Copy)]
pub struct SearchSettings {
    pub depth: u64,
    pub width: u64,
    pub budget_ms: f64,
    pub workers: u64,
}

pub fn search(strategy: &Value, fallback: &SearchSettings) -> SearchSettings {
    let search = &strategy["search"];
    if search.is_null() {
        return *fallback;
    }
    SearchSettings {
        depth: search["depth"].as_u64().unwrap_or(fallback.depth),
        width: search["width"].as_u64().unwrap_or(fallback.width),
        budget_ms: search["budget_ms"].as_f64().unwrap_or(fallback.budget_ms),
        workers: search["workers"].as_u64().unwrap_or(fallback.workers),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_defaults_and_rejects_unsupported_values() {
        let strategy = normalize(&json!({"mode": "safe"})).unwrap();
        assert_eq!(strategy["reward_weight"], 1.0);
        assert!(normalize(&json!({"search": {"depth": 9}})).is_err());
        assert!(normalize(&json!({"rule_estimates": [{"rule": "premium_reward", "value": 0}]})).is_err());
        assert!(normalize(&json!({"unknown": 1})).is_err());
        let search = normalize(&json!({"search": {"depth": 6}})).unwrap();
        assert_eq!(search["search"]["width"], 25);
    }
}
