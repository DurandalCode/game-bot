use serde_json::{json, Value};
use crate::numeric;
use crate::strategy::{MAX_BUDGET_MS, MAX_DEPTH, MAX_WIDTH, MAX_WORKERS};
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::time::{Duration, Instant};

type Point = [i32; 3];
const MOVES: [(&str, Point); 6] = [
    ("x+", [1, 0, 0]), ("x-", [-1, 0, 0]), ("y+", [0, 1, 0]),
    ("y-", [0, -1, 0]), ("z+", [0, 0, 1]), ("z-", [0, 0, -1]),
];

fn point(value: &Value) -> Option<Point> {
    Some([value[0].as_i64()? as i32, value[1].as_i64()? as i32, value[2].as_i64()? as i32])
}

fn points(value: &Value) -> impl Iterator<Item = Point> + '_ {
    value.as_array().into_iter().flatten().filter_map(point)
}

fn destination(from: Point, delta: Point, size: Point, wrap: bool) -> Point {
    let mut next = [from[0] + delta[0], from[1] + delta[1], from[2] + delta[2]];
    if wrap {
        next[0] = next[0].rem_euclid(size[0]);
        next[1] = next[1].rem_euclid(size[1]);
    }
    next
}

fn inside(point: Point, size: Point) -> bool {
    point.iter().zip(size).all(|(&coordinate, bound)| (0..bound).contains(&coordinate))
}

fn distance(a: Point, b: Point, size: Point, wrap: bool) -> i32 {
    let dx = (a[0] - b[0]).abs();
    let dy = (a[1] - b[1]).abs();
    let dz = (a[2] - b[2]).abs();
    if wrap { dx.min(size[0] - dx) + dy.min(size[1] - dy) + dz } else { dx + dy + dz }
}

struct Node {
    body: Vec<Point>,
    eaten: Vec<Point>,
    total: f64,
    priority: f64,
    first: &'static str,
}

pub fn plan(input: &Value) -> Option<Value> {
    let state = &input["state"];
    let strategy = &input["strategy"];
    let size = point(&state["size"])?;
    if size.iter().any(|&axis| axis <= 0) {
        return None;
    }
    let body: Vec<_> = points(&state["body"]).collect();
    let head = *body.first()?;
    let base_wrap = state["public_rules"]["horizontal_wrap"].as_bool().unwrap_or(false);
    let wrap = strategy["rule_estimates"].as_array().into_iter().flatten()
        .find(|entry| entry["rule"] == "horizontal_wrap")
        .and_then(|entry| entry["value"].as_bool()).unwrap_or(base_wrap);
    let mut blocked: HashSet<_> = points(&state["obstacles"]).collect();
    let mut threats = HashSet::new();
    for rival in state["opponents"].as_object().into_iter().flat_map(|rivals| rivals.values()) {
        blocked.extend(points(&rival["visible_body"]));
        if let Some(position) = point(&rival["head"]) {
            threats.extend(MOVES.map(|(_, delta)| destination(position, delta, size, wrap)));
        }
    }
    let food: Vec<_> = state["food"].as_array().into_iter().flatten().filter_map(|item| {
        let kind = item["kind"].as_i64()?;
        let rule = if kind == 5 { "premium_reward" } else { "regular_reward" };
        let value = strategy["rule_estimates"].as_array().into_iter().flatten()
            .find(|entry| entry["rule"] == rule).and_then(|entry| entry["value"].as_f64())
            .unwrap_or(item["value"].as_f64()?);
        Some((point(&item["position"])?, value))
    }).collect();
    let factors = match strategy["mode"].as_str() {
        Some("greedy") => (2.0, 0.75, 0.75),
        Some("safe") => (0.75, 2.0, 1.5),
        _ => (1.0, 1.0, 1.0),
    };
    let reward = strategy["reward_weight"].as_f64()? * factors.0;
    let rule_value = |name: &str, fallback| {
        strategy["rule_estimates"].as_array().into_iter().flatten()
            .find(|entry| entry["rule"] == name).and_then(|entry| entry["value"].as_f64())
            .or_else(|| state["public_rules"][name].as_f64()).unwrap_or(fallback)
    };
    let risk = strategy["collision_weight"].as_f64()? * factors.1
        * (rule_value("collision_penalty", 3.0) + rule_value("respawn_delay", 3.0)) / 6.0;
    let mobility = strategy["mobility_weight"].as_f64()? * factors.2;
    let depth = input["depth"].as_u64()?.clamp(1, MAX_DEPTH);
    let width = input["width"].as_u64()?.clamp(1, MAX_WIDTH) as usize;
    let budget = Duration::from_micros(input["budget_us"].as_u64()?.min((MAX_BUDGET_MS * 1000.0) as u64));
    let start = Instant::now();
    let legal = |from, delta, neck| Some(destination(from, delta, size, false)) != neck;
    let expand = |node: &Node, level, next: &mut Vec<Node>| {
        for (action, delta) in MOVES {
            if !legal(node.body[0], delta, node.body.get(1).copied()) {
                continue;
            }
            let target = destination(node.body[0], delta, size, wrap);
            if !inside(target, size) || blocked.contains(&target) || node.body.contains(&target) {
                continue;
            }
            let value = food.iter().find(|(pos, _)| *pos == target && !node.eaten.contains(pos))
                .map_or(0.0, |(_, value)| *value);
            let mut eaten = node.eaten.clone();
            if value > 0.0 { eaten.push(target); }
            let mut body = Vec::with_capacity(node.body.len() + 1);
            body.push(target);
            body.extend_from_slice(&node.body[..node.body.len() - usize::from(value == 0.0)]);
            let exits = MOVES.iter().filter(|(_, delta)| {
                let exit = destination(target, *delta, size, wrap);
                inside(exit, size) && !blocked.contains(&exit) && !body.contains(&exit)
            }).count();
            let proximity = food.iter().filter(|(pos, _)| !eaten.contains(pos))
                .map(|(pos, v)| v / f64::from(1 + distance(target, *pos, size, wrap)))
                .fold(0.0, f64::max);
            let contact = if level == 0 && threats.contains(&target) { risk } else { 0.0 };
            let total = node.total + reward * value - contact;
            next.push(Node {
                body, eaten, total,
                priority: total + reward * proximity + mobility * exits as f64 / 6.0,
                first: if level == 0 { action } else { node.first },
            });
        }
    };
    let workers = input["workers"].as_u64().unwrap_or(1).clamp(1, MAX_WORKERS) as usize;
    let mut first = MOVES.iter().find(|(_, delta)| legal(head, *delta, body.get(1).copied()))?.0;
    let mut beam = vec![Node { body, eaten: vec![], total: 0.0, priority: 0.0, first }];
    let mut expanded = 0;
    let mut reached = 0;
    let mut workers_used = 1;
    let mut stop_reason = "horizon";
    for level in 0..depth {
        let expand_chunk = |nodes: &[Node]| {
            let mut next = Vec::new();
            for node in nodes {
                if level > 0 && start.elapsed() >= budget {
                    return (next, false);
                }
                expand(node, level, &mut next);
            }
            (next, true)
        };
        let (mut next, complete) = if workers > 1 && beam.len() > 1 && start.elapsed() < budget {
            std::thread::scope(|scope| {
                let chunk_size = beam.len().div_ceil(workers);
                let mut chunks = beam.chunks(chunk_size);
                let first_chunk = chunks.next().unwrap();
                let threads: Vec<_> = chunks.map(|chunk| scope.spawn(move || expand_chunk(chunk))).collect();
                workers_used = workers_used.max(1 + threads.len());
                let (mut next, mut complete) = expand_chunk(first_chunk);
                // Keep insertion order so equal scores break ties the same way as sequential search.
                for thread in threads {
                    let (nodes, finished) = thread.join().expect("beam worker panicked");
                    next.extend(nodes);
                    complete &= finished;
                }
                (next, complete)
            })
        } else {
            expand_chunk(&beam)
        };
        expanded += next.len();
        if !complete {
            stop_reason = "time_budget";
            break;
        }
        if next.is_empty() {
            stop_reason = "no_path";
            break;
        }
        next.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        next.truncate(width);
        first = next[0].first;
        reached = level + 1;
        beam = next;
    }
    Some(json!({
        "action": first, "depth_reached": reached, "expanded_states": expanded,
        "workers_used": workers_used, "stop_reason": stop_reason,
    }))
}

pub fn wrap_evidence(input: &Value) -> Value {
    let Some(size) = point(&input["size"]) else { return json!({"ticks": []}); };
    if size.iter().any(|&axis| axis <= 0) { return json!({"ticks": []}); }
    let ticks: Vec<_> = input["turns"].as_array().into_iter().flatten().filter_map(|row| {
        if row["outcome"]["collision"].as_bool()? { return None; }
        let from = point(&row["observation"]["head"])?;
        let actual = point(&row["outcome"]["head"])?;
        let action = row["action"].as_str()?;
        let delta = MOVES.iter().find(|(name, _)| *name == action)?.1;
        let nominal = destination(from, delta, size, false);
        (actual != nominal && destination(from, delta, size, true) == actual)
            .then(|| row["tick"].as_u64()).flatten()
    }).collect();
    json!({"ticks": ticks})
}

pub fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let input: Value = serde_json::from_str(&line?)?;
        let reply = match input["operation"].as_str() {
            Some("wrap_evidence") => wrap_evidence(&input),
            Some("numeric_evidence") => numeric::diagnose(&input),
            _ => plan(&input).unwrap_or_else(|| json!({"error": "invalid observation"})),
        };
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_layers_preserve_sequential_move_and_tie_order() {
        let mut input = json!({
            "state": {
                "size": [12, 12, 6], "body": [[5, 5, 3], [4, 5, 3]],
                "food": [{"kind": 1, "position": [8, 8, 3], "value": 1}],
            },
            "strategy": {"reward_weight": 1.0, "collision_weight": 2.0, "mobility_weight": 1.0},
            "depth": 3, "width": 10, "budget_us": 45_000, "workers": 1,
        });
        let sequential = plan(&input).unwrap();
        input["workers"] = json!(2);
        let parallel = plan(&input).unwrap();
        assert_eq!(sequential["stop_reason"], "horizon");
        assert_eq!(parallel["stop_reason"], "horizon");
        assert_eq!(parallel["action"], sequential["action"]);
        assert_eq!(parallel["expanded_states"], sequential["expanded_states"]);
        assert_eq!(parallel["workers_used"], 2);
    }
}
