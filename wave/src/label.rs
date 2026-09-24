use crate::{
    BarrierOutcome, Direction, FirstTouch, HorizonExcursion, OPERATING_HORIZONS_SECONDS,
    TradeWaveOutcome, WaveOutcome,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{AttackCandidateId, TradeWaveOutcomeId, WaveId, WaveOutcomeId};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WavePriceSample {
    pub observed_at: DateTime<Utc>,
    pub underlying_price_micros: i64,
    pub option_mark_micros: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveLabelRequest {
    pub wave_id: WaveId,
    pub symbol: String,
    pub direction: Direction,
    pub candidate_timestamp: DateTime<Utc>,
    pub ignition_timestamp: DateTime<Utc>,
    pub termination_timestamp: DateTime<Utc>,
    pub reversal_timestamp: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaveLabelPolicy {
    pub real_wave_minimum_mfe_bps: f64,
    pub minimum_wave_duration_seconds: u32,
    pub underlying_capture_threshold_bps: f64,
    pub option_capture_threshold_micros: i64,
    pub label_policy_version: String,
}

impl Default for WaveLabelPolicy {
    fn default() -> Self {
        Self {
            real_wave_minimum_mfe_bps: 20.0,
            minimum_wave_duration_seconds: 30,
            underlying_capture_threshold_bps: 10.0,
            option_capture_threshold_micros: 1,
            label_policy_version: "CAUSAL_CANDIDATE_POSTHOC_WAVE_LABEL_V1".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum WaveLabelError {
    #[error("wave label timestamps are inconsistent")]
    InvalidTimeline,
    #[error("wave label requires a positive source price and chronological samples")]
    InvalidSamples,
    #[error("wave label direction must be directional")]
    InvalidDirection,
    #[error("wave label policy is invalid")]
    InvalidPolicy,
    #[error("wave duration exceeds supported range")]
    DurationOverflow,
}

/// Creates post-hoc research truth. This function belongs only in replay/labeling workflows;
/// callers must never feed its future-derived output into a live feature frame.
///
/// # Errors
///
/// Rejects non-chronological samples, invalid prices, or inconsistent wave timestamps.
#[allow(clippy::too_many_lines)]
pub fn label_wave(
    request: &WaveLabelRequest,
    samples: &[WavePriceSample],
    policy: &WaveLabelPolicy,
) -> Result<WaveOutcome, WaveLabelError> {
    if request.direction == Direction::None {
        return Err(WaveLabelError::InvalidDirection);
    }
    if request.symbol.trim().is_empty()
        || request.candidate_timestamp < request.ignition_timestamp
        || request.termination_timestamp < request.candidate_timestamp
        || request.reversal_timestamp.is_some_and(|timestamp| {
            timestamp < request.ignition_timestamp || timestamp > request.termination_timestamp
        })
    {
        return Err(WaveLabelError::InvalidTimeline);
    }
    if !policy.real_wave_minimum_mfe_bps.is_finite()
        || !policy.underlying_capture_threshold_bps.is_finite()
        || policy.real_wave_minimum_mfe_bps < 0.0
        || policy.underlying_capture_threshold_bps < 0.0
        || policy.option_capture_threshold_micros < 0
        || policy.label_policy_version.trim().is_empty()
    {
        return Err(WaveLabelError::InvalidPolicy);
    }
    if samples.is_empty()
        || samples
            .iter()
            .any(|sample| sample.underlying_price_micros <= 0)
        || samples
            .windows(2)
            .any(|pair| pair[1].observed_at < pair[0].observed_at)
    {
        return Err(WaveLabelError::InvalidSamples);
    }
    let source = samples
        .iter()
        .find(|sample| sample.observed_at >= request.candidate_timestamp)
        .ok_or(WaveLabelError::InvalidSamples)?;
    let within_wave = samples
        .iter()
        .filter(|sample| {
            sample.observed_at >= source.observed_at
                && sample.observed_at <= request.termination_timestamp
        })
        .collect::<Vec<_>>();
    if within_wave.is_empty() {
        return Err(WaveLabelError::InvalidSamples);
    }
    let excursions = OPERATING_HORIZONS_SECONDS
        .into_iter()
        .map(|horizon_seconds| excursion(source, &within_wave, request.direction, horizon_seconds))
        .collect::<Vec<_>>();
    let whole_wave = excursion(
        source,
        &within_wave,
        request.direction,
        u32::try_from((request.termination_timestamp - source.observed_at).num_seconds())
            .unwrap_or(u32::MAX),
    );
    let peak_timestamp = whole_wave
        .time_to_mfe_seconds
        .map(|seconds| source.observed_at + chrono::Duration::seconds(i64::from(seconds)));
    let mut barrier_outcomes = Vec::with_capacity(12);
    for target_bps in [10_u32, 20, 30, 50] {
        for adverse_bps in [10_u32, 20, 30] {
            barrier_outcomes.push(barrier_outcome(
                source,
                &within_wave,
                request.direction,
                target_bps,
                adverse_bps,
            ));
        }
    }
    let wave_duration_seconds =
        u32::try_from((request.termination_timestamp - request.ignition_timestamp).num_seconds())
            .map_err(|_| WaveLabelError::DurationOverflow)?;
    let mfe = whole_wave.mfe_bps.unwrap_or_default();
    let real_wave = mfe >= policy.real_wave_minimum_mfe_bps
        && wave_duration_seconds >= policy.minimum_wave_duration_seconds;
    let option_capture_possible = source.option_mark_micros.and_then(|source_mark| {
        within_wave
            .iter()
            .filter_map(|sample| sample.option_mark_micros)
            .max()
            .map(|maximum| maximum - source_mark >= policy.option_capture_threshold_micros)
    });
    Ok(WaveOutcome {
        wave_outcome_id: WaveOutcomeId::derived(&format!(
            "wave-outcome/{}/{}/{}",
            request.wave_id, request.candidate_timestamp, policy.label_policy_version
        )),
        wave_id: request.wave_id,
        symbol: request.symbol.to_ascii_uppercase(),
        candidate_timestamp: request.candidate_timestamp,
        direction: request.direction,
        ignition_timestamp: request.ignition_timestamp,
        peak_timestamp,
        termination_timestamp: request.termination_timestamp,
        wave_duration_seconds,
        time_to_peak_seconds: whole_wave.time_to_mfe_seconds,
        excursions,
        barrier_outcomes,
        reversal_timestamp: request.reversal_timestamp,
        real_wave,
        false_ignition: !real_wave,
        underlying_capture_possible: mfe >= policy.underlying_capture_threshold_bps,
        option_capture_possible,
        label_policy_version: policy.label_policy_version.clone(),
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TradeWaveLabel {
    pub wave_id: WaveId,
    pub candidate_id: AttackCandidateId,
    pub entry_timestamp: DateTime<Utc>,
    pub exit_timestamp: DateTime<Utc>,
    pub option_mfe_micros: i64,
    pub option_mae_micros: i64,
    pub realized_after_cost_pnl_micros: i64,
    pub maximum_available_option_pnl_micros: Option<i64>,
}

/// Creates trade-level capture evidence separately from underlying wave truth.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn label_trade_wave_outcome(label: &TradeWaveLabel) -> TradeWaveOutcome {
    let capture_ratio = label
        .maximum_available_option_pnl_micros
        .filter(|maximum| *maximum > 0)
        .map(|maximum| label.realized_after_cost_pnl_micros as f64 / maximum as f64);
    TradeWaveOutcome {
        trade_wave_outcome_id: TradeWaveOutcomeId::derived(&format!(
            "trade-wave-outcome/{}/{}/{}/{}",
            label.wave_id, label.candidate_id, label.entry_timestamp, label.exit_timestamp
        )),
        wave_id: label.wave_id,
        candidate_id: label.candidate_id,
        entry_timestamp: label.entry_timestamp,
        exit_timestamp: label.exit_timestamp,
        option_mfe_micros: label.option_mfe_micros,
        option_mae_micros: label.option_mae_micros,
        realized_after_cost_pnl_micros: label.realized_after_cost_pnl_micros,
        maximum_available_option_pnl_micros: label.maximum_available_option_pnl_micros,
        capture_ratio,
    }
}

fn excursion(
    source: &WavePriceSample,
    samples: &[&WavePriceSample],
    direction: Direction,
    horizon_seconds: u32,
) -> HorizonExcursion {
    let end = source.observed_at + chrono::Duration::seconds(i64::from(horizon_seconds));
    let mut mfe = f64::NEG_INFINITY;
    let mut mae = f64::INFINITY;
    let mut time_to_mfe = None;
    for sample in samples.iter().filter(|sample| sample.observed_at <= end) {
        let directional_return = directional_return_bps(
            source.underlying_price_micros,
            sample.underlying_price_micros,
            direction,
        );
        if directional_return > mfe {
            mfe = directional_return;
            time_to_mfe =
                u32::try_from((sample.observed_at - source.observed_at).num_seconds()).ok();
        }
        mae = mae.min(directional_return);
    }
    HorizonExcursion {
        horizon_seconds,
        mfe_bps: mfe.is_finite().then_some(mfe.max(0.0)),
        mae_bps: mae.is_finite().then_some(mae.min(0.0).abs()),
        time_to_mfe_seconds: time_to_mfe,
    }
}

fn barrier_outcome(
    source: &WavePriceSample,
    samples: &[&WavePriceSample],
    direction: Direction,
    target_bps: u32,
    adverse_bps: u32,
) -> BarrierOutcome {
    for sample in samples {
        let value = directional_return_bps(
            source.underlying_price_micros,
            sample.underlying_price_micros,
            direction,
        );
        let seconds = u32::try_from((sample.observed_at - source.observed_at).num_seconds()).ok();
        if value >= f64::from(target_bps) {
            return BarrierOutcome {
                target_bps,
                adverse_bps,
                first_touch: FirstTouch::Target,
                touch_seconds: seconds,
            };
        }
        if value <= -f64::from(adverse_bps) {
            return BarrierOutcome {
                target_bps,
                adverse_bps,
                first_touch: FirstTouch::Adverse,
                touch_seconds: seconds,
            };
        }
    }
    BarrierOutcome {
        target_bps,
        adverse_bps,
        first_touch: FirstTouch::Neither,
        touch_seconds: None,
    }
}

#[allow(clippy::cast_precision_loss)]
fn directional_return_bps(source: i64, outcome: i64, direction: Direction) -> f64 {
    (outcome - source) as f64 / source as f64 * 10_000.0 * direction.sign()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    #[test]
    fn labeler_measures_excursion_and_first_touch_from_future_replay_only() {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let samples = vec![
            WavePriceSample {
                observed_at: at,
                underlying_price_micros: 100_000_000,
                option_mark_micros: Some(1_000_000),
            },
            WavePriceSample {
                observed_at: at + Duration::seconds(20),
                underlying_price_micros: 100_300_000,
                option_mark_micros: Some(1_200_000),
            },
            WavePriceSample {
                observed_at: at + Duration::seconds(40),
                underlying_price_micros: 99_800_000,
                option_mark_micros: Some(900_000),
            },
        ];
        let outcome = label_wave(
            &WaveLabelRequest {
                wave_id: WaveId::derived("wave"),
                symbol: "AMD".to_owned(),
                direction: Direction::Up,
                candidate_timestamp: at,
                ignition_timestamp: at,
                termination_timestamp: at + Duration::seconds(40),
                reversal_timestamp: Some(at + Duration::seconds(40)),
            },
            &samples,
            &WaveLabelPolicy::default(),
        )
        .unwrap();
        assert!(outcome.real_wave);
        assert_eq!(outcome.excursions[1].mfe_bps, Some(30.0));
        assert_eq!(outcome.barrier_outcomes[0].first_touch, FirstTouch::Target);
        assert_eq!(outcome.option_capture_possible, Some(true));
    }
}
