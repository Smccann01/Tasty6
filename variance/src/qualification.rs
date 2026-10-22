use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VarianceQualificationObservation {
    pub observation_id: String,
    pub trading_date: String,
    pub surface_available: bool,
    pub surface_healthy: bool,
    pub fit_rmse_total_variance: Option<f64>,
    pub after_cost_pnl_micros: i64,
    pub maximum_loss_micros: i64,
    pub hedge_turnover_contracts: u32,
    pub hedge_cost_micros: i64,
    pub attribution_residual_micros: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VarianceQualificationPolicy {
    pub minimum_observations: usize,
    pub minimum_independent_days: usize,
    pub maximum_surface_failure_rate: f64,
    pub maximum_mean_fit_rmse: f64,
    pub minimum_mean_after_cost_pnl_micros: f64,
    pub maximum_loss_to_declared_risk: f64,
    pub maximum_mean_hedge_turnover: f64,
    pub maximum_mean_absolute_attribution_residual_micros: f64,
    pub policy_version: String,
}

impl Default for VarianceQualificationPolicy {
    fn default() -> Self {
        Self {
            minimum_observations: 30,
            minimum_independent_days: 10,
            maximum_surface_failure_rate: 0.05,
            maximum_mean_fit_rmse: 0.01,
            minimum_mean_after_cost_pnl_micros: 0.0,
            maximum_loss_to_declared_risk: 1.0,
            maximum_mean_hedge_turnover: 8.0,
            maximum_mean_absolute_attribution_residual_micros: 1_000_000.0,
            policy_version: "VARIANCE_QUALIFICATION_V1".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualificationDisposition {
    EvidenceInsufficient,
    PassForSimReview,
    Fail,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VarianceQualificationReport {
    pub disposition: QualificationDisposition,
    pub observation_count: usize,
    pub independent_day_count: usize,
    pub surface_failure_rate: f64,
    pub mean_fit_rmse: Option<f64>,
    pub mean_after_cost_pnl_micros: f64,
    pub worst_loss_to_declared_risk: f64,
    pub mean_hedge_turnover: f64,
    pub mean_absolute_attribution_residual_micros: Option<f64>,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
    pub authority: String,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum QualificationError {
    #[error("qualification observation or preregistered policy is invalid")]
    InvalidInput,
}

/// Evaluates a frozen population. A pass is review evidence and grants no execution authority.
///
/// # Errors
///
/// Returns an error for malformed observations or an invalid preregistered policy.
#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
pub fn qualify_variance_population(
    observations: &[VarianceQualificationObservation],
    policy: &VarianceQualificationPolicy,
) -> Result<VarianceQualificationReport, QualificationError> {
    if policy.minimum_observations == 0
        || policy.minimum_independent_days == 0
        || policy.policy_version.trim().is_empty()
        || [
            policy.maximum_surface_failure_rate,
            policy.maximum_mean_fit_rmse,
            policy.maximum_loss_to_declared_risk,
            policy.maximum_mean_hedge_turnover,
            policy.maximum_mean_absolute_attribution_residual_micros,
        ]
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0)
        || observations.iter().any(|observation| {
            observation.observation_id.trim().is_empty()
                || observation.trading_date.trim().is_empty()
                || observation.maximum_loss_micros <= 0
                || observation.hedge_cost_micros < 0
                || observation
                    .fit_rmse_total_variance
                    .is_some_and(|value| !value.is_finite() || value < 0.0)
        })
    {
        return Err(QualificationError::InvalidInput);
    }
    let count = observations.len();
    let days = observations
        .iter()
        .map(|value| value.trading_date.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    let denominator = count.max(1) as f64;
    let failures = observations
        .iter()
        .filter(|value| !value.surface_available || !value.surface_healthy)
        .count();
    let surface_failure_rate = failures as f64 / denominator;
    let rmse_values = observations
        .iter()
        .filter_map(|value| value.fit_rmse_total_variance)
        .collect::<Vec<_>>();
    let mean_fit_rmse = (!rmse_values.is_empty())
        .then(|| rmse_values.iter().sum::<f64>() / rmse_values.len() as f64);
    let mean_after_cost_pnl_micros = observations
        .iter()
        .map(|value| value.after_cost_pnl_micros as f64)
        .sum::<f64>()
        / denominator;
    let worst_loss_to_declared_risk = observations
        .iter()
        .map(|value| {
            (-value.after_cost_pnl_micros).max(0) as f64 / value.maximum_loss_micros as f64
        })
        .fold(0.0, f64::max);
    let mean_hedge_turnover = observations
        .iter()
        .map(|value| f64::from(value.hedge_turnover_contracts))
        .sum::<f64>()
        / denominator;
    let residuals = observations
        .iter()
        .filter_map(|value| value.attribution_residual_micros)
        .map(|value| value.unsigned_abs() as f64)
        .collect::<Vec<_>>();
    let mean_residual =
        (!residuals.is_empty()).then(|| residuals.iter().sum::<f64>() / residuals.len() as f64);
    let insufficient = count < policy.minimum_observations
        || days < policy.minimum_independent_days
        || rmse_values.len() < policy.minimum_observations
        || residuals.len() < policy.minimum_observations;
    let mut reasons = Vec::new();
    if count < policy.minimum_observations {
        reasons.push("OBSERVATION_COUNT_BELOW_POLICY".to_owned());
    }
    if days < policy.minimum_independent_days {
        reasons.push("INDEPENDENT_DAY_COUNT_BELOW_POLICY".to_owned());
    }
    if rmse_values.len() < policy.minimum_observations {
        reasons.push("FIT_DIAGNOSTIC_COVERAGE_INSUFFICIENT".to_owned());
    }
    if residuals.len() < policy.minimum_observations {
        reasons.push("ATTRIBUTION_COVERAGE_INSUFFICIENT".to_owned());
    }
    if surface_failure_rate > policy.maximum_surface_failure_rate {
        reasons.push("SURFACE_FAILURE_RATE_ABOVE_POLICY".to_owned());
    }
    if mean_fit_rmse.is_none_or(|value| value > policy.maximum_mean_fit_rmse) {
        reasons.push("FIT_RMSE_ABOVE_POLICY".to_owned());
    }
    if mean_after_cost_pnl_micros < policy.minimum_mean_after_cost_pnl_micros {
        reasons.push("AFTER_COST_PNL_BELOW_POLICY".to_owned());
    }
    if worst_loss_to_declared_risk > policy.maximum_loss_to_declared_risk {
        reasons.push("REALIZED_LOSS_EXCEEDED_DECLARED_RISK".to_owned());
    }
    if mean_hedge_turnover > policy.maximum_mean_hedge_turnover {
        reasons.push("HEDGE_TURNOVER_ABOVE_POLICY".to_owned());
    }
    if mean_residual
        .is_none_or(|value| value > policy.maximum_mean_absolute_attribution_residual_micros)
    {
        reasons.push("ATTRIBUTION_RESIDUAL_ABOVE_POLICY".to_owned());
    }
    let disposition = if insufficient {
        QualificationDisposition::EvidenceInsufficient
    } else if reasons.is_empty() {
        QualificationDisposition::PassForSimReview
    } else {
        QualificationDisposition::Fail
    };
    Ok(VarianceQualificationReport {
        disposition,
        observation_count: count,
        independent_day_count: days,
        surface_failure_rate,
        mean_fit_rmse,
        mean_after_cost_pnl_micros,
        worst_loss_to_declared_risk,
        mean_hedge_turnover,
        mean_absolute_attribution_residual_micros: mean_residual,
        reason_codes: reasons,
        policy_version: policy.policy_version.clone(),
        authority: "SHADOW_QUALIFICATION_NO_EXECUTION_AUTHORITY".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passing_statistics_cannot_grant_execution_authority() {
        let observations = (0..30)
            .map(|index| VarianceQualificationObservation {
                observation_id: format!("observation-{index}"),
                trading_date: format!("2026-09-{:02}", index % 15 + 1),
                surface_available: true,
                surface_healthy: true,
                fit_rmse_total_variance: Some(0.001),
                after_cost_pnl_micros: 2_000_000,
                maximum_loss_micros: 100_000_000,
                hedge_turnover_contracts: 2,
                hedge_cost_micros: 100_000,
                attribution_residual_micros: Some(10_000),
            })
            .collect::<Vec<_>>();
        let report =
            qualify_variance_population(&observations, &VarianceQualificationPolicy::default())
                .unwrap();
        assert_eq!(
            report.disposition,
            QualificationDisposition::PassForSimReview
        );
        assert!(report.authority.contains("NO_EXECUTION_AUTHORITY"));
    }
}
