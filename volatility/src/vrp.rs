use crate::{ExpectedRealizedVariance, SurfaceAuthority, VARIANCE_UNIT};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{VolSurfaceId, VolatilityStateId};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VolatilityStateAuthority {
    HealthyResearch,
    DegradedResearch,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VrpPenaltyInput {
    /// Volatility-of-volatility in decimal volatility units.
    pub volatility_of_volatility: f64,
    /// Forward jump-risk score normalized to [0, 1].
    pub jump_score: f64,
    /// Expected hedge cost as annualized variance equivalent.
    pub hedge_cost_variance: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VrpPolicy {
    pub vov_lambda: f64,
    pub jump_lambda: f64,
    pub hedge_lambda: f64,
    pub maximum_vov: f64,
    pub policy_version: &'static str,
}

impl Default for VrpPolicy {
    fn default() -> Self {
        Self {
            vov_lambda: 0.10,
            jump_lambda: 0.02,
            hedge_lambda: 1.0,
            maximum_vov: 1.0,
            policy_version: "VRP_STAR_RESEARCH_V1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolatilityState {
    pub volatility_state_id: VolatilityStateId,
    pub source_surface_id: VolSurfaceId,
    pub underlying_symbol: String,
    pub evaluated_at: DateTime<Utc>,
    pub horizon_seconds: u32,
    pub implied_annualized_variance: f64,
    pub expected_realized_annualized_variance: f64,
    pub raw_vrp: f64,
    pub vov_penalty: f64,
    pub jump_penalty: f64,
    pub hedge_penalty: f64,
    pub vrp_star: f64,
    pub volatility_of_volatility: f64,
    pub jump_score: f64,
    pub authority: VolatilityStateAuthority,
    pub reason_codes: Vec<String>,
    pub variance_unit: String,
    pub rv_estimator_version: String,
    pub policy_version: String,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum VrpError {
    #[error("VRP inputs, horizons, or policy are invalid")]
    InvalidInput,
}

/// Computes penalized variance risk premium using explicitly matched annualized variance units.
///
/// # Errors
///
/// Returns an error for non-finite, negative, mismatched-horizon, or invalid policy inputs.
#[allow(clippy::too_many_arguments)]
pub fn compute_vrp_star(
    source_surface_id: VolSurfaceId,
    underlying_symbol: &str,
    evaluated_at: DateTime<Utc>,
    surface_authority: SurfaceAuthority,
    implied_annualized_variance: f64,
    realized: &ExpectedRealizedVariance,
    penalties: VrpPenaltyInput,
    policy: VrpPolicy,
) -> Result<VolatilityState, VrpError> {
    let numbers = [
        implied_annualized_variance,
        realized.annualized_variance,
        penalties.volatility_of_volatility,
        penalties.jump_score,
        penalties.hedge_cost_variance,
        policy.vov_lambda,
        policy.jump_lambda,
        policy.hedge_lambda,
        policy.maximum_vov,
    ];
    if underlying_symbol.trim().is_empty()
        || realized.horizon_seconds == 0
        || numbers
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
        || penalties.jump_score > 1.0
        || penalties.volatility_of_volatility > policy.maximum_vov
        || policy.policy_version.trim().is_empty()
    {
        return Err(VrpError::InvalidInput);
    }
    let raw_vrp = implied_annualized_variance - realized.annualized_variance;
    let vov_penalty = policy.vov_lambda * penalties.volatility_of_volatility;
    let jump_penalty = policy.jump_lambda * penalties.jump_score;
    let hedge_penalty = policy.hedge_lambda * penalties.hedge_cost_variance;
    let vrp_star = raw_vrp - vov_penalty - jump_penalty - hedge_penalty;
    let identity = format!(
        "vrp/{source_surface_id}/{underlying_symbol}/{evaluated_at}/{}/{implied_annualized_variance:.12}/{:.12}/{vrp_star:.12}/{}",
        realized.horizon_seconds, realized.annualized_variance, policy.policy_version
    );
    let (authority, reason_codes) = match surface_authority {
        SurfaceAuthority::HealthyResearch => {
            (VolatilityStateAuthority::HealthyResearch, Vec::new())
        }
        SurfaceAuthority::DegradedResearch => (
            VolatilityStateAuthority::DegradedResearch,
            vec!["UPSTREAM_SURFACE_DEGRADED".to_owned()],
        ),
        SurfaceAuthority::Unavailable => (
            VolatilityStateAuthority::Unavailable,
            vec!["UPSTREAM_SURFACE_UNAVAILABLE".to_owned()],
        ),
    };
    Ok(VolatilityState {
        volatility_state_id: VolatilityStateId::derived(&identity),
        source_surface_id,
        underlying_symbol: underlying_symbol.to_owned(),
        evaluated_at,
        horizon_seconds: realized.horizon_seconds,
        implied_annualized_variance,
        expected_realized_annualized_variance: realized.annualized_variance,
        raw_vrp,
        vov_penalty,
        jump_penalty,
        hedge_penalty,
        vrp_star,
        volatility_of_volatility: penalties.volatility_of_volatility,
        jump_score: penalties.jump_score,
        authority,
        reason_codes,
        variance_unit: VARIANCE_UNIT.to_owned(),
        rv_estimator_version: realized.estimator_version.clone(),
        policy_version: policy.policy_version.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn penalties_reduce_vrp_monotonically() {
        let surface = VolSurfaceId::derived("surface");
        let now = Utc::now();
        let realized = ExpectedRealizedVariance {
            annualized_variance: 0.0225,
            horizon_seconds: 300,
            observation_count: 100,
            estimator_version: "rv-test".to_owned(),
        };
        let low = compute_vrp_star(
            surface,
            "SPX",
            now,
            SurfaceAuthority::HealthyResearch,
            0.04,
            &realized,
            VrpPenaltyInput {
                volatility_of_volatility: 0.01,
                jump_score: 0.1,
                hedge_cost_variance: 0.001,
            },
            VrpPolicy::default(),
        )
        .unwrap();
        let high = compute_vrp_star(
            surface,
            "SPX",
            now,
            SurfaceAuthority::HealthyResearch,
            0.04,
            &realized,
            VrpPenaltyInput {
                volatility_of_volatility: 0.05,
                jump_score: 0.8,
                hedge_cost_variance: 0.004,
            },
            VrpPolicy::default(),
        )
        .unwrap();
        assert!(high.vrp_star < low.vrp_star);
    }
}
