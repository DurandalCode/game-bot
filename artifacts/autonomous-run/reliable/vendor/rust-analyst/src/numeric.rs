use serde_json::{json, Value};

pub const RULES: [&str; 4] = ["regular_reward", "premium_reward", "collision_penalty", "respawn_delay"];
pub const DEFAULTS: [i64; 4] = [1, 5, 3, 3];
pub const MAXIMUMS: [i64; 4] = [20, 20, 20, 12];

#[derive(Clone, Copy, Debug)]
pub struct Witness {
    pub rule: usize,
    pub value: i64,
    pub tick: u64,
}

#[derive(Default)]
pub struct NumericEvidence {
    previous: Option<u64>,
    collision: Option<u64>,
}

impl NumericEvidence {
    pub fn record(&mut self, row: &Value) -> Vec<Witness> {
        let Some(tick) = row["tick"].as_u64() else { return Vec::new(); };
        if self.previous.and_then(|number| number.checked_add(1)) != Some(tick) {
            self.collision = None;
        }
        self.previous = Some(tick);
        let observed = &row["observation"];
        let outcome = &row["outcome"];
        let mut witnessed = Vec::new();
        if outcome["collision"] == true {
            self.collision = Some(tick);
            if let (Some(points), Some(delta)) = (observed["points"].as_i64(), outcome["points_delta"].as_i64()) {
                if (-20..=0).contains(&delta) && -delta < points {
                    witnessed.push(Witness { rule: 2, value: -delta, tick });
                }
            }
        }
        if outcome["respawned"] == true {
            if let Some(start) = self.collision.take() {
                let elapsed = tick.saturating_sub(start);
                if (1..=12).contains(&elapsed) {
                    witnessed.push(Witness { rule: 3, value: elapsed as i64, tick });
                }
            }
        } else if !observed["head"].is_null() && outcome["collision"] != true {
            self.collision = None;
        }
        if outcome["collision"] != true {
            if let Some(reward) = outcome["reward"].as_i64().filter(|value| (1..=20).contains(value)) {
                match observed["food_kind"].as_u64() {
                    Some(1) => witnessed.push(Witness { rule: 0, value: reward, tick }),
                    Some(5) => witnessed.push(Witness { rule: 1, value: reward, tick }),
                    _ => {}
                }
            }
        }
        witnessed
    }
}

pub fn diagnose(input: &Value) -> Value {
    let mut evidence = NumericEvidence::default();
    let mut measurements = serde_json::Map::new();
    for row in input["turns"].as_array().into_iter().flatten() {
        for witness in evidence.record(row) {
            measurements.insert(RULES[witness.rule].into(), json!({"value": witness.value, "tick": witness.tick}));
        }
    }
    Value::Object(measurements)
}
