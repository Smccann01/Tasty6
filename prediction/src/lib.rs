//! Causal, deterministic baseline forecasts and delayed-label evaluation.

use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tasty6_core::{
    ConfigHash, OutcomeDisposition, PredictionDisposition, PredictionId, SnapshotId, canonical_json,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BaselineModel {
    Prior,
    Momentum,
    MeanReversion,
    Logistic,
    ReturnRegression,
}

impl BaselineModel {
    #[must_use]
    pub const fn version(self) -> &'static str {
        match self {
            Self::Prior => "FIXED_PRIOR_V1",
            Self::Momentum => "FIXED_MOMENTUM_60S_V1",
            Self::MeanReversion => "FIXED_MEAN_REVERSION_60S_V1",
            Self::Logistic => "FIXED_LOGISTIC_DIRECTION_V1",
            Self::ReturnRegression => "FIXED_RETURN_REGRESSION_V1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PredictionConfig {
    pub symbol: String,
    pub decision_interval_seconds: u32,
    pub lookback_seconds: u32,
    pub horizons_seconds: Vec<u32>,
    pub maximum_sample_age_seconds: u32,
    pub probability_scale_return: f64,
}

impl PredictionConfig {
    #[must_use]
    pub fn after_hours_baselines(symbol: &str) -> Self {
        Self {
            symbol: symbol.trim().to_ascii_uppercase(),
            decision_interval_seconds: 5,
            lookback_seconds: 60,
            horizons_seconds: vec![60, 300],
            maximum_sample_age_seconds: 15,
            probability_scale_return: 0.0005,
        }
    }

    /// Validates the fixed-frame and model configuration.
    ///
    /// # Errors
    ///
    /// Returns an error when any required bound is missing, zero, duplicated, or non-finite.
    pub fn validate(&self) -> Result<(), PredictionError> {
        let mut horizons = self.horizons_seconds.clone();
        horizons.sort_unstable();
        horizons.dedup();
        if self.symbol.trim().is_empty()
            || self.decision_interval_seconds == 0
            || self.lookback_seconds == 0
            || self.horizons_seconds.is_empty()
            || self.horizons_seconds.contains(&0)
            || horizons.len() != self.horizons_seconds.len()
            || self.maximum_sample_age_seconds == 0
            || !self.probability_scale_return.is_finite()
            || self.probability_scale_return <= 0.0
        {
            return Err(PredictionError::InvalidConfig);
        }
        Ok(())
    }

    /// Returns a canonical digest of the configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if canonical serialization fails.
    pub fn config_hash(&self) -> Result<ConfigHash, PredictionError> {
        self.validate()?;
        Ok(ConfigHash(hex::encode(Sha256::digest(canonical_json(
            self,
        )?))))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PriceSample {
    pub timestamp: DateTime<Utc>,
    pub price: f64,
    pub snapshot_id: SnapshotId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BaselinePrediction {
    pub prediction_id: PredictionId,
    pub symbol: String,
    pub decision_timestamp: DateTime<Utc>,
    pub horizon_seconds: u32,
    pub model: BaselineModel,
    pub model_version: String,
    pub prediction_disposition: PredictionDisposition,
    pub prediction_reason: Option<String>,
    pub source_snapshot_id: Option<SnapshotId>,
    pub source_price_timestamp: Option<DateTime<Utc>>,
    pub source_price: Option<f64>,
    pub lookback_return: Option<f64>,
    pub probability_up: Option<f64>,
    pub expected_return: Option<f64>,
    pub outcome_disposition: OutcomeDisposition,
    pub outcome_reason: Option<String>,
    pub outcome_timestamp: Option<DateTime<Utc>>,
    pub outcome_price: Option<f64>,
    pub realized_return: Option<f64>,
    pub outcome_up: Option<bool>,
    pub config_hash: ConfigHash,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelMetrics {
    pub model: BaselineModel,
    pub model_version: String,
    pub horizon_seconds: u32,
    pub scheduled_frames: u64,
    pub predicted: u64,
    pub abstained: u64,
    pub ineligible: u64,
    pub expired_before_prediction: u64,
    pub labeled: u64,
    pub pending_outcomes: u64,
    pub invalid_outcomes: u64,
    pub brier_score: Option<f64>,
    pub log_loss: Option<f64>,
    pub direction_accuracy: Option<f64>,
    pub return_mae: Option<f64>,
}

/// Evaluates three fixed, non-trained causal baselines on complete wall-clock decision frames.
///
/// # Errors
///
/// Returns an error for invalid configuration, non-finite samples, or unsorted input.
pub fn evaluate_baselines(
    config: &PredictionConfig,
    samples: &[PriceSample],
) -> Result<Vec<BaselinePrediction>, PredictionError> {
    config.validate()?;
    validate_samples(samples)?;
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    let config_hash = config.config_hash()?;
    let interval = i64::from(config.decision_interval_seconds);
    let first_seconds = samples[0].timestamp.timestamp();
    let start_seconds = div_ceil(first_seconds, interval) * interval;
    let end_seconds = samples
        .last()
        .ok_or(PredictionError::InvalidSamples)?
        .timestamp
        .timestamp();
    let mut output = Vec::new();
    let mut frame_seconds = start_seconds;
    while frame_seconds <= end_seconds {
        let frame = Utc
            .timestamp_opt(frame_seconds, 0)
            .single()
            .ok_or(PredictionError::InvalidTimestamp)?;
        for horizon_seconds in &config.horizons_seconds {
            for model in [
                BaselineModel::Prior,
                BaselineModel::Momentum,
                BaselineModel::MeanReversion,
                BaselineModel::Logistic,
                BaselineModel::ReturnRegression,
            ] {
                output.push(evaluate_one(
                    config,
                    &config_hash,
                    samples,
                    frame,
                    *horizon_seconds,
                    model,
                ));
            }
        }
        frame_seconds = frame_seconds.saturating_add(interval);
    }
    Ok(output)
}

#[must_use]
pub fn calculate_metrics(predictions: &[BaselinePrediction]) -> Vec<ModelMetrics> {
    let mut keys = predictions
        .iter()
        .map(|value| (value.model, value.horizon_seconds))
        .collect::<Vec<_>>();
    keys.sort_unstable();
    keys.dedup();
    keys.into_iter()
        .map(|(model, horizon)| metric_for(predictions, model, horizon))
        .collect()
}

fn evaluate_one(
    config: &PredictionConfig,
    config_hash: &ConfigHash,
    samples: &[PriceSample],
    frame: DateTime<Utc>,
    horizon_seconds: u32,
    model: BaselineModel,
) -> BaselinePrediction {
    let current = latest_at_or_before(samples, frame);
    let fresh_current = current.filter(|sample| {
        frame - sample.timestamp <= Duration::seconds(i64::from(config.maximum_sample_age_seconds))
    });
    let lookback_at = frame - Duration::seconds(i64::from(config.lookback_seconds));
    let lookback = latest_at_or_before(samples, lookback_at).filter(|sample| {
        lookback_at - sample.timestamp
            <= Duration::seconds(i64::from(config.maximum_sample_age_seconds))
    });
    let prediction_id = PredictionId::derived(&format!(
        "{}/{}/{}/{}/{}/{}",
        config_hash.0,
        config.symbol,
        frame.to_rfc3339(),
        horizon_seconds,
        model.version(),
        "prediction"
    ));

    let forecast = forecast_decision(config, model, fresh_current, lookback);
    let outcome = outcome_decision(
        config,
        samples,
        frame,
        horizon_seconds,
        forecast.disposition,
        fresh_current,
    );

    BaselinePrediction {
        prediction_id,
        symbol: config.symbol.clone(),
        decision_timestamp: frame,
        horizon_seconds,
        model,
        model_version: model.version().to_owned(),
        prediction_disposition: forecast.disposition,
        prediction_reason: forecast.reason,
        source_snapshot_id: fresh_current.map(|sample| sample.snapshot_id),
        source_price_timestamp: fresh_current.map(|sample| sample.timestamp),
        source_price: fresh_current.map(|sample| sample.price),
        lookback_return: forecast.lookback_return,
        probability_up: forecast.probability_up,
        expected_return: forecast.expected_return,
        outcome_disposition: outcome.disposition,
        outcome_reason: outcome.reason,
        outcome_timestamp: outcome.timestamp,
        outcome_price: outcome.price,
        realized_return: outcome.realized_return,
        outcome_up: outcome.realized_return.map(|value| value > 0.0),
        config_hash: config_hash.clone(),
    }
}

struct ForecastDecision {
    disposition: PredictionDisposition,
    reason: Option<String>,
    lookback_return: Option<f64>,
    probability_up: Option<f64>,
    expected_return: Option<f64>,
}

fn forecast_decision(
    config: &PredictionConfig,
    model: BaselineModel,
    current: Option<&PriceSample>,
    lookback: Option<&PriceSample>,
) -> ForecastDecision {
    let Some(current) = current else {
        return ForecastDecision {
            disposition: PredictionDisposition::Ineligible,
            reason: Some("MISSING_OR_STALE_DECISION_PRICE".to_owned()),
            lookback_return: None,
            probability_up: None,
            expected_return: None,
        };
    };
    if model == BaselineModel::Prior {
        return ForecastDecision {
            disposition: PredictionDisposition::Predicted,
            reason: None,
            lookback_return: None,
            probability_up: Some(0.5),
            expected_return: Some(0.0),
        };
    }
    let Some(prior) = lookback else {
        return ForecastDecision {
            disposition: PredictionDisposition::Abstained,
            reason: Some("INSUFFICIENT_CAUSAL_LOOKBACK".to_owned()),
            lookback_return: None,
            probability_up: None,
            expected_return: None,
        };
    };
    let trailing = current.price / prior.price - 1.0;
    let momentum_probability =
        logistic(trailing / config.probability_scale_return).clamp(0.05, 0.95);
    let (probability_up, expected_return) = match model {
        BaselineModel::Prior => unreachable!("prior returns before causal lookback evaluation"),
        BaselineModel::Momentum => (momentum_probability, trailing),
        BaselineModel::MeanReversion => (1.0 - momentum_probability, -trailing),
        BaselineModel::Logistic => (
            logistic(0.75 * trailing / config.probability_scale_return).clamp(0.05, 0.95),
            trailing * 0.75,
        ),
        BaselineModel::ReturnRegression => (
            logistic(0.5 * trailing / config.probability_scale_return).clamp(0.05, 0.95),
            trailing * 0.5,
        ),
    };
    ForecastDecision {
        disposition: PredictionDisposition::Predicted,
        reason: None,
        lookback_return: Some(trailing),
        probability_up: Some(probability_up),
        expected_return: Some(expected_return),
    }
}

struct OutcomeDecision {
    disposition: OutcomeDisposition,
    reason: Option<String>,
    timestamp: Option<DateTime<Utc>>,
    price: Option<f64>,
    realized_return: Option<f64>,
}

fn outcome_decision(
    config: &PredictionConfig,
    samples: &[PriceSample],
    frame: DateTime<Utc>,
    horizon_seconds: u32,
    prediction_disposition: PredictionDisposition,
    current: Option<&PriceSample>,
) -> OutcomeDecision {
    if prediction_disposition != PredictionDisposition::Predicted {
        return empty_outcome(OutcomeDisposition::Invalid, "NO_PREDICTION_TO_LABEL");
    }
    let target = frame + Duration::seconds(i64::from(horizon_seconds));
    let future = first_at_or_after(samples, target).filter(|sample| {
        sample.timestamp - target <= Duration::seconds(i64::from(config.maximum_sample_age_seconds))
    });
    if let (Some(current), Some(future)) = (current, future) {
        return OutcomeDecision {
            disposition: OutcomeDisposition::Labeled,
            reason: None,
            timestamp: Some(future.timestamp),
            price: Some(future.price),
            realized_return: Some(future.price / current.price - 1.0),
        };
    }
    if samples
        .last()
        .is_some_and(|sample| sample.timestamp < target)
    {
        empty_outcome(OutcomeDisposition::Pending, "HORIZON_NOT_YET_OBSERVED")
    } else {
        empty_outcome(
            OutcomeDisposition::Invalid,
            "MISSING_OR_STALE_OUTCOME_PRICE",
        )
    }
}

fn empty_outcome(disposition: OutcomeDisposition, reason: &str) -> OutcomeDecision {
    OutcomeDecision {
        disposition,
        reason: Some(reason.to_owned()),
        timestamp: None,
        price: None,
        realized_return: None,
    }
}

fn metric_for(
    predictions: &[BaselinePrediction],
    model: BaselineModel,
    horizon: u32,
) -> ModelMetrics {
    let rows = predictions
        .iter()
        .filter(|row| row.model == model && row.horizon_seconds == horizon)
        .collect::<Vec<_>>();
    let labeled = rows
        .iter()
        .copied()
        .filter(|row| row.outcome_disposition == OutcomeDisposition::Labeled)
        .collect::<Vec<_>>();
    let divisor = u32::try_from(labeled.len()).ok().map(f64::from);
    let average = |values: Vec<f64>| {
        divisor.and_then(|count| (count > 0.0).then(|| values.iter().sum::<f64>() / count))
    };
    let brier = average(
        labeled
            .iter()
            .filter_map(|row| {
                let probability = row.probability_up?;
                let outcome = if row.outcome_up? { 1.0 } else { 0.0 };
                Some((probability - outcome).powi(2))
            })
            .collect(),
    );
    let log_loss = average(
        labeled
            .iter()
            .filter_map(|row| {
                let probability = row.probability_up?.clamp(1e-12, 1.0 - 1e-12);
                Some(if row.outcome_up? {
                    -probability.ln()
                } else {
                    -(1.0 - probability).ln()
                })
            })
            .collect(),
    );
    let direction = average(
        labeled
            .iter()
            .filter_map(|row| {
                Some(if (row.probability_up? >= 0.5) == row.outcome_up? {
                    1.0
                } else {
                    0.0
                })
            })
            .collect(),
    );
    let mae = average(
        labeled
            .iter()
            .filter_map(|row| Some((row.expected_return? - row.realized_return?).abs()))
            .collect(),
    );
    let count_prediction = |disposition| {
        u64::try_from(
            rows.iter()
                .filter(|row| row.prediction_disposition == disposition)
                .count(),
        )
        .unwrap_or(u64::MAX)
    };
    let count_outcome = |disposition| {
        u64::try_from(
            rows.iter()
                .filter(|row| row.outcome_disposition == disposition)
                .count(),
        )
        .unwrap_or(u64::MAX)
    };
    ModelMetrics {
        model,
        model_version: model.version().to_owned(),
        horizon_seconds: horizon,
        scheduled_frames: u64::try_from(rows.len()).unwrap_or(u64::MAX),
        predicted: count_prediction(PredictionDisposition::Predicted),
        abstained: count_prediction(PredictionDisposition::Abstained),
        ineligible: count_prediction(PredictionDisposition::Ineligible),
        expired_before_prediction: count_prediction(PredictionDisposition::ExpiredBeforePrediction),
        labeled: count_outcome(OutcomeDisposition::Labeled),
        pending_outcomes: count_outcome(OutcomeDisposition::Pending),
        invalid_outcomes: count_outcome(OutcomeDisposition::Invalid),
        brier_score: brier,
        log_loss,
        direction_accuracy: direction,
        return_mae: mae,
    }
}

fn validate_samples(samples: &[PriceSample]) -> Result<(), PredictionError> {
    if samples.iter().any(|sample| {
        !sample.price.is_finite()
            || sample.price <= 0.0
            || sample.timestamp.timestamp_subsec_nanos() >= 1_000_000_000
    }) || samples
        .windows(2)
        .any(|pair| pair[1].timestamp < pair[0].timestamp)
    {
        return Err(PredictionError::InvalidSamples);
    }
    Ok(())
}

fn latest_at_or_before(samples: &[PriceSample], at: DateTime<Utc>) -> Option<&PriceSample> {
    let index = samples.partition_point(|sample| sample.timestamp <= at);
    index.checked_sub(1).and_then(|value| samples.get(value))
}

fn first_at_or_after(samples: &[PriceSample], at: DateTime<Utc>) -> Option<&PriceSample> {
    samples.get(samples.partition_point(|sample| sample.timestamp < at))
}

fn logistic(value: f64) -> f64 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let exponential = value.exp();
        exponential / (1.0 + exponential)
    }
}

fn div_ceil(value: i64, divisor: i64) -> i64 {
    value.div_euclid(divisor) + i64::from(value.rem_euclid(divisor) != 0)
}

#[derive(Debug, thiserror::Error)]
pub enum PredictionError {
    #[error("invalid prediction configuration")]
    InvalidConfig,
    #[error("price samples must be finite, positive, and chronologically sorted")]
    InvalidSamples,
    #[error("decision frame timestamp is outside the supported range")]
    InvalidTimestamp,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(prices: &[f64]) -> Vec<PriceSample> {
        let start = Utc.with_ymd_and_hms(2026, 9, 16, 1, 0, 0).unwrap();
        prices
            .iter()
            .enumerate()
            .map(|(index, price)| PriceSample {
                timestamp: start + Duration::seconds(i64::try_from(index).unwrap() * 5),
                price: *price,
                snapshot_id: SnapshotId::derived(&format!("snapshot-{index}")),
            })
            .collect()
    }

    #[test]
    fn future_prices_never_change_earlier_forecasts() {
        let mut first = samples(
            &(0..50)
                .map(|n| 100.0 + f64::from(n) * 0.01)
                .collect::<Vec<_>>(),
        );
        let mut second = first.clone();
        second.last_mut().unwrap().price = 1_000.0;
        let config = PredictionConfig::after_hours_baselines("SPY");
        let left = evaluate_baselines(&config, &first).unwrap();
        let right = evaluate_baselines(&config, &second).unwrap();
        let cutoff = first.last().unwrap().timestamp - Duration::seconds(5);
        let left_forecasts = left
            .iter()
            .filter(|row| row.decision_timestamp <= cutoff)
            .map(|row| row.probability_up)
            .collect::<Vec<_>>();
        let right_forecasts = right
            .iter()
            .filter(|row| row.decision_timestamp <= cutoff)
            .map(|row| row.probability_up)
            .collect::<Vec<_>>();
        assert_eq!(left_forecasts, right_forecasts);
        first.clear();
    }

    #[test]
    fn early_lookback_abstention_is_separate_from_pending_outcome() {
        let input = samples(
            &(0..90)
                .map(|n| 100.0 + f64::from(n) * 0.01)
                .collect::<Vec<_>>(),
        );
        let rows =
            evaluate_baselines(&PredictionConfig::after_hours_baselines("SPY"), &input).unwrap();
        assert!(rows.iter().any(|row| {
            row.model == BaselineModel::Momentum
                && row.prediction_disposition == PredictionDisposition::Abstained
                && row.outcome_disposition == OutcomeDisposition::Invalid
        }));
        assert!(rows.iter().any(|row| {
            row.model == BaselineModel::Momentum
                && row.prediction_disposition == PredictionDisposition::Predicted
                && row.outcome_disposition == OutcomeDisposition::Pending
        }));
    }

    #[test]
    fn rising_path_favors_momentum_and_opposes_mean_reversion() {
        let input = samples(
            &(0..100)
                .map(|n| 100.0 + f64::from(n) * 0.02)
                .collect::<Vec<_>>(),
        );
        let rows =
            evaluate_baselines(&PredictionConfig::after_hours_baselines("SPY"), &input).unwrap();
        let at = input[20].timestamp;
        let momentum = rows
            .iter()
            .find(|row| {
                row.decision_timestamp == at
                    && row.horizon_seconds == 60
                    && row.model == BaselineModel::Momentum
            })
            .unwrap();
        let reversion = rows
            .iter()
            .find(|row| {
                row.decision_timestamp == at
                    && row.horizon_seconds == 60
                    && row.model == BaselineModel::MeanReversion
            })
            .unwrap();
        assert!(momentum.probability_up.unwrap() > 0.5);
        assert!(reversion.probability_up.unwrap() < 0.5);
    }

    #[test]
    fn repeated_evaluation_is_identical() {
        let input = samples(
            &(0..100)
                .map(|n| 100.0 + f64::from(n) * 0.01)
                .collect::<Vec<_>>(),
        );
        let config = PredictionConfig::after_hours_baselines("SPY");
        assert_eq!(
            evaluate_baselines(&config, &input).unwrap(),
            evaluate_baselines(&config, &input).unwrap()
        );
    }
}
