//! Snake rule parameters (the arbiter's rule set) and patches.

use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct RuleSet {
    pub regular_reward: i64,
    pub premium_reward: i64,
    pub collision_penalty: i64,
    pub respawn_delay: i64,
    pub horizontal_wrap: bool,
}

pub const FIELDS: [&str; 5] = [
    "regular_reward",
    "premium_reward",
    "collision_penalty",
    "respawn_delay",
    "horizontal_wrap",
];

impl Default for RuleSet {
    fn default() -> Self {
        RuleSet {
            regular_reward: 1,
            premium_reward: 5,
            collision_penalty: 3,
            respawn_delay: 3,
            horizontal_wrap: false,
        }
    }
}

impl RuleSet {
    pub fn reward(&self, kind: u8) -> i64 {
        if kind == 5 {
            self.premium_reward
        } else {
            self.regular_reward
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "regular_reward": self.regular_reward,
            "premium_reward": self.premium_reward,
            "collision_penalty": self.collision_penalty,
            "respawn_delay": self.respawn_delay,
            "horizontal_wrap": self.horizontal_wrap,
        })
    }

    pub fn from_json(value: &Value) -> Result<Self> {
        let map = value
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("rules must be an object"))?;
        RuleSet::default().patched(map)
    }

    /// Apply a patch with the same bounds as the Python `RulePatch` model.
    pub fn patched(&self, patch: &Map<String, Value>) -> Result<Self> {
        let mut next = self.clone();
        for (key, value) in patch {
            if value.is_null() {
                continue;
            }
            let int = |lo: i64, hi: i64| -> Result<i64> {
                match value.as_i64() {
                    Some(v) if (lo..=hi).contains(&v) && !value.is_f64() => Ok(v),
                    _ => bail!("{key} must be an integer in {lo}..={hi}"),
                }
            };
            match key.as_str() {
                "regular_reward" => next.regular_reward = int(1, 20)?,
                "premium_reward" => next.premium_reward = int(1, 20)?,
                "collision_penalty" => next.collision_penalty = int(0, 20)?,
                "respawn_delay" => next.respawn_delay = int(1, 12)?,
                "horizontal_wrap" => {
                    next.horizontal_wrap = value
                        .as_bool()
                        .ok_or_else(|| anyhow::anyhow!("horizontal_wrap must be a boolean"))?
                }
                other => bail!("unknown snake rule {other}"),
            }
        }
        Ok(next)
    }
}

/// Patch in the canonical field order (Python's `model_dump(exclude_none=True)`).
pub fn canonical_patch(patch: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for field in FIELDS {
        if let Some(v) = patch.get(field) {
            if !v.is_null() {
                out.insert(field.to_string(), v.clone());
            }
        }
    }
    out
}
