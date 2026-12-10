use serde_json::{json, Value};
use std::io::{self, BufReader};

mod agent;
mod canals;
mod contract;
mod live;
mod model;
mod movement;
mod numeric;
mod selector;
mod strategy;

struct Pickup<'a> {
    tick: u64,
    food: &'a Value,
    kind: u64,
    advertised: u64,
    paid: u64,
}

fn pickups(input: &Value) -> impl Iterator<Item = Pickup<'_>> {
    input["turns"].as_array().into_iter().flatten().filter_map(|row| {
        let outcome = &row["outcome"];
        let paid = outcome["reward"].as_u64()?;
        if outcome["collision"].as_bool()? || paid == 0 {
            return None;
        }
        let food = row["observation"]["food"].as_array()?.iter()
            .find(|item| item["position"] == outcome["head"])?;
        Some(Pickup {
            tick: row["tick"].as_u64()?,
            food,
            kind: food["kind"].as_u64()?,
            advertised: food["value"].as_u64()?,
            paid,
        })
    })
}

fn scalar_paths<'a>(value: &'a Value, path: Vec<String>, fields: &mut Vec<(Vec<String>, &'a Value)>) {
    match value {
        Value::Object(object) if path.len() < 6 => {
            for (key, child) in object {
                let mut next = path.clone();
                next.push(key.clone());
                scalar_paths(child, next, fields);
            }
        }
        Value::Array(array) if path.len() < 6 => {
            for (index, child) in array.iter().enumerate() {
                let mut next = path.clone();
                next.push(index.to_string());
                scalar_paths(child, next, fields);
            }
        }
        Value::Bool(_) | Value::Number(_) | Value::String(_) => fields.push((path, value)),
        _ => {}
    }
}

fn field_at<'a>(food: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(food, |node, key| match node {
        Value::Array(array) => array.get(key.parse::<usize>().ok()?),
        Value::Object(object) => object.get(key),
        _ => None,
    })
}

fn diagnosis(input: &Value) -> Value {
    let rows: Vec<_> = pickups(input).collect();
    let Some(first) = rows.iter().find(|row| row.paid != row.advertised) else {
        let status = if rows.len() >= 4 { "unchanged" } else { "insufficient_evidence" };
        let evidence: Vec<_> = rows.first().into_iter()
            .flat_map(|first| [first, rows.iter().rfind(|row| row.kind == first.kind).unwrap_or(first)])
            .map(|row| row.tick).collect();
        return json!({
            "status": status, "explanation": "No pickup contradicted its advertised reward.",
            "evidence": evidence, "reward_override": null, "verification": null,
        });
    };

    let before: Vec<_> = rows.iter().filter(|row| {
        row.tick < first.tick && row.kind == first.kind && row.advertised == row.paid
    }).collect();
    let after: Vec<_> = rows.iter().filter(|row| row.tick >= first.tick && row.kind == first.kind).collect();
    let (controls, affected): (Vec<_>, Vec<_>) = after.into_iter().partition(|row| row.advertised == row.paid);
    if before.len() < 2 || affected.len() < 2 || affected.iter().any(|row| row.paid != first.paid) {
        return json!({
            "status": "insufficient_evidence", "explanation": "The samples lack a repeated transition.",
            "evidence": [first.tick], "reward_override": null, "verification": null,
        });
    }
    let evidence = [before[0].tick, before[before.len() - 1].tick, first.tick, affected[affected.len() - 1].tick];
    let mut fields = Vec::new();
    scalar_paths(first.food, Vec::new(), &mut fields);
    let discriminating_field = fields.iter().find(|(path, value)| {
        !controls.is_empty()
            && affected.iter().all(|row| field_at(row.food, path) == Some(*value))
            && controls.iter().all(|row| field_at(row.food, path) != Some(*value))
    });
    if let Some((path, value)) = discriminating_field {
        let control = controls[0];
        return json!({
            "status": "changed",
            "explanation": format!("Reward changed for kind {} when {} equals {}. Replay the two pickups of that kind with different values of the field.", first.kind, path.join("."), value),
            "evidence": evidence.into_iter().chain([control.tick]).collect::<Vec<_>>(),
            "reward_override": {
                "conditions": [
                    {"source": "food", "path": ["kind"], "op": "eq", "value": first.kind},
                    {"source": "food", "path": path, "op": "eq", "value": value},
                ],
                "reward": first.paid,
            },
            "verification": {
                "affected_turn": first.tick, "control_turn": control.tick,
                "affected_reward": first.paid, "control_reward": control.paid,
            },
        });
    }
    json!({
        "status": "changed",
        "explanation": "The reward changed for repeated pickups, but a single observed food field did not explain the controls.",
        "evidence": evidence, "reward_override": null, "verification": null,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("live-agent") {
        let url = std::env::args().nth(2).ok_or("Missing loopback match URL.")?;
        let config = match std::env::args_os().nth(3) {
            Some(path) => serde_json::from_reader(BufReader::new(std::fs::File::open(path)?))?,
            None => json!({
                "schema_version": 1, "mode": "balanced", "reward_weight": 1.1,
                "collision_weight": 2.0, "mobility_weight": 1.3, "rule_estimates": [],
            }),
        };
        agent::run(&url, std::env::var("GAME_BOT_LIVE_TOKEN")?, config)?;
        return Ok(());
    }
    if mode.as_deref() == Some("canals") {
        return canals::serve();
    }
    if mode.as_deref() == Some("live") {
        return live::serve();
    }
    let input: Value = serde_json::from_reader(BufReader::new(io::stdin().lock()))?;
    if input["schema_version"] != 1 {
        return Err("unsupported schema version".into());
    }
    let result = match mode.as_deref() {
        None if input["turns"].is_array() => diagnosis(&input),
        Some("movement") if input["turns"].is_array() => movement::diagnose(&input),
        Some("contract") => contract::diagnose(&input),
        None => return Err("unsupported discovery input".into()),
        Some(_) => return Err("unsupported scenario".into()),
    };
    serde_json::to_writer(io::stdout().lock(), &result)?;
    Ok(())
}
