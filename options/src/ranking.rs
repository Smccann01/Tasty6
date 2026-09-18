use crate::types::{
    BalancedScore, RankedComponentValues, RankingPolicy, RankingRejection, SpreadEvaluation,
    SpreadRankings,
};
use std::collections::BTreeMap;
use tasty6_core::CandidateId;

/// Applies hard eligibility gates, Pareto analysis, and transparent ranking categories.
///
/// # Errors
///
/// Returns an error if the versioned ranking policy contains invalid limits or weights.
pub fn rank_spreads(
    evaluations: &[SpreadEvaluation],
    policy: &RankingPolicy,
) -> Result<SpreadRankings, RankingError> {
    validate_policy(policy)?;
    let mut eligible = Vec::new();
    let mut rejected = Vec::new();
    for evaluation in evaluations {
        let reasons = rejection_reasons(evaluation, policy);
        if reasons.is_empty() {
            eligible.push(evaluation);
        } else {
            rejected.push(RankingRejection {
                candidate_id: evaluation.candidate.candidate_id,
                reason_codes: reasons,
            });
        }
    }
    eligible.sort_by_key(|evaluation| evaluation.candidate.candidate_id);
    let pareto_frontier = eligible
        .iter()
        .filter(|candidate| {
            !eligible.iter().any(|other| {
                other.candidate.candidate_id != candidate.candidate.candidate_id
                    && dominates(other, candidate)
            })
        })
        .map(|evaluation| evaluation.candidate.candidate_id)
        .collect();
    let mut balanced_scores = balanced_scores(&eligible, policy);
    balanced_scores.sort_by(|left, right| {
        right
            .total
            .total_cmp(&left.total)
            .then_with(|| left.candidate_id.cmp(&right.candidate_id))
    });
    Ok(SpreadRankings {
        policy_version: policy.policy_version.clone(),
        eligible_candidate_ids: eligible
            .iter()
            .map(|evaluation| evaluation.candidate.candidate_id)
            .collect(),
        rejected,
        pareto_frontier,
        highest_pop: maximum_by(&eligible, calibrated_pop),
        highest_expected_value: maximum_by(&eligible, |evaluation| evaluation.expected_pnl_micros),
        best_risk_efficiency: maximum_by(&eligible, |evaluation| {
            evaluation.expected_return_on_risk
        }),
        best_downside_adjusted: maximum_by(&eligible, |evaluation| {
            evaluation.downside_adjusted_expectancy.unwrap_or(f64::MAX)
        }),
        best_balanced: balanced_scores.first().map(|score| score.candidate_id),
        balanced_scores,
    })
}

fn rejection_reasons(evaluation: &SpreadEvaluation, policy: &RankingPolicy) -> Vec<String> {
    let mut reasons = Vec::new();
    let Some(calibration) = &evaluation.calibration else {
        reasons.push("CALIBRATION_MISSING".to_owned());
        return reasons;
    };
    if calibration.calibrated_probability_profit < policy.minimum_calibrated_probability_profit {
        reasons.push("CALIBRATED_POP_BELOW_LIMIT".to_owned());
    }
    if evaluation.expected_pnl_micros < policy.minimum_expected_pnl_micros {
        reasons.push("EXPECTED_PNL_BELOW_LIMIT".to_owned());
    }
    if evaluation.expected_return_on_risk < policy.minimum_return_on_risk {
        reasons.push("RETURN_ON_RISK_BELOW_LIMIT".to_owned());
    }
    if evaluation.candidate.liquidity_score < policy.minimum_liquidity_score {
        reasons.push("LIQUIDITY_BELOW_LIMIT".to_owned());
    }
    if evaluation.candidate.max_loss_micros > policy.maximum_loss_micros {
        reasons.push("MAX_LOSS_ABOVE_LIMIT".to_owned());
    }
    if evaluation.candidate.fill_uncertainty_micros > policy.maximum_fill_uncertainty_micros {
        reasons.push("FILL_UNCERTAINTY_ABOVE_LIMIT".to_owned());
    }
    if calibration.historical_sample_size < policy.minimum_calibration_samples {
        reasons.push("CALIBRATION_SAMPLE_BELOW_LIMIT".to_owned());
    }
    if calibration.absolute_calibration_error > policy.maximum_calibration_error {
        reasons.push("CALIBRATION_ERROR_ABOVE_LIMIT".to_owned());
    }
    reasons
}

fn dominates(left: &SpreadEvaluation, right: &SpreadEvaluation) -> bool {
    let left_tail = tail_loss(left);
    let right_tail = tail_loss(right);
    let all_at_least_as_good = calibrated_pop(left) >= calibrated_pop(right)
        && left.expected_pnl_micros >= right.expected_pnl_micros
        && left.expected_return_on_risk >= right.expected_return_on_risk
        && left.probability_target >= right.probability_target
        && left_tail <= right_tail
        && left.candidate.fill_uncertainty_micros <= right.candidate.fill_uncertainty_micros
        && left.candidate.liquidity_score >= right.candidate.liquidity_score;
    let one_strictly_better = calibrated_pop(left) > calibrated_pop(right)
        || left.expected_pnl_micros > right.expected_pnl_micros
        || left.expected_return_on_risk > right.expected_return_on_risk
        || left.probability_target > right.probability_target
        || left_tail < right_tail
        || left.candidate.fill_uncertainty_micros < right.candidate.fill_uncertainty_micros
        || left.candidate.liquidity_score > right.candidate.liquidity_score;
    all_at_least_as_good && one_strictly_better
}

fn balanced_scores(eligible: &[&SpreadEvaluation], policy: &RankingPolicy) -> Vec<BalancedScore> {
    let expected_values: Vec<_> = eligible
        .iter()
        .map(|evaluation| evaluation.expected_pnl_micros)
        .collect();
    let return_on_risk: Vec<_> = eligible
        .iter()
        .map(|evaluation| evaluation.expected_return_on_risk)
        .collect();
    let tail_risks: Vec<_> = eligible
        .iter()
        .map(|evaluation| tail_loss(evaluation))
        .collect();
    let fill_uncertainties: Vec<_> = eligible
        .iter()
        .map(|evaluation| analytical_micros(evaluation.candidate.fill_uncertainty_micros))
        .collect();

    eligible
        .iter()
        .enumerate()
        .map(|(index, evaluation)| {
            let calibration = evaluation
                .calibration
                .as_ref()
                .expect("eligible evaluations always have calibration");
            let calibration_confidence = if policy.maximum_calibration_error == 0.0 {
                1.0
            } else {
                (1.0 - calibration.absolute_calibration_error / policy.maximum_calibration_error)
                    .clamp(0.0, 1.0)
            };
            let components = RankedComponentValues {
                normalized_expected_value: normalize(expected_values[index], &expected_values),
                calibrated_probability_profit: calibration.calibrated_probability_profit,
                normalized_return_on_risk: normalize(return_on_risk[index], &return_on_risk),
                target_probability: evaluation.probability_target,
                normalized_tail_risk: normalize(tail_risks[index], &tail_risks),
                normalized_fill_uncertainty: normalize(
                    fill_uncertainties[index],
                    &fill_uncertainties,
                ),
                normalized_liquidity_penalty: 1.0
                    - (evaluation.candidate.liquidity_score / 100.0).clamp(0.0, 1.0),
                calibration_confidence,
            };
            let mut contributions = BTreeMap::new();
            contributions.insert(
                "expected_value".to_owned(),
                policy.weights.expected_value * components.normalized_expected_value,
            );
            contributions.insert(
                "probability_profit".to_owned(),
                policy.weights.probability_profit * components.calibrated_probability_profit,
            );
            contributions.insert(
                "return_on_risk".to_owned(),
                policy.weights.return_on_risk * components.normalized_return_on_risk,
            );
            contributions.insert(
                "target_probability".to_owned(),
                policy.weights.target_probability * components.target_probability,
            );
            contributions.insert(
                "tail_risk_penalty".to_owned(),
                -policy.weights.tail_risk_penalty * components.normalized_tail_risk,
            );
            contributions.insert(
                "fill_uncertainty_penalty".to_owned(),
                -policy.weights.fill_uncertainty_penalty * components.normalized_fill_uncertainty,
            );
            contributions.insert(
                "liquidity_penalty".to_owned(),
                -policy.weights.liquidity_penalty * components.normalized_liquidity_penalty,
            );
            let total = contributions.values().sum::<f64>() * calibration_confidence;
            BalancedScore {
                candidate_id: evaluation.candidate.candidate_id,
                total,
                components,
                weighted_contributions: contributions,
            }
        })
        .collect()
}

fn maximum_by(
    eligible: &[&SpreadEvaluation],
    metric: impl Fn(&SpreadEvaluation) -> f64,
) -> Option<CandidateId> {
    eligible
        .iter()
        .max_by(|left, right| {
            metric(left).total_cmp(&metric(right)).then_with(|| {
                right
                    .candidate
                    .candidate_id
                    .cmp(&left.candidate.candidate_id)
            })
        })
        .map(|evaluation| evaluation.candidate.candidate_id)
}

fn calibrated_pop(evaluation: &SpreadEvaluation) -> f64 {
    evaluation
        .calibration
        .as_ref()
        .map_or(0.0, |calibration| calibration.calibrated_probability_profit)
}

fn tail_loss(evaluation: &SpreadEvaluation) -> f64 {
    (-evaluation.expected_shortfall_05_micros).max(0.0)
}

// Candidate prices stay fixed-point. Conversion is used only for dimensionless ranking analytics.
#[allow(clippy::cast_precision_loss)]
fn analytical_micros(value: i64) -> f64 {
    value as f64
}

fn normalize(value: f64, values: &[f64]) -> f64 {
    let minimum = values.iter().copied().fold(f64::INFINITY, f64::min);
    let maximum = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if (maximum - minimum).abs() <= f64::EPSILON {
        0.5
    } else {
        (value - minimum) / (maximum - minimum)
    }
}

fn validate_policy(policy: &RankingPolicy) -> Result<(), RankingError> {
    let weights = [
        policy.weights.expected_value,
        policy.weights.probability_profit,
        policy.weights.return_on_risk,
        policy.weights.target_probability,
        policy.weights.tail_risk_penalty,
        policy.weights.fill_uncertainty_penalty,
        policy.weights.liquidity_penalty,
    ];
    if policy.policy_version.trim().is_empty()
        || !policy.minimum_calibrated_probability_profit.is_finite()
        || !(0.0..=1.0).contains(&policy.minimum_calibrated_probability_profit)
        || !policy.minimum_expected_pnl_micros.is_finite()
        || !policy.minimum_return_on_risk.is_finite()
        || !policy.minimum_liquidity_score.is_finite()
        || !(0.0..=100.0).contains(&policy.minimum_liquidity_score)
        || policy.maximum_loss_micros <= 0
        || policy.maximum_fill_uncertainty_micros < 0
        || !policy.maximum_calibration_error.is_finite()
        || !(0.0..=1.0).contains(&policy.maximum_calibration_error)
        || weights
            .iter()
            .any(|weight| !weight.is_finite() || *weight < 0.0)
        || weights.iter().sum::<f64>() <= 0.0
    {
        return Err(RankingError::InvalidPolicy);
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum RankingError {
    #[error("spread ranking policy is invalid")]
    InvalidPolicy,
}
