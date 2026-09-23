//! `TastyCast` V4 research contracts.
//!
//! These types sit beside the served `TastyCastForecast`. Emitting a `ModelForecast` or wrapping a
//! `ServedForecast` cannot change analytical surface authority, ensemble weights, pruning, SIM
//! selection, or broker-write capability.

#![allow(clippy::cast_precision_loss)]

use crate::intelligence::{
    ForecastAuthorityState, MARKET_STATE_VERSION, PATH_CHALLENGER_AUTHORITY, PathChallengerKind,
    ShadowPathChallenger,
};
use crate::{
    BARRIER_HAZARD_AUTHORITY, BARRIER_HAZARD_MODEL_VERSION, BARRIER_SURFACE_AUTHORITY,
    BARRIER_SURFACE_VERSION, BARRIER_TIME_GRID_SECONDS, BarrierForecast, BarrierSide, MarketRegime,
    ReturnQuantiles, TastyCastError, TastyCastForecast,
};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tasty6_core::PredictionId;

pub const V4_CONTRACT_VERSION: &str = "TASTYCAST_V4_MODEL_FORECAST_V1";
pub const V4_SERVED_CONTRACT_VERSION: &str = "TASTYCAST_V4_SERVED_FORECAST_V1";
pub const V3_CONTROL_CAMPAIGN_ID: &str = "TASTYCAST_V3_CONTROL_FREEZE";
pub const CONDITIONAL_HAZARD_MODEL_VERSION: &str = "TASTYCAST_FEATURE_CONDITIONED_STUMP_HAZARD_V1";
pub const BARRIER_ROUTER_MODEL_VERSION: &str = "TASTYCAST_HIERARCHICAL_BARRIER_ROUTER_V1";
pub const COMPETING_RISK_MODEL_VERSION: &str = "TASTYCAST_COMPETING_RISK_EMPIRICAL_V1";
pub const JOINT_PRICE_IV_MODEL_VERSION: &str = "TASTYCAST_JOINT_PRICE_IV_STUMP_V1";
const REFERENCE_HORIZON_SECONDS: u32 = 300;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum V3ControlId {
    A0,
    A1,
    A2,
    A3,
    A4,
    A5,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelFamily {
    AnalyticalFirstPassage,
    EmpiricalHazard,
    ConditionalHazard,
    ShadowRouter,
    CompetingRisk,
    JointPriceIv,
    StateSpace,
    RegimeSpecialist,
    CrossSectional,
    HistoricalAnalog,
    Temporal,
    Foundation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V4ModelStatus {
    Available,
    Warming,
    Stale,
    Unavailable,
    RejectedArtifact,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServedAcceptanceState {
    Normal,
    Degraded,
    Abstain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SessionPhase {
    #[serde(rename = "PREMARKET")]
    Premarket,
    #[serde(rename = "OPEN_0_15")]
    Open0_15,
    #[serde(rename = "OPEN_15_30")]
    Open15_30,
    #[serde(rename = "OPEN_30_60")]
    Open30_60,
    #[serde(rename = "MORNING_60_120")]
    Morning60_120,
    #[serde(rename = "MIDDAY")]
    Midday,
    #[serde(rename = "AFTERNOON")]
    Afternoon,
    #[serde(rename = "POWER_HOUR")]
    PowerHour,
    #[serde(rename = "AFTER_HOURS")]
    AfterHours,
    #[serde(rename = "UNKNOWN_SESSION_PHASE")]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenV3Control {
    pub id: V3ControlId,
    pub name: &'static str,
    pub model_id: &'static str,
    pub model_family: ModelFamily,
    pub model_version: &'static str,
    pub authority: &'static str,
    pub artifact_filename: Option<&'static str>,
}

#[must_use]
pub const fn frozen_v3_controls() -> [FrozenV3Control; 6] {
    [
        FrozenV3Control {
            id: V3ControlId::A0,
            name: "Analytical first-passage",
            model_id: "A0",
            model_family: ModelFamily::AnalyticalFirstPassage,
            model_version: BARRIER_SURFACE_VERSION,
            authority: BARRIER_SURFACE_AUTHORITY,
            artifact_filename: None,
        },
        FrozenV3Control {
            id: V3ControlId::A1,
            name: "Empirical discrete hazard",
            model_id: "A1",
            model_family: ModelFamily::EmpiricalHazard,
            model_version: BARRIER_HAZARD_MODEL_VERSION,
            authority: BARRIER_HAZARD_AUTHORITY,
            artifact_filename: Some("barrier-hazard-shadow.json"),
        },
        FrozenV3Control {
            id: V3ControlId::A2,
            name: "Conditional stump hazard",
            model_id: "A2",
            model_family: ModelFamily::ConditionalHazard,
            model_version: CONDITIONAL_HAZARD_MODEL_VERSION,
            authority: crate::intelligence::CONDITIONAL_HAZARD_AUTHORITY,
            artifact_filename: Some("conditional-hazard-shadow.json"),
        },
        FrozenV3Control {
            id: V3ControlId::A3,
            name: "Current shadow router",
            model_id: "A3",
            model_family: ModelFamily::ShadowRouter,
            model_version: BARRIER_ROUTER_MODEL_VERSION,
            authority: crate::intelligence::BARRIER_ROUTER_AUTHORITY,
            artifact_filename: Some("barrier-router-shadow.json"),
        },
        FrozenV3Control {
            id: V3ControlId::A4,
            name: "Current competing-risk model",
            model_id: "A4",
            model_family: ModelFamily::CompetingRisk,
            model_version: COMPETING_RISK_MODEL_VERSION,
            authority: crate::intelligence::COMPETING_RISK_AUTHORITY,
            artifact_filename: Some("competing-risk-shadow.json"),
        },
        FrozenV3Control {
            id: V3ControlId::A5,
            name: "Current joint price/IV challenger",
            model_id: "A5",
            model_family: ModelFamily::JointPriceIv,
            model_version: JOINT_PRICE_IV_MODEL_VERSION,
            authority: crate::intelligence::JOINT_PRICE_IV_AUTHORITY,
            artifact_filename: Some("joint-price-iv-shadow.json"),
        },
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelIdentity {
    pub forecast_id: PredictionId,
    pub campaign_id: String,
    pub model_id: String,
    pub model_family: ModelFamily,
    pub model_version: String,
    pub model_artifact_hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCausality {
    pub training_cutoff: String,
    pub feature_cutoff: DateTime<Utc>,
    pub decision_timestamp: DateTime<Utc>,
    pub feature_contract_version: String,
    pub training_data_hash: String,
    pub generated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelContext {
    pub symbol: String,
    pub horizon_seconds: u32,
    pub regime: MarketRegime,
    pub session_phase: SessionPhase,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelBarrierPoint {
    pub side: BarrierSide,
    pub price: f64,
    pub normalized_distance: f64,
    pub probability_touch: Option<f64>,
    pub probability_terminal_cross: Option<f64>,
    pub touch_time_p25_seconds: Option<f64>,
    pub touch_time_p50_seconds: Option<f64>,
    pub touch_time_p75_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelBarrierSurface {
    pub version: String,
    pub authority: String,
    pub points: Vec<ModelBarrierPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TouchTimeDistribution {
    pub p25_seconds: Option<f64>,
    pub p50_seconds: Option<f64>,
    pub p75_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompetingRiskPartition {
    pub target_first: f64,
    pub stop_first: f64,
    pub neither: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IvForecast {
    pub atm_iv_change: f64,
    pub skew_change: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRawForecast {
    pub probability_up: Option<f64>,
    pub expected_return: Option<f64>,
    pub return_quantiles: Option<ReturnQuantiles>,
    pub barrier_surface: Option<ModelBarrierSurface>,
    pub touch_time_distribution: Option<TouchTimeDistribution>,
    pub competing_risk: Option<CompetingRiskPartition>,
    pub iv_forecast: Option<IvForecast>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUncertainty {
    pub aleatoric: Option<f64>,
    pub epistemic: Option<f64>,
    pub ood_score: Option<f64>,
    pub model_status: V4ModelStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelAuthority {
    pub research_authority: String,
    pub router_eligible: bool,
    pub pruning_eligible: bool,
    pub authority_reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelForecast {
    pub identity: ModelIdentity,
    pub causality: ModelCausality,
    pub context: ModelContext,
    pub raw: ModelRawForecast,
    pub uncertainty: ModelUncertainty,
    pub authority: ModelAuthority,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServedForecast {
    pub served_id: PredictionId,
    pub parent_forecast_id: PredictionId,
    pub source_model_forecast_ids: Vec<PredictionId>,
    pub contract_version: String,
    pub symbol: String,
    pub decision_timestamp: DateTime<Utc>,
    pub horizon_seconds: u32,
    pub probability_up: f64,
    pub expected_return: f64,
    pub return_quantiles: ReturnQuantiles,
    pub barrier_surface_version: String,
    pub barrier_surface_authority: String,
    pub consensus_agreement: f64,
    pub consensus_dispersion: f64,
    pub acceptance_state: ServedAcceptanceState,
    pub acceptance_reason: String,
    pub source_model_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelForecastSet {
    pub contract_version: String,
    pub parent_forecast_id: PredictionId,
    pub symbol: String,
    pub decision_timestamp: DateTime<Utc>,
    pub served: ServedForecast,
    pub forecasts: Vec<ModelForecast>,
}

impl ModelForecast {
    /// Rejects incomplete lineage, future cutoffs, or malformed probabilities.
    ///
    /// # Errors
    /// Returns [`TastyCastError::InvalidV4Contract`] when the contract is not lineage-complete.
    pub fn validate(&self) -> Result<(), TastyCastError> {
        if self.identity.campaign_id.trim().is_empty()
            || self.identity.model_id.trim().is_empty()
            || self.identity.model_version.trim().is_empty()
            || self.identity.model_artifact_hash.len() != 64
            || self.causality.training_cutoff.trim().is_empty()
            || self.causality.feature_contract_version.trim().is_empty()
            || self.causality.training_data_hash.trim().is_empty()
            || self.context.symbol.trim().is_empty()
            || self.context.horizon_seconds == 0
            || self.causality.feature_cutoff > self.causality.decision_timestamp
            || self.causality.generated_at != self.causality.decision_timestamp
            || self.authority.router_eligible
            || self.authority.pruning_eligible
        {
            return Err(TastyCastError::InvalidV4Contract);
        }
        let cutoff = NaiveDate::parse_from_str(&self.causality.training_cutoff, "%Y-%m-%d")
            .map_err(|_| TastyCastError::InvalidV4Contract)?;
        if cutoff > self.causality.decision_timestamp.date_naive() {
            return Err(TastyCastError::InvalidV4Contract);
        }
        if let Some(probability) = self.raw.probability_up
            && !(0.0..=1.0).contains(&probability)
        {
            return Err(TastyCastError::InvalidV4Contract);
        }
        if let Some(risk) = &self.raw.competing_risk {
            let total = risk.target_first + risk.stop_first + risk.neither;
            if ![risk.target_first, risk.stop_first, risk.neither]
                .iter()
                .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
                || (total - 1.0).abs() > 1e-9
            {
                return Err(TastyCastError::InvalidV4Contract);
            }
        }
        if let Some(surface) = &self.raw.barrier_surface {
            for point in &surface.points {
                if point
                    .probability_touch
                    .is_some_and(|value| !(0.0..=1.0).contains(&value))
                    || point
                        .probability_terminal_cross
                        .is_some_and(|value| !(0.0..=1.0).contains(&value))
                {
                    return Err(TastyCastError::InvalidV4Contract);
                }
            }
        }
        Ok(())
    }
}

impl ServedForecast {
    /// Rejects a served wrapper that claims router or pruning rights.
    ///
    /// # Errors
    /// Returns [`TastyCastError::InvalidV4Contract`] when the wrapper is malformed.
    pub fn validate(&self) -> Result<(), TastyCastError> {
        if self.contract_version != V4_SERVED_CONTRACT_VERSION
            || self.symbol.trim().is_empty()
            || self.horizon_seconds == 0
            || !(0.0..=1.0).contains(&self.probability_up)
            || self.barrier_surface_authority != BARRIER_SURFACE_AUTHORITY
            || self.barrier_surface_version != BARRIER_SURFACE_VERSION
        {
            return Err(TastyCastError::InvalidV4Contract);
        }
        Ok(())
    }
}

/// Emits one lineage-complete `ModelForecast` per frozen control (and attached path challengers).
///
/// # Errors
/// Returns an error when a produced contract fails validation.
#[allow(clippy::too_many_lines)]
pub fn emit_control_model_forecasts(
    forecast: &TastyCastForecast,
) -> Result<Vec<ModelForecast>, TastyCastError> {
    let mut forecasts = Vec::new();
    let controls = frozen_v3_controls();
    forecasts.extend(emit_barrier_control(
        forecast,
        controls[0],
        analytical_slice,
    ));
    forecasts.extend(emit_barrier_control(forecast, controls[1], empirical_slice));
    forecasts.extend(emit_barrier_control(
        forecast,
        controls[2],
        conditional_slice,
    ));
    forecasts.extend(emit_barrier_control(forecast, controls[3], routed_slice));
    forecasts.extend(emit_competing_risk_control(forecast, controls[4]));
    forecasts.extend(emit_joint_iv_control(forecast, controls[5]));
    forecasts.extend(emit_path_challengers(forecast));
    for item in &forecasts {
        item.validate()?;
    }
    Ok(forecasts)
}

/// Wraps the incumbent served `TastyCastForecast` without mutating it.
///
/// # Errors
/// Returns an error when the 300-second horizon or analytical surface is missing.
pub fn wrap_incumbent_served_forecast(
    forecast: &TastyCastForecast,
    source_model_forecast_ids: &[PredictionId],
) -> Result<ServedForecast, TastyCastError> {
    let horizon = forecast
        .horizon(REFERENCE_HORIZON_SECONDS)
        .ok_or(TastyCastError::InvalidV4Contract)?;
    let surface = forecast
        .barrier_surface
        .as_ref()
        .ok_or(TastyCastError::InvalidV4Contract)?;
    let (acceptance_state, acceptance_reason) = match forecast.uncertainty_state.as_ref() {
        Some(state) => (
            match state.authority_state {
                ForecastAuthorityState::Normal => ServedAcceptanceState::Normal,
                ForecastAuthorityState::Degraded => ServedAcceptanceState::Degraded,
                ForecastAuthorityState::Abstain => ServedAcceptanceState::Abstain,
            },
            state.reasons.join(","),
        ),
        None => (
            ServedAcceptanceState::Degraded,
            "V4_INCUMBENT_UNCERTAINTY_UNPUBLISHED".to_owned(),
        ),
    };
    let served = ServedForecast {
        served_id: PredictionId::derived(&format!(
            "{}/{V4_SERVED_CONTRACT_VERSION}",
            forecast.forecast_id
        )),
        parent_forecast_id: forecast.forecast_id,
        source_model_forecast_ids: source_model_forecast_ids.to_vec(),
        contract_version: V4_SERVED_CONTRACT_VERSION.to_owned(),
        symbol: forecast.symbol.clone(),
        decision_timestamp: forecast.decision_timestamp,
        horizon_seconds: REFERENCE_HORIZON_SECONDS,
        probability_up: horizon.probability_up,
        expected_return: horizon.expected_return,
        return_quantiles: horizon.return_quantiles.clone(),
        barrier_surface_version: surface.version.clone(),
        barrier_surface_authority: surface.authority.clone(),
        consensus_agreement: horizon.direction_agreement,
        consensus_dispersion: horizon.forecast_dispersion,
        acceptance_state,
        acceptance_reason,
        source_model_count: source_model_forecast_ids.len(),
    };
    served.validate()?;
    Ok(served)
}

/// Builds the dual-write research payload for one served forecast vintage.
///
/// # Errors
/// Returns an error when control emission or the served wrapper fails validation.
pub fn emit_model_forecast_set(
    forecast: &TastyCastForecast,
) -> Result<ModelForecastSet, TastyCastError> {
    let forecasts = emit_control_model_forecasts(forecast)?;
    let source_ids = forecasts
        .iter()
        .map(|item| item.identity.forecast_id)
        .collect::<Vec<_>>();
    Ok(ModelForecastSet {
        contract_version: V4_CONTRACT_VERSION.to_owned(),
        parent_forecast_id: forecast.forecast_id,
        symbol: forecast.symbol.clone(),
        decision_timestamp: forecast.decision_timestamp,
        served: wrap_incumbent_served_forecast(forecast, &source_ids)?,
        forecasts,
    })
}

fn emit_barrier_control(
    forecast: &TastyCastForecast,
    control: FrozenV3Control,
    slice: fn(&BarrierForecast, u32) -> Option<ModelBarrierPoint>,
) -> Vec<ModelForecast> {
    let Some(surface) = forecast.barrier_surface.as_ref() else {
        return vec![unavailable_stub(
            forecast,
            control,
            REFERENCE_HORIZON_SECONDS,
        )];
    };
    let mut points_by_horizon = BARRIER_TIME_GRID_SECONDS
        .into_iter()
        .map(|horizon| (horizon, Vec::new()))
        .collect::<Vec<_>>();
    for barrier in &surface.barriers {
        for (horizon, points) in &mut points_by_horizon {
            if let Some(point) = slice(barrier, *horizon) {
                points.push(point);
            }
        }
    }
    if points_by_horizon
        .iter()
        .all(|(_, points)| points.is_empty())
    {
        return vec![unavailable_stub(
            forecast,
            control,
            REFERENCE_HORIZON_SECONDS,
        )];
    }
    points_by_horizon
        .into_iter()
        .filter(|(_, points)| !points.is_empty())
        .map(|(horizon, points)| {
            let touch_time_distribution = points
                .iter()
                .find(|point| {
                    point.side == BarrierSide::Upside
                        && (point.normalized_distance - 1.0).abs() < 1e-9
                })
                .map(|point| TouchTimeDistribution {
                    p25_seconds: point.touch_time_p25_seconds,
                    p50_seconds: point.touch_time_p50_seconds,
                    p75_seconds: point.touch_time_p75_seconds,
                });
            available_model(
                forecast,
                control,
                horizon,
                ModelRawForecast {
                    probability_up: horizon_probability_up(forecast, horizon),
                    expected_return: horizon_expected_return(forecast, horizon),
                    return_quantiles: horizon_quantiles(forecast, horizon),
                    barrier_surface: Some(ModelBarrierSurface {
                        version: control.model_version.to_owned(),
                        authority: control.authority.to_owned(),
                        points,
                    }),
                    touch_time_distribution,
                    competing_risk: None,
                    iv_forecast: None,
                },
            )
        })
        .collect()
}

fn emit_competing_risk_control(
    forecast: &TastyCastForecast,
    control: FrozenV3Control,
) -> Vec<ModelForecast> {
    let mut horizons = forecast
        .competing_risks
        .iter()
        .map(|item| item.horizon_seconds)
        .collect::<Vec<_>>();
    horizons.sort_unstable();
    horizons.dedup();
    if horizons.is_empty() {
        return vec![unavailable_stub(
            forecast,
            control,
            REFERENCE_HORIZON_SECONDS,
        )];
    }
    horizons
        .into_iter()
        .map(|horizon| {
            let selected = forecast
                .competing_risks
                .iter()
                .filter(|item| item.horizon_seconds == horizon)
                .min_by(|left, right| {
                    preferred_risk_key(left.target_side, left.normalized_distance).total_cmp(
                        &preferred_risk_key(right.target_side, right.normalized_distance),
                    )
                });
            let competing_risk = selected.map(|item| CompetingRiskPartition {
                target_first: item.probability_target_first,
                stop_first: item.probability_stop_first,
                neither: item.probability_neither,
            });
            available_model(
                forecast,
                control,
                horizon,
                ModelRawForecast {
                    probability_up: None,
                    expected_return: None,
                    return_quantiles: None,
                    barrier_surface: None,
                    touch_time_distribution: None,
                    competing_risk,
                    iv_forecast: None,
                },
            )
        })
        .collect()
}

fn emit_joint_iv_control(
    forecast: &TastyCastForecast,
    control: FrozenV3Control,
) -> Vec<ModelForecast> {
    if forecast.joint_price_iv.is_empty() {
        return vec![unavailable_stub(
            forecast,
            control,
            REFERENCE_HORIZON_SECONDS,
        )];
    }
    forecast
        .joint_price_iv
        .iter()
        .map(|item| {
            available_model(
                forecast,
                control,
                item.horizon_seconds,
                ModelRawForecast {
                    probability_up: None,
                    expected_return: Some(item.expected_price_return),
                    return_quantiles: None,
                    barrier_surface: None,
                    touch_time_distribution: None,
                    competing_risk: None,
                    iv_forecast: Some(IvForecast {
                        atm_iv_change: item.expected_iv_change_points,
                        skew_change: item.expected_skew_change,
                    }),
                },
            )
        })
        .collect()
}

fn emit_path_challengers(forecast: &TastyCastForecast) -> Vec<ModelForecast> {
    forecast
        .path_challengers
        .iter()
        .map(|challenger| path_challenger_forecast(forecast, challenger))
        .collect()
}

fn path_challenger_forecast(
    forecast: &TastyCastForecast,
    challenger: &ShadowPathChallenger,
) -> ModelForecast {
    let (model_id, family) = match challenger.kind {
        PathChallengerKind::Temporal => ("PATH_TEMPORAL", ModelFamily::Temporal),
        PathChallengerKind::TimesFm3 | PathChallengerKind::Chronos2 => {
            ("PATH_FOUNDATION", ModelFamily::Foundation)
        }
    };
    let hash = digest_parts(&[
        &challenger.model_version,
        &challenger.authority,
        &challenger.horizon_seconds.to_string(),
    ]);
    let forecast_id = PredictionId::derived(&format!(
        "{}/{model_id}/{}/{V4_CONTRACT_VERSION}",
        forecast.forecast_id, challenger.horizon_seconds
    ));
    ModelForecast {
        identity: ModelIdentity {
            forecast_id,
            campaign_id: V3_CONTROL_CAMPAIGN_ID.to_owned(),
            model_id: model_id.to_owned(),
            model_family: family,
            model_version: challenger.model_version.clone(),
            model_artifact_hash: hash.clone(),
        },
        causality: causality(
            forecast,
            forecast.decision_timestamp.date_naive() - chrono::Duration::days(1),
            hash,
        ),
        context: context(forecast, challenger.horizon_seconds),
        raw: ModelRawForecast {
            probability_up: Some(challenger.probability_up),
            expected_return: Some(challenger.expected_return),
            return_quantiles: Some(challenger.return_quantiles.clone()),
            barrier_surface: None,
            touch_time_distribution: None,
            competing_risk: None,
            iv_forecast: None,
        },
        uncertainty: ModelUncertainty {
            aleatoric: None,
            epistemic: None,
            ood_score: ood_score(forecast),
            model_status: V4ModelStatus::Available,
        },
        authority: ModelAuthority {
            research_authority: PATH_CHALLENGER_AUTHORITY.to_owned(),
            router_eligible: false,
            pruning_eligible: false,
            authority_reason: "V4_PATH_CHALLENGER_SHADOW_ONLY".to_owned(),
        },
    }
}

fn analytical_slice(barrier: &BarrierForecast, horizon: u32) -> Option<ModelBarrierPoint> {
    barrier_point(barrier, horizon, |item| {
        (
            Some(item.probability_touch),
            Some(item.probability_terminal_cross),
        )
    })
}

fn empirical_slice(barrier: &BarrierForecast, horizon: u32) -> Option<ModelBarrierPoint> {
    let challenger = barrier.challenger.as_ref()?;
    let probability = challenger
        .probabilities
        .iter()
        .find(|item| item.horizon_seconds == horizon)?;
    Some(ModelBarrierPoint {
        side: barrier.side,
        price: barrier.price,
        normalized_distance: barrier.normalized_distance,
        probability_touch: Some(probability.probability_touch),
        probability_terminal_cross: Some(probability.probability_terminal_cross),
        touch_time_p25_seconds: challenger.touch_time_p25_seconds,
        touch_time_p50_seconds: challenger.touch_time_p50_seconds,
        touch_time_p75_seconds: challenger.touch_time_p75_seconds,
    })
}

fn conditional_slice(barrier: &BarrierForecast, horizon: u32) -> Option<ModelBarrierPoint> {
    let challenger = barrier.conditional_challenger.as_ref()?;
    let probability = challenger
        .probabilities
        .iter()
        .find(|item| item.horizon_seconds == horizon)?;
    Some(ModelBarrierPoint {
        side: barrier.side,
        price: barrier.price,
        normalized_distance: barrier.normalized_distance,
        probability_touch: Some(probability.probability_touch),
        probability_terminal_cross: Some(probability.probability_terminal_cross),
        touch_time_p25_seconds: None,
        touch_time_p50_seconds: challenger.touch_time_p50_seconds,
        touch_time_p75_seconds: None,
    })
}

fn routed_slice(barrier: &BarrierForecast, horizon: u32) -> Option<ModelBarrierPoint> {
    let challenger = barrier.routed_challenger.as_ref()?;
    let probability = challenger
        .probabilities
        .iter()
        .find(|item| item.horizon_seconds == horizon)?;
    Some(ModelBarrierPoint {
        side: barrier.side,
        price: barrier.price,
        normalized_distance: barrier.normalized_distance,
        probability_touch: Some(probability.probability_touch),
        probability_terminal_cross: None,
        touch_time_p25_seconds: None,
        touch_time_p50_seconds: None,
        touch_time_p75_seconds: None,
    })
}

fn barrier_point(
    barrier: &BarrierForecast,
    horizon: u32,
    probabilities: impl Fn(&crate::BarrierHorizonProbability) -> (Option<f64>, Option<f64>),
) -> Option<ModelBarrierPoint> {
    let item = barrier
        .probabilities
        .iter()
        .find(|item| item.horizon_seconds == horizon)?;
    let (probability_touch, probability_terminal_cross) = probabilities(item);
    Some(ModelBarrierPoint {
        side: barrier.side,
        price: barrier.price,
        normalized_distance: barrier.normalized_distance,
        probability_touch,
        probability_terminal_cross,
        touch_time_p25_seconds: barrier.touch_time_p25_seconds,
        touch_time_p50_seconds: barrier.touch_time_p50_seconds,
        touch_time_p75_seconds: barrier.touch_time_p75_seconds,
    })
}

fn available_model(
    forecast: &TastyCastForecast,
    control: FrozenV3Control,
    horizon: u32,
    raw: ModelRawForecast,
) -> ModelForecast {
    let hash = digest_parts(&[
        control.model_version,
        control.authority,
        &horizon.to_string(),
    ]);
    let training_cutoff = if control.id == V3ControlId::A0 {
        forecast.decision_timestamp.date_naive()
    } else {
        forecast.decision_timestamp.date_naive() - chrono::Duration::days(1)
    };
    ModelForecast {
        identity: ModelIdentity {
            forecast_id: PredictionId::derived(&format!(
                "{}/{}/{horizon}/{V4_CONTRACT_VERSION}",
                forecast.forecast_id, control.model_id
            )),
            campaign_id: V3_CONTROL_CAMPAIGN_ID.to_owned(),
            model_id: control.model_id.to_owned(),
            model_family: control.model_family,
            model_version: control.model_version.to_owned(),
            model_artifact_hash: hash.clone(),
        },
        causality: causality(forecast, training_cutoff, hash),
        context: context(forecast, horizon),
        raw,
        uncertainty: ModelUncertainty {
            aleatoric: None,
            epistemic: None,
            ood_score: ood_score(forecast),
            model_status: V4ModelStatus::Available,
        },
        authority: ModelAuthority {
            research_authority: control.authority.to_owned(),
            router_eligible: false,
            pruning_eligible: false,
            authority_reason: "V4_FROZEN_CONTROL_RESEARCH_ONLY".to_owned(),
        },
    }
}

fn unavailable_stub(
    forecast: &TastyCastForecast,
    control: FrozenV3Control,
    horizon: u32,
) -> ModelForecast {
    let hash = digest_parts(&[control.model_version, "UNAVAILABLE", &horizon.to_string()]);
    ModelForecast {
        identity: ModelIdentity {
            forecast_id: PredictionId::derived(&format!(
                "{}/{}/{horizon}/{V4_CONTRACT_VERSION}/unavailable",
                forecast.forecast_id, control.model_id
            )),
            campaign_id: V3_CONTROL_CAMPAIGN_ID.to_owned(),
            model_id: control.model_id.to_owned(),
            model_family: control.model_family,
            model_version: control.model_version.to_owned(),
            model_artifact_hash: hash.clone(),
        },
        causality: causality(
            forecast,
            forecast.decision_timestamp.date_naive() - chrono::Duration::days(1),
            hash,
        ),
        context: context(forecast, horizon),
        raw: ModelRawForecast {
            probability_up: None,
            expected_return: None,
            return_quantiles: None,
            barrier_surface: None,
            touch_time_distribution: None,
            competing_risk: None,
            iv_forecast: None,
        },
        uncertainty: ModelUncertainty {
            aleatoric: None,
            epistemic: None,
            ood_score: ood_score(forecast),
            model_status: V4ModelStatus::Unavailable,
        },
        authority: ModelAuthority {
            research_authority: control.authority.to_owned(),
            router_eligible: false,
            pruning_eligible: false,
            authority_reason: "V4_CONTROL_UNAVAILABLE_NO_ATTACHED_ARTIFACT".to_owned(),
        },
    }
}

fn causality(
    forecast: &TastyCastForecast,
    training_cutoff: NaiveDate,
    training_data_hash: String,
) -> ModelCausality {
    ModelCausality {
        training_cutoff: training_cutoff.to_string(),
        feature_cutoff: forecast.decision_timestamp,
        decision_timestamp: forecast.decision_timestamp,
        feature_contract_version: forecast.market_state.as_ref().map_or_else(
            || "TASTYCAST_ENSEMBLE_FEATURES_V1".to_owned(),
            |_| MARKET_STATE_VERSION.to_owned(),
        ),
        training_data_hash,
        generated_at: forecast.decision_timestamp,
    }
}

fn context(forecast: &TastyCastForecast, horizon_seconds: u32) -> ModelContext {
    ModelContext {
        symbol: forecast.symbol.clone(),
        horizon_seconds,
        regime: forecast.regime,
        session_phase: session_phase(forecast.decision_timestamp),
    }
}

fn horizon_probability_up(forecast: &TastyCastForecast, horizon: u32) -> Option<f64> {
    forecast.horizon(horizon).map(|item| item.probability_up)
}

fn horizon_expected_return(forecast: &TastyCastForecast, horizon: u32) -> Option<f64> {
    forecast.horizon(horizon).map(|item| item.expected_return)
}

fn horizon_quantiles(forecast: &TastyCastForecast, horizon: u32) -> Option<ReturnQuantiles> {
    forecast
        .horizon(horizon)
        .map(|item| item.return_quantiles.clone())
}

fn ood_score(forecast: &TastyCastForecast) -> Option<f64> {
    forecast
        .uncertainty_state
        .as_ref()
        .map(|state| f64::from(u8::from(state.out_of_distribution)))
}

fn preferred_risk_key(side: BarrierSide, distance: f64) -> f64 {
    let side_rank = if side == BarrierSide::Upside {
        0.0
    } else {
        10.0
    };
    side_rank + (distance - 1.0).abs()
}

fn digest_parts(parts: &[&str]) -> String {
    hex::encode(Sha256::digest(parts.join("/").as_bytes()))
}

#[must_use]
pub fn session_phase(timestamp: DateTime<Utc>) -> SessionPhase {
    let date = timestamp.date_naive();
    let utc_minutes = i32::try_from(timestamp.hour() * 60 + timestamp.minute()).unwrap_or_default();
    let eastern_minutes =
        (utc_minutes + eastern_utc_offset_hours(date).saturating_mul(60)).rem_euclid(1_440);
    match eastern_minutes {
        ..570 => SessionPhase::Premarket,
        570..585 => SessionPhase::Open0_15,
        585..600 => SessionPhase::Open15_30,
        600..630 => SessionPhase::Open30_60,
        630..690 => SessionPhase::Morning60_120,
        690..810 => SessionPhase::Midday,
        810..900 => SessionPhase::Afternoon,
        900..960 => SessionPhase::PowerHour,
        _ => SessionPhase::AfterHours,
    }
}

fn eastern_utc_offset_hours(date: NaiveDate) -> i32 {
    let second_sunday_march = nth_sunday(date.year(), 3, 2);
    let first_sunday_november = nth_sunday(date.year(), 11, 1);
    if date >= second_sunday_march && date < first_sunday_november {
        -4
    } else {
        -5
    }
}

fn nth_sunday(year: i32, month: u32, occurrence: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("valid calendar month");
    let days_until_sunday = (7 - first.weekday().num_days_from_sunday()) % 7;
    let day = 1 + days_until_sunday + 7 * occurrence.saturating_sub(1);
    NaiveDate::from_ymd_opt(year, month, day).expect("valid US DST transition")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BARRIER_HAZARD_MODEL_SCHEMA_VERSION, BarrierHazardBin, BarrierHazardInterval,
        BarrierHazardModelArtifact, attach_barrier_hazard_challenger, attach_barrier_surface,
        forecast_at,
    };
    use crate::{TastyCastConfig, intelligence::MARKET_STATE_VERSION};
    use chrono::Duration;
    use tasty6_core::{SnapshotId, canonical_json};
    use tasty6_prediction::PriceSample;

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

    fn served_forecast() -> TastyCastForecast {
        let input = samples(80, 0.01);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        attach_barrier_surface(&mut forecast).unwrap();
        forecast
    }

    #[test]
    fn frozen_controls_match_v3_identities() {
        let controls = frozen_v3_controls();
        assert_eq!(controls[0].model_version, BARRIER_SURFACE_VERSION);
        assert_eq!(controls[0].authority, BARRIER_SURFACE_AUTHORITY);
        assert_eq!(controls[1].model_version, BARRIER_HAZARD_MODEL_VERSION);
        assert_eq!(controls[1].authority, BARRIER_HAZARD_AUTHORITY);
        assert_eq!(controls[2].model_version, CONDITIONAL_HAZARD_MODEL_VERSION);
        assert_eq!(
            controls[2].authority,
            crate::intelligence::CONDITIONAL_HAZARD_AUTHORITY
        );
        assert_eq!(controls[3].model_version, BARRIER_ROUTER_MODEL_VERSION);
        assert_eq!(controls[4].model_version, COMPETING_RISK_MODEL_VERSION);
        assert_eq!(controls[5].model_version, JOINT_PRICE_IV_MODEL_VERSION);
        assert!(controls.iter().all(|control| !matches!(
            control.model_family,
            ModelFamily::HistoricalAnalog | ModelFamily::Foundation
        )));
    }

    #[test]
    fn session_phase_matches_v31_dst_aware_buckets() {
        let open = DateTime::parse_from_rfc3339("2026-09-18T13:35:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(session_phase(open), SessionPhase::Open0_15);
        let winter = DateTime::parse_from_rfc3339("2026-01-16T14:35:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(session_phase(winter), SessionPhase::Open0_15);
    }

    #[test]
    fn a0_model_forecasts_copy_the_analytical_surface() {
        let forecast = served_forecast();
        let models = emit_control_model_forecasts(&forecast).unwrap();
        let a0 = models
            .iter()
            .filter(|item| item.identity.model_id == "A0")
            .collect::<Vec<_>>();
        assert_eq!(a0.len(), BARRIER_TIME_GRID_SECONDS.len());
        assert!(a0.iter().all(
            |item| item.uncertainty.model_status == V4ModelStatus::Available
                && item.authority.research_authority == BARRIER_SURFACE_AUTHORITY
                && !item.authority.router_eligible
                && !item.authority.pruning_eligible
        ));
        let three_hundred = a0
            .iter()
            .find(|item| item.context.horizon_seconds == 300)
            .unwrap();
        let surface = three_hundred.raw.barrier_surface.as_ref().unwrap();
        assert_eq!(
            surface.points.len(),
            forecast.barrier_surface.as_ref().unwrap().barriers.len()
        );
        let parent = forecast.horizon(300).unwrap();
        assert_eq!(
            three_hundred.raw.probability_up,
            Some(parent.probability_up)
        );
    }

    #[test]
    fn missing_challengers_emit_unavailable_stubs() {
        let forecast = served_forecast();
        let models = emit_control_model_forecasts(&forecast).unwrap();
        for model_id in ["A1", "A2", "A3", "A4", "A5"] {
            let items = models
                .iter()
                .filter(|item| item.identity.model_id == model_id)
                .collect::<Vec<_>>();
            assert_eq!(items.len(), 1);
            assert_eq!(
                items[0].uncertainty.model_status,
                V4ModelStatus::Unavailable
            );
            assert!(items[0].raw.barrier_surface.is_none());
        }
    }

    #[test]
    fn empirical_challenger_is_copied_as_a1() {
        let mut forecast = served_forecast();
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
            bins: vec![BarrierHazardBin {
                side: BarrierSide::Upside,
                normalized_distance: 1.0,
                episode_count: 1_000,
                intervals: intervals(0.10),
            }],
        };
        attach_barrier_hazard_challenger(&mut forecast, &artifact).unwrap();
        let models = emit_control_model_forecasts(&forecast).unwrap();
        let a1 = models
            .iter()
            .filter(|item| item.identity.model_id == "A1")
            .collect::<Vec<_>>();
        assert!(!a1.is_empty());
        assert!(a1.iter().all(
            |item| item.uncertainty.model_status == V4ModelStatus::Available
                && item.raw.barrier_surface.is_some()
        ));
    }

    #[test]
    fn served_wrapper_does_not_change_parent_forecast_or_surface_authority() {
        let forecast = served_forecast();
        let original = forecast.clone();
        let set = emit_model_forecast_set(&forecast).unwrap();
        assert_eq!(forecast, original);
        assert_eq!(
            set.served.barrier_surface_authority,
            BARRIER_SURFACE_AUTHORITY
        );
        assert_eq!(set.served.parent_forecast_id, forecast.forecast_id);
        assert_eq!(set.forecasts.len(), set.served.source_model_count);
        let first = canonical_json(&set).unwrap();
        let second = canonical_json(&set).unwrap();
        assert_eq!(first, second);
        assert_eq!(MARKET_STATE_VERSION, "TASTYCAST_CAUSAL_MARKET_STATE_V1");
    }
}
