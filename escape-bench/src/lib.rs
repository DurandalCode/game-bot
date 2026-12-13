// Compile the game modules directly, without the HTTP server and journal dependencies.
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

#[cfg(feature = "planning")]
pub mod adapter;

#[path = "../../escape-engine/src/shadow.rs"]
pub mod shadow;
#[path = "../../escape-engine/src/valid.rs"]
pub mod valid;
pub mod courier;
pub mod courier2;
pub mod convoy;
pub use courier2::cartographer;
pub mod caravan;
pub mod economist;
pub mod expedition;

pub mod navigator;

pub mod surveyor;

pub mod opportunist;

pub mod adaptive;

pub mod relay;

pub mod hunt;
pub mod pack;

pub mod hybrid;
pub mod customs_genome;
pub mod customs_v2;
mod customs_v21;
mod customs_v22;
mod customs_v23;
mod customs_v24;
mod customs_v25;
mod customs_v26;
mod customs_v27;
mod customs_v28;
mod customs_open27;
mod customs_follow26;
mod customs_pivot26;
mod customs_sweep26;
mod customs_finish24;
mod customs_survival24;
pub mod rivals;
pub mod lineup;
pub mod tide;
pub mod switch24;
