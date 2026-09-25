//! Deterministic, SIM-only Wave Trader operating domain.
//!
//! This crate deliberately has no broker, network, or wall-clock dependency. It turns bounded,
//! causal market evidence into attention, wave, forecast, and attack decisions. The existing
//! `TastyCast` path remains the comparison control until chronological qualification promotes a
//! Wave Trader component outside this crate.

mod action;
mod attack;
mod decision_trace;
mod detector;
mod engine;
mod fast_qualification;
mod fire;
mod focus;
mod forecast;
mod hot_trigger;
mod inference;
mod label;
mod latency;
mod learning;
mod magazine;
mod management;
mod models;
mod oi;
mod outcome;
mod qualification;
mod radar;
mod remaining;
mod research_agents;
mod tactical;
mod trade_learning;
mod types;

pub use action::*;
pub use attack::*;
pub use decision_trace::*;
pub use detector::*;
pub use engine::*;
pub use fast_qualification::*;
pub use fire::*;
pub use focus::*;
pub use forecast::*;
pub use hot_trigger::*;
pub use inference::*;
pub use label::*;
pub use latency::*;
pub use learning::*;
pub use magazine::*;
pub use management::*;
pub use models::*;
pub use oi::*;
pub use outcome::*;
pub use qualification::*;
pub use radar::*;
pub use remaining::*;
pub use research_agents::*;
pub use tactical::*;
pub use trade_learning::*;
pub use types::*;

/// The initial Wave Trader can emit SIM and research decisions only.
pub const WAVE_AUTHORITY: &str = "SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY";
/// Tactical language-model assessments are context only.
pub const TACTICAL_AUTHORITY: &str = "SHADOW_ONLY_NO_EXECUTION_AUTHORITY";
/// Frozen short operating horizons. Longer horizons remain contextual research.
pub const OPERATING_HORIZONS_SECONDS: [u32; 6] = [30, 60, 120, 180, 300, 600];
/// A Wave Trader position may never intentionally remain open beyond this age.
pub const MAXIMUM_HOLD_SECONDS: u32 = 600;
/// Versioned authority attached to the fast-entry slice. It does not grant broker writes.
pub const FAST_WAVE_AUTHORITY: &str = "FAST_WAVE_V2_SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY";
