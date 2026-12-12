//! Rule-change scenarios ported from the Python arenas.

use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

use crate::mechanic::RuleChange;
use crate::pyrand::PyRandom;

fn change(tick: u32, patch: Value, reason: &str, visibility: &str) -> RuleChange {
    RuleChange {
        effective_tick: tick,
        changes: patch.as_object().cloned().unwrap_or_default(),
        visibility: visibility.into(),
        reason: reason.into(),
    }
}

/// Scenarios of the base `Arena` (`hidden`, `announced`, `fixed`).
pub fn base_arena(scenario: &str, turns: u32) -> Result<Vec<RuleChange>> {
    if scenario == "fixed" || turns < 4 {
        return Ok(vec![]);
    }
    let visibility = if scenario == "announced" {
        "announced"
    } else {
        "hidden"
    };
    if !matches!(scenario, "hidden" | "announced") {
        bail!("unknown base scenario {scenario}");
    }
    Ok(vec![
        change(
            turns / 4,
            json!({"premium_reward": 10}),
            "Premium food is now worth more.",
            visibility,
        ),
        change(
            turns / 2,
            json!({"collision_penalty": 8, "respawn_delay": 6}),
            "Collisions cost more and respawn takes longer.",
            visibility,
        ),
        change(
            3 * turns / 4,
            json!({"regular_reward": 2, "premium_reward": 3, "horizontal_wrap": true}),
            "Horizontal edges now wrap and regular food gives more points.",
            visibility,
        ),
    ])
}

/// Scenarios of the shared live arena (`wrap`, `apples-and-collisions`).
pub fn shared_arena(
    scenario: &str,
    turns: u32,
    seed: i128,
    shuffle: bool,
) -> Result<Vec<RuleChange>> {
    let mut changes: Vec<(i64, Value, &str)> = match scenario {
        "wrap" => vec![(
            (turns / 2) as i64,
            json!({"horizontal_wrap": true}),
            "Horizontal movement wraps around the map edges.",
        )],
        "apples-and-collisions" if turns >= 6 => vec![
            (
                (turns / 6) as i64,
                json!({"regular_reward": 4, "premium_reward": 2}),
                "Ordinary apples become more valuable.",
            ),
            (
                (turns / 3) as i64,
                json!({"collision_penalty": 7}),
                "Collisions cost more points.",
            ),
            (
                (turns / 2) as i64,
                json!({"respawn_delay": 8}),
                "Respawn takes longer.",
            ),
            (
                (2 * turns / 3) as i64,
                json!({"regular_reward": 2, "premium_reward": 9}),
                "Premium apples become more valuable.",
            ),
            (
                (5 * turns / 6) as i64,
                json!({"collision_penalty": 2, "respawn_delay": 1}),
                "Collisions cost less and respawn is faster.",
            ),
        ],
        "none" | "fixed" => vec![],
        _ => bail!("unknown shared scenario {scenario} (or fewer than six turns)"),
    };
    if shuffle {
        if scenario != "apples-and-collisions" {
            bail!("Shuffling needs the apples-and-collisions scenario.");
        }
        let mut rng = PyRandom::new(seed ^ 0xD5A7_84BA);
        let mut patches: Vec<(Value, &str)> =
            changes.iter().map(|(_, p, r)| (p.clone(), *r)).collect();
        rng.shuffle(&mut patches);
        let jitter = 20i64.min(((turns / 6) / 4) as i64);
        changes = changes
            .iter()
            .zip(patches)
            .map(|((tick, _, _), (patch, reason))| {
                (tick + rng.randint(-jitter, jitter), patch, reason)
            })
            .collect();
    }
    Ok(changes
        .into_iter()
        .map(|(tick, patch, reason)| change(tick as u32, patch, reason, "hidden"))
        .collect())
}

pub fn parse_schedule(value: &Value) -> Result<Vec<RuleChange>> {
    Ok(serde_json::from_value(value.clone())?)
}

pub fn empty() -> Map<String, Value> {
    Map::new()
}
