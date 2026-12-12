//! Built-in one-step policy used by logical and HTTP matches.

use std::collections::HashSet;

use serde_json::Value;

use crate::geom::{destination, distance, inside, parse_point, Point, Size, DIRECTIONS};

pub struct OneStep {
    pub reward_weight: f64,
    pub mobility_weight: f64,
}

impl Default for OneStep {
    fn default() -> Self {
        OneStep {
            reward_weight: 1.0,
            mobility_weight: 0.5,
        }
    }
}

fn points(v: &Value) -> Vec<Point> {
    v.as_array()
        .map(|a| a.iter().filter_map(parse_point).collect())
        .unwrap_or_default()
}

impl OneStep {
    /// Choose an action for a snake observation; `None` when the snake is off board.
    pub fn choose(&self, state: &Value) -> Option<&'static str> {
        let body = points(&state["body"]);
        let head = *body.first()?;
        let size: Size = parse_point(&state["size"])?;
        let wrap = state["public_rules"]["horizontal_wrap"]
            .as_bool()
            .unwrap_or(false);
        let mut blocked: HashSet<Point> = points(&state["obstacles"]).into_iter().collect();
        blocked.extend(body.iter().copied());
        let mut contested: HashSet<Point> = HashSet::new();
        if let Some(opps) = state["opponents"].as_object() {
            for o in opps.values() {
                blocked.extend(points(&o["visible_body"]));
                if let Some(h) = parse_point(&o["head"]) {
                    for (_, d) in DIRECTIONS {
                        contested.insert(destination(h, d, size, wrap));
                    }
                }
            }
        }
        let food: Vec<(Point, f64)> = state["food"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|f| {
                        Some((
                            parse_point(&f["position"])?,
                            f["value"].as_f64().unwrap_or(1.0),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut best: Option<(f64, &'static str)> = None;
        for (name, d) in DIRECTIONS {
            if body.len() > 1 && crate::geom::add(head, d) == body[1] {
                continue;
            }
            let target = destination(head, d, size, wrap);
            let fatal = !inside(target, size) || blocked.contains(&target);
            let mobility = DIRECTIONS
                .iter()
                .filter(|(_, d2)| {
                    let n = destination(target, *d2, size, wrap);
                    inside(n, size) && !blocked.contains(&n)
                })
                .count() as f64
                / 6.0;
            let reward = food
                .iter()
                .map(|(p, v)| v / (1.0 + distance(target, *p, size, wrap) as f64))
                .fold(0.0, f64::max);
            let risk = if contested.contains(&target) {
                1.0
            } else {
                0.0
            };
            let score = if fatal { -1e9 } else { 0.0 }
                + self.reward_weight * reward
                + self.mobility_weight * mobility
                - 2.0 * risk;
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, name));
            }
        }
        best.map(|(_, n)| n)
    }
}
