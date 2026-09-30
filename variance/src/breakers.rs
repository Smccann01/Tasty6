use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VarianceBreakerReason {
    SurfaceUnavailable,
    VolatilityOfVolatilityStress,
    JumpStress,
    SessionLossLimit,
    HedgeDivergence,
    AttributionResidual,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VarianceBreakerObservation {
    pub observed_at: DateTime<Utc>,
    pub surface_healthy: bool,
    pub volatility_of_volatility: f64,
    pub jump_score: f64,
    pub session_pnl_micros: i64,
    pub hedge_delta_error: f64,
    pub attribution_residual_micros: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VarianceBreakerPolicy {
    pub maximum_vov: f64,
    pub maximum_jump_score: f64,
    pub maximum_session_loss_micros: i64,
    pub maximum_hedge_delta_error: f64,
    pub maximum_attribution_residual_micros: i64,
    pub policy_version: &'static str,
}

impl Default for VarianceBreakerPolicy {
    fn default() -> Self {
        Self {
            maximum_vov: 0.10,
            maximum_jump_score: 0.80,
            maximum_session_loss_micros: 500_000_000,
            maximum_hedge_delta_error: 250.0,
            maximum_attribution_residual_micros: 5_000_000,
            policy_version: "VARIANCE_BREAKERS_V1",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VarianceBreakerState {
    pub latched: bool,
    pub latched_at: Option<DateTime<Utc>>,
    pub reasons: Vec<VarianceBreakerReason>,
    pub policy_version: String,
    pub reset_audit: Vec<VarianceBreakerReset>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct VarianceBreakerReset {
    pub reset_at: DateTime<Utc>,
    pub reviewer: String,
    pub reason: String,
}

impl VarianceBreakerState {
    #[must_use]
    pub fn new(policy: VarianceBreakerPolicy) -> Self {
        Self {
            latched: false,
            latched_at: None,
            reasons: Vec::new(),
            policy_version: policy.policy_version.to_owned(),
            reset_audit: Vec::new(),
        }
    }

    /// Observes breakers. Once set, reasons remain latched until an explicit audited reset.
    ///
    /// # Errors
    ///
    /// Returns an error when an observation or breaker policy is invalid.
    pub fn observe(
        &mut self,
        observation: &VarianceBreakerObservation,
        policy: VarianceBreakerPolicy,
    ) -> Result<(), VarianceBreakerError> {
        validate(observation, policy)?;
        let mut triggered = Vec::new();
        if !observation.surface_healthy {
            triggered.push(VarianceBreakerReason::SurfaceUnavailable);
        }
        if observation.volatility_of_volatility > policy.maximum_vov {
            triggered.push(VarianceBreakerReason::VolatilityOfVolatilityStress);
        }
        if observation.jump_score > policy.maximum_jump_score {
            triggered.push(VarianceBreakerReason::JumpStress);
        }
        if observation.session_pnl_micros < -policy.maximum_session_loss_micros {
            triggered.push(VarianceBreakerReason::SessionLossLimit);
        }
        if observation.hedge_delta_error.abs() > policy.maximum_hedge_delta_error {
            triggered.push(VarianceBreakerReason::HedgeDivergence);
        }
        if observation.attribution_residual_micros.unsigned_abs()
            > policy.maximum_attribution_residual_micros.unsigned_abs()
        {
            triggered.push(VarianceBreakerReason::AttributionResidual);
        }
        if !triggered.is_empty() {
            self.latched = true;
            self.latched_at.get_or_insert(observation.observed_at);
            self.reasons.extend(triggered);
            self.reasons.sort_unstable();
            self.reasons.dedup();
        }
        Ok(())
    }

    /// Clears the latch only with named human review. The audit remains immutable in the state.
    ///
    /// # Errors
    ///
    /// Returns an error unless a breaker is latched and reviewer/reason are non-empty.
    pub fn manual_reset(
        &mut self,
        reset_at: DateTime<Utc>,
        reviewer: &str,
        reason: &str,
    ) -> Result<(), VarianceBreakerError> {
        if reviewer.trim().is_empty() || reason.trim().is_empty() || !self.latched {
            return Err(VarianceBreakerError::InvalidReset);
        }
        self.reset_audit.push(VarianceBreakerReset {
            reset_at,
            reviewer: reviewer.to_owned(),
            reason: reason.to_owned(),
        });
        self.latched = false;
        self.latched_at = None;
        self.reasons.clear();
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum VarianceBreakerError {
    #[error("variance breaker observation or policy is invalid")]
    InvalidInput,
    #[error("latched breaker reset requires an active latch, reviewer, and reason")]
    InvalidReset,
}

fn validate(
    observation: &VarianceBreakerObservation,
    policy: VarianceBreakerPolicy,
) -> Result<(), VarianceBreakerError> {
    if [
        observation.volatility_of_volatility,
        observation.jump_score,
        policy.maximum_vov,
        policy.maximum_jump_score,
        policy.maximum_hedge_delta_error,
    ]
    .iter()
    .any(|value| !value.is_finite() || *value < 0.0)
        || !observation.hedge_delta_error.is_finite()
        || observation.jump_score > 1.0
        || policy.maximum_session_loss_micros <= 0
        || policy.maximum_attribution_residual_micros < 0
        || policy.policy_version.trim().is_empty()
    {
        return Err(VarianceBreakerError::InvalidInput);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaker_stays_latched_until_audited_manual_reset() {
        let policy = VarianceBreakerPolicy::default();
        let mut state = VarianceBreakerState::new(policy);
        let now = Utc::now();
        state
            .observe(
                &VarianceBreakerObservation {
                    observed_at: now,
                    surface_healthy: false,
                    volatility_of_volatility: 0.02,
                    jump_score: 0.1,
                    session_pnl_micros: 0,
                    hedge_delta_error: 0.0,
                    attribution_residual_micros: 0,
                },
                policy,
            )
            .unwrap();
        assert!(state.latched);
        state
            .observe(
                &VarianceBreakerObservation {
                    observed_at: now,
                    surface_healthy: true,
                    volatility_of_volatility: 0.02,
                    jump_score: 0.1,
                    session_pnl_micros: 0,
                    hedge_delta_error: 0.0,
                    attribution_residual_micros: 0,
                },
                policy,
            )
            .unwrap();
        assert!(state.latched);
        assert_eq!(
            state.manual_reset(now, "", "reviewed"),
            Err(VarianceBreakerError::InvalidReset)
        );
        state.manual_reset(now, "operator", "reviewed").unwrap();
        assert!(!state.latched);
        assert_eq!(state.reset_audit.len(), 1);
    }
}
