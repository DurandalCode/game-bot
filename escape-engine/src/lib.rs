//! DatsEscape shadow core: rules model, turn transition, scoring, replay
//! against live journals, and a local arena on generated maps.
pub mod api;
pub mod bots;
pub mod engine;
pub mod map;
pub mod model;
pub mod obs;
pub mod params;
pub mod runner;
pub mod shadow;
pub mod valid;
pub mod vision;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod live_tests;

#[cfg(test)]
mod regression_tests;

#[cfg(test)]
mod server_v2_tests;

#[cfg(test)]
mod balance_tests;

#[cfg(test)]
mod speed8_tests;
