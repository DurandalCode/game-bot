//! Replaceable game-server contracts.
//!
//! The game loop only sees [`Contract`]. `live` speaks the loopback live-match protocol of the Python
//! arena (and of the Rust arena in `engine/`, which keeps the same HTTP contract). DatsEscape uses
//! the published API mapping in `examples/datsescape-contract.json`.

use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

mod config;
mod datsescape;
#[cfg(feature = "keep-https")]
mod pooled;
pub use config::HttpConfig;
pub mod live;

#[derive(Clone, Debug)]
pub struct LastMove {
    pub tick: i64,
    pub action: String,
    pub outcome: Value,
    /// Absent on older arenas. A fallback can have the same action as the original command.
    pub accepted: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct Observation {
    pub round_id: String,
    pub tick: i64,
    pub state: Value,
    pub finished: bool,
    /// Monotonic deadline for this turn's command in the bot process.
    pub deadline: Instant,
    pub last: Option<LastMove>,
}

impl Observation {
    pub fn turn_id(&self) -> String {
        format!("{}:{}", self.round_id, self.tick)
    }

    pub fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

#[derive(Debug)]
pub enum Submit {
    /// The server confirmed the command for this turn.
    Accepted { outcome: Option<Value> },
    /// The server answered and did not take the command. `consumed` tells whether a later command
    /// for the same turn could still be taken (`Some(false)`), was already taken (`Some(true)`, for
    /// example a duplicate), or is unknown.
    Rejected {
        status: u16,
        reason: String,
        consumed: Option<bool>,
    },
    /// The request provably never reached the server. Only this outcome may be repeated.
    NotSent { error: String },
    /// The request was sent and the reply was lost; the command may have been taken.
    Unknown { error: String },
}

#[derive(Debug)]
pub enum ObserveError {
    Transport(String),
    Protocol(String),
}

impl std::fmt::Display for ObserveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ObserveError::Transport(error) => write!(f, "transport: {error}"),
            ObserveError::Protocol(error) => write!(f, "protocol: {error}"),
        }
    }
}

/// What the arbiter says about a turn whose reply was lost.
#[derive(Debug, PartialEq)]
pub enum Reconciled {
    /// The arbiter shows the command as taken.
    Accepted,
    /// The arbiter applied a fallback or took a different command.
    NotAccepted,
    /// The turn closed; the contract cannot tell whether the command was used.
    AdvancedUnknown,
    /// The turn is still open and the arbiter cannot say. Never resend in this state.
    Open,
}

pub trait Contract: Send {
    fn name(&self) -> &'static str;

    /// Append every request and the unmodified reply to `path`, one JSON object per line.
    fn record_raw(&mut self, _path: &Path, _secrets: Vec<String>) -> std::io::Result<()> {
        Ok(())
    }

    /// Wait for the first observation whose tick is greater than `after`, up to `wait`.
    fn observe(&mut self, after: i64, wait: Duration) -> Result<Observation, ObserveError>;

    /// Send one command for `tick`. Must not retry by itself.
    fn submit(&mut self, observation: &Observation, action: &str, timeout: Duration) -> Submit;

    /// Called after `Submit::Unknown` (or on restart for an unconfirmed journaled send), with the
    /// next observation if one is available. Must not send the command again.
    fn reconcile(&mut self, tick: i64, action: &str, next: Option<&Observation>) -> Reconciled;
}

pub fn build(name: &str, url: &str, token: Option<String>) -> Result<Box<dyn Contract>, String> {
    let config = HttpConfig::from_file(None, name == "datsescape")?;
    build_with_http(name, url, token, config)
}

pub fn build_with_http(
    name: &str,
    url: &str,
    token: Option<String>,
    config: HttpConfig,
) -> Result<Box<dyn Contract>, String> {
    let kind = match name {
        "live" => "live",
        "datsescape" => "datsescape",
        other => return Err(format!("unknown contract {other}; use live or datsescape")),
    };
    Ok(Box::new(live::LiveContract::configured(
        kind, url, token, config,
    )?))
}
