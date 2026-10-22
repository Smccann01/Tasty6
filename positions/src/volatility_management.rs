use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{VariancePermissionId, VolSurfaceId, VolatilityStateId};
use thiserror::Error;

pub const VOLATILITY_MANAGEMENT_AUTHORITY: &str = "SHADOW_MANAGEMENT_ADVISORY_NO_ORDER_CAPABILITY";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VarianceExposure {
    ShortVariance,
    LongVariance,
    Directional,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VolatilityManagementAction {
    Hold,
    HedgeReview,
    RiskExitReview,
    ManagementBlocked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct VolatilityManagementInput {
    pub position_id: String,
    pub underlying_symbol: String,
    pub evaluated_at: DateTime<Utc>,
    pub entry_surface_id: VolSurfaceId,
    pub current_surface_id: VolSurfaceId,
    pub volatility_state_id: VolatilityStateId,
    pub permission_id: VariancePermissionId,
    pub exposure: VarianceExposure,
    pub surface_healthy: bool,
    pub stress: bool,
    pub allow_short_variance: bool,
    pub allow_long_variance: bool,
    pub entry_vrp_star: f64,
    pub current_vrp_star: f64,
    pub volatility_of_volatility: f64,
    pub jump_score: f64,
    pub projected_delta_error: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolatilityManagementPolicy {
    pub minimum_short_vrp_star: f64,
    pub maximum_long_vrp_star: f64,
    pub maximum_short_edge_decay: f64,
    pub maximum_vov: f64,
    pub maximum_jump_score: f64,
    pub maximum_projected_delta_error: f64,
    pub policy_version: &'static str,
}

impl Default for VolatilityManagementPolicy {
    fn default() -> Self {
        Self {
            minimum_short_vrp_star: 0.0,
            maximum_long_vrp_star: 0.0,
            maximum_short_edge_decay: 0.015,
            maximum_vov: 0.08,
            maximum_jump_score: 0.50,
            maximum_projected_delta_error: 150.0,
            policy_version: "VOLATILITY_POSITION_MANAGEMENT_SHADOW_V1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolatilityManagementDecision {
    pub position_id: String,
    pub evaluated_at: DateTime<Utc>,
    pub action: VolatilityManagementAction,
    pub reason_codes: Vec<String>,
    pub entry_surface_id: VolSurfaceId,
    pub current_surface_id: VolSurfaceId,
    pub volatility_state_id: VolatilityStateId,
    pub permission_id: VariancePermissionId,
    pub policy_version: String,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum VolatilityManagementError {
    #[error("volatility-management input or policy is invalid")]
    InvalidInput,
}

/// Produces a shadow-only management advisory. It cannot mutate a position or submit an order.
///
/// # Errors
///
/// Returns an error for missing identity, non-finite evidence, or invalid policy bounds.
pub fn evaluate_volatility_management(
    input: &VolatilityManagementInput,
    policy: VolatilityManagementPolicy,
) -> Result<VolatilityManagementDecision, VolatilityManagementError> {
    let numbers = [
        input.entry_vrp_star,
        input.current_vrp_star,
        input.volatility_of_volatility,
        input.jump_score,
        input.projected_delta_error,
        policy.minimum_short_vrp_star,
        policy.maximum_long_vrp_star,
        policy.maximum_short_edge_decay,
        policy.maximum_vov,
        policy.maximum_jump_score,
        policy.maximum_projected_delta_error,
    ];
    if input.position_id.trim().is_empty()
        || input.underlying_symbol.trim().is_empty()
        || policy.policy_version.trim().is_empty()
        || numbers.iter().any(|value| !value.is_finite())
        || input.volatility_of_volatility < 0.0
        || !(0.0..=1.0).contains(&input.jump_score)
        || policy.maximum_short_edge_decay < 0.0
        || policy.maximum_vov < 0.0
        || !(0.0..=1.0).contains(&policy.maximum_jump_score)
        || policy.maximum_projected_delta_error < 0.0
    {
        return Err(VolatilityManagementError::InvalidInput);
    }
    let mut reasons = Vec::new();
    let action = if !input.surface_healthy {
        reasons.push("SURFACE_UNHEALTHY_MANAGEMENT_BLOCKED".to_owned());
        VolatilityManagementAction::ManagementBlocked
    } else if input.stress
        || input.volatility_of_volatility > policy.maximum_vov
        || input.jump_score > policy.maximum_jump_score
    {
        reasons.push("VOLATILITY_STRESS_RISK_REVIEW".to_owned());
        VolatilityManagementAction::RiskExitReview
    } else {
        match input.exposure {
            VarianceExposure::ShortVariance
                if !input.allow_short_variance
                    || input.current_vrp_star < policy.minimum_short_vrp_star
                    || input.entry_vrp_star - input.current_vrp_star
                        > policy.maximum_short_edge_decay =>
            {
                reasons.push("SHORT_VARIANCE_EDGE_EXHAUSTED".to_owned());
                VolatilityManagementAction::RiskExitReview
            }
            VarianceExposure::LongVariance
                if !input.allow_long_variance
                    && input.current_vrp_star > policy.maximum_long_vrp_star =>
            {
                reasons.push("LONG_VARIANCE_EDGE_EXHAUSTED".to_owned());
                VolatilityManagementAction::RiskExitReview
            }
            _ if input.projected_delta_error.abs() > policy.maximum_projected_delta_error => {
                reasons.push("PROJECTED_DELTA_OUTSIDE_MANAGEMENT_BAND".to_owned());
                VolatilityManagementAction::HedgeReview
            }
            _ => {
                reasons.push("VOLATILITY_POSITION_WITHIN_POLICY".to_owned());
                VolatilityManagementAction::Hold
            }
        }
    };
    Ok(VolatilityManagementDecision {
        position_id: input.position_id.clone(),
        evaluated_at: input.evaluated_at,
        action,
        reason_codes: reasons,
        entry_surface_id: input.entry_surface_id,
        current_surface_id: input.current_surface_id,
        volatility_state_id: input.volatility_state_id,
        permission_id: input.permission_id,
        policy_version: policy.policy_version.to_owned(),
        authority: VOLATILITY_MANAGEMENT_AUTHORITY.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> VolatilityManagementInput {
        VolatilityManagementInput {
            position_id: "SIM/variance-1".to_owned(),
            underlying_symbol: "SPY".to_owned(),
            evaluated_at: Utc::now(),
            entry_surface_id: VolSurfaceId::derived("entry"),
            current_surface_id: VolSurfaceId::derived("current"),
            volatility_state_id: VolatilityStateId::derived("volatility"),
            permission_id: VariancePermissionId::derived("permission"),
            exposure: VarianceExposure::ShortVariance,
            surface_healthy: true,
            stress: false,
            allow_short_variance: true,
            allow_long_variance: false,
            entry_vrp_star: 0.025,
            current_vrp_star: 0.020,
            volatility_of_volatility: 0.02,
            jump_score: 0.10,
            projected_delta_error: 20.0,
        }
    }

    #[test]
    fn exhausted_short_variance_edge_requests_review_without_exiting() {
        let mut value = input();
        value.current_vrp_star = -0.001;
        value.allow_short_variance = false;
        let decision =
            evaluate_volatility_management(&value, VolatilityManagementPolicy::default()).unwrap();
        assert_eq!(decision.action, VolatilityManagementAction::RiskExitReview);
        assert_eq!(decision.authority, VOLATILITY_MANAGEMENT_AUTHORITY);
    }

    #[test]
    fn unhealthy_surface_blocks_management_instead_of_guessing() {
        let mut value = input();
        value.surface_healthy = false;
        let decision =
            evaluate_volatility_management(&value, VolatilityManagementPolicy::default()).unwrap();
        assert_eq!(
            decision.action,
            VolatilityManagementAction::ManagementBlocked
        );
    }

    #[test]
    fn delta_breach_requests_shadow_hedge_review() {
        let mut value = input();
        value.projected_delta_error = 200.0;
        let decision =
            evaluate_volatility_management(&value, VolatilityManagementPolicy::default()).unwrap();
        assert_eq!(decision.action, VolatilityManagementAction::HedgeReview);
    }
}
