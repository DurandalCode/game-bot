//! Claude's independent DatsEscape strategies (tempo, bounty) and a local league
//! that pits them against escape_strategy::ANALYZERS. Engine modules are compiled
//! directly from escape-engine, the adapter is a snapshot of escape-bench/src/adapter.rs.
#[path = "../../escape-engine/src/api.rs"]
pub mod api;
#[path = "../../escape-engine/src/engine.rs"]
pub mod engine;
#[path = "../../escape-engine/src/map.rs"]
pub mod map;
#[path = "../../escape-engine/src/model.rs"]
pub mod model;
#[path = "../../escape-engine/src/obs.rs"]
pub mod obs;
#[path = "../../escape-engine/src/params.rs"]
pub mod params;
#[path = "../../escape-engine/src/vision.rs"]
pub mod vision;
#[path = "../../escape-engine/src/shadow.rs"]
pub mod shadow;
#[path = "../../escape-engine/src/valid.rs"]
pub mod valid;
pub mod adapter;
pub mod probe;
pub mod bounty;
pub mod tempo;

use escape_strategy::Analyzer;
/// Claude's analyzers, same contract as escape_strategy::ANALYZERS.
pub const CLAUDE: &[(&str, Analyzer)] = &[("tempo", tempo::analyze), ("bounty", bounty::analyze)];
