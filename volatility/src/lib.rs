//! Deterministic volatility intelligence with no market adapter or execution capability.

mod black76;
mod forward;
mod realized;
mod surface;
mod vrp;

pub use black76::*;
pub use forward::*;
pub use realized::*;
pub use surface::*;
pub use vrp::*;

pub const VOLATILITY_AUTHORITY: &str = "RESEARCH_MODEL_ONLY_NO_EXECUTION_AUTHORITY";
pub const VARIANCE_UNIT: &str = "ANNUALIZED_DECIMAL_VARIANCE";
