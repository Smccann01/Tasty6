//! Shadow-only model contracts for the V3.2+ `TastyCast` research program.
//!
//! These contracts deliberately keep model evidence separate from forecast authority. Loading an
//! artifact can attach challenger output, but cannot promote it into pruning or execution.

use crate::{
    BARRIER_TIME_GRID_SECONDS, BarrierHorizonProbability, BarrierSide, MarketRegime,
    TastyCastError, TastyCastForecast,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const MARKET_STATE_VERSION: &str = "TASTYCAST_CAUSAL_MARKET_STATE_V1";
pub const CONDITIONAL_HAZARD_SCHEMA_VERSION: u16 = 1;
pub const CONDITIONAL_HAZARD_AUTHORITY: &str = "SHADOW_ONLY_NO_PRUNING_AUTHORITY";
pub const COMPETING_RISK_AUTHORITY: &str = "SHADOW_ONLY_NO_EXECUTION_AUTHORITY";
pub const JOINT_PRICE_IV_AUTHORITY: &str = "SHADOW_ONLY_NO_SCENARIO_AUTHORITY";
pub const PATH_CHALLENGER_AUTHORITY: &str = "SHADOW_ONLY_NO_FORECAST_AUTHORITY";
pub const BARRIER_ROUTER_AUTHORITY: &str = "SHADOW_ONLY_NO_PRUNING_AUTHORITY";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CausalFeature {
    pub name: String,
    pub value: Option<f64>,
    pub source_timestamp: DateTime<Utc>,
    pub source_age_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketStateSnapshot {
    pub version: String,
    pub decision_timestamp: DateTime<Utc>,
    pub features: Vec<CausalFeature>,
}

impl MarketStateSnapshot {
    #[must_use]
    pub fn value(&self, name: &str) -> Option<f64> {
        self.features
            .iter()
            .find(|feature| feature.name == name)
            .and_then(|feature| feature.value)
    }

    pub(crate) fn validate(&self) -> Result<(), TastyCastError> {
        let mut names = BTreeSet::new();
        if self.version != MARKET_STATE_VERSION
            || self.features.is_empty()
            || self.features.iter().any(|feature| {
                feature.name.trim().is_empty()
                    || !names.insert(feature.name.clone())
                    || feature.source_timestamp > self.decision_timestamp
                    || feature.source_age_ms
                        != u64::try_from(
                            self.decision_timestamp
                                .signed_duration_since(feature.source_timestamp)
                                .num_milliseconds()
                                .max(0),
                        )
                        .unwrap_or(u64::MAX)
                    || feature.value.is_some_and(|value| !value.is_finite())
            })
        {
            return Err(TastyCastError::InvalidMarketState);
        }
        Ok(())
    }
}

/// Attaches an immutable causal feature vector and binds it into forecast identity.
///
/// # Errors
/// Returns an error if any feature is future-dated, duplicated, stale-age inconsistent, or
/// non-finite.
pub fn attach_market_state(
    forecast: &mut TastyCastForecast,
    state: MarketStateSnapshot,
) -> Result<(), TastyCastError> {
    if state.decision_timestamp != forecast.decision_timestamp {
        return Err(TastyCastError::InvalidMarketState);
    }
    state.validate()?;
    let digest = hex::encode(Sha256::digest(tasty6_core::canonical_json(&state)?));
    forecast.forecast_id = tasty6_core::PredictionId::derived(&format!(
        "{}/{}/{}",
        forecast.forecast_id, state.version, digest
    ));
    forecast.market_state = Some(state);
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastAuthorityState {
    Normal,
    Degraded,
    Abstain,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ForecastUncertaintyState {
    pub policy_version: String,
    pub authority_state: ForecastAuthorityState,
    pub shift_detected: bool,
    pub low_consensus: bool,
    pub out_of_distribution: bool,
    pub data_quality_degraded: bool,
    pub hard_pruning_allowed: bool,
    pub reasons: Vec<String>,
}

#[must_use]
pub fn assess_uncertainty(
    forecast: &TastyCastForecast,
    state: &MarketStateSnapshot,
) -> ForecastUncertaintyState {
    let mut reasons = Vec::new();
    let missing = state
        .features
        .iter()
        .filter(|feature| feature.value.is_none())
        .count();
    let data_quality_degraded = missing.saturating_mul(4) > state.features.len();
    if data_quality_degraded {
        reasons.push("MARKET_STATE_FEATURE_COVERAGE_LOW".to_owned());
    }
    let low_consensus = forecast
        .horizons
        .iter()
        .any(|horizon| horizon.direction_agreement < 0.55);
    if low_consensus {
        reasons.push("MODEL_CONSENSUS_LOW".to_owned());
    }
    let shift_detected = matches!(forecast.regime, MarketRegime::EventShock)
        || state
            .value("symbol.realized_volatility_60s")
            .is_some_and(|value| value > 0.02);
    if shift_detected {
        reasons.push("DISTRIBUTION_SHIFT_SIGNAL".to_owned());
    }
    let out_of_distribution = state.features.iter().any(|feature| {
        feature.value.is_some()
            && (feature.source_age_ms > 5_000
                || feature
                    .value
                    .is_some_and(|value| feature_value_out_of_distribution(&feature.name, value)))
    });
    if out_of_distribution {
        reasons.push("OUT_OF_DISTRIBUTION_OR_STALE_CONTEXT".to_owned());
    }
    let authority_state = if data_quality_degraded && out_of_distribution {
        ForecastAuthorityState::Abstain
    } else if shift_detected || low_consensus || out_of_distribution || data_quality_degraded {
        ForecastAuthorityState::Degraded
    } else {
        ForecastAuthorityState::Normal
    };
    ForecastUncertaintyState {
        policy_version: "TASTYCAST_UNCERTAINTY_STATE_V1".to_owned(),
        authority_state,
        shift_detected,
        low_consensus,
        out_of_distribution,
        data_quality_degraded,
        hard_pruning_allowed: authority_state == ForecastAuthorityState::Normal,
        reasons,
    }
}

fn feature_value_out_of_distribution(name: &str, value: f64) -> bool {
    match name {
        "session.minutes_since_regular_open" => !(-960.0..=960.0).contains(&value),
        "mover.rank" => !(1.0..=100.0).contains(&value),
        "mover.rank_velocity" => value.abs() > 100.0,
        "mover.persistence" => !(0.0..=100_000.0).contains(&value),
        "symbol.relative_volume" => !(0.0..=100.0).contains(&value),
        "symbol.realized_volatility_change" => value.abs() > 1.0,
        "mover.spread_quality" => !(0.0..=1.0).contains(&value),
        "volatility.atm_iv" => !(0.0..=5.0).contains(&value),
        "volatility.skew" | "volatility.iv_change_60s" => value.abs() > 5.0,
        _ if name.contains("return") => value.abs() > 0.50,
        _ if name.contains("velocity") || name.contains("acceleration") => value.abs() > 0.25,
        _ if name.contains("volatility") => !(0.0..=1.0).contains(&value),
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionStump {
    pub feature_name: String,
    pub threshold: f64,
    pub left_value: f64,
    pub right_value: f64,
    pub missing_value: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoostedBinaryModel {
    pub base_logit: f64,
    pub learning_rate: f64,
    pub stumps: Vec<DecisionStump>,
}

impl BoostedBinaryModel {
    #[must_use]
    pub fn probability(&self, features: &BTreeMap<String, f64>) -> f64 {
        let logit = self.stumps.iter().fold(self.base_logit, |value, stump| {
            let contribution =
                features
                    .get(&stump.feature_name)
                    .map_or(stump.missing_value, |feature| {
                        if *feature <= stump.threshold {
                            stump.left_value
                        } else {
                            stump.right_value
                        }
                    });
            value + self.learning_rate * contribution
        });
        logistic(logit)
    }

    fn valid(&self) -> bool {
        self.base_logit.is_finite()
            && self.learning_rate.is_finite()
            && self.learning_rate > 0.0
            && self.learning_rate <= 1.0
            && !self.stumps.is_empty()
            && self.stumps.iter().all(|stump| {
                !stump.feature_name.trim().is_empty()
                    && stump.threshold.is_finite()
                    && stump.left_value.is_finite()
                    && stump.right_value.is_finite()
                    && stump.missing_value.is_finite()
            })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureConditionedHazardArtifact {
    pub schema_version: u16,
    pub status: String,
    pub authority: String,
    pub model_version: String,
    pub feature_contract_version: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub evidence_days: u64,
    pub training_rows: u64,
    pub source_database_sha256: String,
    pub model: BoostedBinaryModel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalHazardForecast {
    pub authority: String,
    pub model_version: String,
    pub probabilities: Vec<BarrierHorizonProbability>,
    pub touch_time_p50_seconds: Option<f64>,
}

/// Attaches a prior-day-only boosted discrete-hazard forecast beside the analytical surface.
///
/// # Errors
/// Returns an error for malformed, same-day, future-dated, or non-shadow artifacts, or when the
/// forecast lacks a valid causal feature snapshot and barrier surface.
pub fn attach_feature_conditioned_hazard(
    forecast: &mut TastyCastForecast,
    artifact: &FeatureConditionedHazardArtifact,
) -> Result<(), TastyCastError> {
    validate_shadow_artifact(forecast, artifact)?;
    let state = forecast
        .market_state
        .as_ref()
        .ok_or(TastyCastError::InvalidConditionalHazardModel)?;
    state.validate()?;
    let base = feature_map(state);
    let surface = forecast
        .barrier_surface
        .as_mut()
        .ok_or(TastyCastError::InvalidBarrierSurface)?;
    for barrier in &mut surface.barriers {
        let mut survival = 1.0;
        let mut probabilities = Vec::with_capacity(BARRIER_TIME_GRID_SECONDS.len());
        let mut start_seconds = 0_u32;
        for end_seconds in BARRIER_TIME_GRID_SECONDS {
            let mut features = base.clone();
            features.insert(
                "barrier.side".to_owned(),
                if barrier.side == BarrierSide::Upside {
                    1.0
                } else {
                    -1.0
                },
            );
            features.insert(
                "barrier.normalized_distance".to_owned(),
                barrier.normalized_distance,
            );
            features.insert("hazard.start_seconds".to_owned(), f64::from(start_seconds));
            features.insert("hazard.end_seconds".to_owned(), f64::from(end_seconds));
            let hazard = artifact.model.probability(&features);
            survival *= 1.0 - hazard;
            let terminal = barrier
                .probabilities
                .iter()
                .find(|item| item.horizon_seconds == end_seconds)
                .map_or(0.0, |item| item.probability_terminal_cross);
            probabilities.push(BarrierHorizonProbability {
                horizon_seconds: end_seconds,
                probability_touch: (1.0 - survival).clamp(terminal, 1.0),
                probability_terminal_cross: terminal,
            });
            start_seconds = end_seconds;
        }
        let final_touch = probabilities
            .last()
            .map_or(0.0, |item| item.probability_touch);
        let touch_time_p50_seconds = conditional_time(&probabilities, final_touch, 0.5);
        barrier.conditional_challenger = Some(ConditionalHazardForecast {
            authority: artifact.authority.clone(),
            model_version: artifact.model_version.clone(),
            probabilities,
            touch_time_p50_seconds,
        });
    }
    enforce_conditional_distance_monotonicity(surface);
    Ok(())
}

fn validate_shadow_artifact(
    forecast: &TastyCastForecast,
    artifact: &FeatureConditionedHazardArtifact,
) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&artifact.training_cutoff_date, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidConditionalHazardModel)?;
    if artifact.schema_version != CONDITIONAL_HAZARD_SCHEMA_VERSION
        || artifact.status != "SHADOW"
        || artifact.authority != CONDITIONAL_HAZARD_AUTHORITY
        || artifact.feature_contract_version != MARKET_STATE_VERSION
        || artifact.generated_at > forecast.decision_timestamp
        || cutoff >= forecast.decision_timestamp.date_naive()
        || artifact.evidence_days == 0
        || artifact.training_rows == 0
        || artifact.source_database_sha256.len() != 64
        || !artifact
            .source_database_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || !artifact.model.valid()
    {
        return Err(TastyCastError::InvalidConditionalHazardModel);
    }
    Ok(())
}

fn enforce_conditional_distance_monotonicity(surface: &mut crate::BarrierSurface) {
    for side in [BarrierSide::Upside, BarrierSide::Downside] {
        let indexes = surface
            .barriers
            .iter()
            .enumerate()
            .filter_map(|(index, barrier)| (barrier.side == side).then_some(index))
            .collect::<Vec<_>>();
        for pair in indexes.windows(2) {
            let (left, right) = surface.barriers.split_at_mut(pair[1]);
            let Some(nearer) = left[pair[0]].conditional_challenger.as_ref() else {
                continue;
            };
            let Some(farther) = right[0].conditional_challenger.as_mut() else {
                continue;
            };
            for (near, far) in nearer.probabilities.iter().zip(&mut farther.probabilities) {
                far.probability_touch = far.probability_touch.min(near.probability_touch);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompetingRiskForecast {
    pub authority: String,
    pub model_version: String,
    pub horizon_seconds: u32,
    pub target_side: BarrierSide,
    pub normalized_distance: f64,
    pub probability_target_first: f64,
    pub probability_stop_first: f64,
    pub probability_neither: f64,
}

impl CompetingRiskForecast {
    #[must_use]
    pub fn valid(&self) -> bool {
        let total =
            self.probability_target_first + self.probability_stop_first + self.probability_neither;
        [
            self.probability_target_first,
            self.probability_stop_first,
            self.probability_neither,
        ]
        .iter()
        .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
            && (total - 1.0).abs() <= 1e-9
            && self.authority == COMPETING_RISK_AUTHORITY
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompetingRiskBin {
    pub regime: MarketRegime,
    pub target_side: BarrierSide,
    pub normalized_distance: f64,
    pub horizon_seconds: u32,
    pub episode_count: u64,
    pub target_first: u64,
    pub stop_first: u64,
    pub neither: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompetingRiskModelArtifact {
    pub schema_version: u16,
    pub status: String,
    pub authority: String,
    pub model_version: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub evidence_days: u64,
    pub source_database_sha256: String,
    pub bins: Vec<CompetingRiskBin>,
}

/// Attaches target-first, stop-first, and neither probabilities without changing trade authority.
///
/// # Errors
/// Returns an error for malformed, same-day, future-dated, or non-shadow artifacts.
pub fn attach_competing_risk_challenger(
    forecast: &mut TastyCastForecast,
    artifact: &CompetingRiskModelArtifact,
) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&artifact.training_cutoff_date, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidCompetingRiskModel)?;
    if artifact.schema_version != 1
        || artifact.status != "SHADOW"
        || artifact.authority != COMPETING_RISK_AUTHORITY
        || artifact.generated_at > forecast.decision_timestamp
        || cutoff >= forecast.decision_timestamp.date_naive()
        || artifact.evidence_days == 0
        || artifact.source_database_sha256.len() != 64
        || !artifact
            .source_database_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || artifact.bins.is_empty()
        || artifact.bins.iter().any(|bin| {
            bin.episode_count == 0
                || bin
                    .target_first
                    .saturating_add(bin.stop_first)
                    .saturating_add(bin.neither)
                    != bin.episode_count
        })
    {
        return Err(TastyCastError::InvalidCompetingRiskModel);
    }
    forecast.competing_risks = artifact
        .bins
        .iter()
        .filter(|bin| bin.regime == forecast.regime && bin.episode_count > 0)
        .map(|bin| {
            // Jeffreys smoothing preserves a proper three-way partition without manufacturing
            // certainty in sparse regime/distance cells.
            let denominator = bin.episode_count as f64 + 1.5;
            CompetingRiskForecast {
                authority: artifact.authority.clone(),
                model_version: artifact.model_version.clone(),
                horizon_seconds: bin.horizon_seconds,
                target_side: bin.target_side,
                normalized_distance: bin.normalized_distance,
                probability_target_first: (bin.target_first as f64 + 0.5) / denominator,
                probability_stop_first: (bin.stop_first as f64 + 0.5) / denominator,
                probability_neither: (bin.neither as f64 + 0.5) / denominator,
            }
        })
        .collect();
    if forecast.competing_risks.iter().any(|item| !item.valid()) {
        return Err(TastyCastError::InvalidCompetingRiskModel);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JointPriceIvForecast {
    pub authority: String,
    pub model_version: String,
    pub horizon_seconds: u32,
    pub expected_price_return: f64,
    pub expected_iv_change_points: f64,
    pub expected_skew_change: f64,
    pub correlation: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoostedRegressionModel {
    pub base_value: f64,
    pub learning_rate: f64,
    pub stumps: Vec<DecisionStump>,
}

impl BoostedRegressionModel {
    #[must_use]
    pub fn predict(&self, features: &BTreeMap<String, f64>) -> f64 {
        self.stumps.iter().fold(self.base_value, |value, stump| {
            let contribution =
                features
                    .get(&stump.feature_name)
                    .map_or(stump.missing_value, |feature| {
                        if *feature <= stump.threshold {
                            stump.left_value
                        } else {
                            stump.right_value
                        }
                    });
            value + self.learning_rate * contribution
        })
    }

    fn valid(&self) -> bool {
        self.base_value.is_finite()
            && self.learning_rate.is_finite()
            && self.learning_rate > 0.0
            && self.learning_rate <= 1.0
            && !self.stumps.is_empty()
            && self.stumps.iter().all(|stump| {
                !stump.feature_name.trim().is_empty()
                    && stump.threshold.is_finite()
                    && stump.left_value.is_finite()
                    && stump.right_value.is_finite()
                    && stump.missing_value.is_finite()
            })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JointPriceIvModelArtifact {
    pub schema_version: u16,
    pub status: String,
    pub authority: String,
    pub model_version: String,
    pub feature_contract_version: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub evidence_days: u64,
    pub source_database_sha256: String,
    pub required_features: Vec<String>,
    pub horizons_seconds: Vec<u32>,
    pub iv_change_model: BoostedRegressionModel,
    pub skew_change_model: BoostedRegressionModel,
    pub price_iv_correlation: f64,
}

/// Attaches joint price/IV research output when every required causal feature is available.
///
/// # Errors
/// Returns an error for invalid chronology, authority, feature coverage, or model structure.
pub fn attach_joint_price_iv_challenger(
    forecast: &mut TastyCastForecast,
    artifact: &JointPriceIvModelArtifact,
) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&artifact.training_cutoff_date, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidJointPriceIvModel)?;
    let state = forecast
        .market_state
        .as_ref()
        .ok_or(TastyCastError::InvalidJointPriceIvModel)?;
    let features = feature_map(state);
    if artifact.schema_version != 1
        || artifact.status != "SHADOW"
        || artifact.authority != JOINT_PRICE_IV_AUTHORITY
        || artifact.feature_contract_version != MARKET_STATE_VERSION
        || artifact.generated_at > forecast.decision_timestamp
        || cutoff >= forecast.decision_timestamp.date_naive()
        || artifact.evidence_days == 0
        || artifact.source_database_sha256.len() != 64
        || !artifact
            .source_database_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || artifact.horizons_seconds.is_empty()
        || !artifact.iv_change_model.valid()
        || !artifact.skew_change_model.valid()
        || !artifact.price_iv_correlation.is_finite()
        || !(-1.0..=1.0).contains(&artifact.price_iv_correlation)
        || artifact
            .required_features
            .iter()
            .any(|feature| !features.contains_key(feature))
    {
        return Err(TastyCastError::InvalidJointPriceIvModel);
    }
    forecast.joint_price_iv = artifact
        .horizons_seconds
        .iter()
        .filter_map(|horizon_seconds| {
            let horizon = forecast.horizon(*horizon_seconds)?;
            let mut horizon_features = features.clone();
            horizon_features.insert(
                "forecast.horizon_seconds".to_owned(),
                f64::from(*horizon_seconds),
            );
            horizon_features.insert(
                "forecast.expected_return".to_owned(),
                horizon.expected_return,
            );
            Some(JointPriceIvForecast {
                authority: artifact.authority.clone(),
                model_version: artifact.model_version.clone(),
                horizon_seconds: *horizon_seconds,
                expected_price_return: horizon.expected_return,
                expected_iv_change_points: artifact.iv_change_model.predict(&horizon_features),
                expected_skew_change: artifact.skew_change_model.predict(&horizon_features),
                correlation: artifact.price_iv_correlation,
            })
        })
        .collect();
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutedBarrierForecast {
    pub authority: String,
    pub router_version: String,
    pub probabilities: Vec<RoutedBarrierHorizonProbability>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutedBarrierHorizonProbability {
    pub horizon_seconds: u32,
    pub probability_touch: f64,
    pub component_weights: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierRouterSlice {
    pub regime: MarketRegime,
    pub side: BarrierSide,
    pub normalized_distance: f64,
    pub horizon_seconds: u32,
    pub sample_count: u64,
    pub component_weights: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierRouterArtifact {
    pub schema_version: u16,
    pub status: String,
    pub authority: String,
    pub router_version: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub evidence_days: u64,
    pub source_database_sha256: String,
    pub slices: Vec<BarrierRouterSlice>,
}

/// Attaches a shadow mixture forecast from independently retained component outputs.
///
/// # Errors
/// Returns an error for invalid chronology, authority, or a missing barrier surface.
#[allow(clippy::too_many_lines)]
pub fn attach_barrier_router(
    forecast: &mut TastyCastForecast,
    artifact: &BarrierRouterArtifact,
) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&artifact.training_cutoff_date, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidBarrierRouter)?;
    if artifact.schema_version != 1
        || artifact.status != "SHADOW"
        || artifact.authority != BARRIER_ROUTER_AUTHORITY
        || artifact.generated_at > forecast.decision_timestamp
        || cutoff >= forecast.decision_timestamp.date_naive()
        || artifact.evidence_days == 0
        || artifact.source_database_sha256.len() != 64
        || !artifact
            .source_database_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || artifact.slices.is_empty()
        || artifact.slices.iter().any(|slice| {
            slice.sample_count == 0
                || slice.component_weights.is_empty()
                || slice
                    .component_weights
                    .values()
                    .any(|weight| !weight.is_finite() || *weight < 0.0)
                || (slice.component_weights.values().sum::<f64>() - 1.0).abs() > 1e-9
        })
    {
        return Err(TastyCastError::InvalidBarrierRouter);
    }
    let surface = forecast
        .barrier_surface
        .as_mut()
        .ok_or(TastyCastError::InvalidBarrierSurface)?;
    for barrier in &mut surface.barriers {
        let mut routed = Vec::new();
        for analytical in &barrier.probabilities {
            let Some(slice) = artifact.slices.iter().find(|slice| {
                slice.regime == forecast.regime
                    && slice.side == barrier.side
                    && slice.horizon_seconds == analytical.horizon_seconds
                    && (slice.normalized_distance - barrier.normalized_distance).abs() <= 1e-9
            }) else {
                continue;
            };
            let empirical = barrier.challenger.as_ref().and_then(|challenger| {
                challenger
                    .probabilities
                    .iter()
                    .find(|item| item.horizon_seconds == analytical.horizon_seconds)
            });
            let conditional = barrier
                .conditional_challenger
                .as_ref()
                .and_then(|challenger| {
                    challenger
                        .probabilities
                        .iter()
                        .find(|item| item.horizon_seconds == analytical.horizon_seconds)
                });
            let mut weighted = 0.0;
            let mut total_weight = 0.0;
            let mut applied = BTreeMap::new();
            for (name, probability) in [
                ("ANALYTICAL", Some(analytical.probability_touch)),
                (
                    "EMPIRICAL_HAZARD",
                    empirical.map(|item| item.probability_touch),
                ),
                (
                    "CONDITIONAL_HAZARD",
                    conditional.map(|item| item.probability_touch),
                ),
            ] {
                let Some(probability) = probability else {
                    continue;
                };
                let weight = slice
                    .component_weights
                    .get(name)
                    .copied()
                    .unwrap_or_default();
                if weight > 0.0 {
                    weighted += weight * probability;
                    total_weight += weight;
                    applied.insert(name.to_owned(), weight);
                }
            }
            if total_weight <= f64::EPSILON {
                continue;
            }
            for weight in applied.values_mut() {
                *weight /= total_weight;
            }
            routed.push(RoutedBarrierHorizonProbability {
                horizon_seconds: analytical.horizon_seconds,
                probability_touch: (weighted / total_weight).clamp(0.0, 1.0),
                component_weights: applied,
            });
        }
        if !routed.is_empty() {
            barrier.routed_challenger = Some(RoutedBarrierForecast {
                authority: artifact.authority.clone(),
                router_version: artifact.router_version.clone(),
                probabilities: routed,
            });
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PathChallengerKind {
    Temporal,
    TimesFm3,
    Chronos2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowPathChallenger {
    pub kind: PathChallengerKind,
    pub authority: String,
    pub model_version: String,
    pub feature_cutoff_timestamp: DateTime<Utc>,
    pub horizon_seconds: u32,
    pub probability_up: f64,
    pub expected_return: f64,
    pub return_quantiles: crate::ReturnQuantiles,
}

/// Attaches an externally computed temporal/foundation-model result only when it was produced at
/// the same causal decision boundary. This adapter deliberately does not run Python or download a
/// model inside the latency-critical Rust sidecar.
///
/// # Errors
/// Returns an error for invalid authority, chronology, horizon, probabilities, quantiles, or a
/// duplicate model/horizon result.
pub fn attach_shadow_path_challenger(
    forecast: &mut TastyCastForecast,
    challenger: ShadowPathChallenger,
) -> Result<(), TastyCastError> {
    let quantiles = &challenger.return_quantiles;
    if challenger.authority != PATH_CHALLENGER_AUTHORITY
        || challenger.model_version.trim().is_empty()
        || challenger.feature_cutoff_timestamp != forecast.decision_timestamp
        || forecast.horizon(challenger.horizon_seconds).is_none()
        || !challenger.probability_up.is_finite()
        || !(0.0..=1.0).contains(&challenger.probability_up)
        || !challenger.expected_return.is_finite()
        || ![
            quantiles.p10,
            quantiles.p25,
            quantiles.p50,
            quantiles.p75,
            quantiles.p90,
        ]
        .iter()
        .all(|value| value.is_finite())
        || !(quantiles.p10 <= quantiles.p25
            && quantiles.p25 <= quantiles.p50
            && quantiles.p50 <= quantiles.p75
            && quantiles.p75 <= quantiles.p90)
        || forecast.path_challengers.iter().any(|existing| {
            existing.kind == challenger.kind
                && existing.horizon_seconds == challenger.horizon_seconds
        })
    {
        return Err(TastyCastError::InvalidPathChallenger);
    }
    let digest = hex::encode(Sha256::digest(tasty6_core::canonical_json(&challenger)?));
    forecast.forecast_id = tasty6_core::PredictionId::derived(&format!(
        "{}/{}/{}",
        forecast.forecast_id, challenger.model_version, digest
    ));
    forecast.path_challengers.push(challenger);
    Ok(())
}

fn feature_map(state: &MarketStateSnapshot) -> BTreeMap<String, f64> {
    state
        .features
        .iter()
        .filter_map(|feature| feature.value.map(|value| (feature.name.clone(), value)))
        .collect()
}

fn logistic(value: f64) -> f64 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let exponential = value.exp();
        exponential / (1.0 + exponential)
    }
}

fn conditional_time(
    probabilities: &[BarrierHorizonProbability],
    final_probability: f64,
    quantile: f64,
) -> Option<f64> {
    if final_probability <= 0.0 {
        return None;
    }
    let target = final_probability * quantile;
    let mut prior_seconds = 0.0;
    let mut prior_probability = 0.0;
    for probability in probabilities {
        if probability.probability_touch >= target {
            let span = probability.probability_touch - prior_probability;
            let weight = if span <= f64::EPSILON {
                0.0
            } else {
                (target - prior_probability) / span
            };
            return Some(
                prior_seconds + weight * (f64::from(probability.horizon_seconds) - prior_seconds),
            );
        }
        prior_seconds = f64::from(probability.horizon_seconds);
        prior_probability = probability.probability_touch;
    }
    probabilities
        .last()
        .map(|probability| f64::from(probability.horizon_seconds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn boosted_model_handles_missing_features_deterministically() {
        let model = BoostedBinaryModel {
            base_logit: 0.0,
            learning_rate: 0.5,
            stumps: vec![DecisionStump {
                feature_name: "velocity".to_owned(),
                threshold: 0.0,
                left_value: -1.0,
                right_value: 1.0,
                missing_value: 0.25,
            }],
        };
        let mut positive = BTreeMap::new();
        positive.insert("velocity".to_owned(), 1.0);
        assert!(model.probability(&positive) > 0.5);
        assert!(model.probability(&BTreeMap::new()) > 0.5);
    }

    #[test]
    fn market_state_rejects_future_features() {
        let decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        let state = MarketStateSnapshot {
            version: MARKET_STATE_VERSION.to_owned(),
            decision_timestamp: decision,
            features: vec![CausalFeature {
                name: "future".to_owned(),
                value: Some(1.0),
                source_timestamp: decision + chrono::Duration::seconds(1),
                source_age_ms: 0,
            }],
        };
        assert!(state.validate().is_err());
    }

    #[test]
    fn ordinary_late_session_time_is_not_out_of_distribution() {
        assert!(!feature_value_out_of_distribution(
            "session.minutes_since_regular_open",
            385.0
        ));
        assert!(feature_value_out_of_distribution(
            "session.minutes_since_regular_open",
            1_000.0
        ));
    }

    #[test]
    fn competing_risk_probabilities_must_partition_outcomes() {
        let forecast = CompetingRiskForecast {
            authority: COMPETING_RISK_AUTHORITY.to_owned(),
            model_version: "test".to_owned(),
            horizon_seconds: 300,
            target_side: BarrierSide::Upside,
            normalized_distance: 1.0,
            probability_target_first: 0.4,
            probability_stop_first: 0.2,
            probability_neither: 0.4,
        };
        assert!(forecast.valid());
    }
}
