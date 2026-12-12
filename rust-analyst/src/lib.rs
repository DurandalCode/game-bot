//! Shared planner and rule-evidence code.
//!
//! The `game-bot-rust-analyst` binary uses these modules through its JSON pipe,
//! while the Rust bot harness in `bot/` links them and calls `live::plan` directly.

pub mod live;
pub mod model;
pub mod numeric;
pub mod selector;
pub mod strategy;
