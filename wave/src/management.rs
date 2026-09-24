use crate::{
    FlowPersistence, MAXIMUM_HOLD_SECONDS, WaveHealth, WaveManagementDecision, WaveManagerAction,
};
use chrono::{DateTime, Utc};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct WaveManagerPolicy {
    pub maximum_hold_seconds: u32,
    pub minimum_continuation_probability: f64,
    pub minimum_remaining_mfe_bps: f64,
    pub maximum_reversal_probability: f64,
    pub maximum_exhaustion_probability: f64,
    pub manager_version: String,
}

impl Default for WaveManagerPolicy {
    fn default() -> Self {
        Self {
            maximum_hold_seconds: MAXIMUM_HOLD_SECONDS,
            minimum_continuation_probability: 0.45,
            minimum_remaining_mfe_bps: 8.0,
            maximum_reversal_probability: 0.38,
            maximum_exhaustion_probability: 0.60,
            manager_version: "WAVE_POSITION_MANAGER_V1".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaveManagerInput<'a> {
    pub opened_at: DateTime<Utc>,
    pub now: DateTime<Utc>,
    pub health: &'a WaveHealth,
    pub risk_conditions: &'a [RiskCondition],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RiskCondition {
    CatastrophicLoss,
    PortfolioLossLimit,
    StaleMark,
    DataFailure,
    ExposureLimit,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum WaveManagementError {
    #[error("wave management timestamp precedes position entry")]
    BackwardTime,
    #[error("wave manager policy is invalid or exceeds the hard 600-second ceiling")]
    InvalidPolicy,
    #[error("wave health is malformed, stale, or from an unidentified forecast")]
    InvalidHealth,
}

/// Applies risk exits before wave exits. Wave evidence can force an exit but can never cancel one.
///
/// # Errors
///
/// Rejects backward time or a policy that attempts to exceed the hard hold ceiling.
pub fn manage_wave_position(
    input: &WaveManagerInput<'_>,
    policy: &WaveManagerPolicy,
) -> Result<WaveManagementDecision, WaveManagementError> {
    if policy.maximum_hold_seconds == 0
        || policy.maximum_hold_seconds > MAXIMUM_HOLD_SECONDS
        || ![
            policy.minimum_continuation_probability,
            policy.maximum_reversal_probability,
            policy.maximum_exhaustion_probability,
        ]
        .into_iter()
        .all(|value| (0.0..=1.0).contains(&value))
        || !policy.minimum_remaining_mfe_bps.is_finite()
        || policy.minimum_remaining_mfe_bps < 0.0
        || policy.manager_version.trim().is_empty()
    {
        return Err(WaveManagementError::InvalidPolicy);
    }
    if input.health.observed_at != input.now
        || ![
            input.health.wave_strength,
            input.health.continuation_probability,
            input.health.remaining_mfe_bps,
            input.health.reversal_probability,
            input.health.exhaustion_probability,
        ]
        .into_iter()
        .all(f64::is_finite)
        || !(0.0..=100.0).contains(&input.health.wave_strength)
        || !(0.0..=1.0).contains(&input.health.continuation_probability)
        || input.health.remaining_mfe_bps < 0.0
        || !(0.0..=1.0).contains(&input.health.reversal_probability)
        || !(0.0..=1.0).contains(&input.health.exhaustion_probability)
        || input.health.source_forecast_version.trim().is_empty()
    {
        return Err(WaveManagementError::InvalidHealth);
    }
    let age_seconds = u32::try_from((input.now - input.opened_at).num_seconds())
        .map_err(|_| WaveManagementError::BackwardTime)?;
    let mut risk_reasons = input
        .risk_conditions
        .iter()
        .map(|condition| match condition {
            RiskCondition::CatastrophicLoss => "CATASTROPHIC_LOSS_EXIT",
            RiskCondition::PortfolioLossLimit => "PORTFOLIO_LOSS_LIMIT_EXIT",
            RiskCondition::StaleMark => "STALE_MARK_EXIT",
            RiskCondition::DataFailure => "DATA_FAILURE_EXIT",
            RiskCondition::ExposureLimit => "EXPOSURE_LIMIT_EXIT",
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if age_seconds >= policy.maximum_hold_seconds {
        risk_reasons.push("HARD_600_SECOND_EXIT".to_owned());
    }
    if !risk_reasons.is_empty() {
        return Ok(WaveManagementDecision {
            wave_id: input.health.wave_id,
            decided_at: input.now,
            action: WaveManagerAction::Exit,
            risk_exit: true,
            reason_codes: risk_reasons,
            manager_version: policy.manager_version.clone(),
        });
    }
    let mut wave_reasons = Vec::new();
    if input.health.continuation_probability < policy.minimum_continuation_probability {
        wave_reasons.push("CONTINUATION_COLLAPSE".to_owned());
    }
    if input.health.remaining_mfe_bps < policy.minimum_remaining_mfe_bps {
        wave_reasons.push("REMAINING_REWARD_COLLAPSE".to_owned());
    }
    if input.health.reversal_probability >= policy.maximum_reversal_probability {
        wave_reasons.push("FLOW_REVERSAL".to_owned());
    }
    if input.health.exhaustion_probability >= policy.maximum_exhaustion_probability {
        wave_reasons.push("WAVE_EXHAUSTION".to_owned());
    }
    if input.health.flow_persistence == FlowPersistence::Falling {
        wave_reasons.push("FLOW_PERSISTENCE_FALLING".to_owned());
    }
    if !input.health.regime_intact {
        wave_reasons.push("REGIME_BREAK".to_owned());
    }
    Ok(WaveManagementDecision {
        wave_id: input.health.wave_id,
        decided_at: input.now,
        action: if wave_reasons.is_empty() {
            WaveManagerAction::Hold
        } else {
            WaveManagerAction::Exit
        },
        risk_exit: false,
        reason_codes: if wave_reasons.is_empty() {
            vec!["WAVE_INTACT_HOLD".to_owned()]
        } else {
            wave_reasons
        },
        manager_version: policy.manager_version.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use tasty6_core::WaveId;

    fn health(at: DateTime<Utc>) -> WaveHealth {
        WaveHealth {
            wave_id: WaveId::derived("wave"),
            observed_at: at,
            wave_strength: 80.0,
            continuation_probability: 0.7,
            remaining_mfe_bps: 30.0,
            reversal_probability: 0.1,
            flow_persistence: FlowPersistence::High,
            exhaustion_probability: 0.1,
            regime_intact: true,
            source_forecast_version: "forecast-v1".to_owned(),
        }
    }

    #[test]
    fn risk_exit_dominates_healthy_wave() {
        let opened = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let now = opened + Duration::seconds(20);
        let decision = manage_wave_position(
            &WaveManagerInput {
                opened_at: opened,
                now,
                health: &health(now),
                risk_conditions: &[RiskCondition::PortfolioLossLimit],
            },
            &WaveManagerPolicy::default(),
        )
        .unwrap();
        assert_eq!(decision.action, WaveManagerAction::Exit);
        assert!(decision.risk_exit);
    }

    #[test]
    fn hard_ceiling_is_enforced() {
        let opened = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let now = opened + Duration::seconds(600);
        let decision = manage_wave_position(
            &WaveManagerInput {
                opened_at: opened,
                now,
                health: &health(now),
                risk_conditions: &[],
            },
            &WaveManagerPolicy::default(),
        )
        .unwrap();
        assert_eq!(decision.action, WaveManagerAction::Exit);
        assert!(
            decision
                .reason_codes
                .contains(&"HARD_600_SECOND_EXIT".to_owned())
        );
    }
}
