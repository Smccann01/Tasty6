//! Deterministic, causal, regime-aware underlying-price ensemble forecasts.
//!
#![allow(clippy::cast_precision_loss)]

//! `TastyCast` has no order, account, or broker-write concepts. It transforms bounded
//! point-in-time underlying observations into immutable probability forecasts.

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use tasty6_core::{ConfigHash, PredictionId, SnapshotId, canonical_json};
use tasty6_prediction::PriceSample;

pub mod factor_residual;
pub mod intelligence;
pub mod run_detector;
pub mod sim_learning;
pub mod structure_advice;
pub mod v4;
pub mod v4_campaign;
pub mod v4_skill;

pub use factor_residual::{
    AdaptiveFactorResidual, FACTOR_RESIDUAL_VERSION, FactorSnapshot, apply_factor_residual,
};
pub use intelligence::{
    BarrierRouterArtifact, CausalFeature, CompetingRiskForecast, CompetingRiskModelArtifact,
    ConditionalHazardForecast, FeatureConditionedHazardArtifact, ForecastAuthorityState,
    ForecastUncertaintyState, JointPriceIvForecast, JointPriceIvModelArtifact, MarketStateSnapshot,
    RoutedBarrierForecast, ShadowPathChallenger, assess_uncertainty, attach_barrier_router,
    attach_competing_risk_challenger, attach_feature_conditioned_hazard,
    attach_joint_price_iv_challenger, attach_market_state, attach_shadow_path_challenger,
};
pub use run_detector::{
    RUN_DETECTOR_POLICY_VERSION, RUN_HORIZON_SECONDS, RunDirection, RunState, detect_run,
};
pub use sim_learning::{
    SIM_LEARNING_AUTHORITY, SIM_LEARNING_POLICY_VERSION, SimLearningArtifacts,
    SimLearningComponentDecision, SimLearningComponentMode, SimLearningDecision,
    SimLearningDisposition, SimLearningEvidenceState, evaluate_sim_learning,
};

/// SIM hold is 180–900s; quality is scored on this horizon rather than the mean of 60s–30m.
const TRADE_QUALITY_HORIZON_SECONDS: u32 = 300;

const Z10: f64 = -1.281_551_565_544_600_4;
const Z25: f64 = -0.674_489_750_196_081_7;
const Z75: f64 = 0.674_489_750_196_081_7;
const Z90: f64 = 1.281_551_565_544_600_4;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastModel {
    Prior,
    Momentum,
    MeanReversion,
    StateSpace,
    Logistic,
    ReturnRegression,
    GradientBoosted,
    Temporal,
}

impl ForecastModel {
    #[must_use]
    pub const fn version(self) -> &'static str {
        match self {
            Self::Prior => "TASTYCAST_PRIOR_V1",
            Self::Momentum => "TASTYCAST_MOMENTUM_V1",
            Self::MeanReversion => "TASTYCAST_MEAN_REVERSION_V1",
            Self::StateSpace => "TASTYCAST_ALPHA_BETA_STATE_V1",
            Self::Logistic => "TASTYCAST_LOGISTIC_V1",
            Self::ReturnRegression => "TASTYCAST_RETURN_REGRESSION_V1",
            Self::GradientBoosted => "TASTYCAST_CAUSAL_STUMP_BOOST_V1",
            Self::Temporal => "TASTYCAST_CAUSAL_HOLT_TEMPORAL_V1",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelStatus {
    Active,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MarketRegime {
    TrendUp,
    TrendDown,
    MeanReverting,
    HighVolatility,
    LowVolatility,
    EventShock,
    Chop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastQuality {
    High,
    Medium,
    Low,
    Abstain,
}

pub const CROSS_MARKET_CONTEXT_VERSION: &str = "TASTYCAST_CROSS_MARKET_CONTEXT_V1";

/// One causal benchmark/sector observation attached for challenger training and audit. These
/// features are evidence only in V2.1; the production V1 ensemble does not assign them weight.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossMarketFeature {
    pub symbol: String,
    pub source_timestamp: DateTime<Utc>,
    pub source_age_ms: u64,
    pub source_price: f64,
    pub return_60_seconds: Option<f64>,
    pub return_300_seconds: Option<f64>,
    pub realized_volatility_60_seconds: Option<f64>,
}

/// Immutable multivariate context captured at a forecast decision boundary. This does not alter
/// the served forecast distribution until a chronologically validated model artifact consumes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossMarketContext {
    pub version: String,
    pub features: Vec<CrossMarketFeature>,
}

pub const FORECAST_ACCEPTANCE_POLICY_VERSION: &str = "TASTYCAST_FORECAST_ACCEPTANCE_V1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastAcceptanceDisposition {
    AcceptedCalibrated,
    AcceptedUncalibrated,
    Abstain,
}

/// Explicit authority carried beside the compatibility disposition. Research acceptance permits
/// evidence collection only; hard strike pruning additionally requires an independently qualified
/// barrier activation and is never inferred from interval calibration.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastAcceptanceAuthority {
    ResearchAcceptedUncalibrated,
    CalibratedForecastAccepted,
    StrikeGateEligible,
    Abstain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastArchetype {
    StrongBullish,
    ModerateBullish,
    Neutral,
    ModerateBearish,
    StrongBearish,
    Uncertain,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastAcceptanceComponents {
    pub direction_edge: f64,
    pub calibration: f64,
    pub model_consensus: f64,
    pub regime_confidence: f64,
    pub data_quality: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastAcceptance {
    pub acceptance_id: String,
    pub forecast_id: PredictionId,
    pub horizon_seconds: u32,
    pub policy_version: String,
    pub disposition: ForecastAcceptanceDisposition,
    pub authority: ForecastAcceptanceAuthority,
    pub research_eligible: bool,
    pub strike_gate_eligible: bool,
    pub archetype: ForecastArchetype,
    pub overall_score: f64,
    pub minimum_score: f64,
    pub components: ForecastAcceptanceComponents,
    pub reason_codes: Vec<String>,
}

impl ForecastAcceptance {
    #[must_use]
    pub const fn accepted(&self) -> bool {
        matches!(
            self.disposition,
            ForecastAcceptanceDisposition::AcceptedCalibrated
                | ForecastAcceptanceDisposition::AcceptedUncalibrated
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TastyCastConfig {
    pub decision_interval_seconds: u32,
    pub lookback_seconds: u32,
    pub horizons_seconds: Vec<u32>,
    pub maximum_sample_age_seconds: u32,
    pub minimum_samples: usize,
    pub probability_scale_return: f64,
    pub ensemble_version: String,
    pub weight_policy_version: String,
    pub calibration_version: String,
}

impl Default for TastyCastConfig {
    fn default() -> Self {
        Self {
            decision_interval_seconds: 5,
            lookback_seconds: 300,
            horizons_seconds: vec![60, 300, 900, 1_800],
            maximum_sample_age_seconds: 15,
            minimum_samples: 12,
            probability_scale_return: 0.000_5,
            ensemble_version: "TASTYCAST_CAUSAL_ENSEMBLE_V1".to_owned(),
            weight_policy_version: "TASTYCAST_REGIME_WEIGHTS_V1".to_owned(),
            calibration_version: "UNCALIBRATED_V1".to_owned(),
        }
    }
}

impl TastyCastConfig {
    /// Returns the canonical configuration digest.
    ///
    /// # Errors
    /// Returns an error for unsafe bounds or non-canonical serialization.
    pub fn config_hash(&self) -> Result<ConfigHash, TastyCastError> {
        self.validate()?;
        Ok(ConfigHash(hex::encode(Sha256::digest(canonical_json(
            self,
        )?))))
    }

    /// Validates bounded, deterministic forecast settings.
    ///
    /// # Errors
    /// Returns an error when a required bound is absent or invalid.
    pub fn validate(&self) -> Result<(), TastyCastError> {
        let mut horizons = self.horizons_seconds.clone();
        horizons.sort_unstable();
        horizons.dedup();
        if self.decision_interval_seconds == 0
            || self.lookback_seconds < 30
            || horizons.len() != self.horizons_seconds.len()
            || horizons.first().copied().unwrap_or_default() == 0
            || self.maximum_sample_age_seconds == 0
            || self.minimum_samples < 3
            || !self.probability_scale_return.is_finite()
            || self.probability_scale_return <= 0.0
            || self.ensemble_version.trim().is_empty()
            || self.weight_policy_version.trim().is_empty()
            || self.calibration_version.trim().is_empty()
        {
            return Err(TastyCastError::InvalidConfig);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReturnQuantiles {
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceQuantiles {
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConformalStatus {
    Warming,
    Active,
}

/// Causal interval-calibration evidence available immediately before a forecast was issued.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConformalHorizonCalibration {
    pub version: String,
    pub status: ConformalStatus,
    pub sample_size: usize,
    pub minimum_samples: usize,
    pub trailing_raw_80_coverage: Option<f64>,
    pub trailing_served_80_coverage: Option<f64>,
    pub trailing_raw_50_coverage: Option<f64>,
    pub trailing_served_50_coverage: Option<f64>,
    pub calibrated_80_half_width: Option<f64>,
    pub calibrated_50_half_width: Option<f64>,
}

/// Causal direction-probability calibration evidence. Ensemble members keep raw P(up); only the
/// served horizon probability is mapped once enough matured outcomes exist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectionHorizonCalibration {
    pub version: String,
    pub status: ConformalStatus,
    pub sample_size: usize,
    pub minimum_samples: usize,
    pub brier_score: Option<f64>,
    pub reliability_error: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnsembleMember {
    pub model: ForecastModel,
    pub model_version: String,
    pub status: ModelStatus,
    pub reason: Option<String>,
    pub probability_up: Option<f64>,
    pub expected_return: Option<f64>,
    pub return_sigma: Option<f64>,
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastPathPoint {
    pub minute: f64,
    /// Alias of `p50` retained for the shared UI forecast-point contract.
    pub price: f64,
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
}

pub const BARRIER_SURFACE_VERSION: &str = "TASTYCAST_BARRIER_ANALYTICAL_V1";
pub const BARRIER_SURFACE_AUTHORITY: &str = "ANALYTICAL_BASELINE_UNCALIBRATED";
pub const BARRIER_HAZARD_MODEL_SCHEMA_VERSION: u16 = 2;
pub const BARRIER_HAZARD_MODEL_VERSION: &str = "TASTYCAST_EMPIRICAL_DISCRETE_HAZARD_V1";
pub const BARRIER_HAZARD_AUTHORITY: &str = "SHADOW_ONLY_UNCALIBRATED";
pub const BARRIER_TIME_GRID_SECONDS: [u32; 10] =
    [30, 60, 120, 180, 300, 450, 600, 900, 1_200, 1_800];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BarrierSide {
    Upside,
    Downside,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierHorizonProbability {
    pub horizon_seconds: u32,
    pub probability_touch: f64,
    pub probability_terminal_cross: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierHazardInterval {
    pub start_seconds: u32,
    pub end_seconds: u32,
    pub at_risk: u64,
    pub events: u64,
    pub hazard_probability: f64,
    pub confidence_lower: f64,
    pub confidence_upper: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierHazardBin {
    pub side: BarrierSide,
    pub normalized_distance: f64,
    pub episode_count: u64,
    pub intervals: Vec<BarrierHazardInterval>,
}

/// Chronologically trained challenger. Loading this artifact never grants pruning or execution
/// authority; promotion remains the responsibility of a separate qualification artifact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierHazardModelArtifact {
    pub schema_version: u16,
    pub status: String,
    pub authority: String,
    pub model_version: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub evidence_days: u64,
    pub raw_episode_count: u64,
    pub effective_training_episode_count: u64,
    pub thinning_policy_version: String,
    /// Backward-compatible alias for the effective training population.
    pub episode_count: u64,
    pub source_database_sha256: String,
    pub bins: Vec<BarrierHazardBin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierChallengerForecast {
    pub authority: String,
    pub model_version: String,
    pub episode_count: u64,
    pub probabilities: Vec<BarrierHorizonProbability>,
    pub touch_time_p25_seconds: Option<f64>,
    pub touch_time_p50_seconds: Option<f64>,
    pub touch_time_p75_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierForecast {
    pub side: BarrierSide,
    pub price: f64,
    pub normalized_distance: f64,
    pub probabilities: Vec<BarrierHorizonProbability>,
    pub touch_time_p25_seconds: Option<f64>,
    pub touch_time_p50_seconds: Option<f64>,
    pub touch_time_p75_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenger: Option<BarrierChallengerForecast>,
    /// Feature-conditioned V3.2 output. This is always shadow evidence unless a separate,
    /// chronologically qualified activation explicitly promotes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditional_challenger: Option<ConditionalHazardForecast>,
    /// V3.4 router output. The router remains shadow-only and never replaces the authoritative
    /// analytical surface in-place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed_challenger: Option<RoutedBarrierForecast>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierSurface {
    pub version: String,
    pub authority: String,
    pub reference_horizon_seconds: u32,
    pub reference_volatility: f64,
    pub barriers: Vec<BarrierForecast>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrikeCrossingForecast {
    pub strike: f64,
    pub side: BarrierSide,
    pub normalized_distance: f64,
    pub probabilities: Vec<BarrierHorizonProbability>,
    pub touch_time_p25_seconds: Option<f64>,
    pub touch_time_p50_seconds: Option<f64>,
    pub touch_time_p75_seconds: Option<f64>,
    pub authority: String,
    pub model_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenger: Option<BarrierChallengerForecast>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HorizonForecast {
    pub horizon_seconds: u32,
    pub probability_up: f64,
    pub expected_return: f64,
    pub expected_price: f64,
    pub return_quantiles: ReturnQuantiles,
    pub price_quantiles: PriceQuantiles,
    /// Original ensemble distribution retained even when the served interval is conformalized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_return_quantiles: Option<ReturnQuantiles>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_price_quantiles: Option<PriceQuantiles>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<ConformalHorizonCalibration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_probability_up: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction_calibration: Option<DirectionHorizonCalibration>,
    pub direction_agreement: f64,
    pub forecast_dispersion: f64,
    pub members: Vec<EnsembleMember>,
    pub path: Vec<ForecastPathPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TastyCastForecast {
    pub forecast_id: PredictionId,
    pub symbol: String,
    pub decision_timestamp: DateTime<Utc>,
    pub source_snapshot_id: SnapshotId,
    pub source_price_timestamp: DateTime<Utc>,
    pub source_price: f64,
    pub source_sample_count: usize,
    pub source_age_ms: u64,
    pub regime: MarketRegime,
    pub regime_confidence: f64,
    pub quality: ForecastQuality,
    pub quality_reason: String,
    pub ensemble_version: String,
    pub weight_policy_version: String,
    pub calibration_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction_calibration_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction_calibration_snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_market_context: Option<CrossMarketContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_state: Option<MarketStateSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertainty_state: Option<ForecastUncertaintyState>,
    /// Counterfactual replay-learner permission lane. Baseline forecast fields remain authoritative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sim_learning: Option<SimLearningDecision>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub competing_risks: Vec<CompetingRiskForecast>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joint_price_iv: Vec<JointPriceIvForecast>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path_challengers: Vec<ShadowPathChallenger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier_surface: Option<BarrierSurface>,
    pub config_hash: ConfigHash,
    pub horizons: Vec<HorizonForecast>,
}

impl TastyCastForecast {
    #[must_use]
    pub fn horizon(&self, seconds: u32) -> Option<&HorizonForecast> {
        self.horizons
            .iter()
            .find(|item| item.horizon_seconds == seconds)
    }

    /// Interpolates the immutable standardized barrier surface onto one real option strike.
    /// Values outside the modeled ±3σ surface are deliberately not extrapolated.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn crossing_forecast(&self, strike: f64) -> Option<StrikeCrossingForecast> {
        let surface = self.barrier_surface.as_ref()?;
        if !strike.is_finite()
            || strike <= 0.0
            || (strike - self.source_price).abs() <= f64::EPSILON
        {
            return None;
        }
        let side = if strike > self.source_price {
            BarrierSide::Upside
        } else {
            BarrierSide::Downside
        };
        let mut barriers = surface
            .barriers
            .iter()
            .filter(|barrier| barrier.side == side)
            .collect::<Vec<_>>();
        barriers.sort_by(|left, right| {
            left.normalized_distance
                .total_cmp(&right.normalized_distance)
        });
        let normalized_distance = (strike / self.source_price - 1.0).abs()
            / surface.reference_volatility.max(f64::EPSILON);
        let first = *barriers.first()?;
        let last = *barriers.last()?;
        if normalized_distance > last.normalized_distance {
            return None;
        }
        if normalized_distance < first.normalized_distance {
            let weight = (normalized_distance / first.normalized_distance).clamp(0.0, 1.0);
            let mut probabilities = first
                .probabilities
                .iter()
                .map(|far| {
                    let direction_probability =
                        direction_probability_at(self, far.horizon_seconds, side);
                    BarrierHorizonProbability {
                        horizon_seconds: far.horizon_seconds,
                        probability_touch: lerp(1.0, far.probability_touch, weight),
                        probability_terminal_cross: lerp(
                            direction_probability,
                            far.probability_terminal_cross,
                            weight,
                        ),
                    }
                })
                .collect::<Vec<_>>();
            normalize_barrier_probabilities(&mut probabilities);
            return Some(StrikeCrossingForecast {
                strike,
                side,
                normalized_distance,
                probabilities,
                touch_time_p25_seconds: first.touch_time_p25_seconds.map(|value| value * weight),
                touch_time_p50_seconds: first.touch_time_p50_seconds.map(|value| value * weight),
                touch_time_p75_seconds: first.touch_time_p75_seconds.map(|value| value * weight),
                authority: surface.authority.clone(),
                model_version: surface.version.clone(),
                challenger: first.challenger.as_ref().map(|challenger| {
                    let mut probabilities = challenger
                        .probabilities
                        .iter()
                        .map(|item| BarrierHorizonProbability {
                            horizon_seconds: item.horizon_seconds,
                            probability_touch: lerp(1.0, item.probability_touch, weight),
                            probability_terminal_cross: item.probability_terminal_cross,
                        })
                        .collect::<Vec<_>>();
                    normalize_barrier_probabilities(&mut probabilities);
                    BarrierChallengerForecast {
                        authority: challenger.authority.clone(),
                        model_version: challenger.model_version.clone(),
                        episode_count: challenger.episode_count,
                        probabilities,
                        touch_time_p25_seconds: challenger
                            .touch_time_p25_seconds
                            .map(|value| value * weight),
                        touch_time_p50_seconds: challenger
                            .touch_time_p50_seconds
                            .map(|value| value * weight),
                        touch_time_p75_seconds: challenger
                            .touch_time_p75_seconds
                            .map(|value| value * weight),
                    }
                }),
            });
        }
        let (lower, upper) = barriers
            .windows(2)
            .find_map(|pair| {
                (normalized_distance >= pair[0].normalized_distance
                    && normalized_distance <= pair[1].normalized_distance)
                    .then_some((pair[0], pair[1]))
            })
            .unwrap_or((last, last));
        let span = upper.normalized_distance - lower.normalized_distance;
        let weight = if span.abs() <= f64::EPSILON {
            0.0
        } else {
            ((normalized_distance - lower.normalized_distance) / span).clamp(0.0, 1.0)
        };
        let mut probabilities = lower
            .probabilities
            .iter()
            .zip(&upper.probabilities)
            .map(|(low, high)| BarrierHorizonProbability {
                horizon_seconds: low.horizon_seconds,
                probability_touch: lerp(low.probability_touch, high.probability_touch, weight),
                probability_terminal_cross: lerp(
                    low.probability_terminal_cross,
                    high.probability_terminal_cross,
                    weight,
                ),
            })
            .collect::<Vec<_>>();
        normalize_barrier_probabilities(&mut probabilities);
        Some(StrikeCrossingForecast {
            strike,
            side,
            normalized_distance,
            probabilities,
            touch_time_p25_seconds: interpolate_optional(
                lower.touch_time_p25_seconds,
                upper.touch_time_p25_seconds,
                weight,
            ),
            touch_time_p50_seconds: interpolate_optional(
                lower.touch_time_p50_seconds,
                upper.touch_time_p50_seconds,
                weight,
            ),
            touch_time_p75_seconds: interpolate_optional(
                lower.touch_time_p75_seconds,
                upper.touch_time_p75_seconds,
                weight,
            ),
            authority: surface.authority.clone(),
            model_version: surface.version.clone(),
            challenger: interpolate_barrier_challenger(
                lower.challenger.as_ref(),
                upper.challenger.as_ref(),
                weight,
            ),
        })
    }
}

/// Adds a bounded, deterministic first-passage baseline to a served forecast. The surface is
/// analytical and intentionally uncalibrated; it supplies trainable labels without claiming a
/// learned market edge.
///
/// # Errors
/// Returns a serialization error if the immutable surface cannot be identity-bound.
pub fn attach_barrier_surface(forecast: &mut TastyCastForecast) -> Result<(), TastyCastError> {
    const DISTANCES: [f64; 6] = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0];
    let reference = forecast
        .horizon(300)
        .or_else(|| forecast.horizons.first())
        .ok_or(TastyCastError::InvalidBarrierSurface)?;
    let reference_volatility = quantile_sigma(&reference.return_quantiles).max(0.000_1);
    let reference_horizon_seconds = reference.horizon_seconds;
    let mut barriers = Vec::with_capacity(DISTANCES.len() * 2);
    for side in [BarrierSide::Upside, BarrierSide::Downside] {
        for distance in DISTANCES {
            let signed = if side == BarrierSide::Upside {
                distance
            } else {
                -distance
            };
            let price = forecast.source_price * (1.0 + signed * reference_volatility);
            if price <= 0.0 {
                continue;
            }
            let barrier_return = (price / forecast.source_price - 1.0).abs();
            let mut probabilities = BARRIER_TIME_GRID_SECONDS
                .iter()
                .filter_map(|seconds| {
                    barrier_probability_at(forecast, *seconds, side, barrier_return)
                })
                .collect::<Vec<_>>();
            probabilities.sort_by_key(|item| item.horizon_seconds);
            let mut prior_touch: f64 = 0.0;
            for probability in &mut probabilities {
                probability.probability_touch = probability
                    .probability_touch
                    .max(prior_touch)
                    .max(probability.probability_terminal_cross)
                    .clamp(0.0, 1.0);
                prior_touch = probability.probability_touch;
            }
            let final_touch = probabilities
                .last()
                .map_or(0.0, |item| item.probability_touch);
            barriers.push(BarrierForecast {
                side,
                price,
                normalized_distance: distance,
                touch_time_p25_seconds: conditional_touch_time(&probabilities, final_touch, 0.25),
                touch_time_p50_seconds: conditional_touch_time(&probabilities, final_touch, 0.50),
                touch_time_p75_seconds: conditional_touch_time(&probabilities, final_touch, 0.75),
                probabilities,
                challenger: None,
                conditional_challenger: None,
                routed_challenger: None,
            });
        }
    }
    // A farther barrier cannot be more likely to be touched than a nearer barrier at the same
    // horizon. Clamp numerical/model inconsistencies into that hard path invariant.
    for side in [BarrierSide::Upside, BarrierSide::Downside] {
        let indexes = barriers
            .iter()
            .enumerate()
            .filter_map(|(index, barrier)| (barrier.side == side).then_some(index))
            .collect::<Vec<_>>();
        for pair in indexes.windows(2) {
            let (left, right) = barriers.split_at_mut(pair[1]);
            let nearer = &left[pair[0]];
            let farther = &mut right[0];
            for (near, far) in nearer.probabilities.iter().zip(&mut farther.probabilities) {
                far.probability_touch = far.probability_touch.min(near.probability_touch);
                far.probability_terminal_cross = far
                    .probability_terminal_cross
                    .min(near.probability_terminal_cross)
                    .min(far.probability_touch);
            }
        }
    }
    for barrier in &mut barriers {
        let final_touch = barrier
            .probabilities
            .last()
            .map_or(0.0, |item| item.probability_touch);
        barrier.touch_time_p25_seconds =
            conditional_touch_time(&barrier.probabilities, final_touch, 0.25);
        barrier.touch_time_p50_seconds =
            conditional_touch_time(&barrier.probabilities, final_touch, 0.50);
        barrier.touch_time_p75_seconds =
            conditional_touch_time(&barrier.probabilities, final_touch, 0.75);
    }
    let surface = BarrierSurface {
        version: BARRIER_SURFACE_VERSION.to_owned(),
        authority: BARRIER_SURFACE_AUTHORITY.to_owned(),
        reference_horizon_seconds,
        reference_volatility,
        barriers,
    };
    let digest = hex::encode(Sha256::digest(canonical_json(&surface)?));
    forecast.forecast_id = PredictionId::derived(&format!(
        "{}/{}/{}",
        forecast.forecast_id, BARRIER_SURFACE_VERSION, digest
    ));
    forecast.barrier_surface = Some(surface);
    Ok(())
}

fn barrier_probability(
    horizon: &HorizonForecast,
    side: BarrierSide,
    barrier_return: f64,
) -> BarrierHorizonProbability {
    let sigma = quantile_sigma(&horizon.return_quantiles).max(1e-8);
    let drift = if side == BarrierSide::Upside {
        horizon.return_quantiles.p50
    } else {
        -horizon.return_quantiles.p50
    };
    let terminal = normal_cdf((drift - barrier_return) / sigma);
    let exponent = (2.0 * drift * barrier_return / sigma.powi(2)).clamp(-50.0, 50.0);
    let touch = (terminal + exponent.exp() * normal_cdf((-drift - barrier_return) / sigma))
        .clamp(terminal, 1.0);
    BarrierHorizonProbability {
        horizon_seconds: horizon.horizon_seconds,
        probability_touch: touch,
        probability_terminal_cross: terminal,
    }
}

fn barrier_probability_at(
    forecast: &TastyCastForecast,
    horizon_seconds: u32,
    side: BarrierSide,
    barrier_return: f64,
) -> Option<BarrierHorizonProbability> {
    if let Some(exact) = forecast.horizon(horizon_seconds) {
        return Some(barrier_probability(exact, side, barrier_return));
    }
    let mut horizons = forecast.horizons.iter().collect::<Vec<_>>();
    horizons.sort_by_key(|horizon| horizon.horizon_seconds);
    let first = *horizons.first()?;
    let last = *horizons.last()?;
    let (drift, sigma) = if horizon_seconds < first.horizon_seconds {
        let ratio = f64::from(horizon_seconds) / f64::from(first.horizon_seconds);
        let signed_drift = if side == BarrierSide::Upside {
            first.return_quantiles.p50
        } else {
            -first.return_quantiles.p50
        };
        (
            signed_drift * ratio,
            quantile_sigma(&first.return_quantiles) * ratio.sqrt(),
        )
    } else if horizon_seconds > last.horizon_seconds {
        return None;
    } else {
        let (lower, upper) = horizons.windows(2).find_map(|pair| {
            (horizon_seconds > pair[0].horizon_seconds && horizon_seconds < pair[1].horizon_seconds)
                .then_some((pair[0], pair[1]))
        })?;
        let weight = f64::from(horizon_seconds - lower.horizon_seconds)
            / f64::from(upper.horizon_seconds - lower.horizon_seconds);
        let lower_drift = if side == BarrierSide::Upside {
            lower.return_quantiles.p50
        } else {
            -lower.return_quantiles.p50
        };
        let upper_drift = if side == BarrierSide::Upside {
            upper.return_quantiles.p50
        } else {
            -upper.return_quantiles.p50
        };
        (
            lerp(lower_drift, upper_drift, weight),
            lerp(
                quantile_sigma(&lower.return_quantiles),
                quantile_sigma(&upper.return_quantiles),
                weight,
            ),
        )
    };
    let sigma = sigma.max(1e-8);
    let terminal = normal_cdf((drift - barrier_return) / sigma);
    let exponent = (2.0 * drift * barrier_return / sigma.powi(2)).clamp(-50.0, 50.0);
    let touch = (terminal + exponent.exp() * normal_cdf((-drift - barrier_return) / sigma))
        .clamp(terminal, 1.0);
    Some(BarrierHorizonProbability {
        horizon_seconds,
        probability_touch: touch,
        probability_terminal_cross: terminal,
    })
}

fn direction_probability_at(
    forecast: &TastyCastForecast,
    horizon_seconds: u32,
    side: BarrierSide,
) -> f64 {
    let mut horizons = forecast.horizons.iter().collect::<Vec<_>>();
    horizons.sort_by_key(|horizon| horizon.horizon_seconds);
    let probability_up = if let Some(exact) = forecast.horizon(horizon_seconds) {
        exact.probability_up
    } else if let Some(first) = horizons
        .first()
        .filter(|first| horizon_seconds < first.horizon_seconds)
    {
        lerp(
            0.5,
            first.probability_up,
            f64::from(horizon_seconds) / f64::from(first.horizon_seconds),
        )
    } else {
        horizons
            .windows(2)
            .find_map(|pair| {
                (horizon_seconds > pair[0].horizon_seconds
                    && horizon_seconds < pair[1].horizon_seconds)
                    .then(|| {
                        let weight = f64::from(horizon_seconds - pair[0].horizon_seconds)
                            / f64::from(pair[1].horizon_seconds - pair[0].horizon_seconds);
                        lerp(pair[0].probability_up, pair[1].probability_up, weight)
                    })
            })
            .unwrap_or_else(|| horizons.last().map_or(0.5, |last| last.probability_up))
    };
    match side {
        BarrierSide::Upside => probability_up,
        BarrierSide::Downside => 1.0 - probability_up,
    }
}

fn quantile_sigma(quantiles: &ReturnQuantiles) -> f64 {
    let outer = (quantiles.p90 - quantiles.p10).abs() / (Z90 - Z10);
    let inner = (quantiles.p75 - quantiles.p25).abs() / (Z75 - Z25);
    outer.max(inner).max(0.0)
}

fn conditional_touch_time(
    probabilities: &[BarrierHorizonProbability],
    final_touch: f64,
    quantile: f64,
) -> Option<f64> {
    if final_touch <= 1e-9 {
        return None;
    }
    let target = final_touch * quantile;
    let mut previous_seconds = 0.0;
    let mut previous_probability = 0.0;
    for item in probabilities {
        if item.probability_touch >= target {
            let delta_probability = item.probability_touch - previous_probability;
            let fraction = if delta_probability <= 1e-9 {
                1.0
            } else {
                ((target - previous_probability) / delta_probability).clamp(0.0, 1.0)
            };
            return Some(lerp(
                previous_seconds,
                f64::from(item.horizon_seconds),
                fraction,
            ));
        }
        previous_seconds = f64::from(item.horizon_seconds);
        previous_probability = item.probability_touch;
    }
    probabilities
        .last()
        .map(|item| f64::from(item.horizon_seconds))
}

fn lerp(left: f64, right: f64, weight: f64) -> f64 {
    left + (right - left) * weight
}

fn interpolate_optional(left: Option<f64>, right: Option<f64>, weight: f64) -> Option<f64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(lerp(left, right, weight)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn normalize_barrier_probabilities(probabilities: &mut [BarrierHorizonProbability]) {
    let mut prior_touch = 0.0_f64;
    for probability in probabilities.iter_mut() {
        let touch = probability
            .probability_touch
            .max(prior_touch)
            .clamp(0.0, 1.0);
        probability.probability_touch = touch;
        probability.probability_terminal_cross = probability
            .probability_terminal_cross
            .clamp(0.0, 1.0)
            .min(touch);
        prior_touch = touch;
    }
}

fn interpolate_barrier_challenger(
    left: Option<&BarrierChallengerForecast>,
    right: Option<&BarrierChallengerForecast>,
    weight: f64,
) -> Option<BarrierChallengerForecast> {
    let (left, right) = (left?, right?);
    if left.authority != right.authority
        || left.model_version != right.model_version
        || left.probabilities.len() != right.probabilities.len()
    {
        return None;
    }
    let mut probabilities = left
        .probabilities
        .iter()
        .zip(&right.probabilities)
        .map(|(near, far)| {
            (near.horizon_seconds == far.horizon_seconds).then_some(BarrierHorizonProbability {
                horizon_seconds: near.horizon_seconds,
                probability_touch: lerp(near.probability_touch, far.probability_touch, weight),
                probability_terminal_cross: lerp(
                    near.probability_terminal_cross,
                    far.probability_terminal_cross,
                    weight,
                ),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    normalize_barrier_probabilities(&mut probabilities);
    Some(BarrierChallengerForecast {
        authority: left.authority.clone(),
        model_version: left.model_version.clone(),
        episode_count: left.episode_count.min(right.episode_count),
        probabilities,
        touch_time_p25_seconds: interpolate_optional(
            left.touch_time_p25_seconds,
            right.touch_time_p25_seconds,
            weight,
        ),
        touch_time_p50_seconds: interpolate_optional(
            left.touch_time_p50_seconds,
            right.touch_time_p50_seconds,
            weight,
        ),
        touch_time_p75_seconds: interpolate_optional(
            left.touch_time_p75_seconds,
            right.touch_time_p75_seconds,
            weight,
        ),
    })
}

/// Attaches a chronologically prior empirical discrete-hazard challenger to the analytical
/// surface. The analytical probabilities remain authoritative; challenger values are shadow-only
/// evidence until an independent compatibility activation qualifies them.
///
/// # Errors
/// Returns an error when the artifact is malformed, future-dated, or trained through the current
/// forecast date.
pub fn attach_barrier_hazard_challenger(
    forecast: &mut TastyCastForecast,
    artifact: &BarrierHazardModelArtifact,
) -> Result<(), TastyCastError> {
    let cutoff = NaiveDate::parse_from_str(&artifact.training_cutoff_date, "%Y-%m-%d")
        .map_err(|_| TastyCastError::InvalidBarrierModel)?;
    if artifact.schema_version != BARRIER_HAZARD_MODEL_SCHEMA_VERSION
        || artifact.status != "SHADOW"
        || artifact.authority != BARRIER_HAZARD_AUTHORITY
        || artifact.model_version != BARRIER_HAZARD_MODEL_VERSION
        || artifact.generated_at > forecast.decision_timestamp
        || cutoff >= forecast.decision_timestamp.date_naive()
        || artifact.evidence_days == 0
        || artifact.raw_episode_count < artifact.effective_training_episode_count
        || artifact.effective_training_episode_count == 0
        || artifact.thinning_policy_version != "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1"
        || artifact.episode_count == 0
        || artifact.source_database_sha256.len() != 64
        || !artifact
            .source_database_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || artifact.bins.is_empty()
        || artifact.bins.iter().any(invalid_hazard_bin)
    {
        return Err(TastyCastError::InvalidBarrierModel);
    }
    let surface = forecast
        .barrier_surface
        .as_mut()
        .ok_or(TastyCastError::InvalidBarrierSurface)?;
    for barrier in &mut surface.barriers {
        let Some(bin) = artifact.bins.iter().find(|bin| {
            bin.side == barrier.side
                && (bin.normalized_distance - barrier.normalized_distance).abs() <= 1e-9
        }) else {
            continue;
        };
        let mut survival = 1.0_f64;
        let mut probabilities = bin
            .intervals
            .iter()
            .map(|interval| {
                survival *= 1.0 - interval.hazard_probability;
                let terminal = barrier
                    .probabilities
                    .iter()
                    .find(|item| item.horizon_seconds == interval.end_seconds)
                    .map_or(0.0, |item| item.probability_terminal_cross);
                BarrierHorizonProbability {
                    horizon_seconds: interval.end_seconds,
                    probability_touch: (1.0 - survival).clamp(0.0, 1.0),
                    probability_terminal_cross: terminal,
                }
            })
            .collect::<Vec<_>>();
        // Empirical touch and the copied analytical terminal come from different models.
        // Keep the learned touch and fold terminal down so the UI contract
        // `P(touch) >= P(terminal cross)` still holds.
        normalize_barrier_probabilities(&mut probabilities);
        let final_touch = probabilities
            .last()
            .map_or(0.0, |item| item.probability_touch);
        barrier.challenger = Some(BarrierChallengerForecast {
            authority: artifact.authority.clone(),
            model_version: artifact.model_version.clone(),
            episode_count: bin.episode_count,
            touch_time_p25_seconds: conditional_touch_time(&probabilities, final_touch, 0.25),
            touch_time_p50_seconds: conditional_touch_time(&probabilities, final_touch, 0.50),
            touch_time_p75_seconds: conditional_touch_time(&probabilities, final_touch, 0.75),
            probabilities,
        });
    }
    let digest = hex::encode(Sha256::digest(canonical_json(artifact)?));
    forecast.forecast_id = PredictionId::derived(&format!(
        "{}/{}/{}",
        forecast.forecast_id, artifact.model_version, digest
    ));
    Ok(())
}

fn invalid_hazard_bin(bin: &BarrierHazardBin) -> bool {
    if bin.episode_count == 0
        || !bin.normalized_distance.is_finite()
        || bin.normalized_distance <= 0.0
        || bin.intervals.is_empty()
    {
        return true;
    }
    let mut prior_end = 0_u32;
    bin.intervals.iter().any(|interval| {
        let invalid = interval.start_seconds != prior_end
            || interval.end_seconds <= interval.start_seconds
            || interval.at_risk == 0
            || interval.events > interval.at_risk
            || !valid_probability(interval.hazard_probability)
            || !valid_probability(interval.confidence_lower)
            || !valid_probability(interval.confidence_upper)
            || interval.confidence_lower > interval.hazard_probability
            || interval.hazard_probability > interval.confidence_upper;
        prior_end = interval.end_seconds;
        invalid
    })
}

const fn valid_probability(value: f64) -> bool {
    value.is_finite() && value >= 0.0 && value <= 1.0
}

/// Attaches a causal context snapshot and binds the forecast identity to its exact contents.
/// Context remains diagnostic/shadow evidence and cannot silently change ensemble weights.
///
/// # Errors
/// Returns an error for future, duplicate, malformed, internally inconsistent, or non-finite
/// context features.
pub fn attach_cross_market_context(
    forecast: &mut TastyCastForecast,
    context: CrossMarketContext,
) -> Result<(), TastyCastError> {
    let mut symbols = std::collections::BTreeSet::new();
    if context.version != CROSS_MARKET_CONTEXT_VERSION
        || context.features.iter().any(|feature| {
            let Ok(symbol) = normalize_symbol(&feature.symbol) else {
                return true;
            };
            let expected_age_ms = u64::try_from(
                forecast
                    .decision_timestamp
                    .signed_duration_since(feature.source_timestamp)
                    .num_milliseconds()
                    .max(0),
            )
            .unwrap_or(u64::MAX);
            !symbols.insert(symbol.clone())
                || symbol != feature.symbol
                || feature.source_timestamp > forecast.decision_timestamp
                || feature.source_age_ms != expected_age_ms
                || !feature.source_price.is_finite()
                || feature.source_price <= 0.0
                || feature
                    .realized_volatility_60_seconds
                    .is_some_and(|value| value < 0.0)
                || feature
                    .return_60_seconds
                    .into_iter()
                    .chain(feature.return_300_seconds)
                    .chain(feature.realized_volatility_60_seconds)
                    .any(|value| !value.is_finite())
        })
    {
        return Err(TastyCastError::InvalidCrossMarketContext);
    }
    let digest = hex::encode(Sha256::digest(canonical_json(&context)?));
    forecast.forecast_id = PredictionId::derived(&format!(
        "{}/{}/{}",
        forecast.forecast_id, context.version, digest
    ));
    forecast.cross_market_context = Some(context);
    Ok(())
}

/// Applies the versioned causal forecast gate before any new trade expression is eligible.
/// This gate does not inspect option prices and therefore cannot choose or justify a strategy.
#[must_use]
pub fn assess_forecast(
    forecast: &TastyCastForecast,
    horizon_seconds: u32,
) -> Option<ForecastAcceptance> {
    const MINIMUM_SCORE: f64 = 0.60;
    let horizon = forecast.horizon(horizon_seconds)?;
    let direction_edge = ((horizon.probability_up - 0.5).abs() * 2.0).clamp(0.0, 1.0);
    let direction_calibrated = direction_is_calibrated(horizon);
    let calibration_reversed_direction = direction_was_reversed(horizon);
    // Conformal state calibrates interval coverage only. It does not calibrate the direction
    // probability, so it must never promote this forecast to `AcceptedCalibrated`. Direction
    // auto-calibration may promote once it has enough matured outcomes.
    let interval_calibration = match horizon.calibration.as_ref() {
        Some(state) if state.status == ConformalStatus::Active => {
            let coverage = state.trailing_served_80_coverage.unwrap_or(0.8);
            (1.0 - (coverage - 0.8).abs() / 0.2).clamp(0.0, 1.0)
        }
        Some(state) => {
            (0.25 + 0.25 * state.sample_size as f64 / state.minimum_samples as f64).clamp(0.25, 0.5)
        }
        None => 0.20,
    };
    let model_consensus = horizon.direction_agreement.clamp(0.0, 1.0);
    let regime_confidence = forecast.regime_confidence.clamp(0.0, 1.0);
    let data_quality = (1.0 - forecast.source_age_ms as f64 / 5_000.0).clamp(0.0, 1.0);
    let overall_score = 0.25 * direction_edge
        + 0.25 * interval_calibration
        + 0.20 * model_consensus
        + 0.15 * regime_confidence
        + 0.15 * data_quality;
    let mut reason_codes = Vec::new();
    if !matches!(
        forecast.quality,
        ForecastQuality::High | ForecastQuality::Medium
    ) {
        reason_codes.push("FORECAST_QUALITY_BELOW_ACCEPTABLE".to_owned());
    }
    if direction_edge < 0.10 {
        reason_codes.push("DIRECTION_EDGE_BELOW_10_PERCENT".to_owned());
    }
    if model_consensus < 0.55 {
        reason_codes.push("MODEL_CONSENSUS_BELOW_55_PERCENT".to_owned());
    }
    if regime_confidence < 0.45 {
        reason_codes.push("REGIME_CONFIDENCE_BELOW_45_PERCENT".to_owned());
    }
    if forecast.source_age_ms > 5_000 {
        reason_codes.push("SOURCE_DATA_OLDER_THAN_5_SECONDS".to_owned());
    }
    if overall_score < MINIMUM_SCORE {
        reason_codes.push("OVERALL_SCORE_BELOW_60_PERCENT".to_owned());
    }
    if calibration_reversed_direction {
        reason_codes.push("DIRECTION_CALIBRATION_REVERSED_SIGNAL".to_owned());
    }
    let disposition = if reason_codes.is_empty() {
        if direction_calibrated {
            reason_codes.push("DIRECTION_CALIBRATED_PRIOR_DAY".to_owned());
            ForecastAcceptanceDisposition::AcceptedCalibrated
        } else {
            if horizon
                .calibration
                .as_ref()
                .is_some_and(|state| state.status == ConformalStatus::Active)
            {
                reason_codes.push("INTERVAL_CALIBRATED_DIRECTION_UNCALIBRATED".to_owned());
            }
            reason_codes.push("ACCEPTED_FOR_SIM_RESEARCH_UNCALIBRATED".to_owned());
            ForecastAcceptanceDisposition::AcceptedUncalibrated
        }
    } else {
        ForecastAcceptanceDisposition::Abstain
    };
    let archetype = forecast_archetype(horizon.probability_up, direction_edge, disposition);
    Some(ForecastAcceptance {
        acceptance_id: format!(
            "forecast-acceptance/{}/{horizon_seconds}/{FORECAST_ACCEPTANCE_POLICY_VERSION}",
            forecast.forecast_id
        ),
        forecast_id: forecast.forecast_id,
        horizon_seconds,
        policy_version: FORECAST_ACCEPTANCE_POLICY_VERSION.to_owned(),
        disposition,
        authority: match disposition {
            ForecastAcceptanceDisposition::Abstain => ForecastAcceptanceAuthority::Abstain,
            ForecastAcceptanceDisposition::AcceptedCalibrated => {
                ForecastAcceptanceAuthority::CalibratedForecastAccepted
            }
            ForecastAcceptanceDisposition::AcceptedUncalibrated => {
                ForecastAcceptanceAuthority::ResearchAcceptedUncalibrated
            }
        },
        research_eligible: disposition != ForecastAcceptanceDisposition::Abstain,
        strike_gate_eligible: false,
        archetype,
        overall_score,
        minimum_score: MINIMUM_SCORE,
        components: ForecastAcceptanceComponents {
            direction_edge,
            calibration: interval_calibration,
            model_consensus,
            regime_confidence,
            data_quality,
        },
        reason_codes,
    })
}

fn direction_was_reversed(horizon: &HorizonForecast) -> bool {
    horizon.raw_probability_up.is_some_and(|raw| {
        (raw - 0.5).abs() > f64::EPSILON
            && (horizon.probability_up - 0.5).abs() > f64::EPSILON
            && (raw - 0.5).is_sign_positive() != (horizon.probability_up - 0.5).is_sign_positive()
    })
}

fn direction_is_calibrated(horizon: &HorizonForecast) -> bool {
    horizon.direction_calibration.as_ref().is_some_and(|state| {
        state.status == ConformalStatus::Active && state.sample_size >= state.minimum_samples
    })
}

fn forecast_archetype(
    probability_up: f64,
    direction_edge: f64,
    disposition: ForecastAcceptanceDisposition,
) -> ForecastArchetype {
    if disposition == ForecastAcceptanceDisposition::Abstain {
        return if direction_edge < 0.10 {
            ForecastArchetype::Neutral
        } else {
            ForecastArchetype::Uncertain
        };
    }
    if probability_up >= 0.70 {
        ForecastArchetype::StrongBullish
    } else if probability_up >= 0.55 {
        ForecastArchetype::ModerateBullish
    } else if probability_up <= 0.30 {
        ForecastArchetype::StrongBearish
    } else if probability_up <= 0.45 {
        ForecastArchetype::ModerateBearish
    } else {
        ForecastArchetype::Neutral
    }
}

/// Produces one immutable, causal ensemble forecast at `decision_timestamp`.
///
/// # Errors
/// Returns an error for invalid configuration, insufficient/future/non-finite data, or stale data.
#[allow(clippy::too_many_lines)]
pub fn forecast_at(
    config: &TastyCastConfig,
    symbol: &str,
    samples: &[PriceSample],
    decision_timestamp: DateTime<Utc>,
) -> Result<TastyCastForecast, TastyCastError> {
    forecast_at_with_skill(config, symbol, samples, decision_timestamp, None)
}

/// Same as [`forecast_at`], blending causal model skill into member weights when enough
/// matured outcomes exist. Skill may only use outcomes strictly older than `decision_timestamp`.
///
/// # Errors
/// Returns an error for invalid configuration, insufficient/future/non-finite data, or stale data.
#[allow(clippy::too_many_lines)]
pub fn forecast_at_with_skill(
    config: &TastyCastConfig,
    symbol: &str,
    samples: &[PriceSample],
    decision_timestamp: DateTime<Utc>,
    skill: Option<&AdaptiveModelSkill>,
) -> Result<TastyCastForecast, TastyCastError> {
    config.validate()?;
    let symbol = normalize_symbol(symbol)?;
    let causal = samples
        .iter()
        .filter(|sample| sample.timestamp <= decision_timestamp)
        .filter(|sample| {
            decision_timestamp
                .signed_duration_since(sample.timestamp)
                .num_seconds()
                <= i64::from(config.lookback_seconds)
        })
        .collect::<Vec<_>>();
    if causal.len() < config.minimum_samples {
        return Err(TastyCastError::InsufficientSamples);
    }
    if causal
        .windows(2)
        .any(|pair| pair[0].timestamp > pair[1].timestamp)
        || causal
            .iter()
            .any(|sample| !sample.price.is_finite() || sample.price <= 0.0)
    {
        return Err(TastyCastError::InvalidSamples);
    }
    let latest = causal.last().ok_or(TastyCastError::InsufficientSamples)?;
    let source_age_ms = u64::try_from(
        decision_timestamp
            .signed_duration_since(latest.timestamp)
            .num_milliseconds()
            .max(0),
    )
    .unwrap_or(u64::MAX);
    if source_age_ms > u64::from(config.maximum_sample_age_seconds) * 1_000 {
        return Err(TastyCastError::StaleSamples);
    }
    let returns = causal
        .windows(2)
        .filter_map(|pair| {
            let value = pair[1].price / pair[0].price - 1.0;
            value.is_finite().then_some(value)
        })
        .collect::<Vec<_>>();
    if returns.len() < 2 {
        return Err(TastyCastError::InsufficientSamples);
    }
    let config_hash = config.config_hash()?;
    let (regime, regime_confidence) = classify_regime(&returns);
    let source_price = latest.price;
    let horizons = config
        .horizons_seconds
        .iter()
        .map(|horizon| {
            ensemble_horizon(
                config,
                regime,
                &causal,
                &returns,
                source_price,
                *horizon,
                skill,
            )
        })
        .collect::<Vec<_>>();
    let mean_agreement = average(horizons.iter().map(|item| item.direction_agreement));
    let quality_horizon = horizons
        .iter()
        .find(|item| item.horizon_seconds == TRADE_QUALITY_HORIZON_SECONDS)
        .or(horizons.first());
    let trade_agreement = quality_horizon.map_or(mean_agreement, |item| item.direction_agreement);
    let active_members = horizons.first().map_or(0, |item| {
        item.members
            .iter()
            .filter(|member| member.status == ModelStatus::Active)
            .count()
    });
    let directional_voters =
        quality_horizon.map_or(0, |item| directional_voter_count(&item.members));
    let after_hours_chop =
        !is_us_equity_regular_hours(decision_timestamp) && regime == MarketRegime::Chop;
    let (quality, quality_reason) = if active_members < 4 {
        (ForecastQuality::Abstain, "INSUFFICIENT_ACTIVE_MODELS")
    } else if after_hours_chop {
        (ForecastQuality::Low, "AFTER_HOURS_CHOP")
    } else if source_age_ms > 5_000 || trade_agreement < 0.55 || regime_confidence < 0.45 {
        (ForecastQuality::Low, "LOW_ENSEMBLE_OR_REGIME_CONFIDENCE")
    } else if trade_agreement >= 0.78
        && regime_confidence >= 0.65
        && causal.len() >= 30
        && directional_voters >= 3
    {
        (ForecastQuality::High, "STRONG_CAUSAL_MODEL_AGREEMENT")
    } else {
        (ForecastQuality::Medium, "ADEQUATE_CAUSAL_MODEL_AGREEMENT")
    };
    let identity = format!(
        "{symbol}/{decision_timestamp}/{}/{}/{}",
        latest.snapshot_id, config.ensemble_version, config_hash.0
    );
    Ok(TastyCastForecast {
        forecast_id: PredictionId::derived(&identity),
        symbol,
        decision_timestamp,
        source_snapshot_id: latest.snapshot_id,
        source_price_timestamp: latest.timestamp,
        source_price,
        source_sample_count: causal.len(),
        source_age_ms,
        regime,
        regime_confidence,
        quality,
        quality_reason: quality_reason.to_owned(),
        ensemble_version: config.ensemble_version.clone(),
        weight_policy_version: config.weight_policy_version.clone(),
        calibration_version: config.calibration_version.clone(),
        calibration_snapshot_id: None,
        direction_calibration_version: None,
        direction_calibration_snapshot_id: None,
        cross_market_context: None,
        market_state: None,
        uncertainty_state: None,
        sim_learning: None,
        competing_risks: Vec::new(),
        joint_price_iv: Vec::new(),
        path_challengers: Vec::new(),
        barrier_surface: None,
        config_hash,
        horizons,
    })
}

#[allow(clippy::too_many_lines)]
fn ensemble_horizon(
    config: &TastyCastConfig,
    regime: MarketRegime,
    samples: &[&PriceSample],
    returns: &[f64],
    source_price: f64,
    horizon_seconds: u32,
    skill: Option<&AdaptiveModelSkill>,
) -> HorizonForecast {
    let elapsed_seconds = samples
        .last()
        .and_then(|last| {
            samples.first().map(|first| {
                last.timestamp
                    .signed_duration_since(first.timestamp)
                    .num_seconds()
            })
        })
        .unwrap_or(1)
        .max(1) as f64;
    let lookback_return = samples.last().map_or(source_price, |sample| sample.price)
        / samples.first().map_or(source_price, |sample| sample.price)
        - 1.0;
    let scale = f64::from(horizon_seconds) / elapsed_seconds;
    let realized_sigma = standard_deviation(returns)
        * (f64::from(horizon_seconds) / average_sample_seconds(samples)).sqrt();
    let sigma = realized_sigma
        .max(config.probability_scale_return * f64::from(horizon_seconds).sqrt() / 10.0);
    let recent = returns.iter().rev().take(12).copied().collect::<Vec<_>>();
    let recent_mean = average(recent.iter().copied());
    let regression = regression_return(samples, horizon_seconds);
    let state = state_space_return(returns, horizon_seconds, average_sample_seconds(samples));
    let sample_seconds = average_sample_seconds(samples);
    let estimates = [
        (ForecastModel::Prior, 0.0),
        (
            ForecastModel::Momentum,
            (lookback_return * scale).clamp(-0.08, 0.08),
        ),
        (
            ForecastModel::MeanReversion,
            (-0.38 * lookback_return * scale).clamp(-0.08, 0.08),
        ),
        (ForecastModel::StateSpace, state.clamp(-0.08, 0.08)),
        (
            ForecastModel::Logistic,
            (recent_mean * f64::from(horizon_seconds) / sample_seconds * 0.65).clamp(-0.08, 0.08),
        ),
        (
            ForecastModel::ReturnRegression,
            regression.clamp(-0.08, 0.08),
        ),
        (
            ForecastModel::GradientBoosted,
            causal_stump_boost_return(returns, horizon_seconds, sample_seconds).clamp(-0.08, 0.08),
        ),
        (
            ForecastModel::Temporal,
            holt_temporal_return(samples, horizon_seconds, sample_seconds).clamp(-0.08, 0.08),
        ),
    ];
    let raw_weights = skill.map_or_else(
        || regime_weights(regime),
        |state| state.blended_weights(horizon_seconds, regime),
    );
    let total_weight = raw_weights.iter().copied().sum::<f64>().max(f64::EPSILON);
    let members = estimates
        .iter()
        .enumerate()
        .map(|(index, (model, expected))| EnsembleMember {
            model: *model,
            model_version: model.version().to_owned(),
            status: ModelStatus::Active,
            reason: None,
            probability_up: Some(normal_cdf(*expected / sigma.max(1e-9))),
            expected_return: Some(*expected),
            return_sigma: Some(sigma),
            weight: raw_weights[index] / total_weight,
        })
        .collect::<Vec<_>>();
    let expected_return = members
        .iter()
        .map(|member| member.weight * member.expected_return.unwrap_or(0.0))
        .sum::<f64>();
    let mixture_variance = members
        .iter()
        .filter(|member| member.status == ModelStatus::Active)
        .map(|member| {
            let mean = member.expected_return.unwrap_or(0.0);
            member.weight * (sigma.mul_add(sigma, (mean - expected_return).powi(2)))
        })
        .sum::<f64>();
    let mixture_sigma = mixture_variance.sqrt().max(1e-9);
    let probability_up = normal_cdf(expected_return / mixture_sigma);
    let return_quantiles = ReturnQuantiles {
        p10: Z10.mul_add(mixture_sigma, expected_return),
        p25: Z25.mul_add(mixture_sigma, expected_return),
        p50: expected_return,
        p75: Z75.mul_add(mixture_sigma, expected_return),
        p90: Z90.mul_add(mixture_sigma, expected_return),
    };
    let price_quantiles = price_quantiles(source_price, &return_quantiles);
    let vote_epsilon = (0.20 * sigma).max(1e-6);
    let direction_agreement = weighted_direction_agreement(&members, expected_return, vote_epsilon);
    let forecast_dispersion = standard_deviation(
        &members
            .iter()
            .filter_map(|member| member.expected_return)
            .collect::<Vec<_>>(),
    );
    HorizonForecast {
        horizon_seconds,
        probability_up,
        expected_return,
        expected_price: source_price * (1.0 + expected_return),
        return_quantiles,
        price_quantiles,
        raw_return_quantiles: None,
        raw_price_quantiles: None,
        calibration: None,
        raw_probability_up: None,
        direction_calibration: None,
        direction_agreement,
        forecast_dispersion,
        path: build_path(
            source_price,
            expected_return,
            mixture_sigma,
            horizon_seconds,
        ),
        members,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConformalObservation {
    absolute_error: f64,
    raw_coverage: IntervalCoverage,
    served_coverage: IntervalCoverage,
}

/// Bounded online conformal state. Observations may be added only after their forecast horizon has
/// elapsed; applying this state to a later forecast is therefore causal by construction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveConformalCalibrator {
    pub version: String,
    pub minimum_samples: usize,
    pub maximum_samples_per_horizon: usize,
    buckets: BTreeMap<u32, VecDeque<ConformalObservation>>,
}

impl AdaptiveConformalCalibrator {
    /// Creates a bounded calibrator.
    ///
    /// # Errors
    /// Returns an error for an empty version or unsafe sample bounds.
    pub fn new(
        version: impl Into<String>,
        minimum_samples: usize,
        maximum_samples_per_horizon: usize,
    ) -> Result<Self, TastyCastError> {
        let value = Self {
            version: version.into(),
            minimum_samples,
            maximum_samples_per_horizon,
            buckets: BTreeMap::new(),
        };
        value.validate()?;
        Ok(value)
    }

    /// Validates persisted calibration state before it is trusted.
    ///
    /// # Errors
    /// Returns an error when bounds, observations, or coverage flags are invalid.
    pub fn validate(&self) -> Result<(), TastyCastError> {
        if self.version.trim().is_empty()
            || self.minimum_samples < 10
            || self.maximum_samples_per_horizon < self.minimum_samples
            || self.maximum_samples_per_horizon > 10_000
            || self.buckets.iter().any(|(horizon, observations)| {
                *horizon == 0
                    || observations.len() > self.maximum_samples_per_horizon
                    || observations
                        .iter()
                        .any(|item| !item.absolute_error.is_finite() || item.absolute_error < 0.0)
            })
        {
            return Err(TastyCastError::InvalidCalibrationState);
        }
        Ok(())
    }

    #[must_use]
    pub fn total_observations(&self) -> usize {
        self.buckets.values().map(VecDeque::len).sum()
    }

    /// Adds one matured result. The forecast's preserved raw bands and actually served bands are
    /// recorded separately so calibration cannot disguise model undercoverage.
    ///
    /// # Errors
    /// Returns an error for a non-finite result or invalid persisted state.
    pub fn observe(
        &mut self,
        forecast: &HorizonForecast,
        realized_return: f64,
    ) -> Result<(), TastyCastError> {
        let raw = forecast
            .raw_return_quantiles
            .as_ref()
            .unwrap_or(&forecast.return_quantiles);
        self.observe_quantiles(
            forecast.horizon_seconds,
            raw,
            &forecast.return_quantiles,
            realized_return,
        )
    }

    /// Restores one matured compact learning observation without requiring the original path or
    /// model-member payload. This is used only by the verified learning compiler when rebuilding
    /// bounded cross-session calibration state from retained causal evidence.
    ///
    /// # Errors
    /// Returns an error for invalid state, horizon, quantiles, or realized return.
    pub fn observe_quantiles(
        &mut self,
        horizon_seconds: u32,
        raw: &ReturnQuantiles,
        served: &ReturnQuantiles,
        realized_return: f64,
    ) -> Result<(), TastyCastError> {
        self.validate()?;
        if horizon_seconds == 0
            || !realized_return.is_finite()
            || [raw.p10, raw.p25, raw.p50, raw.p75, raw.p90]
                .into_iter()
                .chain([served.p10, served.p25, served.p50, served.p75, served.p90])
                .any(|value| !value.is_finite())
        {
            return Err(TastyCastError::InvalidCalibrationObservation);
        }
        let observation = ConformalObservation {
            absolute_error: (realized_return - raw.p50).abs(),
            raw_coverage: interval_coverage(raw, realized_return),
            served_coverage: interval_coverage(served, realized_return),
        };
        let bucket = self.buckets.entry(horizon_seconds).or_default();
        bucket.push_back(observation);
        while bucket.len() > self.maximum_samples_per_horizon {
            bucket.pop_front();
        }
        Ok(())
    }

    /// Applies only previously matured outcomes to every horizon, preserving the raw ensemble
    /// bands and binding the new forecast identity to the exact calibration-state digest.
    ///
    /// # Errors
    /// Returns an error when calibration state cannot be validated or hashed canonically.
    pub fn apply(&self, forecast: &mut TastyCastForecast) -> Result<(), TastyCastError> {
        self.validate()?;
        let snapshot_id = hex::encode(Sha256::digest(canonical_json(self)?));
        for horizon in &mut forecast.horizons {
            let raw_returns = horizon.return_quantiles.clone();
            let raw_prices = horizon.price_quantiles.clone();
            let observations = self.buckets.get(&horizon.horizon_seconds);
            let sample_size = observations.map_or(0, VecDeque::len);
            let active = sample_size >= self.minimum_samples;
            let (width_50, width_80) = if active {
                let errors = observations
                    .into_iter()
                    .flatten()
                    .map(|item| item.absolute_error)
                    .collect::<Vec<_>>();
                let width_50 = empirical_quantile(&errors, 1, 2);
                let width_80 = empirical_quantile(&errors, 4, 5).max(width_50);
                (Some(width_50), Some(width_80))
            } else {
                (None, None)
            };
            if let (Some(width_50), Some(width_80)) = (width_50, width_80) {
                let median = raw_returns.p50;
                horizon.return_quantiles = ReturnQuantiles {
                    p10: median - width_80,
                    p25: median - width_50,
                    p50: median,
                    p75: median + width_50,
                    p90: median + width_80,
                };
                horizon.price_quantiles =
                    price_quantiles(forecast.source_price, &horizon.return_quantiles);
                horizon.path = build_path_from_quantiles(
                    forecast.source_price,
                    horizon.horizon_seconds,
                    &horizon.return_quantiles,
                );
            }
            horizon.raw_return_quantiles = Some(raw_returns);
            horizon.raw_price_quantiles = Some(raw_prices);
            horizon.calibration = Some(calibration_view(
                &self.version,
                self.minimum_samples,
                observations,
                width_50,
                width_80,
            ));
        }
        forecast.calibration_version.clone_from(&self.version);
        forecast.calibration_snapshot_id = Some(snapshot_id.clone());
        forecast.forecast_id = PredictionId::derived(&format!(
            "{}/{}/{}",
            forecast.forecast_id, self.version, snapshot_id
        ));
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DirectionObservation {
    probability_up: f64,
    realized_up: bool,
}

/// Bounded direction-probability calibrator. Production state is compiled from matured prior-day
/// evidence; applying that frozen state to a later forecast is causal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveDirectionCalibrator {
    pub version: String,
    pub minimum_samples: usize,
    pub maximum_samples_per_horizon: usize,
    buckets: BTreeMap<u32, VecDeque<DirectionObservation>>,
}

impl AdaptiveDirectionCalibrator {
    /// Creates a bounded direction calibrator.
    ///
    /// # Errors
    /// Returns an error for an empty version or unsafe sample bounds.
    pub fn new(
        version: impl Into<String>,
        minimum_samples: usize,
        maximum_samples_per_horizon: usize,
    ) -> Result<Self, TastyCastError> {
        let value = Self {
            version: version.into(),
            minimum_samples,
            maximum_samples_per_horizon,
            buckets: BTreeMap::new(),
        };
        value.validate()?;
        Ok(value)
    }

    /// Validates persisted direction-calibration state before it is trusted.
    ///
    /// # Errors
    /// Returns an error when bounds or observations are invalid.
    pub fn validate(&self) -> Result<(), TastyCastError> {
        if self.version.trim().is_empty()
            || self.minimum_samples < 10
            || self.maximum_samples_per_horizon < self.minimum_samples
            || self.maximum_samples_per_horizon > 10_000
            || self.buckets.iter().any(|(horizon, observations)| {
                *horizon == 0
                    || observations.len() > self.maximum_samples_per_horizon
                    || observations.iter().any(|item| {
                        !item.probability_up.is_finite()
                            || !(0.0..=1.0).contains(&item.probability_up)
                    })
            })
        {
            return Err(TastyCastError::InvalidCalibrationState);
        }
        Ok(())
    }

    /// Records one matured direction outcome from the raw (pre-map) probability.
    ///
    /// # Errors
    /// Returns an error for a non-finite result or invalid persisted state.
    pub fn observe(
        &mut self,
        forecast: &HorizonForecast,
        realized_return: f64,
    ) -> Result<(), TastyCastError> {
        self.observe_probability(
            forecast.horizon_seconds,
            forecast
                .raw_probability_up
                .unwrap_or(forecast.probability_up),
            realized_return,
        )
    }

    /// Records one matured direction outcome without a full horizon struct.
    ///
    /// # Errors
    /// Returns an error for a non-finite result or invalid persisted state.
    pub fn observe_probability(
        &mut self,
        horizon_seconds: u32,
        probability_up: f64,
        realized_return: f64,
    ) -> Result<(), TastyCastError> {
        self.validate()?;
        if horizon_seconds == 0
            || !realized_return.is_finite()
            || !probability_up.is_finite()
            || !(0.0..=1.0).contains(&probability_up)
        {
            return Err(TastyCastError::InvalidCalibrationObservation);
        }
        let observation = DirectionObservation {
            probability_up,
            realized_up: realized_return > 0.0,
        };
        let bucket = self.buckets.entry(horizon_seconds).or_default();
        bucket.push_back(observation);
        while bucket.len() > self.maximum_samples_per_horizon {
            bucket.pop_front();
        }
        Ok(())
    }

    #[must_use]
    pub fn sample_size(&self, horizon_seconds: u32) -> usize {
        self.buckets.get(&horizon_seconds).map_or(0, VecDeque::len)
    }

    /// Maps served P(up) from previously matured outcomes. Ensemble members stay raw.
    ///
    /// # Errors
    /// Returns an error when calibration state cannot be validated or hashed.
    pub fn apply(&self, forecast: &mut TastyCastForecast) -> Result<(), TastyCastError> {
        self.validate()?;
        let snapshot_id = hex::encode(Sha256::digest(canonical_json(self)?));
        for horizon in &mut forecast.horizons {
            if horizon.raw_probability_up.is_none() {
                horizon.raw_probability_up = Some(horizon.probability_up);
            }
            let observations = self.buckets.get(&horizon.horizon_seconds);
            let sample_size = observations.map_or(0, VecDeque::len);
            let mapped = observations.and_then(|values| {
                calibrated_direction_probability(values, horizon.probability_up)
            });
            let active = sample_size >= self.minimum_samples
                && mapped.is_some_and(|(_, bin_samples)| bin_samples >= self.minimum_samples);
            if let Some((calibrated, _)) = mapped.filter(|_| active) {
                horizon.probability_up = calibrated;
            }
            horizon.direction_calibration = Some(DirectionHorizonCalibration {
                version: self.version.clone(),
                status: if active {
                    ConformalStatus::Active
                } else {
                    ConformalStatus::Warming
                },
                sample_size,
                minimum_samples: self.minimum_samples,
                brier_score: observations.and_then(direction_brier),
                reliability_error: observations.and_then(direction_reliability_error),
            });
        }
        forecast.direction_calibration_version = Some(self.version.clone());
        forecast.direction_calibration_snapshot_id = Some(snapshot_id.clone());
        forecast.forecast_id = PredictionId::derived(&format!(
            "{}/{}/{}",
            forecast.forecast_id, self.version, snapshot_id
        ));
        Ok(())
    }
}

pub const MODEL_SKILL_VERSION: &str = "TASTYCAST_MODEL_SKILL_V1";
const MODEL_SKILL_BLEND: f64 = 0.70;

/// Trailing per-model Brier scores. Observations are matured outcomes only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveModelSkill {
    pub version: String,
    pub minimum_samples: usize,
    pub maximum_samples_per_key: usize,
    buckets: BTreeMap<String, VecDeque<f64>>,
}

impl AdaptiveModelSkill {
    /// Creates empty causal model-skill state.
    ///
    /// # Errors
    /// Returns an error for empty version or unsafe bounds.
    pub fn new(
        version: impl Into<String>,
        minimum_samples: usize,
        maximum_samples_per_key: usize,
    ) -> Result<Self, TastyCastError> {
        let value = Self {
            version: version.into(),
            minimum_samples,
            maximum_samples_per_key,
            buckets: BTreeMap::new(),
        };
        value.validate()?;
        Ok(value)
    }

    /// Validates persisted skill state.
    ///
    /// # Errors
    /// Returns an error when bounds or observations are invalid.
    pub fn validate(&self) -> Result<(), TastyCastError> {
        if self.version.trim().is_empty()
            || self.minimum_samples < 10
            || self.maximum_samples_per_key < self.minimum_samples
            || self.maximum_samples_per_key > 10_000
            || self.buckets.values().any(|values| {
                values.len() > self.maximum_samples_per_key
                    || values.iter().any(|value| !value.is_finite())
            })
        {
            return Err(TastyCastError::InvalidCalibrationState);
        }
        Ok(())
    }

    /// Records one matured Brier score per active member.
    ///
    /// # Errors
    /// Returns an error for invalid state or a non-finite realized return.
    pub fn observe(
        &mut self,
        horizon: &HorizonForecast,
        realized_return: f64,
    ) -> Result<(), TastyCastError> {
        self.validate()?;
        if horizon.horizon_seconds == 0 || !realized_return.is_finite() {
            return Err(TastyCastError::InvalidCalibrationObservation);
        }
        let actual = if realized_return > 0.0 { 1.0 } else { 0.0 };
        for member in &horizon.members {
            if member.status != ModelStatus::Active {
                continue;
            }
            let Some(probability) = member.probability_up else {
                continue;
            };
            if !probability.is_finite() {
                continue;
            }
            let brier = (probability.clamp(1e-9, 1.0 - 1e-9) - actual).powi(2);
            let key = skill_key(horizon.horizon_seconds, member.model);
            let bucket = self.buckets.entry(key).or_default();
            bucket.push_back(brier);
            while bucket.len() > self.maximum_samples_per_key {
                bucket.pop_front();
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn blended_weights(&self, horizon_seconds: u32, regime: MarketRegime) -> [f64; 8] {
        let regime_w = regime_weights(regime);
        let models = [
            ForecastModel::Prior,
            ForecastModel::Momentum,
            ForecastModel::MeanReversion,
            ForecastModel::StateSpace,
            ForecastModel::Logistic,
            ForecastModel::ReturnRegression,
            ForecastModel::GradientBoosted,
            ForecastModel::Temporal,
        ];
        let mut skill_w = [0.0; 8];
        let mut ready = true;
        for (index, model) in models.iter().enumerate() {
            let bucket = self.buckets.get(&skill_key(horizon_seconds, *model));
            let n = bucket.map_or(0, VecDeque::len);
            if n < self.minimum_samples {
                ready = false;
                break;
            }
            let Some(values) = bucket else {
                ready = false;
                break;
            };
            let mean_brier = average(values.iter().copied()).clamp(1e-4, 1.0);
            skill_w[index] = (1.0 / mean_brier).max(0.0);
        }
        if !ready {
            return regime_w;
        }
        let skill_sum = skill_w.iter().copied().sum::<f64>().max(f64::EPSILON);
        let mut blended = [0.0; 8];
        let mut total = 0.0;
        for index in 0..8 {
            blended[index] = (1.0 - MODEL_SKILL_BLEND) * regime_w[index]
                + MODEL_SKILL_BLEND * (skill_w[index] / skill_sum);
            total += blended[index];
        }
        if total <= f64::EPSILON {
            return regime_w;
        }
        for weight in &mut blended {
            *weight /= total;
        }
        blended
    }
}

fn skill_key(horizon_seconds: u32, model: ForecastModel) -> String {
    format!("{horizon_seconds}/{}", model.version())
}

const DIRECTION_CALIBRATION_EDGES: [f64; 6] = [0.0, 0.45, 0.50, 0.55, 0.65, 1.000_000_1];

fn calibrated_direction_probability(
    observations: &VecDeque<DirectionObservation>,
    probability_up: f64,
) -> Option<(f64, usize)> {
    let mut counts = [(0_u32, 0_u32); 5];
    for item in observations {
        if let Some(index) = direction_bin(item.probability_up) {
            counts[index].1 = counts[index].1.saturating_add(1);
            if item.realized_up {
                counts[index].0 = counts[index].0.saturating_add(1);
            }
        }
    }
    let index = direction_bin(probability_up)?;
    let mut blocks = Vec::<(usize, usize, f64, f64)>::new();
    for (bin, (wins, n)) in counts.iter().copied().enumerate() {
        if n == 0 {
            continue;
        }
        blocks.push((bin, bin, f64::from(wins) + 1.0, f64::from(n) + 2.0));
        while blocks.len() >= 2 {
            let right = blocks[blocks.len() - 1];
            let left = blocks[blocks.len() - 2];
            if left.2 / left.3 <= right.2 / right.3 {
                break;
            }
            let _ = blocks.pop();
            let _ = blocks.pop();
            blocks.push((left.0, right.1, left.2 + right.2, left.3 + right.3));
        }
    }
    let calibrated = blocks
        .iter()
        .find(|block| block.0 <= index && index <= block.1)
        .map(|block| (block.2 / block.3).clamp(0.02, 0.98))?;
    Some((calibrated, counts[index].1 as usize))
}

fn direction_bin(probability_up: f64) -> Option<usize> {
    DIRECTION_CALIBRATION_EDGES
        .windows(2)
        .position(|edges| probability_up >= edges[0] && probability_up < edges[1])
}

fn direction_brier(observations: &VecDeque<DirectionObservation>) -> Option<f64> {
    if observations.is_empty() {
        return None;
    }
    let total = observations
        .iter()
        .map(|item| {
            let outcome = if item.realized_up { 1.0 } else { 0.0 };
            (item.probability_up - outcome).powi(2)
        })
        .sum::<f64>();
    Some(total / observations.len() as f64)
}

fn direction_reliability_error(observations: &VecDeque<DirectionObservation>) -> Option<f64> {
    if observations.is_empty() {
        return None;
    }
    let mut counts = [(0_u32, 0_u32, 0.0); 5];
    for item in observations {
        if let Some(index) = direction_bin(item.probability_up) {
            counts[index].1 = counts[index].1.saturating_add(1);
            counts[index].2 += item.probability_up;
            if item.realized_up {
                counts[index].0 = counts[index].0.saturating_add(1);
            }
        }
    }
    let n = observations.len() as f64;
    let error = counts
        .into_iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(wins, count, sum_p)| {
            let count = f64::from(count);
            let observed = f64::from(wins) / count;
            let forecast = sum_p / count;
            (count / n) * (forecast - observed).abs()
        })
        .sum::<f64>();
    Some(error)
}

fn calibration_view(
    version: &str,
    minimum_samples: usize,
    observations: Option<&VecDeque<ConformalObservation>>,
    width_50: Option<f64>,
    width_80: Option<f64>,
) -> ConformalHorizonCalibration {
    let sample_size = observations.map_or(0, VecDeque::len);
    ConformalHorizonCalibration {
        version: version.to_owned(),
        status: if sample_size >= minimum_samples {
            ConformalStatus::Active
        } else {
            ConformalStatus::Warming
        },
        sample_size,
        minimum_samples,
        trailing_raw_80_coverage: coverage(observations, |item| item.raw_coverage.p10_p90_covered),
        trailing_served_80_coverage: coverage(observations, |item| {
            item.served_coverage.p10_p90_covered
        }),
        trailing_raw_50_coverage: coverage(observations, |item| item.raw_coverage.p25_p75_covered),
        trailing_served_50_coverage: coverage(observations, |item| {
            item.served_coverage.p25_p75_covered
        }),
        calibrated_80_half_width: width_80,
        calibrated_50_half_width: width_50,
    }
}

fn coverage(
    observations: Option<&VecDeque<ConformalObservation>>,
    predicate: impl Fn(&ConformalObservation) -> bool,
) -> Option<f64> {
    let observations = observations.filter(|values| !values.is_empty())?;
    Some(
        observations.iter().filter(|item| predicate(item)).count() as f64
            / observations.len() as f64,
    )
}

fn contains(low: f64, high: f64, value: f64) -> bool {
    value >= low && value <= high
}

fn interval_coverage(quantiles: &ReturnQuantiles, value: f64) -> IntervalCoverage {
    IntervalCoverage {
        p10_p90_covered: contains(quantiles.p10, quantiles.p90, value),
        p25_p75_covered: contains(quantiles.p25, quantiles.p75, value),
    }
}

fn empirical_quantile(values: &[f64], numerator: usize, denominator: usize) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    // Split-conformal finite-sample correction: ceil((n + 1) * target coverage).
    let rank = (numerator * ordered.len().saturating_add(1)).div_ceil(denominator);
    ordered[rank.saturating_sub(1).min(ordered.len().saturating_sub(1))]
}

fn build_path_from_quantiles(
    price: f64,
    horizon_seconds: u32,
    terminal: &ReturnQuantiles,
) -> Vec<ForecastPathPoint> {
    (0..=5)
        .map(|step| {
            let fraction = f64::from(step) / 5.0;
            let root = fraction.sqrt();
            let median = terminal.p50 * fraction;
            let local = ReturnQuantiles {
                p10: (terminal.p10 - terminal.p50).mul_add(root, median),
                p25: (terminal.p25 - terminal.p50).mul_add(root, median),
                p50: median,
                p75: (terminal.p75 - terminal.p50).mul_add(root, median),
                p90: (terminal.p90 - terminal.p50).mul_add(root, median),
            };
            let prices = price_quantiles(price, &local);
            ForecastPathPoint {
                minute: f64::from(horizon_seconds) * fraction / 60.0,
                price: prices.p50,
                p10: prices.p10,
                p25: prices.p25,
                p50: prices.p50,
                p75: prices.p75,
                p90: prices.p90,
            }
        })
        .collect()
}

fn build_path(price: f64, mean: f64, sigma: f64, horizon_seconds: u32) -> Vec<ForecastPathPoint> {
    (0..=5)
        .map(|step| {
            let fraction = f64::from(step) / 5.0;
            let local_mean = mean * fraction;
            let local_sigma = sigma * fraction.sqrt();
            let quantiles = ReturnQuantiles {
                p10: Z10.mul_add(local_sigma, local_mean),
                p25: Z25.mul_add(local_sigma, local_mean),
                p50: local_mean,
                p75: Z75.mul_add(local_sigma, local_mean),
                p90: Z90.mul_add(local_sigma, local_mean),
            };
            let prices = price_quantiles(price, &quantiles);
            ForecastPathPoint {
                minute: f64::from(horizon_seconds) * fraction / 60.0,
                price: prices.p50,
                p10: prices.p10,
                p25: prices.p25,
                p50: prices.p50,
                p75: prices.p75,
                p90: prices.p90,
            }
        })
        .collect()
}

fn price_quantiles(price: f64, quantiles: &ReturnQuantiles) -> PriceQuantiles {
    PriceQuantiles {
        p10: price * (1.0 + quantiles.p10),
        p25: price * (1.0 + quantiles.p25),
        p50: price * (1.0 + quantiles.p50),
        p75: price * (1.0 + quantiles.p75),
        p90: price * (1.0 + quantiles.p90),
    }
}

fn classify_regime(returns: &[f64]) -> (MarketRegime, f64) {
    let mean = average(returns.iter().copied());
    let sigma = standard_deviation(returns).max(1e-9);
    let shock = returns.iter().map(|value| value.abs()).fold(0.0, f64::max);
    let same_sign = returns
        .iter()
        .filter(|value| value.signum() == mean.signum())
        .count() as f64
        / returns.len() as f64;
    let signal = (mean.abs() / sigma).min(1.0);
    if shock > sigma * 4.5 && shock > 0.002 {
        (
            MarketRegime::EventShock,
            (shock / (sigma * 8.0)).clamp(0.5, 0.98),
        )
    } else if same_sign > 0.68 && mean > 0.0 {
        (
            MarketRegime::TrendUp,
            f64::midpoint(same_sign, signal).clamp(0.5, 0.98),
        )
    } else if same_sign > 0.68 && mean < 0.0 {
        (
            MarketRegime::TrendDown,
            f64::midpoint(same_sign, signal).clamp(0.5, 0.98),
        )
    } else if sigma > 0.002 {
        (
            MarketRegime::HighVolatility,
            (sigma / 0.01).clamp(0.5, 0.95),
        )
    } else if sigma < 0.000_15 {
        (
            MarketRegime::LowVolatility,
            (1.0 - sigma / 0.000_15).clamp(0.5, 0.9),
        )
    } else if same_sign < 0.47 {
        (
            MarketRegime::MeanReverting,
            (1.0 - same_sign).clamp(0.5, 0.85),
        )
    } else {
        (
            MarketRegime::Chop,
            0.5 + (0.5 - (same_sign - 0.5).abs()).clamp(0.0, 0.4),
        )
    }
}

fn regime_weights(regime: MarketRegime) -> [f64; 8] {
    match regime {
        MarketRegime::TrendUp | MarketRegime::TrendDown => {
            [0.04, 0.24, 0.04, 0.20, 0.12, 0.16, 0.12, 0.08]
        }
        MarketRegime::MeanReverting => [0.06, 0.06, 0.26, 0.18, 0.12, 0.12, 0.10, 0.10],
        MarketRegime::HighVolatility | MarketRegime::EventShock => {
            [0.10, 0.10, 0.14, 0.24, 0.12, 0.08, 0.12, 0.10]
        }
        MarketRegime::LowVolatility => [0.08, 0.14, 0.14, 0.18, 0.12, 0.12, 0.12, 0.10],
        MarketRegime::Chop => [0.08, 0.08, 0.20, 0.18, 0.12, 0.12, 0.12, 0.10],
    }
}

fn member_direction_vote(member: &EnsembleMember, vote_epsilon: f64) -> Option<bool> {
    if member.status != ModelStatus::Active || member.model == ForecastModel::Prior {
        return None;
    }
    let expected = member.expected_return?;
    (expected.abs() >= vote_epsilon).then_some(expected > 0.0)
}

fn vote_epsilon_for(member: &EnsembleMember) -> f64 {
    (0.20 * member.return_sigma.unwrap_or(0.0)).max(1e-6)
}

fn directional_voter_count(members: &[EnsembleMember]) -> usize {
    members
        .iter()
        .filter(|member| member_direction_vote(member, vote_epsilon_for(member)).is_some())
        .count()
}

fn weighted_direction_agreement(
    members: &[EnsembleMember],
    expected_return: f64,
    vote_epsilon: f64,
) -> f64 {
    let ensemble_up = expected_return > vote_epsilon;
    let ensemble_down = expected_return < -vote_epsilon;
    if !ensemble_up && !ensemble_down {
        return 0.0;
    }
    let mut agree = 0.0;
    let mut total = 0.0;
    for member in members {
        let Some(vote_up) = member_direction_vote(member, vote_epsilon) else {
            continue;
        };
        total += member.weight.max(0.0);
        if vote_up == ensemble_up {
            agree += member.weight.max(0.0);
        }
    }
    if total <= f64::EPSILON {
        0.0
    } else {
        agree / total
    }
}

fn causal_stump_boost_return(returns: &[f64], horizon_seconds: u32, sample_seconds: f64) -> f64 {
    if returns.len() < 16 {
        return 0.0;
    }
    let mut rows = Vec::new();
    for end in 12..returns.len() {
        let window = &returns[end.saturating_sub(12)..end];
        let lag1 = *window.last().unwrap_or(&0.0);
        let mean3 = average(window.iter().rev().take(3).copied());
        let mean6 = average(window.iter().rev().take(6).copied());
        let vol6 = standard_deviation(&window[window.len().saturating_sub(6)..]);
        rows.push(([lag1, mean3, mean6, vol6], returns[end]));
    }
    if rows.len() < 8 {
        return 0.0;
    }
    let mut residual: Vec<f64> = rows.iter().map(|row| row.1).collect();
    let mut stumps = Vec::new();
    for _ in 0..6 {
        let mut best: Option<(usize, f64, f64, f64, f64)> = None;
        for feature in 0..4 {
            let mut values = rows.iter().map(|row| row.0[feature]).collect::<Vec<_>>();
            values.sort_by(f64::total_cmp);
            let split = values[values.len() / 2];
            let mut left = (0.0, 0_usize);
            let mut right = (0.0, 0_usize);
            for (row, resid) in rows.iter().zip(residual.iter()) {
                if row.0[feature] <= split {
                    left.0 += *resid;
                    left.1 += 1;
                } else {
                    right.0 += *resid;
                    right.1 += 1;
                }
            }
            if left.1 == 0 || right.1 == 0 {
                continue;
            }
            let left_mean = left.0 / left.1 as f64;
            let right_mean = right.0 / right.1 as f64;
            let sse = rows
                .iter()
                .zip(residual.iter())
                .map(|(row, resid)| {
                    let pred = if row.0[feature] <= split {
                        left_mean
                    } else {
                        right_mean
                    };
                    (resid - pred).powi(2)
                })
                .sum::<f64>();
            if best.as_ref().is_none_or(|current| sse < current.4) {
                best = Some((feature, split, left_mean, right_mean, sse));
            }
        }
        let Some((feature, split, left_mean, right_mean, _)) = best else {
            break;
        };
        for (row, resid) in rows.iter().zip(residual.iter_mut()) {
            let pred = if row.0[feature] <= split {
                left_mean
            } else {
                right_mean
            };
            *resid -= pred;
        }
        stumps.push((feature, split, left_mean, right_mean));
    }
    let last = &returns[returns.len().saturating_sub(12)..];
    let features = [
        *last.last().unwrap_or(&0.0),
        average(last.iter().rev().take(3).copied()),
        average(last.iter().rev().take(6).copied()),
        standard_deviation(&last[last.len().saturating_sub(6)..]),
    ];
    let mut prediction = 0.0;
    for (feature, split, left_mean, right_mean) in stumps {
        prediction += if features[feature] <= split {
            left_mean
        } else {
            right_mean
        };
    }
    prediction * (f64::from(horizon_seconds) / sample_seconds.max(0.1))
}

fn holt_temporal_return(
    samples: &[&PriceSample],
    horizon_seconds: u32,
    sample_seconds: f64,
) -> f64 {
    if samples.len() < 8 {
        return 0.0;
    }
    let logs = samples
        .iter()
        .map(|sample| sample.price.ln())
        .collect::<Vec<_>>();
    let mut level = logs[0];
    let mut trend = logs.get(1).copied().unwrap_or(level) - level;
    for value in logs.iter().skip(1) {
        let prev_level = level;
        level = 0.35 * value + 0.65 * (level + trend);
        trend = 0.08 * (level - prev_level) + 0.92 * trend;
    }
    let steps = (f64::from(horizon_seconds) / sample_seconds.max(0.1)).max(1.0);
    (level + trend * steps).exp() / samples.last().map_or(1.0, |sample| sample.price) - 1.0
}

/// Cheap skip for the 8-member ensemble: after-hours CHOP cannot be HIGH.
///
/// Uses the same causal return window as [`forecast_at`]. When this is true, callers may
/// omit `forecast_at` while still recording prices and resolving matured outcomes.
#[must_use]
pub fn after_hours_chop_skip(
    config: &TastyCastConfig,
    samples: &[PriceSample],
    decision_timestamp: DateTime<Utc>,
) -> bool {
    if is_us_equity_regular_hours(decision_timestamp) {
        return false;
    }
    causal_simple_returns(config, samples, decision_timestamp)
        .is_some_and(|returns| classify_regime(&returns).0 == MarketRegime::Chop)
}

fn causal_simple_returns(
    config: &TastyCastConfig,
    samples: &[PriceSample],
    decision_timestamp: DateTime<Utc>,
) -> Option<Vec<f64>> {
    let causal = samples
        .iter()
        .filter(|sample| sample.timestamp <= decision_timestamp)
        .filter(|sample| {
            decision_timestamp
                .signed_duration_since(sample.timestamp)
                .num_seconds()
                <= i64::from(config.lookback_seconds)
        })
        .collect::<Vec<_>>();
    if causal.len() < config.minimum_samples {
        return None;
    }
    let returns = causal
        .windows(2)
        .filter_map(|pair| {
            let value = pair[1].price / pair[0].price - 1.0;
            value.is_finite().then_some(value)
        })
        .collect::<Vec<_>>();
    (returns.len() >= 2).then_some(returns)
}

/// Minutes from Eastern midnight for `timestamp` (DST-aware). Same clock as [`is_us_equity_regular_hours`].
#[must_use]
pub fn us_eastern_clock_minutes(timestamp: DateTime<Utc>) -> i32 {
    let offset_hours = us_eastern_offset_hours(timestamp.date_naive());
    let utc_minutes = i32::try_from(timestamp.hour() * 60 + timestamp.minute()).unwrap_or(0);
    let eastern_minutes = utc_minutes + offset_hours.saturating_mul(60);
    ((eastern_minutes % (24 * 60)) + (24 * 60)) % (24 * 60)
}

#[must_use]
pub fn is_us_equity_regular_hours(timestamp: DateTime<Utc>) -> bool {
    match timestamp.weekday() {
        Weekday::Sat | Weekday::Sun => return false,
        _ => {}
    }
    (9 * 60 + 30..16 * 60).contains(&us_eastern_clock_minutes(timestamp))
}

fn us_eastern_offset_hours(date: NaiveDate) -> i32 {
    // America/New_York: UTC-4 in DST, UTC-5 otherwise. DST starts the second Sunday in March
    // and ends the first Sunday in November.
    let year = date.year();
    let dst_start = nth_weekday(year, 3, Weekday::Sun, 2);
    let dst_end = nth_weekday(year, 11, Weekday::Sun, 1);
    if date >= dst_start && date < dst_end {
        -4
    } else {
        -5
    }
}

fn nth_weekday(year: i32, month: u32, weekday: Weekday, nth: u8) -> NaiveDate {
    let mut remaining = nth;
    for day in 1..=31 {
        let Some(date) = NaiveDate::from_ymd_opt(year, month, day) else {
            break;
        };
        if date.weekday() == weekday {
            remaining -= 1;
            if remaining == 0 {
                return date;
            }
        }
    }
    NaiveDate::from_ymd_opt(year, month, 1).expect("valid fallback date")
}

fn regression_return(samples: &[&PriceSample], horizon_seconds: u32) -> f64 {
    let origin = samples
        .first()
        .map_or(0, |sample| sample.timestamp.timestamp());
    let xs = samples
        .iter()
        .map(|sample| (sample.timestamp.timestamp() - origin) as f64)
        .collect::<Vec<_>>();
    let ys = samples
        .iter()
        .map(|sample| sample.price.ln())
        .collect::<Vec<_>>();
    let x_mean = average(xs.iter().copied());
    let y_mean = average(ys.iter().copied());
    let denominator = xs.iter().map(|x| (x - x_mean).powi(2)).sum::<f64>();
    if denominator <= f64::EPSILON {
        return 0.0;
    }
    let slope = xs
        .iter()
        .zip(ys.iter())
        .map(|(x, y)| (x - x_mean) * (y - y_mean))
        .sum::<f64>()
        / denominator;
    (slope * f64::from(horizon_seconds)).exp() - 1.0
}

fn state_space_return(returns: &[f64], horizon_seconds: u32, sample_seconds: f64) -> f64 {
    let mut level = returns.first().copied().unwrap_or(0.0);
    let mut velocity = 0.0;
    for observation in returns.iter().skip(1) {
        let forecast = level + velocity;
        let residual = observation - forecast;
        level = forecast + 0.35 * residual;
        velocity += 0.08 * residual;
    }
    (level + velocity).mul_add(f64::from(horizon_seconds) / sample_seconds, 0.0)
}

fn average_sample_seconds(samples: &[&PriceSample]) -> f64 {
    let seconds = samples.windows(2).filter_map(|pair| {
        let value = pair[1]
            .timestamp
            .signed_duration_since(pair[0].timestamp)
            .num_milliseconds() as f64
            / 1_000.0;
        (value > 0.0).then_some(value)
    });
    average(seconds).max(0.1)
}

fn average(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0_usize), |(sum, count), value| {
        (sum + value, count + 1)
    });
    if count == 0 { 0.0 } else { sum / count as f64 }
}

fn standard_deviation(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let mean = average(values.iter().copied());
    (values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / values.len() as f64)
        .sqrt()
}

fn normal_cdf(value: f64) -> f64 {
    // Smooth logistic approximation; deterministic and dependency-free.
    (1.0 / (1.0 + (-1.702 * value).exp())).clamp(0.001, 0.999)
}

fn normalize_symbol(raw: &str) -> Result<String, TastyCastError> {
    let symbol = raw.trim().to_ascii_uppercase();
    if symbol.is_empty()
        || symbol.len() > 16
        || !symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'/' | b'-'))
    {
        return Err(TastyCastError::InvalidSymbol);
    }
    Ok(symbol)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastScore {
    pub brier_score: f64,
    pub log_loss: f64,
    pub return_error: f64,
    pub squared_return_error: f64,
    pub p10_p90_covered: bool,
    pub p25_p75_covered: bool,
    pub raw_coverage: IntervalCoverage,
    pub mean_quantile_loss: f64,
    pub approximate_crps: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntervalCoverage {
    pub p10_p90_covered: bool,
    pub p25_p75_covered: bool,
}

#[must_use]
pub fn score_horizon(forecast: &HorizonForecast, realized_return: f64) -> ForecastScore {
    let actual = if realized_return > 0.0 { 1.0 } else { 0.0 };
    let probability = forecast.probability_up.clamp(1e-9, 1.0 - 1e-9);
    let error = forecast.expected_return - realized_return;
    let quantiles = [
        (0.10, forecast.return_quantiles.p10),
        (0.25, forecast.return_quantiles.p25),
        (0.50, forecast.return_quantiles.p50),
        (0.75, forecast.return_quantiles.p75),
        (0.90, forecast.return_quantiles.p90),
    ];
    let raw = forecast
        .raw_return_quantiles
        .as_ref()
        .unwrap_or(&forecast.return_quantiles);
    let mean_quantile_loss = average(quantiles.into_iter().map(|(level, prediction)| {
        let residual = realized_return - prediction;
        if residual >= 0.0 {
            level * residual
        } else {
            (level - 1.0) * residual
        }
    }));
    ForecastScore {
        brier_score: (probability - actual).powi(2),
        log_loss: -(actual.mul_add(probability.ln(), (1.0 - actual) * (1.0 - probability).ln())),
        return_error: error.abs(),
        squared_return_error: error.powi(2),
        p10_p90_covered: realized_return >= forecast.return_quantiles.p10
            && realized_return <= forecast.return_quantiles.p90,
        p25_p75_covered: realized_return >= forecast.return_quantiles.p25
            && realized_return <= forecast.return_quantiles.p75,
        raw_coverage: interval_coverage(raw, realized_return),
        mean_quantile_loss,
        approximate_crps: 2.0 * mean_quantile_loss,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TastyCastError {
    #[error("invalid TastyCast configuration")]
    InvalidConfig,
    #[error("invalid symbol")]
    InvalidSymbol,
    #[error("insufficient causal samples")]
    InsufficientSamples,
    #[error("invalid or unordered samples")]
    InvalidSamples,
    #[error("latest causal sample is stale")]
    StaleSamples,
    #[error("invalid adaptive conformal calibration state")]
    InvalidCalibrationState,
    #[error("invalid adaptive conformal calibration observation")]
    InvalidCalibrationObservation,
    #[error("invalid causal cross-market context")]
    InvalidCrossMarketContext,
    #[error("invalid causal market-state feature snapshot")]
    InvalidMarketState,
    #[error("invalid analytical barrier surface")]
    InvalidBarrierSurface,
    #[error("invalid or non-causal barrier hazard challenger")]
    InvalidBarrierModel,
    #[error("invalid or non-causal feature-conditioned hazard challenger")]
    InvalidConditionalHazardModel,
    #[error("invalid or non-causal competing-risk challenger")]
    InvalidCompetingRiskModel,
    #[error("invalid or non-causal barrier router")]
    InvalidBarrierRouter,
    #[error("invalid or non-causal joint price/IV challenger")]
    InvalidJointPriceIvModel,
    #[error("invalid or non-causal temporal/foundation path challenger")]
    InvalidPathChallenger,
    #[error("invalid TastyCast V4 model or served forecast contract")]
    InvalidV4Contract,
    #[error(transparent)]
    Serialization(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn samples(count: usize, drift: f64) -> Vec<PriceSample> {
        let start = DateTime::parse_from_rfc3339("2026-09-17T14:30:00Z")
            .unwrap()
            .to_utc();
        (0..count)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::try_from(index).unwrap()),
                price: 100.0 + drift * index as f64 + ((index % 3) as f64 - 1.0) * 0.002,
                snapshot_id: SnapshotId::derived(&format!("snapshot-{index}")),
            })
            .collect()
    }

    #[test]
    fn forecast_at_throughput_smoke() {
        let input = samples(80, 0.015);
        let decision = input.last().unwrap().timestamp;
        let config = TastyCastConfig::default();
        let warmup = forecast_at(&config, "AMD", &input, decision).unwrap();
        assert_eq!(warmup.horizons.first().map(|h| h.members.len()), Some(8));
        let started = std::time::Instant::now();
        let n = 200_u32;
        for _ in 0..n {
            let _ = forecast_at(&config, "AMD", &input, decision).unwrap();
        }
        let elapsed = started.elapsed();
        let per = elapsed / n;
        eprintln!(
            "forecast_at n={n} total={elapsed:?} per={per:?} ({:.0} /s)",
            f64::from(n) / elapsed.as_secs_f64()
        );
        assert!(per.as_millis() < 250, "forecast_at too slow: {per:?}");
    }

    #[test]
    fn forecast_is_deterministic_causal_and_monotone() {
        let input = samples(80, 0.015);
        let decision = input[70].timestamp;
        let first = forecast_at(&TastyCastConfig::default(), "amd", &input, decision).unwrap();
        let mut changed_future = input.clone();
        changed_future[71].price = 1_000.0;
        let second = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &changed_future,
            decision,
        )
        .unwrap();
        assert_eq!(first, second);
        assert_eq!(first.symbol, "AMD");
        assert!(
            first
                .horizons
                .iter()
                .all(
                    |horizon| horizon.price_quantiles.p10 <= horizon.price_quantiles.p25
                        && horizon.price_quantiles.p25 <= horizon.price_quantiles.p50
                        && horizon.price_quantiles.p50 <= horizon.price_quantiles.p75
                        && horizon.price_quantiles.p75 <= horizon.price_quantiles.p90
                )
        );
    }

    #[test]
    fn cross_market_context_is_identity_bound_and_rejects_future_evidence() {
        let input = samples(80, 0.015);
        let decision = input[70].timestamp;
        let mut forecast =
            forecast_at(&TastyCastConfig::default(), "AMD", &input, decision).unwrap();
        let raw_id = forecast.forecast_id;
        let context = CrossMarketContext {
            version: CROSS_MARKET_CONTEXT_VERSION.to_owned(),
            features: vec![CrossMarketFeature {
                symbol: "SPY".to_owned(),
                source_timestamp: decision - Duration::seconds(1),
                source_age_ms: 1_000,
                source_price: 600.0,
                return_60_seconds: Some(0.001),
                return_300_seconds: Some(0.002),
                realized_volatility_60_seconds: Some(0.000_4),
            }],
        };

        attach_cross_market_context(&mut forecast, context.clone()).unwrap();
        assert_ne!(forecast.forecast_id, raw_id);
        assert_eq!(forecast.cross_market_context, Some(context));

        let mut future = forecast_at(&TastyCastConfig::default(), "AMD", &input, decision).unwrap();
        let invalid = CrossMarketContext {
            version: CROSS_MARKET_CONTEXT_VERSION.to_owned(),
            features: vec![CrossMarketFeature {
                symbol: "SPY".to_owned(),
                source_timestamp: decision + Duration::seconds(1),
                source_age_ms: 0,
                source_price: 600.0,
                return_60_seconds: None,
                return_300_seconds: None,
                realized_volatility_60_seconds: None,
            }],
        };
        assert!(matches!(
            attach_cross_market_context(&mut future, invalid),
            Err(TastyCastError::InvalidCrossMarketContext)
        ));
    }

    #[test]
    fn causal_boost_and_temporal_are_active_and_weights_are_normalized() {
        let input = samples(80, -0.01);
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        for horizon in &forecast.horizons {
            let weight = horizon
                .members
                .iter()
                .map(|member| member.weight)
                .sum::<f64>();
            assert!((weight - 1.0).abs() < 1e-9);
            assert_eq!(horizon.members.len(), 8);
            assert!(
                horizon
                    .members
                    .iter()
                    .all(|member| member.status == ModelStatus::Active)
            );
            assert!(
                horizon
                    .members
                    .iter()
                    .any(|member| member.model == ForecastModel::GradientBoosted
                        && member.model_version == "TASTYCAST_CAUSAL_STUMP_BOOST_V1")
            );
            assert!(
                horizon
                    .members
                    .iter()
                    .any(|member| member.model == ForecastModel::Temporal
                        && member.model_version == "TASTYCAST_CAUSAL_HOLT_TEMPORAL_V1")
            );
        }
    }

    #[test]
    fn quality_uses_five_minute_horizon_not_the_thirty_minute_mean() {
        let start = DateTime::parse_from_rfc3339("2026-09-18T14:30:00Z")
            .unwrap()
            .to_utc();
        let input = (0..80)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::from(index)),
                price: 100.0 + 0.04 * f64::from(index),
                snapshot_id: SnapshotId::derived(&format!("rth-trend-{index}")),
            })
            .collect::<Vec<_>>();
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let agr_300 = forecast
            .horizon(300)
            .map_or(0.0, |item| item.direction_agreement);
        match forecast.quality {
            ForecastQuality::High => {
                assert!(agr_300 >= 0.78);
                assert!(forecast.regime_confidence >= 0.65);
            }
            ForecastQuality::Medium => {
                assert!(agr_300 >= 0.55);
            }
            ForecastQuality::Low | ForecastQuality::Abstain => {
                assert!(agr_300 < 0.55 || forecast.regime_confidence < 0.45);
            }
        }
    }

    #[test]
    fn after_hours_chop_cannot_be_high() {
        let start = DateTime::parse_from_rfc3339("2026-09-19T18:00:00Z")
            .unwrap()
            .to_utc();
        let input = (0..80)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::from(index)),
                price: 100.0 + if index % 2 == 0 { 0.04 } else { -0.03 },
                snapshot_id: SnapshotId::derived(&format!("chop-{index}")),
            })
            .collect::<Vec<_>>();
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        assert_eq!(forecast.regime, MarketRegime::Chop);
        assert_eq!(forecast.quality, ForecastQuality::Low);
        assert_eq!(forecast.quality_reason, "AFTER_HOURS_CHOP");
        assert!(after_hours_chop_skip(
            &TastyCastConfig::default(),
            &input,
            input.last().unwrap().timestamp,
        ));
    }

    #[test]
    fn us_equity_regular_hours_uses_eastern_offset() {
        let rth_open_edt = DateTime::parse_from_rfc3339("2026-09-18T13:30:00Z")
            .unwrap()
            .to_utc();
        let rth_close_edt = DateTime::parse_from_rfc3339("2026-09-18T20:00:00Z")
            .unwrap()
            .to_utc();
        let winter_rth_open = DateTime::parse_from_rfc3339("2026-01-16T14:30:00Z")
            .unwrap()
            .to_utc();
        let after_hours = DateTime::parse_from_rfc3339("2026-09-18T21:00:00Z")
            .unwrap()
            .to_utc();
        assert!(is_us_equity_regular_hours(rth_open_edt));
        assert!(is_us_equity_regular_hours(
            rth_open_edt + Duration::seconds(60)
        ));
        assert!(!is_us_equity_regular_hours(
            rth_open_edt - Duration::seconds(60)
        ));
        assert!(!is_us_equity_regular_hours(rth_close_edt));
        assert!(is_us_equity_regular_hours(
            rth_close_edt - Duration::seconds(60)
        ));
        assert!(is_us_equity_regular_hours(winter_rth_open));
        assert!(!is_us_equity_regular_hours(after_hours));
    }

    #[test]
    fn after_hours_chop_skip_is_false_in_regular_hours() {
        let start = DateTime::parse_from_rfc3339("2026-09-18T14:30:00Z")
            .unwrap()
            .to_utc();
        let input = (0..80)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::from(index)),
                price: 100.0 + if index % 2 == 0 { 0.04 } else { -0.03 },
                snapshot_id: SnapshotId::derived(&format!("rth-chop-{index}")),
            })
            .collect::<Vec<_>>();
        let decision = input.last().unwrap().timestamp;
        assert!(is_us_equity_regular_hours(decision));
        assert!(!after_hours_chop_skip(
            &TastyCastConfig::default(),
            &input,
            decision,
        ));
    }

    #[test]
    fn after_hours_chop_skip_is_false_for_after_hours_trend() {
        let start = DateTime::parse_from_rfc3339("2026-09-18T21:00:00Z")
            .unwrap()
            .to_utc();
        let input = (0..80)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::from(index)),
                price: 100.0 + 0.05 * f64::from(index),
                snapshot_id: SnapshotId::derived(&format!("ah-trend-{index}")),
            })
            .collect::<Vec<_>>();
        let decision = input.last().unwrap().timestamp;
        assert!(!is_us_equity_regular_hours(decision));
        let forecast = forecast_at(&TastyCastConfig::default(), "SPY", &input, decision).unwrap();
        assert_ne!(forecast.regime, MarketRegime::Chop);
        assert!(!after_hours_chop_skip(
            &TastyCastConfig::default(),
            &input,
            decision,
        ));
    }

    #[test]
    fn prior_is_excluded_from_direction_votes() {
        let members = vec![
            EnsembleMember {
                model: ForecastModel::Prior,
                model_version: ForecastModel::Prior.version().to_owned(),
                status: ModelStatus::Active,
                reason: None,
                probability_up: Some(0.5),
                expected_return: Some(0.0),
                return_sigma: Some(0.01),
                weight: 0.5,
            },
            EnsembleMember {
                model: ForecastModel::Momentum,
                model_version: ForecastModel::Momentum.version().to_owned(),
                status: ModelStatus::Active,
                reason: None,
                probability_up: Some(0.8),
                expected_return: Some(0.02),
                return_sigma: Some(0.01),
                weight: 0.5,
            },
        ];
        assert_eq!(directional_voter_count(&members), 1);
        let agreement = weighted_direction_agreement(&members, 0.01, 0.002);
        assert!((agreement - 1.0).abs() < 1e-9);
    }

    #[test]
    fn scoring_reports_distribution_coverage() {
        let input = samples(80, 0.01);
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let horizon = forecast.horizon(300).unwrap();
        let score = score_horizon(horizon, horizon.expected_return);
        assert!(score.p10_p90_covered);
        assert!(score.p25_p75_covered);
        assert!(score.brier_score.is_finite());
        assert!(score.approximate_crps >= 0.0);
    }

    #[test]
    fn forecast_acceptance_abstains_without_direction_edge() {
        let input = samples(80, 0.0);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.52;
        horizon.direction_agreement = 0.9;

        let acceptance = assess_forecast(&forecast, 300).unwrap();
        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::Abstain
        );
        assert!(
            acceptance
                .reason_codes
                .iter()
                .any(|reason| reason == "DIRECTION_EDGE_BELOW_10_PERCENT")
        );
    }

    #[test]
    fn medium_quality_forecast_can_enter_sim_research() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::Medium;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::AcceptedUncalibrated
        );
        assert!(
            !acceptance
                .reason_codes
                .iter()
                .any(|reason| reason == "FORECAST_QUALITY_BELOW_ACCEPTABLE")
        );
    }

    #[test]
    fn low_quality_forecast_cannot_enter_sim() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::Low;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::Abstain
        );
        assert!(
            acceptance
                .reason_codes
                .iter()
                .any(|reason| reason == "FORECAST_QUALITY_BELOW_ACCEPTABLE")
        );
    }

    #[test]
    fn directional_forecast_can_enter_uncalibrated_sim_research() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;

        let acceptance = assess_forecast(&forecast, 300).unwrap();
        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::AcceptedUncalibrated
        );
        assert_eq!(acceptance.archetype, ForecastArchetype::StrongBullish);
        assert!(acceptance.accepted());
    }

    #[test]
    fn conformal_interval_evidence_does_not_claim_direction_calibration() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        horizon.calibration = Some(ConformalHorizonCalibration {
            version: "interval-only-v1".to_owned(),
            status: ConformalStatus::Active,
            sample_size: 512,
            minimum_samples: 64,
            trailing_raw_80_coverage: Some(0.72),
            trailing_served_80_coverage: Some(0.80),
            trailing_raw_50_coverage: Some(0.43),
            trailing_served_50_coverage: Some(0.50),
            calibrated_80_half_width: Some(0.02),
            calibrated_50_half_width: Some(0.01),
        });

        let acceptance = assess_forecast(&forecast, 300).unwrap();

        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::AcceptedUncalibrated
        );
        assert!(
            acceptance
                .reason_codes
                .iter()
                .any(|reason| { reason == "INTERVAL_CALIBRATED_DIRECTION_UNCALIBRATED" })
        );
    }

    #[test]
    fn adaptive_conformal_intervals_warm_then_activate_without_rewriting_raw_evidence() {
        let input = samples(80, 0.01);
        let raw = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let source = raw.horizon(300).unwrap().clone();
        let mut calibrator = AdaptiveConformalCalibrator::new("conformal-test-v1", 10, 12).unwrap();
        for index in 0..9 {
            calibrator
                .observe(&source, source.expected_return + 0.001 * f64::from(index))
                .unwrap();
        }
        let mut warming = raw.clone();
        calibrator.apply(&mut warming).unwrap();
        let warming_horizon = warming.horizon(300).unwrap();
        assert_eq!(
            warming_horizon.calibration.as_ref().unwrap().status,
            ConformalStatus::Warming
        );
        assert_eq!(warming_horizon.return_quantiles, source.return_quantiles);

        calibrator
            .observe(&source, source.expected_return + 0.02)
            .unwrap();
        let mut active = raw;
        calibrator.apply(&mut active).unwrap();
        let active_horizon = active.horizon(300).unwrap();
        assert_eq!(
            active_horizon.calibration.as_ref().unwrap().status,
            ConformalStatus::Active
        );
        assert_eq!(
            active_horizon.raw_return_quantiles.as_ref().unwrap(),
            &source.return_quantiles
        );
        assert!(active_horizon.return_quantiles.p10 <= active_horizon.return_quantiles.p25);
        assert!(active_horizon.return_quantiles.p25 <= active_horizon.return_quantiles.p50);
        assert!(active_horizon.return_quantiles.p50 <= active_horizon.return_quantiles.p75);
        assert!(active_horizon.return_quantiles.p75 <= active_horizon.return_quantiles.p90);
        assert_ne!(active.forecast_id, warming.forecast_id);
        assert!(active.calibration_snapshot_id.is_some());
    }

    #[test]
    fn adaptive_conformal_state_is_bounded() {
        let input = samples(80, -0.01);
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let horizon = forecast.horizon(60).unwrap();
        let mut calibrator = AdaptiveConformalCalibrator::new("conformal-test-v1", 10, 10).unwrap();
        for index in 0..25 {
            calibrator
                .observe(horizon, horizon.expected_return + 0.0001 * f64::from(index))
                .unwrap();
        }
        assert_eq!(calibrator.total_observations(), 10);
        calibrator.validate().unwrap();
    }

    #[test]
    fn direction_calibrator_maps_overconfident_probability_without_rewriting_members() {
        let input = samples(80, 0.01);
        let raw = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let mut source = raw.horizon(300).unwrap().clone();
        source.probability_up = 0.90;
        source.raw_probability_up = Some(0.90);
        let mut calibrator = AdaptiveDirectionCalibrator::new("direction-test-v1", 10, 64).unwrap();
        for index in 0..9 {
            calibrator
                .observe(&source, if index % 2 == 0 { 0.01 } else { -0.01 })
                .unwrap();
        }
        let mut warming = raw.clone();
        calibrator.apply(&mut warming).unwrap();
        let warming_horizon = warming.horizon(300).unwrap();
        assert_eq!(
            warming_horizon
                .direction_calibration
                .as_ref()
                .unwrap()
                .status,
            ConformalStatus::Warming
        );
        assert!(
            (warming_horizon.raw_probability_up.unwrap()
                - raw.horizon(300).unwrap().probability_up)
                .abs()
                <= f64::EPSILON
        );

        for _ in 0..5 {
            calibrator.observe(&source, 0.01).unwrap();
            calibrator.observe(&source, -0.01).unwrap();
        }
        let mut active = raw.clone();
        let member_before = active.horizon(300).unwrap().members.clone();
        calibrator.apply(&mut active).unwrap();
        let active_horizon = active.horizon(300).unwrap();
        assert_eq!(
            active_horizon
                .direction_calibration
                .as_ref()
                .unwrap()
                .status,
            ConformalStatus::Active
        );
        assert!(active_horizon.probability_up < 0.80);
        assert_eq!(active_horizon.members, member_before);

        active.quality = ForecastQuality::High;
        active.regime_confidence = 0.9;
        active.source_age_ms = 0;
        let horizon = active
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.direction_agreement = 0.95;
        horizon.probability_up = 0.70;
        let acceptance = assess_forecast(&active, 300).unwrap();
        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::AcceptedCalibrated
        );
        assert!(
            acceptance
                .reason_codes
                .iter()
                .any(|reason| reason == "DIRECTION_CALIBRATED_PRIOR_DAY")
        );
    }

    #[test]
    fn direction_calibration_is_monotone_and_requires_samples_in_the_selected_bin() {
        let mut contradictory = VecDeque::new();
        for _ in 0..20 {
            contradictory.push_back(DirectionObservation {
                probability_up: 0.20,
                realized_up: true,
            });
            contradictory.push_back(DirectionObservation {
                probability_up: 0.90,
                realized_up: false,
            });
        }
        let low = calibrated_direction_probability(&contradictory, 0.20)
            .unwrap()
            .0;
        let high = calibrated_direction_probability(&contradictory, 0.90)
            .unwrap()
            .0;
        assert!(low <= high);

        let input = samples(80, 0.01);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let selected = forecast
            .horizons
            .iter_mut()
            .find(|horizon| horizon.horizon_seconds == 300)
            .unwrap();
        selected.probability_up = 0.90;
        selected.raw_probability_up = Some(0.90);
        let mut calibrator = AdaptiveDirectionCalibrator::new("direction-test-v2", 10, 64).unwrap();
        for _ in 0..20 {
            calibrator.observe_probability(300, 0.20, 0.01).unwrap();
        }
        calibrator.observe_probability(300, 0.90, -0.01).unwrap();
        calibrator.apply(&mut forecast).unwrap();
        let selected = forecast.horizon(300).unwrap();
        assert_eq!(
            selected.direction_calibration.as_ref().unwrap().status,
            ConformalStatus::Warming
        );
        assert!((selected.probability_up - 0.90).abs() <= f64::EPSILON);
    }

    #[test]
    fn acceptance_abstains_when_served_probability_reverses_raw_direction() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|horizon| horizon.horizon_seconds == 300)
            .unwrap();
        horizon.raw_probability_up = Some(0.80);
        horizon.probability_up = 0.30;
        horizon.direction_agreement = 0.95;
        horizon.direction_calibration = Some(DirectionHorizonCalibration {
            version: "direction-test-v2".to_owned(),
            status: ConformalStatus::Warming,
            sample_size: 0,
            minimum_samples: 30,
            brier_score: Some(0.25),
            reliability_error: Some(0.05),
        });
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        assert_eq!(
            acceptance.disposition,
            ForecastAcceptanceDisposition::Abstain
        );
        assert!(
            acceptance
                .reason_codes
                .iter()
                .any(|reason| reason == "DIRECTION_CALIBRATION_REVERSED_SIGNAL")
        );
    }

    #[test]
    fn barrier_surface_obeys_distance_time_and_terminal_invariants() {
        let input = samples(80, 0.01);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let original_id = forecast.forecast_id;
        attach_barrier_surface(&mut forecast).unwrap();
        let surface = forecast.barrier_surface.as_ref().unwrap();
        assert_eq!(surface.authority, BARRIER_SURFACE_AUTHORITY);
        assert_ne!(forecast.forecast_id, original_id);
        assert_eq!(surface.barriers.len(), 12);

        for barrier in &surface.barriers {
            assert_eq!(
                barrier
                    .probabilities
                    .iter()
                    .map(|item| item.horizon_seconds)
                    .collect::<Vec<_>>(),
                BARRIER_TIME_GRID_SECONDS
            );
            assert!(
                barrier
                    .probabilities
                    .windows(2)
                    .all(|pair| pair[0].probability_touch <= pair[1].probability_touch)
            );
            assert!(barrier.probabilities.iter().all(|item| {
                item.probability_touch >= item.probability_terminal_cross
                    && (0.0..=1.0).contains(&item.probability_touch)
            }));
        }
        for side in [BarrierSide::Upside, BarrierSide::Downside] {
            let barriers = surface
                .barriers
                .iter()
                .filter(|barrier| barrier.side == side)
                .collect::<Vec<_>>();
            for pair in barriers.windows(2) {
                assert!(
                    pair[0]
                        .probabilities
                        .iter()
                        .zip(&pair[1].probabilities)
                        .all(|(near, far)| near.probability_touch >= far.probability_touch)
                );
            }
        }
    }

    #[test]
    fn real_strike_interpolation_is_bounded_by_neighboring_barriers() {
        let input = samples(80, -0.005);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        attach_barrier_surface(&mut forecast).unwrap();
        let surface = forecast.barrier_surface.as_ref().unwrap();
        let near = surface
            .barriers
            .iter()
            .find(|barrier| {
                barrier.side == BarrierSide::Upside
                    && (barrier.normalized_distance - 1.0).abs() < f64::EPSILON
            })
            .unwrap();
        let far = surface
            .barriers
            .iter()
            .find(|barrier| {
                barrier.side == BarrierSide::Upside
                    && (barrier.normalized_distance - 1.5).abs() < f64::EPSILON
            })
            .unwrap();
        let strike = f64::midpoint(near.price, far.price);
        let mapped = forecast.crossing_forecast(strike).unwrap();
        assert_eq!(mapped.side, BarrierSide::Upside);
        assert!(
            mapped
                .probabilities
                .iter()
                .zip(&near.probabilities)
                .zip(&far.probabilities)
                .all(|((actual, upper), lower)| {
                    actual.probability_touch <= upper.probability_touch
                        && actual.probability_touch >= lower.probability_touch
                })
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn prior_day_hazard_artifact_attaches_as_shadow_and_interpolates() {
        let input = samples(80, 0.01);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        attach_barrier_surface(&mut forecast).unwrap();
        let intervals = |hazard: f64| {
            let mut start = 0;
            BARRIER_TIME_GRID_SECONDS
                .into_iter()
                .map(|end| {
                    let interval = BarrierHazardInterval {
                        start_seconds: start,
                        end_seconds: end,
                        at_risk: 1_000,
                        events: u64::from(end == 30),
                        hazard_probability: hazard,
                        confidence_lower: (hazard - 0.01).max(0.0),
                        confidence_upper: (hazard + 0.01).min(1.0),
                    };
                    start = end;
                    interval
                })
                .collect()
        };
        let artifact = BarrierHazardModelArtifact {
            schema_version: BARRIER_HAZARD_MODEL_SCHEMA_VERSION,
            status: "SHADOW".to_owned(),
            authority: BARRIER_HAZARD_AUTHORITY.to_owned(),
            model_version: BARRIER_HAZARD_MODEL_VERSION.to_owned(),
            generated_at: forecast.decision_timestamp - Duration::hours(1),
            training_cutoff_date: (forecast.decision_timestamp.date_naive() - Duration::days(1))
                .to_string(),
            evidence_days: 10,
            raw_episode_count: 2_400,
            effective_training_episode_count: 2_000,
            thinning_policy_version: "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1".to_owned(),
            episode_count: 2_000,
            source_database_sha256: "0".repeat(64),
            bins: vec![
                BarrierHazardBin {
                    side: BarrierSide::Upside,
                    normalized_distance: 1.0,
                    episode_count: 1_000,
                    intervals: intervals(0.10),
                },
                BarrierHazardBin {
                    side: BarrierSide::Upside,
                    normalized_distance: 1.5,
                    episode_count: 1_000,
                    intervals: intervals(0.05),
                },
            ],
        };
        attach_barrier_hazard_challenger(&mut forecast, &artifact).unwrap();
        let surface = forecast.barrier_surface.as_ref().unwrap();
        let near = surface
            .barriers
            .iter()
            .find(|barrier| {
                barrier.side == BarrierSide::Upside
                    && (barrier.normalized_distance - 1.0).abs() < f64::EPSILON
            })
            .unwrap();
        let far = surface
            .barriers
            .iter()
            .find(|barrier| {
                barrier.side == BarrierSide::Upside
                    && (barrier.normalized_distance - 1.5).abs() < f64::EPSILON
            })
            .unwrap();
        assert_eq!(
            near.challenger.as_ref().unwrap().authority,
            BARRIER_HAZARD_AUTHORITY
        );
        let mapped = forecast
            .crossing_forecast(f64::midpoint(near.price, far.price))
            .unwrap();
        assert!(mapped.challenger.is_some());
        assert!(surface.barriers.iter().all(|barrier| {
            barrier.challenger.as_ref().is_none_or(|challenger| {
                challenger
                    .probabilities
                    .windows(2)
                    .all(|pair| pair[0].probability_touch <= pair[1].probability_touch)
                    && challenger.probabilities.iter().all(|item| {
                        item.probability_touch >= item.probability_terminal_cross
                            && (0.0..=1.0).contains(&item.probability_touch)
                            && (0.0..=1.0).contains(&item.probability_terminal_cross)
                    })
            })
        }));

        let mut same_day = artifact;
        same_day.training_cutoff_date = forecast.decision_timestamp.date_naive().to_string();
        assert!(matches!(
            attach_barrier_hazard_challenger(&mut forecast, &same_day),
            Err(TastyCastError::InvalidBarrierModel)
        ));
    }

    #[test]
    fn empirical_hazard_challenger_keeps_touch_above_copied_terminal() {
        let input = samples(80, -0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        attach_barrier_surface(&mut forecast).unwrap();
        let intervals = BARRIER_TIME_GRID_SECONDS
            .into_iter()
            .scan(0, |start, end| {
                let interval = BarrierHazardInterval {
                    start_seconds: *start,
                    end_seconds: end,
                    at_risk: 1_000,
                    events: 0,
                    hazard_probability: 0.0,
                    confidence_lower: 0.0,
                    confidence_upper: 0.01,
                };
                *start = end;
                Some(interval)
            })
            .collect::<Vec<_>>();
        let bins = forecast
            .barrier_surface
            .as_ref()
            .unwrap()
            .barriers
            .iter()
            .map(|barrier| BarrierHazardBin {
                side: barrier.side,
                normalized_distance: barrier.normalized_distance,
                episode_count: 500,
                intervals: intervals.clone(),
            })
            .collect();
        let artifact = BarrierHazardModelArtifact {
            schema_version: BARRIER_HAZARD_MODEL_SCHEMA_VERSION,
            status: "SHADOW".to_owned(),
            authority: BARRIER_HAZARD_AUTHORITY.to_owned(),
            model_version: BARRIER_HAZARD_MODEL_VERSION.to_owned(),
            generated_at: forecast.decision_timestamp - Duration::hours(1),
            training_cutoff_date: (forecast.decision_timestamp.date_naive() - Duration::days(1))
                .to_string(),
            evidence_days: 10,
            raw_episode_count: 2_400,
            effective_training_episode_count: 2_000,
            thinning_policy_version: "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1".to_owned(),
            episode_count: 2_000,
            source_database_sha256: "0".repeat(64),
            bins,
        };
        attach_barrier_hazard_challenger(&mut forecast, &artifact).unwrap();
        let surface = forecast.barrier_surface.as_ref().unwrap();
        assert!(surface.barriers.iter().all(|barrier| {
            let challenger = barrier.challenger.as_ref().expect("challenger");
            challenger.probabilities.iter().all(|item| {
                item.probability_touch >= item.probability_terminal_cross
                    && (0.0..=1.0).contains(&item.probability_touch)
            })
        }));
        let near_down = surface
            .barriers
            .iter()
            .find(|barrier| {
                barrier.side == BarrierSide::Downside
                    && (barrier.normalized_distance - 0.5).abs() < f64::EPSILON
            })
            .unwrap();
        let analytical_terminal = near_down.probabilities[0].probability_terminal_cross;
        let challenger_terminal =
            near_down.challenger.as_ref().unwrap().probabilities[0].probability_terminal_cross;
        assert!(analytical_terminal > 0.0);
        assert!(challenger_terminal.abs() < f64::EPSILON);
    }
}
