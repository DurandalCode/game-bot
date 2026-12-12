//! Built-in HTTP player and its one-step policy.

use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde_json::{json, Value};

pub use crate::policy::OneStep;

/// Play one match over the HTTP contract (`GET /arena`, `POST /move`).
pub fn play_http(base_url: &str, token: &str, policy: &OneStep) -> Result<Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout_read(Duration::from_secs(120))
        .build();
    let auth = format!("Bearer {token}");
    let mut last_tick: i64 = -1;
    let (mut sent, mut accepted, mut rejected) = (0u64, 0u64, 0u64);
    let mut think = Vec::new();
    loop {
        let response = agent
            .get(&format!("{base_url}/arena"))
            .query("after", &last_tick.to_string())
            .set("Authorization", &auth)
            .call();
        let message: Value = match response {
            Ok(r) => r.into_json()?,
            Err(ureq::Error::Status(code, r)) => {
                bail!("GET /arena failed with {code}: {}", r.into_string()?)
            }
            Err(e) => return Err(e.into()),
        };
        if message["finished"].as_bool() == Some(true)
            || message["eliminated"].as_bool() == Some(true)
        {
            return Ok(
                json!({"sent": sent, "accepted": accepted, "rejected": rejected,
                "points": message["state"]["points"], "think_ms_max": think.iter().cloned().fold(0.0, f64::max)}),
            );
        }
        last_tick = message["tick"].as_i64().unwrap_or(last_tick + 1);
        let started = Instant::now();
        let Some(action) = policy.choose(&message["state"]) else {
            continue;
        };
        think.push(started.elapsed().as_secs_f64() * 1000.0);
        sent += 1;
        match agent
            .post(&format!("{base_url}/move"))
            .set("Authorization", &auth)
            .send_json(json!({"tick": last_tick, "action": action, "decision": {"reason": "rust one-step"}}))
        {
            Ok(_) => accepted += 1,
            Err(ureq::Error::Status(_, _)) => rejected += 1,
            Err(e) => return Err(e.into()),
        }
    }
}
