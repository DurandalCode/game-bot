//! One-step move scoring and rule-mismatch detection, ported from `ArenaRules` and `choose_move`.
//! The one-step move is the fallback whenever search has no time or fails.

use serde_json::{json, Value};
use std::collections::HashSet;

pub type Point = [i64; 3];
pub const DIRECTIONS: [(&str, Point); 6] = [
    ("x+", [1, 0, 0]), ("x-", [-1, 0, 0]), ("y+", [0, 1, 0]),
    ("y-", [0, -1, 0]), ("z+", [0, 0, 1]), ("z-", [0, 0, -1]),
];

pub fn point(value: &Value) -> Option<Point> {
    Some([value[0].as_i64()?, value[1].as_i64()?, value[2].as_i64()?])
}

fn points(value: &Value) -> impl Iterator<Item = Point> + '_ {
    value.as_array().into_iter().flatten().filter_map(point)
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn destination(from: Point, delta: Point, size: Point, wrap: bool) -> Point {
    let next = add(from, delta);
    if wrap { [next[0].rem_euclid(size[0]), next[1].rem_euclid(size[1]), next[2]] } else { next }
}

fn inside(p: Point, size: Point) -> bool {
    (0..3).all(|axis| 0 <= p[axis] && p[axis] < size[axis])
}

fn distance(a: Point, b: Point, size: Point, wrap: bool) -> i64 {
    let (mut dx, mut dy, dz) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs(), (a[2] - b[2]).abs());
    if wrap {
        dx = dx.min(size[0] - dx);
        dy = dy.min(size[1] - dy);
    }
    dx + dy + dz
}

#[derive(Clone, Debug)]
pub struct Rules {
    pub regular_reward: i64,
    pub premium_reward: i64,
    pub collision_penalty: i64,
    pub respawn_delay: i64,
    pub horizontal_wrap: bool,
}

impl Rules {
    pub fn reward(&self, kind: i64) -> i64 {
        if kind == 5 { self.premium_reward } else { self.regular_reward }
    }
}

/// Public rules from the observation, overridden by the strategy's rule estimates.
pub fn estimated(state: &Value, strategy: &Value) -> Rules {
    let public = &state["public_rules"];
    let mut rules = Rules {
        regular_reward: public["regular_reward"].as_i64().unwrap_or(1),
        premium_reward: public["premium_reward"].as_i64().unwrap_or(5),
        collision_penalty: public["collision_penalty"].as_i64().unwrap_or(3),
        respawn_delay: public["respawn_delay"].as_i64().unwrap_or(3),
        horizontal_wrap: public["horizontal_wrap"].as_bool().unwrap_or(false),
    };
    for estimate in strategy["rule_estimates"].as_array().into_iter().flatten() {
        let value = &estimate["value"];
        match estimate["rule"].as_str() {
            Some("regular_reward") => rules.regular_reward = value.as_i64().unwrap_or(rules.regular_reward),
            Some("premium_reward") => rules.premium_reward = value.as_i64().unwrap_or(rules.premium_reward),
            Some("collision_penalty") => rules.collision_penalty = value.as_i64().unwrap_or(rules.collision_penalty),
            Some("respawn_delay") => rules.respawn_delay = value.as_i64().unwrap_or(rules.respawn_delay),
            Some("horizontal_wrap") => rules.horizontal_wrap = value.as_bool().unwrap_or(rules.horizontal_wrap),
            _ => {}
        }
    }
    rules
}

pub struct Candidate {
    pub action: &'static str,
    pub reward: f64,
    pub risk: f64,
    pub mobility: f64,
    pub fatal: bool,
}

pub fn candidates(state: &Value, strategy: &Value) -> Vec<Candidate> {
    let body: Vec<Point> = points(&state["body"]).collect();
    let Some(&head) = body.first() else { return Vec::new() };
    let Some(size) = point(&state["size"]) else { return Vec::new() };
    let rules = estimated(state, strategy);
    let wrap = rules.horizontal_wrap;
    let mut blocked: HashSet<Point> = points(&state["obstacles"]).collect();
    blocked.extend(body.iter().copied());
    let mut competing = HashSet::new();
    for rival in state["opponents"].as_object().into_iter().flat_map(|rivals| rivals.values()) {
        blocked.extend(points(&rival["visible_body"]));
        if let Some(rival_head) = point(&rival["head"]) {
            competing.extend(DIRECTIONS.iter().map(|(_, delta)| destination(rival_head, *delta, size, wrap)));
        }
    }
    let food: Vec<(Point, f64)> = state["food"].as_array().into_iter().flatten().filter_map(|item| {
        Some((point(&item["position"])?, rules.reward(item["kind"].as_i64()?) as f64))
    }).collect();
    let mut result = Vec::with_capacity(6);
    for (action, delta) in DIRECTIONS {
        if body.len() > 1 && add(head, delta) == body[1] {
            continue;
        }
        let target = destination(head, delta, size, wrap);
        let fatal = !inside(target, size) || blocked.contains(&target);
        let mobility = DIRECTIONS.iter().filter(|(_, next)| {
            let cell = destination(target, *next, size, wrap);
            inside(cell, size) && !blocked.contains(&cell)
        }).count() as f64 / 6.0;
        let reward = food.iter().map(|(position, value)| value / (1 + distance(target, *position, size, wrap)) as f64)
            .fold(0.0, f64::max);
        let risk = if competing.contains(&target) {
            (rules.collision_penalty + rules.respawn_delay) as f64 / 6.0
        } else { 0.0 };
        result.push(Candidate { action, reward, risk, mobility, fatal });
    }
    result
}

fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// The weighted one-step choice and the scored candidates in the Python log format.
pub fn choose_move(state: &Value, strategy: &Value) -> (&'static str, Vec<Value>) {
    let (reward_factor, risk_factor, mobility_factor) = match strategy["mode"].as_str() {
        Some("safe") => (0.75, 2.0, 1.5),
        Some("greedy") => (2.0, 0.75, 0.75),
        _ => (1.0, 1.0, 1.0),
    };
    let reward_weight = strategy["reward_weight"].as_f64().unwrap_or(1.0);
    let collision_weight = strategy["collision_weight"].as_f64().unwrap_or(2.0);
    let mobility_weight = strategy["mobility_weight"].as_f64().unwrap_or(0.5);
    let mut best: Option<(&'static str, bool, f64)> = None;
    let mut evaluated = Vec::new();
    for candidate in candidates(state, strategy) {
        let reward = round6(candidate.reward * reward_weight * reward_factor);
        let collision = round6(-candidate.risk * collision_weight * risk_factor);
        let mobility = round6(candidate.mobility * mobility_weight * mobility_factor);
        let score = round6(reward + collision + mobility);
        let better = match best {
            None => true,
            Some((_, fatal, best_score)) => (!candidate.fatal, score) > (!fatal, best_score),
        };
        if better {
            best = Some((candidate.action, candidate.fatal, score));
        }
        evaluated.push(json!({
            "action": candidate.action, "fatal": candidate.fatal,
            "components": {"reward": reward, "collision": collision, "mobility": mobility}, "score": score,
        }));
    }
    (best.map_or("wait", |(action, _, _)| action), evaluated)
}

/// Compare a confirmed outcome with what the current estimates predict (`ArenaRules.detect_mismatch`).
pub fn detect_mismatch(state: &Value, strategy: &Value, action: &str, outcome: &Value) -> Option<Value> {
    let head = point(&state["body"][0])?;
    let size = point(&state["size"])?;
    let rules = estimated(state, strategy);
    if outcome["collision"].as_bool()? {
        let points = state["points"].as_i64().unwrap_or(0);
        let expected = points.min(rules.collision_penalty);
        let observed = -outcome["points_delta"].as_i64().unwrap_or(0);
        if observed != expected {
            let estimate = if observed < points { json!(observed) } else { Value::Null };
            return Some(json!({"rule": "collision_penalty", "expected": expected, "observed": observed, "estimate": estimate}));
        }
        return None;
    }
    let delta = DIRECTIONS.iter().find(|(name, _)| *name == action)?.1;
    let target = destination(head, delta, size, rules.horizontal_wrap);
    let observed = point(&outcome["head"]);
    if observed != Some(target) {
        let alternate = !rules.horizontal_wrap;
        let wrapped = destination(head, delta, size, true);
        let unwrapped = destination(head, delta, size, false);
        let explains = wrapped != unwrapped && observed == Some(if alternate { wrapped } else { unwrapped });
        return Some(json!({
            "rule": if explains { "horizontal_wrap" } else { "conditional_motion" },
            "expected": target, "observed": outcome["head"],
            "estimate": if explains { json!(alternate) } else { Value::Null },
        }));
    }
    let food = state["food"].as_array()?.iter().find(|item| point(&item["position"]) == Some(target))?;
    let kind = food["kind"].as_i64()?;
    let reward = outcome["reward"].as_i64()?;
    if reward != rules.reward(kind) {
        return Some(json!({
            "rule": if kind == 5 { "premium_reward" } else { "regular_reward" },
            "expected": rules.reward(kind), "observed": reward, "estimate": reward,
        }));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_step_avoids_fatal_moves_and_prefers_food() {
        let state = json!({
            "size": [5, 5, 1], "body": [[0, 0, 0]], "obstacles": [[1, 0, 0]],
            "food": [{"position": [0, 2, 0], "kind": 1, "value": 1}], "opponents": {},
            "public_rules": {"regular_reward": 1, "premium_reward": 5, "collision_penalty": 3, "respawn_delay": 3, "horizontal_wrap": false},
        });
        let strategy = crate::snake::strategy::normalize(&json!({})).unwrap();
        let (action, candidates) = choose_move(&state, &strategy);
        assert_eq!(action, "y+");
        assert_eq!(candidates.len(), 6);
    }

    #[test]
    fn mismatch_detects_wrap() {
        let state = json!({"size": [4, 4, 1], "body": [[3, 1, 0]], "points": 0, "food": [],
            "public_rules": {"horizontal_wrap": false}});
        let outcome = json!({"collision": false, "head": [0, 1, 0], "reward": 0, "points_delta": 0});
        let found = detect_mismatch(&state, &json!({}), "x+", &outcome).unwrap();
        assert_eq!(found["rule"], "horizontal_wrap");
        assert_eq!(found["estimate"], true);
    }
}
