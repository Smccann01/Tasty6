use crate::{
    BarrierRace, HorizonProbability, MAXIMUM_HOLD_SECONDS, OPERATING_HORIZONS_SECONDS,
    SpecialistPredictions, WAVE_AUTHORITY, WaveForecast, WaveObservation, WaveQuality,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpecialistFeatureVector {
    pub action_strength: f64,
    pub directional_strength: f64,
    pub expansion: f64,
    pub flow_persistence: f64,
    pub exhaustion: f64,
    pub reversal: f64,
    pub liquidity: f64,
    pub wave_age_seconds: u32,
}

/// Three separate deterministic logistic controls. They are intentionally not one blended model.
#[must_use]
pub fn predict_specialists(input: &SpecialistFeatureVector) -> SpecialistPredictions {
    let signed = input.directional_strength.clamp(-1.0, 1.0);
    let ignition_strength = sigmoid(
        -2.4 + 2.0 * input.action_strength.clamp(0.0, 1.0)
            + 1.4 * signed.abs()
            + 0.8 * input.expansion.clamp(0.0, 1.0)
            + 0.4 * input.liquidity.clamp(0.0, 1.0),
    );
    let up_share = f64::midpoint(signed, 1.0);
    let ignition_up = ignition_strength * up_share;
    let ignition_down = ignition_strength * (1.0 - up_share);
    let no_wave = 1.0 - ignition_strength;
    let continuation_base = sigmoid(
        -0.8 + 2.2 * input.flow_persistence.clamp(0.0, 1.0)
            + input.expansion.clamp(0.0, 1.0)
            + 0.5 * input.liquidity.clamp(0.0, 1.0)
            - 2.0 * input.exhaustion.clamp(0.0, 1.0)
            - 1.8 * input.reversal.clamp(0.0, 1.0),
    );
    let exhaustion_base = sigmoid(
        -2.0 + 3.2 * input.exhaustion.clamp(0.0, 1.0)
            + 1.4 * input.reversal.clamp(0.0, 1.0)
            + f64::from(input.wave_age_seconds) / 300.0,
    );
    let reversal_base = sigmoid(
        -2.5 + 3.4 * input.reversal.clamp(0.0, 1.0) + 1.2 * input.exhaustion.clamp(0.0, 1.0),
    );
    SpecialistPredictions {
        ignition_up,
        ignition_down,
        no_wave,
        continuation: horizon_curve(continuation_base, -0.20),
        exhaustion: horizon_curve(exhaustion_base, 0.18),
        reversal: horizon_curve(reversal_base, 0.15),
        predictor_version: "SPECIALIST_LOGISTIC_CONTROLS_V1".to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarrierModelInput {
    pub directional_drift_bps_per_second: f64,
    pub volatility_bps_per_sqrt_second: f64,
    pub target_bps: u32,
    pub adverse_bps: u32,
}

/// Produces a bounded competing-risk approximation at all operating horizons.
#[must_use]
pub fn barrier_races(input: &BarrierModelInput) -> Vec<BarrierRace> {
    OPERATING_HORIZONS_SECONDS
        .into_iter()
        .map(|horizon_seconds| {
            let horizon = f64::from(horizon_seconds);
            let drift = input.directional_drift_bps_per_second * horizon;
            let noise = input.volatility_bps_per_sqrt_second.max(0.01) * horizon.sqrt();
            let target_score = (drift - f64::from(input.target_bps)) / noise;
            let adverse_score = (-drift - f64::from(input.adverse_bps)) / noise;
            let target_hazard = sigmoid(target_score) * (1.0 - (-horizon / 180.0).exp());
            let adverse_hazard = sigmoid(adverse_score) * (1.0 - (-horizon / 180.0).exp());
            let total = target_hazard + adverse_hazard;
            let event_probability = total.min(0.96);
            let probability_target_first = if total > 0.0 {
                event_probability * target_hazard / total
            } else {
                0.0
            };
            let probability_adverse_first = if total > 0.0 {
                event_probability * adverse_hazard / total
            } else {
                0.0
            };
            BarrierRace {
                horizon_seconds,
                target_bps: input.target_bps,
                adverse_bps: input.adverse_bps,
                probability_target_first,
                probability_adverse_first,
                probability_neither: 1.0 - event_probability,
                expected_target_touch_seconds: (probability_target_first > 0.05)
                    .then_some(expected_touch(input.target_bps, drift, noise, horizon)),
                expected_adverse_touch_seconds: (probability_adverse_first > 0.05)
                    .then_some(expected_touch(input.adverse_bps, -drift, noise, horizon)),
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForecastEstimate {
    pub expected_remaining_mfe_bps: f64,
    pub expected_remaining_mae_bps: f64,
    /// Seconds from ignition to the expected peak.
    pub predicted_peak_seconds: u32,
    pub confidence: f64,
    pub calibration_version: String,
    pub forecast_version: String,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ForecastError {
    #[error("a wave forecast requires an active wave identity and start time")]
    MissingWaveIdentity,
    #[error("the forecast timestamp precedes wave ignition")]
    BackwardTime,
    #[error("forecast probabilities or estimates are invalid")]
    InvalidEstimate,
    #[error("forecast does not cover every operating horizon exactly once")]
    MissingOperatingHorizon,
    #[error("forecast evidence exceeds Wave Trader authority or has inconsistent lineage")]
    InvalidLineage,
}

/// Publishes the frozen `WaveForecast` contract from causal specialist outputs.
///
/// # Errors
///
/// Rejects incomplete horizons, invalid probabilities, or non-causal timestamps.
#[allow(clippy::too_many_lines)]
pub fn build_wave_forecast(
    observation: &WaveObservation,
    predictions: &SpecialistPredictions,
    races: Vec<BarrierRace>,
    estimate: &ForecastEstimate,
) -> Result<WaveForecast, ForecastError> {
    let wave_id = observation
        .wave_id
        .ok_or(ForecastError::MissingWaveIdentity)?;
    let wave_started_at = observation
        .wave_started_at
        .ok_or(ForecastError::MissingWaveIdentity)?;
    if observation.authority != WAVE_AUTHORITY
        || !observation.state.is_active()
        || observation.direction != observation.state.direction()
        || observation.detector_version.trim().is_empty()
        || observation.config_hash.0.trim().is_empty()
        || predictions.predictor_version.trim().is_empty()
    {
        return Err(ForecastError::InvalidLineage);
    }
    let age = observation.observed_at - wave_started_at;
    let wave_age_seconds =
        u32::try_from(age.num_seconds()).map_err(|_| ForecastError::BackwardTime)?;
    if !estimate.expected_remaining_mfe_bps.is_finite()
        || !estimate.expected_remaining_mae_bps.is_finite()
        || estimate.expected_remaining_mfe_bps < 0.0
        || estimate.expected_remaining_mae_bps < 0.0
        || estimate.predicted_peak_seconds > MAXIMUM_HOLD_SECONDS
        || !(0.0..=1.0).contains(&estimate.confidence)
        || estimate.calibration_version.trim().is_empty()
        || estimate.forecast_version.trim().is_empty()
        || !valid_curve(&predictions.continuation)
        || !valid_curve(&predictions.exhaustion)
        || !valid_curve(&predictions.reversal)
        || races.iter().any(|race| {
            race.target_bps == 0
                || race.adverse_bps == 0
                || race.expected_target_touch_seconds.is_some_and(|seconds| {
                    !seconds.is_finite()
                        || seconds < 0.0
                        || seconds > f64::from(race.horizon_seconds)
                })
                || race.expected_adverse_touch_seconds.is_some_and(|seconds| {
                    !seconds.is_finite()
                        || seconds < 0.0
                        || seconds > f64::from(race.horizon_seconds)
                })
                || !probability_triplet(
                    race.probability_target_first,
                    race.probability_adverse_first,
                    race.probability_neither,
                )
        })
    {
        return Err(ForecastError::InvalidEstimate);
    }
    if !complete_horizons(&predictions.continuation)
        || !complete_horizons(&predictions.exhaustion)
        || !complete_horizons(&predictions.reversal)
        || !complete_race_horizons(&races)
    {
        return Err(ForecastError::MissingOperatingHorizon);
    }
    let expected_remaining_seconds = estimate
        .predicted_peak_seconds
        .saturating_sub(wave_age_seconds);
    let continuation_120 =
        WaveForecast::probability_at(&predictions.continuation, 120).unwrap_or_default();
    let quality_score = (continuation_120 * 0.45
        + estimate.confidence * 0.35
        + (estimate.expected_remaining_mfe_bps / 50.0).clamp(0.0, 1.0) * 0.20)
        .clamp(0.0, 1.0);
    let quality = if quality_score >= 0.72 {
        WaveQuality::High
    } else if quality_score >= 0.48 {
        WaveQuality::Medium
    } else {
        WaveQuality::Low
    };
    let mut reason_codes = observation.reason_codes.clone();
    reason_codes.push(
        match quality {
            WaveQuality::High => "WAVE_QUALITY_HIGH",
            WaveQuality::Medium => "WAVE_QUALITY_MEDIUM",
            WaveQuality::Low => "WAVE_QUALITY_LOW",
        }
        .to_owned(),
    );
    if expected_remaining_seconds == 0 {
        reason_codes.push("PREDICTED_PEAK_ALREADY_REACHED".to_owned());
    }
    Ok(WaveForecast {
        wave_id,
        symbol: observation.symbol.clone(),
        forecast_at: observation.observed_at,
        wave_started_at,
        wave_age_seconds,
        state: observation.state,
        direction: observation.direction,
        continuation: predictions.continuation.clone(),
        exhaustion: predictions.exhaustion.clone(),
        reversal: predictions.reversal.clone(),
        expected_remaining_mfe_bps: estimate.expected_remaining_mfe_bps,
        expected_remaining_mae_bps: estimate.expected_remaining_mae_bps,
        predicted_peak_seconds: estimate.predicted_peak_seconds,
        expected_remaining_seconds,
        barrier_races: races,
        quality,
        confidence: estimate.confidence,
        calibration_version: estimate.calibration_version.clone(),
        reason_codes,
        forecast_version: estimate.forecast_version.clone(),
        authority: WAVE_AUTHORITY.to_owned(),
    })
}

fn horizon_curve(base: f64, slope: f64) -> Vec<HorizonProbability> {
    OPERATING_HORIZONS_SECONDS
        .into_iter()
        .map(|horizon_seconds| HorizonProbability {
            horizon_seconds,
            probability: (base + slope * f64::from(horizon_seconds) / 600.0).clamp(0.0, 1.0),
        })
        .collect()
}

fn valid_curve(values: &[HorizonProbability]) -> bool {
    values
        .iter()
        .all(|value| (0.0..=1.0).contains(&value.probability))
}

fn complete_horizons(values: &[HorizonProbability]) -> bool {
    values.len() == OPERATING_HORIZONS_SECONDS.len()
        && OPERATING_HORIZONS_SECONDS.into_iter().all(|horizon| {
            values
                .iter()
                .filter(|value| value.horizon_seconds == horizon)
                .count()
                == 1
        })
}

fn complete_race_horizons(values: &[BarrierRace]) -> bool {
    values.len() == OPERATING_HORIZONS_SECONDS.len()
        && OPERATING_HORIZONS_SECONDS.into_iter().all(|horizon| {
            values
                .iter()
                .filter(|value| value.horizon_seconds == horizon)
                .count()
                == 1
        })
}

fn probability_triplet(first: f64, second: f64, third: f64) -> bool {
    [first, second, third]
        .into_iter()
        .all(|value| value.is_finite() && (0.0..=1.0).contains(&value))
        && (first + second + third - 1.0).abs() <= 1e-9
}

fn expected_touch(barrier_bps: u32, drift: f64, noise: f64, horizon: f64) -> f64 {
    let effective_rate = (drift.abs() + noise).max(1.0) / horizon;
    (f64::from(barrier_bps) / effective_rate).clamp(1.0, horizon)
}

fn sigmoid(value: f64) -> f64 {
    1.0 / (1.0 + (-value.clamp(-30.0, 30.0)).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specialists_publish_every_short_horizon() {
        let output = predict_specialists(&SpecialistFeatureVector {
            action_strength: 0.9,
            directional_strength: 0.8,
            expansion: 0.8,
            flow_persistence: 0.8,
            exhaustion: 0.1,
            reversal: 0.1,
            liquidity: 0.9,
            wave_age_seconds: 20,
        });
        assert!(complete_horizons(&output.continuation));
        assert!(output.ignition_up > output.ignition_down);
        assert!(output.continuation[0].probability > output.continuation[5].probability);
    }

    #[test]
    fn barrier_race_probabilities_sum_to_one() {
        let races = barrier_races(&BarrierModelInput {
            directional_drift_bps_per_second: 0.1,
            volatility_bps_per_sqrt_second: 1.0,
            target_bps: 25,
            adverse_bps: 15,
        });
        assert_eq!(races.len(), 6);
        for race in races {
            assert!(probability_triplet(
                race.probability_target_first,
                race.probability_adverse_first,
                race.probability_neither
            ));
        }
    }
}
