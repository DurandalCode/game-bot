//! The boundary between the engine core and a game mechanic.
//!
//! The core (HTTP arena, clock, journal, logical runner, replay harness) only
//! talks to a [`GameState`]. A mechanic is a [`Mechanic`] factory registered in
//! [`registry`]. Adding DatsEscape means adding a module that implements these
//! two traits and one line in `registry`; the core does not change.

use std::path::Path;

use anyhow::Result;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A scheduled rule change. `changes` is mechanic-specific; the core only
/// routes it. Hidden changes are visible to the arbiter journal only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RuleChange {
    pub effective_tick: u32,
    pub changes: Map<String, Value>,
    #[serde(default = "hidden")]
    pub visibility: String,
    #[serde(default = "default_reason")]
    pub reason: String,
}

fn hidden() -> String {
    "hidden".into()
}

fn default_reason() -> String {
    "Operator changed the arena rules.".into()
}

/// Everything the core needs to create a match. `options` is passed through
/// to the mechanic untouched (geometry, densities, scenario, ...).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MatchConfig {
    pub match_id: String,
    pub seed: i128,
    pub turns: u32,
    pub participants: Vec<String>,
    #[serde(default)]
    pub options: Map<String, Value>,
}

/// Result of resolving one tick.
pub struct TickResolution {
    /// Per-participant outcome, in seat order. Goes to the journal and to the
    /// next observation as `last.outcome`.
    pub outcomes: IndexMap<String, Value>,
    /// Extra journal fields for the `tick` event (for the snake: `targets`
    /// and `collision_causes`), in insertion order.
    pub extra: IndexMap<String, Value>,
    /// Arbiter-only records produced while resolving (spawns, hidden effects).
    pub arbiter: Vec<Value>,
}

/// One running match of some mechanic. All methods are deterministic given
/// the seed and the sequence of applied commands.
pub trait GameState: Send {
    fn mechanic(&self) -> &'static str;
    fn match_id(&self) -> &str;
    fn seed(&self) -> i128;
    fn tick(&self) -> u32;
    fn turns(&self) -> u32;
    fn finished(&self) -> bool {
        self.tick() >= self.turns()
    }
    /// Map description written as `map` in `match_started`.
    fn map(&self) -> Value;
    fn lives(&self) -> Option<u32>;
    fn participants(&self) -> Vec<String>;

    /// Activate the rule change scheduled for the current tick, if any.
    /// Returns the arbiter record of the activation.
    fn activate_rules(&mut self) -> Option<Value>;
    /// Mark the current tick's observation as opened (no more scheduling for it).
    fn mark_observed(&mut self);
    fn schedule(&mut self, change: RuleChange) -> Result<()>;
    fn scheduled(&self) -> Vec<RuleChange>;
    fn rule_scenario(&self) -> Value {
        Value::Null
    }
    fn rules_shuffled(&self) -> bool {
        false
    }

    /// Full world for the arbiter journal. `with_static` controls whether
    /// large static layers (obstacles) are repeated every tick.
    fn snapshot(&self, with_static: bool) -> Value;
    /// Static layers that are written once when `snapshot(false)` is used.
    fn static_layers(&self) -> Value {
        Value::Null
    }
    /// Player view. Must only expose what the player may know.
    fn observe(&self, participant: &str) -> Value;

    /// The participant has to send a command this tick (e.g. snake on board).
    fn needs_command(&self, participant: &str) -> bool;
    fn eliminated(&self, participant: &str) -> bool;
    fn validate_command(&self, participant: &str, action: &Value) -> Result<(), &'static str>;
    /// Command applied when a participant that needs one sent nothing.
    fn fallback_command(&self, participant: &str, previous: Option<&Value>) -> Value;
    /// Command applied for a participant that does not act this tick.
    fn idle_command(&self, participant: &str) -> Value;
    /// Whether an applied command should become the "previous" heading.
    fn remembers(&self, action: &Value) -> bool;

    fn resolve(&mut self, actions: &IndexMap<String, Value>) -> Result<TickResolution>;

    /// Hash of the initial world (geometry, seats, objects, rules, schedule).
    fn fingerprint(&self) -> String;
    fn progress(&self) -> Value;
    /// Build `report.json` from a finished journal.
    fn summarize(&self, journal: &Path) -> Result<Value>;
    /// Points per participant (for quick summaries).
    fn scores(&self) -> IndexMap<String, i64>;
}

pub trait Mechanic: Sync {
    fn id(&self) -> &'static str;
    fn describe(&self) -> &'static str;
    fn create(&self, config: &MatchConfig) -> Result<Box<dyn GameState>>;
}

/// All mechanics compiled into this binary. DatsEscape plugs in here.
#[cfg(feature = "snake")]
pub fn registry() -> Vec<&'static dyn Mechanic> {
    vec![&crate::snake::SnakeMechanic]
}

#[cfg(feature = "snake")]
pub fn find(id: &str) -> Result<&'static dyn Mechanic> {
    registry()
        .into_iter()
        .find(|m| m.id() == id)
        .ok_or_else(|| anyhow::anyhow!("unknown mechanic {id}"))
}
