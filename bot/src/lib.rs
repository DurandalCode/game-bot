//! Reusable Rust bot runner. Supply a game policy and an observation/command contract.

pub mod contract;
pub mod control;
pub mod core;
pub mod escape;
pub mod game;
pub mod http;
pub mod policy;
pub mod shadow;
pub mod store;
pub mod surveyor;

#[cfg(feature = "snake")]
pub mod snake;
