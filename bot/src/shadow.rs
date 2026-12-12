//! Replay an accepted action against the next recorded observation.

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct Prediction {
    pub name: String,
    pub path: String,
    pub expected: Value,
}

pub trait Model {
    fn predict(&self, before: &Value, action: &Value) -> Vec<Prediction>;
}

#[derive(Default)]
struct Score {
    checked: usize,
    matched: usize,
    missing: usize,
    first_mismatch: Option<Value>,
}

pub fn replay(journal: &[Value], model: &impl Model) -> Value {
    let mut frames = BTreeMap::new();
    let mut turns = BTreeMap::new();
    let mut reconciled = BTreeSet::new();
    for (index, row) in journal.iter().enumerate() {
        let Some(round) = row["round_id"].as_str() else {
            continue;
        };
        let Some(tick) = row["tick"].as_i64() else {
            continue;
        };
        let key = (round, tick);
        match row["event"].as_str() {
            Some("turn") => {
                frames.insert(key, &row["observation"]);
                turns.insert(key, (index, row));
            }
            Some("round_finished") if row.get("observation").is_some() => {
                frames.insert(key, &row["observation"]);
            }
            Some("reconciled") if row["result"] == "accepted" => {
                if let Some(action) = row["action"].as_str() {
                    reconciled.insert((round, tick, action));
                }
            }
            _ => {}
        }
    }

    let mut scores = BTreeMap::<String, Score>::new();
    let (mut accepted, mut missing_next, mut without_prediction) = (0, 0, 0);
    let mut turns: Vec<_> = turns.into_iter().collect();
    turns.sort_unstable_by_key(|(_, (index, _))| *index);
    for ((round, tick), (_, row)) in turns {
        let Some(action) = row["action"].as_str() else {
            continue;
        };
        let submission = row["submission"].as_str().unwrap_or("");
        if submission != "accepted" && !reconciled.contains(&(round, tick, action)) {
            continue;
        }
        accepted += 1;
        let Some(next) = tick
            .checked_add(1)
            .and_then(|next_tick| frames.get(&(round, next_tick)))
        else {
            missing_next += 1;
            continue;
        };
        let action = serde_json::from_str(action).unwrap_or_else(|_| Value::String(action.into()));
        let predictions = model.predict(&row["observation"], &action);
        if predictions.is_empty() {
            without_prediction += 1;
        }
        for prediction in predictions {
            let score = scores.entry(prediction.name).or_default();
            if let Some(actual) = next.pointer(&prediction.path) {
                score.checked += 1;
                if actual == &prediction.expected {
                    score.matched += 1;
                } else if score.first_mismatch.is_none() {
                    score.first_mismatch = Some(json!({
                        "round_id": round, "tick": tick, "path": prediction.path,
                        "expected": prediction.expected, "actual": actual
                    }));
                }
            } else {
                score.missing += 1;
            }
        }
    }
    let rules: serde_json::Map<String, Value> = scores.into_iter().map(|(name, score)| {
        (name, json!({"checked": score.checked, "matched": score.matched, "missing_field": score.missing,
                     "first_mismatch": score.first_mismatch}))
    }).collect();
    json!({
        "accepted_turns": accepted, "missing_next_observation": missing_next,
        "without_prediction": without_prediction, "rules": rules
    })
}

pub struct Rules(Vec<DeltaRule>);

struct DeltaRule {
    name: String,
    when_action: Option<Value>,
    path: String,
    delta: i64,
    cap: Option<i64>,
}

impl Rules {
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let rows = value
            .as_array()
            .ok_or("shadow rules must be a JSON array")?;
        let mut rules = Vec::new();
        let mut names = BTreeSet::new();
        for row in rows {
            let fields = row.as_object().ok_or("shadow rule must be an object")?;
            if !fields
                .keys()
                .all(|key| ["name", "when_action", "path", "delta", "cap"].contains(&key.as_str()))
            {
                return Err("unsupported shadow rule field".into());
            }
            let name = row["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .ok_or("shadow rule needs a name")?;
            if !names.insert(name) {
                return Err(format!("duplicate shadow rule {name}"));
            }
            let path = row["path"]
                .as_str()
                .filter(|path| path.starts_with('/'))
                .ok_or("shadow rule path must be a JSON pointer")?;
            let delta = row["delta"]
                .as_i64()
                .ok_or("shadow rule delta must be an integer")?;
            let cap = row
                .get("cap")
                .map(|cap| cap.as_i64().ok_or("shadow rule cap must be an integer"))
                .transpose()?;
            rules.push(DeltaRule {
                name: name.into(),
                when_action: row.get("when_action").cloned(),
                path: path.into(),
                delta,
                cap,
            });
        }
        Ok(Self(rules))
    }
}

impl Model for Rules {
    fn predict(&self, before: &Value, action: &Value) -> Vec<Prediction> {
        self.0
            .iter()
            .filter_map(|rule| {
                if rule
                    .when_action
                    .as_ref()
                    .is_some_and(|expected| expected != action)
                {
                    return None;
                }
                let expected = before
                    .pointer(&rule.path)?
                    .as_i64()?
                    .checked_add(rule.delta)?;
                let expected = rule.cap.map_or(expected, |cap| expected.min(cap));
                Some(Prediction {
                    name: rule.name.clone(),
                    path: rule.path.clone(),
                    expected: expected.into(),
                })
            })
            .collect()
    }
}

pub fn run(args: impl Iterator<Item = String>) -> Result<(), String> {
    let args: Vec<_> = args.collect();
    let [journal, rules] = args.as_slice() else {
        return Err("usage: game-bot-harness shadow JOURNAL.jsonl RULES.json".into());
    };
    let journal = std::path::Path::new(journal);
    if !journal.is_file() {
        return Err(format!("{}: journal not found", journal.display()));
    }
    let events = crate::store::read_events(journal).map_err(|error| error.to_string())?;
    let rules_file = std::fs::File::open(rules).map_err(|error| format!("{rules}: {error}"))?;
    let rules = serde_json::from_reader(rules_file).map_err(|error| format!("{rules}: {error}"))?;
    let report = replay(&events, &Rules::from_value(&rules)?);
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_consecutive_observations_and_excludes_rejected_actions() {
        let rules = Rules::from_value(&json!([
            {"name":"yield","when_action":{"action":"hold"},"path":"/charge","delta":3}
        ]))
        .unwrap();
        let report = replay(
            &[
                json!({"event":"turn","round_id":"a","tick":0,"submission":"accepted",
                   "action":"{\"action\":\"hold\"}","observation":{"charge":1}}),
                json!({"event":"turn","round_id":"a","tick":1,"submission":"rejected:late",
                   "action":"{\"action\":\"hold\"}","observation":{"charge":4}}),
                json!({"event":"turn","round_id":"b","tick":0,"submission":"accepted",
                   "action":"{\"action\":\"hold\"}","observation":{"charge":0}}),
                json!({"event":"round_finished","round_id":"b","tick":1,"observation":{"charge":2}}),
                json!({"event":"turn","round_id":"c","tick":0,"submission":"accepted",
                   "action":"{\"action\":\"hold\"}","observation":{"charge":7}}),
                json!({"event":"turn","round_id":"c","tick":2,"submission":"skipped_wait",
                   "action":"{\"action\":\"hold\"}","observation":{"charge":9}}),
            ],
            &rules,
        );
        assert_eq!(report["accepted_turns"], 3);
        assert_eq!(report["missing_next_observation"], 1);
        assert_eq!(
            report["rules"]["yield"],
            json!({
                "checked":2,"matched":1,"missing_field":0,
                "first_mismatch":{"round_id":"b","tick":0,"path":"/charge","expected":3,"actual":2}
            })
        );
    }
}
