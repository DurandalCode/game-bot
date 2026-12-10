use crate::{field_at, scalar_paths};
use serde_json::{json, Value};

struct Step<'a> {
    tick: u64,
    command: &'a str,
    actual: &'static str,
    landing: &'a Value,
    tile: Option<&'a Value>,
}

fn direction(head: &Value, landing: &Value) -> Option<&'static str> {
    let delta = [
        landing[0].as_i64()? - head[0].as_i64()?,
        landing[1].as_i64()? - head[1].as_i64()?,
        landing[2].as_i64()? - head[2].as_i64()?,
    ];
    match delta {
        [1, 0, 0] => Some("x+"),
        [-1, 0, 0] => Some("x-"),
        [0, 1, 0] => Some("y+"),
        [0, -1, 0] => Some("y-"),
        [0, 0, 1] => Some("z+"),
        [0, 0, -1] => Some("z-"),
        _ => None,
    }
}

fn steps(input: &Value) -> impl Iterator<Item = Step<'_>> {
    input["turns"].as_array().into_iter().flatten().filter_map(|row| {
        let observation = &row["observation"];
        let outcome = &row["outcome"];
        if outcome["collision"].as_bool()? {
            return None;
        }
        let command = row["action"].as_str()?;
        if command == "wait" {
            return None;
        }
        Some(Step {
            tick: row["tick"].as_u64()?,
            command,
            actual: direction(&observation["head"], &outcome["head"])?,
            landing: &outcome["head"],
            tile: observation["tiles"].as_array().and_then(|tiles| tiles.first()),
        })
    })
}

type Equality<'a> = (&'a [String], &'a [String]);

fn equality_matches(tile: &Value, (left, right): Equality<'_>) -> bool {
    field_at(tile, left).is_some_and(|left_value| field_at(tile, right) == Some(left_value))
}

fn matching_rule<'a>(
    fields: &'a [(Vec<String>, &Value)],
    observations: &[Step<'_>],
    deviations: &[&Step<'_>],
) -> Option<(&'a [String], &'a [String], Option<Equality<'a>>)> {
    for (entry, _) in fields.iter().filter(|(path, _)| {
        deviations.iter().all(|step| {
            step.tile.and_then(|tile| field_at(tile, path)).and_then(Value::as_str)
                == Some(step.command)
        })
    }) {
        for (exit, _) in fields.iter().filter(|(path, _)| {
            deviations.iter().all(|step| {
                step.tile.and_then(|tile| field_at(tile, path)).and_then(Value::as_str)
                    == Some(step.actual)
            })
        }) {
            let fits = |condition: Option<Equality<'_>>| {
                observations.iter().all(|step| {
                    let predicted = step.tile.and_then(|tile| {
                        let requested = field_at(tile, entry).and_then(Value::as_str);
                        if requested != Some(step.command)
                            || condition.is_some_and(|pair| !equality_matches(tile, pair))
                        {
                            return None;
                        }
                        field_at(tile, exit).and_then(Value::as_str)
                    });
                    predicted.unwrap_or(step.command) == step.actual
                })
            };
            if fits(None) {
                return Some((entry, exit, None));
            }
            for (index, (left, _)) in fields.iter().enumerate() {
                for (right, _) in fields.iter().skip(index + 1) {
                    let pair = (left.as_slice(), right.as_slice());
                    if fits(Some(pair)) {
                        return Some((entry, exit, Some(pair)));
                    }
                }
            }
        }
    }
    None
}

pub fn diagnose(input: &Value) -> Value {
    let observations: Vec<_> = steps(input).collect();
    let deviations: Vec<_> = observations.iter().filter(|step| step.command != step.actual).collect();
    let Some(first) = deviations.first() else {
        let evidence: Vec<_> = observations.iter().take(2)
            .chain(observations.iter().rev().take(2))
            .map(|step| step.tick).collect();
        return json!({
            "status": if observations.len() >= 4 { "unchanged" } else { "insufficient_evidence" },
            "explanation": "Successful moves matched the commanded direction.",
            "evidence": evidence, "motion_override": null, "verification": null,
        });
    };

    let mut fields = Vec::new();
    if let Some(tile) = first.tile {
        scalar_paths(tile, Vec::new(), &mut fields);
    }
    let before = observations.iter().find(|step| step.tile.is_none() && step.command == first.command);
    let mut evidence: Vec<_> = before.into_iter().map(|step| step.tick)
        .chain(deviations.iter().take(3).map(|step| step.tick)).collect();
    if let Some((entry, exit, condition)) = matching_rule(&fields, &observations, &deviations) {
        let comparisons: Vec<_> = condition.into_iter().map(|(left, right)| {
            json!({"left": left, "right": right})
        }).collect();
        let controls = observations.iter().filter(|step| {
            step.tile.is_some() && step.command == first.command && step.actual == step.command
        });
        let control = controls.clone().find(|step| {
            step.tile.and_then(|tile| field_at(tile, entry)).and_then(Value::as_str) == Some(step.command)
        }).or_else(|| controls.into_iter().next());
        let verification = control.map(|step| {
            evidence.push(step.tick);
            json!({
                "affected_turn": first.tick, "control_turn": step.tick,
                "affected_landing": first.landing, "control_landing": step.landing,
            })
        });
        return json!({
            "status": "changed",
            "explanation": "A tile field matches the command and another supplies the actual direction. Test two identical commands under different tile conditions.",
            "evidence": evidence,
            "motion_override": {
                "tiles_path": ["tiles"], "entry_path": entry, "exit_path": exit, "equalities": comparisons,
            },
            "verification": verification,
        });
    }
    json!({
        "status": "changed",
        "explanation": "Successful steps deviated from their command. A redirect with at most one tile-field equality did not explain all steps.",
        "evidence": evidence, "motion_override": null, "verification": null,
    })
}
