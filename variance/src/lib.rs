//! Broker-agnostic strategy-expression policy for volatility evidence.

mod breakers;
mod qualification;

pub use breakers::*;
pub use qualification::*;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{PredictionId, VariancePermissionId};
use tasty6_options::SpreadKind;
use tasty6_structure::{EstimateConfidence, StructureState, VolatilityRegime};
use tasty6_volatility::{SurfaceAuthority, VolatilityState, VolatilityStateAuthority};
use thiserror::Error;

pub const VARIANCE_STRATEGY_AUTHORITY: &str = "SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastBias {
    Bullish,
    Bearish,
    Neutral,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForecastView {
    pub prediction_id: PredictionId,
    pub probability_up: f64,
    pub expected_absolute_move_fraction: f64,
    pub accepted: bool,
}

impl ForecastView {
    #[must_use]
    pub fn bias(&self, directional_threshold: f64) -> ForecastBias {
        if self.probability_up >= directional_threshold {
            ForecastBias::Bullish
        } else if self.probability_up <= 1.0 - directional_threshold {
            ForecastBias::Bearish
        } else {
            ForecastBias::Neutral
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariancePermissionPolicy {
    pub minimum_short_vrp_star: f64,
    pub maximum_long_vrp_star: f64,
    pub maximum_vov_for_short: f64,
    pub maximum_jump_score_for_short: f64,
    pub policy_version: &'static str,
}

impl Default for VariancePermissionPolicy {
    fn default() -> Self {
        Self {
            minimum_short_vrp_star: 0.005,
            maximum_long_vrp_star: -0.0025,
            maximum_vov_for_short: 0.08,
            maximum_jump_score_for_short: 0.50,
            policy_version: "VARIANCE_PERMISSION_SHADOW_V1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct VariancePermission {
    pub permission_id: VariancePermissionId,
    pub evaluated_at: DateTime<Utc>,
    pub allow_short_variance: bool,
    pub allow_long_variance: bool,
    pub surface_healthy: bool,
    pub regime: VolatilityRegime,
    pub stress: bool,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StrategyExpression {
    DirectionalDebit,
    DirectionalDefinedRiskCredit,
    DefinedRiskShortVariance,
    LongConvexity,
    Abstain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DefinedRiskTemplate {
    BullCallDebit,
    BearPutDebit,
    BullPutCredit,
    BearCallCredit,
    IronCondor,
    IronButterfly,
    LongStraddle,
    LongStrangle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrategyExpressionDecision {
    pub prediction_id: PredictionId,
    pub evaluated_at: DateTime<Utc>,
    pub forecast_bias: ForecastBias,
    pub expression: StrategyExpression,
    pub permitted_templates: Vec<DefinedRiskTemplate>,
    pub reason_codes: Vec<String>,
    pub selector_version: String,
    pub authority: String,
}

/// Maps a shadow expression into structures already supported by the deterministic candidate lab.
/// Long straddles/strangles intentionally return no executable kind until their atomic candidate
/// and payoff model is implemented and qualified.
#[must_use]
pub fn supported_spread_kinds(decision: &StrategyExpressionDecision) -> Vec<SpreadKind> {
    decision
        .permitted_templates
        .iter()
        .filter_map(|template| match template {
            DefinedRiskTemplate::BullCallDebit => Some(SpreadKind::BullCallDebit),
            DefinedRiskTemplate::BearPutDebit => Some(SpreadKind::BearPutDebit),
            DefinedRiskTemplate::BullPutCredit => Some(SpreadKind::BullPutCredit),
            DefinedRiskTemplate::BearCallCredit => Some(SpreadKind::BearCallCredit),
            DefinedRiskTemplate::IronCondor => Some(SpreadKind::IronCondor),
            DefinedRiskTemplate::IronButterfly => Some(SpreadKind::IronButterfly),
            DefinedRiskTemplate::LongStraddle | DefinedRiskTemplate::LongStrangle => None,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum VariancePolicyError {
    #[error("variance permission or selector input is invalid")]
    InvalidInput,
}

/// Computes strategy-local variance permissions. It has no effect on global trading authority.
///
/// # Errors
///
/// Returns an error for non-finite volatility state or invalid permission policy.
pub fn evaluate_permission(
    volatility: &VolatilityState,
    surface_authority: SurfaceAuthority,
    structure: Option<&StructureState>,
    evaluated_at: DateTime<Utc>,
    policy: VariancePermissionPolicy,
) -> Result<VariancePermission, VariancePolicyError> {
    if !volatility.vrp_star.is_finite()
        || !volatility.volatility_of_volatility.is_finite()
        || !volatility.jump_score.is_finite()
        || policy.minimum_short_vrp_star < 0.0
        || policy.maximum_long_vrp_star > 0.0
        || policy.policy_version.trim().is_empty()
    {
        return Err(VariancePolicyError::InvalidInput);
    }
    let surface_healthy = surface_authority == SurfaceAuthority::HealthyResearch
        && volatility.authority == VolatilityStateAuthority::HealthyResearch;
    let regime = structure.map_or(VolatilityRegime::Unknown, |value| value.confirmed_regime);
    let stress = matches!(regime, VolatilityRegime::VovStress | VolatilityRegime::Jump)
        || volatility.volatility_of_volatility > policy.maximum_vov_for_short
        || volatility.jump_score > policy.maximum_jump_score_for_short;
    let allow_short_variance =
        surface_healthy && !stress && volatility.vrp_star >= policy.minimum_short_vrp_star;
    let allow_long_variance =
        surface_healthy && volatility.vrp_star <= policy.maximum_long_vrp_star;
    let mut reasons = Vec::new();
    if !surface_healthy {
        reasons.push("SURFACE_NOT_HEALTHY".to_owned());
    }
    if stress {
        reasons.push("VOLATILITY_STRESS".to_owned());
    }
    if volatility.vrp_star < policy.minimum_short_vrp_star {
        reasons.push("SHORT_VRP_STAR_BELOW_THRESHOLD".to_owned());
    }
    if volatility.vrp_star > policy.maximum_long_vrp_star {
        reasons.push("LONG_VARIANCE_NOT_CHEAP".to_owned());
    }
    if structure.is_some_and(|value| {
        value.confidence <= EstimateConfidence::Low
            && value.confirmed_regime != VolatilityRegime::Unknown
    }) {
        reasons.push("STRUCTURE_REGIME_LOW_CONFIDENCE".to_owned());
    }
    let identity = format!(
        "variance-permission/{}/{evaluated_at}/{allow_short_variance}/{allow_long_variance}/{}",
        volatility.volatility_state_id, policy.policy_version
    );
    Ok(VariancePermission {
        permission_id: VariancePermissionId::derived(&identity),
        evaluated_at,
        allow_short_variance,
        allow_long_variance,
        surface_healthy,
        regime,
        stress,
        reason_codes: reasons,
        policy_version: policy.policy_version.to_owned(),
        authority: VARIANCE_STRATEGY_AUTHORITY.to_owned(),
    })
}

/// Selects an option-expression family without changing the accepted `TastyCast` path forecast.
///
/// # Errors
///
/// Returns an error for invalid forecast probabilities, move size, or threshold.
pub fn select_expression(
    forecast: &ForecastView,
    volatility: &VolatilityState,
    permission: &VariancePermission,
    evaluated_at: DateTime<Utc>,
    directional_threshold: f64,
) -> Result<StrategyExpressionDecision, VariancePolicyError> {
    if !forecast.probability_up.is_finite()
        || !(0.0..=1.0).contains(&forecast.probability_up)
        || !forecast.expected_absolute_move_fraction.is_finite()
        || forecast.expected_absolute_move_fraction < 0.0
        || !directional_threshold.is_finite()
        || !(0.5..1.0).contains(&directional_threshold)
    {
        return Err(VariancePolicyError::InvalidInput);
    }
    let bias = forecast.bias(directional_threshold);
    let (expression, templates, reasons) = if forecast.accepted {
        match bias {
            ForecastBias::Neutral if permission.allow_short_variance => (
                StrategyExpression::DefinedRiskShortVariance,
                vec![
                    DefinedRiskTemplate::IronCondor,
                    DefinedRiskTemplate::IronButterfly,
                ],
                vec!["NEUTRAL_FORECAST_POSITIVE_VRP_STAR".to_owned()],
            ),
            ForecastBias::Neutral if permission.allow_long_variance => (
                StrategyExpression::LongConvexity,
                vec![
                    DefinedRiskTemplate::LongStraddle,
                    DefinedRiskTemplate::LongStrangle,
                ],
                vec!["NEUTRAL_FORECAST_NEGATIVE_VRP_STAR".to_owned()],
            ),
            ForecastBias::Bullish if volatility.vrp_star > 0.0 => (
                StrategyExpression::DirectionalDefinedRiskCredit,
                vec![DefinedRiskTemplate::BullPutCredit],
                vec!["BULLISH_FORECAST_RICH_VOLATILITY".to_owned()],
            ),
            ForecastBias::Bearish if volatility.vrp_star > 0.0 => (
                StrategyExpression::DirectionalDefinedRiskCredit,
                vec![DefinedRiskTemplate::BearCallCredit],
                vec!["BEARISH_FORECAST_RICH_VOLATILITY".to_owned()],
            ),
            ForecastBias::Bullish => (
                StrategyExpression::DirectionalDebit,
                vec![DefinedRiskTemplate::BullCallDebit],
                vec!["BULLISH_FORECAST_NON_RICH_VOLATILITY".to_owned()],
            ),
            ForecastBias::Bearish => (
                StrategyExpression::DirectionalDebit,
                vec![DefinedRiskTemplate::BearPutDebit],
                vec!["BEARISH_FORECAST_NON_RICH_VOLATILITY".to_owned()],
            ),
            ForecastBias::Neutral => (
                StrategyExpression::Abstain,
                Vec::new(),
                vec!["NEUTRAL_FORECAST_NO_VARIANCE_PERMISSION".to_owned()],
            ),
        }
    } else {
        (
            StrategyExpression::Abstain,
            Vec::new(),
            vec!["FORECAST_NOT_ACCEPTED".to_owned()],
        )
    };
    Ok(StrategyExpressionDecision {
        prediction_id: forecast.prediction_id,
        evaluated_at,
        forecast_bias: bias,
        expression,
        permitted_templates: templates,
        reason_codes: reasons,
        selector_version: "FORECAST_VOLATILITY_EXPRESSION_SHADOW_V1".to_owned(),
        authority: VARIANCE_STRATEGY_AUTHORITY.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty6_core::{VolSurfaceId, VolatilityStateId};

    fn state(vrp_star: f64) -> VolatilityState {
        VolatilityState {
            volatility_state_id: VolatilityStateId::derived("state"),
            source_surface_id: VolSurfaceId::derived("surface"),
            underlying_symbol: "SPX".to_owned(),
            evaluated_at: Utc::now(),
            horizon_seconds: 300,
            implied_annualized_variance: 0.04,
            expected_realized_annualized_variance: 0.03,
            raw_vrp: 0.01,
            vov_penalty: 0.0,
            jump_penalty: 0.0,
            hedge_penalty: 0.0,
            vrp_star,
            volatility_of_volatility: 0.02,
            jump_score: 0.1,
            authority: VolatilityStateAuthority::HealthyResearch,
            reason_codes: Vec::new(),
            variance_unit: "ANNUALIZED_DECIMAL_VARIANCE".to_owned(),
            rv_estimator_version: "rv".to_owned(),
            policy_version: "vrp".to_owned(),
        }
    }

    #[test]
    fn negative_vrp_blocks_short_but_not_directional_expression() {
        let volatility = state(-0.01);
        let permission = evaluate_permission(
            &volatility,
            SurfaceAuthority::HealthyResearch,
            None,
            Utc::now(),
            VariancePermissionPolicy::default(),
        )
        .unwrap();
        assert!(!permission.allow_short_variance);
        assert!(permission.allow_long_variance);
        let decision = select_expression(
            &ForecastView {
                prediction_id: PredictionId::derived("prediction"),
                probability_up: 0.70,
                expected_absolute_move_fraction: 0.01,
                accepted: true,
            },
            &volatility,
            &permission,
            Utc::now(),
            0.60,
        )
        .unwrap();
        assert_eq!(decision.expression, StrategyExpression::DirectionalDebit);
    }

    #[test]
    fn neutral_positive_vrp_selects_defined_risk_short_variance() {
        let volatility = state(0.02);
        let permission = evaluate_permission(
            &volatility,
            SurfaceAuthority::HealthyResearch,
            None,
            Utc::now(),
            VariancePermissionPolicy::default(),
        )
        .unwrap();
        let decision = select_expression(
            &ForecastView {
                prediction_id: PredictionId::derived("prediction"),
                probability_up: 0.51,
                expected_absolute_move_fraction: 0.005,
                accepted: true,
            },
            &volatility,
            &permission,
            Utc::now(),
            0.60,
        )
        .unwrap();
        assert_eq!(
            decision.expression,
            StrategyExpression::DefinedRiskShortVariance
        );
        assert!(
            decision
                .permitted_templates
                .contains(&DefinedRiskTemplate::IronCondor)
        );
        assert_eq!(
            supported_spread_kinds(&decision),
            vec![SpreadKind::IronCondor, SpreadKind::IronButterfly]
        );
    }
}
