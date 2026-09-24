use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use thiserror::Error;

pub const FLOW_WINDOWS_SECONDS: [u32; 4] = [5, 15, 30, 60];
pub const MAXIMUM_FLOW_SYMBOLS: usize = 128;
pub const MAXIMUM_FLOW_TICKS_PER_SYMBOL: usize = 4_096;

/// One causal cumulative feed observation. Signed premium and delta flow are approximations and
/// retain that status throughout the operating path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowTick {
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub underlying_price_micros: i64,
    pub underlying_trade_count: u64,
    pub share_volume: u64,
    pub option_trade_count: u64,
    pub option_volume: u64,
    pub signed_premium_flow_micros: i64,
    pub approximate_delta_flow: f64,
    pub implied_volatility: f64,
    pub underlying_spread_bps: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowWindowFeatures {
    pub window_seconds: u32,
    pub observed_seconds: f64,
    pub price_velocity_bps_per_second: f64,
    pub price_acceleration_bps_per_second_squared: f64,
    pub underlying_trade_count_per_second: f64,
    pub share_volume_per_second: f64,
    pub option_trade_count_per_second: f64,
    pub option_volume_per_second: f64,
    pub premium_flow_micros_per_second: f64,
    pub delta_flow_per_second: f64,
    pub iv_change: f64,
    pub spread_change_bps: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowRadarSnapshot {
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub windows: Vec<FlowWindowFeatures>,
    pub radar_version: String,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum FlowRadarError {
    #[error("flow tick is malformed")]
    InvalidTick,
    #[error("flow ticks must be chronological per symbol")]
    BackwardTime,
    #[error("cumulative flow counters moved backward")]
    CounterReset,
    #[error("flow radar symbol capacity was exceeded")]
    SymbolCapacity,
}

#[derive(Clone, Debug)]
pub struct FlowRadar {
    history: BTreeMap<String, VecDeque<FlowTick>>,
    radar_version: String,
}

impl FlowRadar {
    #[must_use]
    pub fn new(radar_version: impl Into<String>) -> Self {
        Self {
            history: BTreeMap::new(),
            radar_version: radar_version.into(),
        }
    }

    /// Adds one feed observation and publishes only backward-looking rolling features.
    ///
    /// # Errors
    ///
    /// Rejects malformed, backward, or reset cumulative data. Session resets should create a new
    /// radar instance so one session's totals cannot contaminate another.
    pub fn observe(&mut self, mut tick: FlowTick) -> Result<FlowRadarSnapshot, FlowRadarError> {
        if tick.symbol.trim().is_empty()
            || tick.underlying_price_micros <= 0
            || ![
                tick.approximate_delta_flow,
                tick.implied_volatility,
                tick.underlying_spread_bps,
            ]
            .into_iter()
            .all(f64::is_finite)
            || tick.implied_volatility < 0.0
            || tick.underlying_spread_bps < 0.0
        {
            return Err(FlowRadarError::InvalidTick);
        }
        tick.symbol.make_ascii_uppercase();
        if !self.history.contains_key(&tick.symbol) && self.history.len() >= MAXIMUM_FLOW_SYMBOLS {
            return Err(FlowRadarError::SymbolCapacity);
        }
        let history = self.history.entry(tick.symbol.clone()).or_default();
        if let Some(previous) = history.back() {
            if tick.observed_at < previous.observed_at {
                return Err(FlowRadarError::BackwardTime);
            }
            if tick.underlying_trade_count < previous.underlying_trade_count
                || tick.share_volume < previous.share_volume
                || tick.option_trade_count < previous.option_trade_count
                || tick.option_volume < previous.option_volume
            {
                return Err(FlowRadarError::CounterReset);
            }
        }
        history.push_back(tick.clone());
        while history.len() > MAXIMUM_FLOW_TICKS_PER_SYMBOL {
            history.pop_front();
        }
        let cutoff = tick.observed_at - Duration::seconds(65);
        while history
            .front()
            .is_some_and(|sample| sample.observed_at < cutoff)
        {
            history.pop_front();
        }
        let windows = FLOW_WINDOWS_SECONDS
            .into_iter()
            .filter_map(|window_seconds| window(history, &tick, window_seconds))
            .collect();
        Ok(FlowRadarSnapshot {
            symbol: tick.symbol,
            observed_at: tick.observed_at,
            windows,
            radar_version: self.radar_version.clone(),
        })
    }
}

impl Default for FlowRadar {
    fn default() -> Self {
        Self::new("FLOW_RADAR_V1")
    }
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn window(
    history: &VecDeque<FlowTick>,
    latest: &FlowTick,
    window_seconds: u32,
) -> Option<FlowWindowFeatures> {
    let start_at = latest.observed_at - Duration::seconds(i64::from(window_seconds));
    let first = history
        .iter()
        .find(|sample| sample.observed_at >= start_at)?;
    let observed_seconds =
        (latest.observed_at - first.observed_at).num_milliseconds() as f64 / 1_000.0;
    if observed_seconds < f64::from(window_seconds) * 0.8 || observed_seconds <= 0.0 {
        return None;
    }
    let midpoint_at =
        first.observed_at + Duration::milliseconds(((observed_seconds * 500.0).round()) as i64);
    let midpoint = history
        .iter()
        .find(|sample| sample.observed_at >= midpoint_at)
        .unwrap_or(first);
    let first_half_seconds = (midpoint.observed_at - first.observed_at)
        .num_milliseconds()
        .max(1) as f64
        / 1_000.0;
    let second_half_seconds = (latest.observed_at - midpoint.observed_at)
        .num_milliseconds()
        .max(1) as f64
        / 1_000.0;
    let first_velocity = price_return_bps(first, midpoint) / first_half_seconds;
    let second_velocity = price_return_bps(midpoint, latest) / second_half_seconds;
    Some(FlowWindowFeatures {
        window_seconds,
        observed_seconds,
        price_velocity_bps_per_second: price_return_bps(first, latest) / observed_seconds,
        price_acceleration_bps_per_second_squared: (second_velocity - first_velocity)
            / observed_seconds,
        underlying_trade_count_per_second: (latest.underlying_trade_count
            - first.underlying_trade_count) as f64
            / observed_seconds,
        share_volume_per_second: (latest.share_volume - first.share_volume) as f64
            / observed_seconds,
        option_trade_count_per_second: (latest.option_trade_count - first.option_trade_count)
            as f64
            / observed_seconds,
        option_volume_per_second: (latest.option_volume - first.option_volume) as f64
            / observed_seconds,
        premium_flow_micros_per_second: latest
            .signed_premium_flow_micros
            .saturating_sub(first.signed_premium_flow_micros)
            as f64
            / observed_seconds,
        delta_flow_per_second: (latest.approximate_delta_flow - first.approximate_delta_flow)
            / observed_seconds,
        iv_change: latest.implied_volatility - first.implied_volatility,
        spread_change_bps: latest.underlying_spread_bps - first.underlying_spread_bps,
    })
}

#[allow(clippy::cast_precision_loss)]
fn price_return_bps(first: &FlowTick, last: &FlowTick) -> f64 {
    (last.underlying_price_micros - first.underlying_price_micros) as f64
        / first.underlying_price_micros as f64
        * 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[allow(clippy::cast_precision_loss)]
    fn tick(at: DateTime<Utc>, sequence: u64) -> FlowTick {
        FlowTick {
            symbol: "amd".to_owned(),
            observed_at: at,
            underlying_price_micros: 100_000_000 + i64::try_from(sequence).unwrap() * 10_000,
            underlying_trade_count: sequence * 10,
            share_volume: sequence * 100,
            option_trade_count: sequence * 4,
            option_volume: sequence * 8,
            signed_premium_flow_micros: i64::try_from(sequence).unwrap() * 50_000,
            approximate_delta_flow: sequence as f64 * 2.0,
            implied_volatility: 0.30 + sequence as f64 * 0.0001,
            underlying_spread_bps: 2.0,
        }
    }

    #[test]
    fn publishes_all_four_causal_windows_after_one_minute() {
        let start = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let mut radar = FlowRadar::default();
        let mut latest = None;
        for sequence in 0_u64..=12 {
            latest = Some(
                radar
                    .observe(tick(
                        start + Duration::seconds(i64::try_from(sequence * 5).unwrap()),
                        sequence,
                    ))
                    .unwrap(),
            );
        }
        let latest = latest.unwrap();
        assert_eq!(latest.symbol, "AMD");
        assert_eq!(
            latest
                .windows
                .iter()
                .map(|window| window.window_seconds)
                .collect::<Vec<_>>(),
            FLOW_WINDOWS_SECONDS
        );
    }

    #[test]
    fn rejects_backward_ticks() {
        let start = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let mut radar = FlowRadar::default();
        radar.observe(tick(start, 1)).unwrap();
        assert_eq!(
            radar.observe(tick(start - Duration::seconds(1), 2)),
            Err(FlowRadarError::BackwardTime)
        );
    }
}
