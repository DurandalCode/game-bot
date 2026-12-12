//! Shadow game engine for the DatsEscape testbed.
//!
//! * [`mechanic`] — the trait boundary between the core and a game mechanic.
//! * `snake` — the 3D snake mechanic (sparse large maps + exact Python layouts).
//! * [`arena`] — HTTP arena with the live-match contract (wall clock or logical ticks).
//! * [`journal`] — `match.jsonl.gz` writer compatible with `game_bot.live_report`.
//! * `replay` — verification of transitions against recorded Python journals.
//! * [`pyrand`] — CPython-compatible MT19937 used for deterministic worlds.

pub mod arena;
#[cfg(feature = "snake")]
pub mod bots;
pub mod geom;
pub mod journal;
pub mod mechanic;
#[cfg(feature = "snake")]
pub mod policy;
pub mod pyrand;
#[cfg(feature = "snake")]
pub mod replay;
#[cfg(feature = "snake")]
pub mod snake;
