use crate::types::{
    CalibrationBucket, CalibrationCurve, CalibrationResult, ExitPolicy, ExitReason,
    InvalidationDirection, LegSide, PayoffZoneProbabilities, PnlQuantiles, ScenarioOutcome,
    ScenarioPath, ScenarioSet, SpreadCandidate, SpreadEvaluation,
};
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::{EvidenceAuthorityLevel, SpreadEvaluationId};

const PROBABILITY_TOLERANCE: f64 = 1e-6;
const MAX_OUTCOME_TOLERANCE_MICROS: i64 = 10_000;

/// Evaluates one complete spread across a versioned set of market paths.
///
/// # Errors
///
/// Returns an error when lineage, scenarios, the exit policy, or calibration evidence is invalid,
/// when a required leg fill is absent, or when fixed-point arithmetic overflows.
pub fn evaluate_spread(
    candidate: &SpreadCandidate,
    scenarios: &ScenarioSet,
    exit_policy: &ExitPolicy,
    calibration_curve: Option<&CalibrationCurve>,
) -> Result<SpreadEvaluation, EvaluationError> {
    evaluate_spreads(
        std::slice::from_ref(candidate),
        scenarios,
        exit_policy,
        calibration_curve,
    )?
    .pop()
    .ok_or(EvaluationError::InvalidScenarioSet)
}

/// Evaluates a bounded group of spreads against one immutable scenario set.
///
/// Scenario leg fills are indexed into one contiguous row-major matrix before candidate work
/// begins. Every option leg is therefore decoded from the nested scenario maps once per scenario
/// step, while each vertical composes its P&L from two indexed columns. This is the authoritative
/// batch path for live option surfaces.
///
/// # Errors
///
/// Returns an error when the shared scenario set/policy is invalid, any candidate has mismatched
/// lineage, or a required fill is missing.
pub fn evaluate_spreads(
    candidates: &[SpreadCandidate],
    scenarios: &ScenarioSet,
    exit_policy: &ExitPolicy,
    calibration_curve: Option<&CalibrationCurve>,
) -> Result<Vec<SpreadEvaluation>, EvaluationError> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    for candidate in candidates {
        validate_candidate_lineage(candidate, scenarios)?;
    }
    validate_shared_inputs(scenarios, exit_policy, calibration_curve)?;
    let matrix = ContractScenarioMatrix::build(scenarios, candidates)?;
    candidates
        .iter()
        .map(|candidate| {
            evaluate_spread_from_matrix(
                candidate,
                scenarios,
                &matrix,
                exit_policy,
                calibration_curve,
            )
        })
        .collect()
}

fn evaluate_spread_from_matrix(
    candidate: &SpreadCandidate,
    scenarios: &ScenarioSet,
    matrix: &ContractScenarioMatrix,
    exit_policy: &ExitPolicy,
    calibration_curve: Option<&CalibrationCurve>,
) -> Result<SpreadEvaluation, EvaluationError> {
    let total_probability: f64 = scenarios.paths.iter().map(|path| path.probability).sum();
    let outcomes = matrix
        .paths
        .iter()
        .map(|path| evaluate_matrix_path(candidate, matrix, path, exit_policy, total_probability))
        .collect::<Result<Vec<_>, _>>()?;
    let expected_pnl = outcomes
        .iter()
        .map(|outcome| outcome.probability * analytical_micros(outcome.pnl_micros))
        .sum();
    let probability_profit = probability_for(&outcomes, |outcome| outcome.pnl_micros > 0);
    let quantiles = PnlQuantiles {
        p05_micros: weighted_quantile(&outcomes, 0.05),
        p25_micros: weighted_quantile(&outcomes, 0.25),
        p50_micros: weighted_quantile(&outcomes, 0.50),
        p75_micros: weighted_quantile(&outcomes, 0.75),
        p95_micros: weighted_quantile(&outcomes, 0.95),
    };
    let expected_shortfall = expected_shortfall(&outcomes, 0.05);
    let probability_max_profit = probability_for(&outcomes, |outcome| {
        outcome.pnl_micros >= candidate.max_profit_micros - MAX_OUTCOME_TOLERANCE_MICROS
    });
    let probability_max_loss = probability_for(&outcomes, |outcome| {
        outcome.pnl_micros <= -candidate.max_loss_micros + MAX_OUTCOME_TOLERANCE_MICROS
    });
    let payoff_zones = PayoffZoneProbabilities {
        max_profit: probability_max_profit,
        profit_below_max: (probability_profit - probability_max_profit).max(0.0),
        loss_above_max_loss: (1.0 - probability_profit - probability_max_loss).max(0.0),
        max_loss: probability_max_loss,
    };
    let calibration = calibration_curve.and_then(|curve| calibrate(curve, probability_profit));
    let evaluation_key = format!(
        "{}/{}/{}/{}/{}/{}",
        candidate.candidate_id,
        scenarios.scenario_set_id,
        exit_policy.policy_version,
        scenarios.repricer_version,
        scenarios.fill_model_version,
        calibration_curve.map_or("uncalibrated", |curve| &curve.calibration_version)
    );
    Ok(SpreadEvaluation {
        evaluation_id: SpreadEvaluationId::derived(&evaluation_key),
        candidate: candidate.clone(),
        exit_policy_version: exit_policy.policy_version.clone(),
        scenario_set_version: scenarios.scenario_set_version.clone(),
        scenario_set_id: scenarios.scenario_set_id,
        authority_level: EvidenceAuthorityLevel::ScenarioEvaluated,
        expected_pnl_micros: expected_pnl,
        median_pnl_micros: quantiles.p50_micros,
        probability_profit,
        probability_target: probability_for(&outcomes, |outcome| {
            outcome.exit_reason == ExitReason::ProfitTarget
        }),
        probability_stop: probability_for(&outcomes, |outcome| {
            outcome.exit_reason == ExitReason::StopLoss
        }),
        probability_invalidation: probability_for(&outcomes, |outcome| {
            outcome.exit_reason == ExitReason::Invalidation
        }),
        probability_time_exit: probability_for(&outcomes, |outcome| {
            outcome.exit_reason == ExitReason::TimeStop
        }),
        probability_max_profit,
        probability_max_loss,
        payoff_zones,
        pnl_quantiles: quantiles,
        expected_shortfall_05_micros: expected_shortfall,
        expected_return_on_risk: expected_pnl / analytical_micros(candidate.max_loss_micros),
        downside_adjusted_expectancy: if expected_shortfall < 0.0 {
            Some(expected_pnl / expected_shortfall.abs())
        } else {
            None
        },
        calibration,
        outcomes,
    })
}

#[derive(Clone, Debug)]
struct MatrixPath {
    scenario_id: String,
    probability: f64,
    step_start: usize,
    step_end: usize,
}

#[derive(Clone, Debug)]
struct ContractScenarioMatrix {
    contract_index: BTreeMap<String, usize>,
    contract_count: usize,
    paths: Vec<MatrixPath>,
    elapsed_minutes: Vec<u32>,
    underlying_price_micros: Vec<i64>,
    sell_fill_micros: Vec<i64>,
    buy_fill_micros: Vec<i64>,
}

impl ContractScenarioMatrix {
    fn build(
        scenarios: &ScenarioSet,
        candidates: &[SpreadCandidate],
    ) -> Result<Self, EvaluationError> {
        let symbols = candidates
            .iter()
            .flat_map(|candidate| {
                [
                    candidate.long_leg.symbol.clone(),
                    candidate.short_leg.symbol.clone(),
                ]
            })
            .collect::<BTreeSet<_>>();
        let contract_index = symbols
            .into_iter()
            .enumerate()
            .map(|(index, symbol)| (symbol, index))
            .collect::<BTreeMap<_, _>>();
        let contract_count = contract_index.len();
        let step_count: usize = scenarios.paths.iter().map(|path| path.steps.len()).sum();
        let matrix_len = step_count
            .checked_mul(contract_count)
            .ok_or(EvaluationError::ArithmeticOverflow)?;
        let mut matrix = Self {
            contract_index,
            contract_count,
            paths: Vec::with_capacity(scenarios.paths.len()),
            elapsed_minutes: Vec::with_capacity(step_count),
            underlying_price_micros: Vec::with_capacity(step_count),
            sell_fill_micros: Vec::with_capacity(matrix_len),
            buy_fill_micros: Vec::with_capacity(matrix_len),
        };
        for path in &scenarios.paths {
            let step_start = matrix.elapsed_minutes.len();
            for step in &path.steps {
                matrix.elapsed_minutes.push(step.elapsed_minutes);
                matrix
                    .underlying_price_micros
                    .push(step.underlying_price_micros);
                for symbol in matrix.contract_index.keys() {
                    matrix.sell_fill_micros.push(
                        step.leg_sell_fill_micros
                            .get(symbol)
                            .copied()
                            .ok_or_else(|| EvaluationError::MissingLegFill {
                                scenario_id: path.scenario_id.clone(),
                                symbol: symbol.clone(),
                            })?,
                    );
                    matrix.buy_fill_micros.push(
                        step.leg_buy_fill_micros
                            .get(symbol)
                            .copied()
                            .ok_or_else(|| EvaluationError::MissingLegFill {
                                scenario_id: path.scenario_id.clone(),
                                symbol: symbol.clone(),
                            })?,
                    );
                }
            }
            matrix.paths.push(MatrixPath {
                scenario_id: path.scenario_id.clone(),
                probability: path.probability,
                step_start,
                step_end: matrix.elapsed_minutes.len(),
            });
        }
        Ok(matrix)
    }

    fn fill(&self, step: usize, contract: usize, side: LegSide) -> Option<i64> {
        let index = step
            .checked_mul(self.contract_count)?
            .checked_add(contract)?;
        match side {
            LegSide::Long => self.sell_fill_micros.get(index).copied(),
            LegSide::Short => self.buy_fill_micros.get(index).copied(),
        }
    }
}

fn evaluate_matrix_path(
    candidate: &SpreadCandidate,
    matrix: &ContractScenarioMatrix,
    path: &MatrixPath,
    policy: &ExitPolicy,
    total_probability: f64,
) -> Result<ScenarioOutcome, EvaluationError> {
    let target = policy.profit_target_return_on_risk.map(|value| {
        let uncapped = value * analytical_micros(candidate.max_loss_micros);
        uncapped.min(analytical_micros(candidate.max_profit_micros))
    });
    let stop = policy
        .stop_loss_return_on_risk
        .map(|value| -value * analytical_micros(candidate.max_loss_micros));
    let long_index = *matrix
        .contract_index
        .get(&candidate.long_leg.symbol)
        .ok_or_else(|| EvaluationError::MissingLegFill {
            scenario_id: path.scenario_id.clone(),
            symbol: candidate.long_leg.symbol.clone(),
        })?;
    let short_index = *matrix
        .contract_index
        .get(&candidate.short_leg.symbol)
        .ok_or_else(|| EvaluationError::MissingLegFill {
            scenario_id: path.scenario_id.clone(),
            symbol: candidate.short_leg.symbol.clone(),
        })?;
    let final_index = path.step_end.saturating_sub(1);
    let confirm = policy.stop_confirmation_steps.max(1);
    let mut stop_streak = 0_u32;
    for step_index in path.step_start..path.step_end {
        let long_close = matrix
            .fill(step_index, long_index, LegSide::Long)
            .ok_or(EvaluationError::ArithmeticOverflow)?;
        let short_close = matrix
            .fill(step_index, short_index, LegSide::Short)
            .ok_or(EvaluationError::ArithmeticOverflow)?;
        let per_share = candidate
            .opening_cash_per_share_micros
            .checked_add(long_close)
            .and_then(|value| value.checked_sub(short_close))
            .ok_or(EvaluationError::ArithmeticOverflow)?;
        let pnl = per_share
            .checked_mul(i64::from(candidate.multiplier))
            .and_then(|value| value.checked_sub(candidate.entry_fees_micros))
            .and_then(|value| value.checked_sub(candidate.exit_fees_micros))
            .ok_or(EvaluationError::ArithmeticOverflow)?;
        let elapsed_minutes = matrix.elapsed_minutes[step_index];
        let in_grace = elapsed_minutes.saturating_mul(60) < policy.grace_seconds;
        let at_stop = stop.is_some_and(|threshold| analytical_micros(pnl) <= threshold);
        if in_grace || !at_stop {
            stop_streak = 0;
        } else {
            stop_streak = stop_streak.saturating_add(1);
        }

        // Conservative same-step precedence is versioned by the exit policy: stop, invalidation,
        // target, then time. Grace and stop confirmation match live SIM marks.
        let reason = if !in_grace && at_stop && stop_streak >= confirm {
            Some(ExitReason::StopLoss)
        } else if !in_grace && invalidated(policy, matrix.underlying_price_micros[step_index]) {
            Some(ExitReason::Invalidation)
        } else if target.is_some_and(|threshold| analytical_micros(pnl) >= threshold) {
            Some(ExitReason::ProfitTarget)
        } else if elapsed_minutes >= policy.time_stop_minutes {
            Some(ExitReason::TimeStop)
        } else if step_index == final_index {
            Some(ExitReason::Horizon)
        } else {
            None
        };
        if let Some(exit_reason) = reason {
            return Ok(ScenarioOutcome {
                scenario_id: path.scenario_id.clone(),
                probability: path.probability / total_probability,
                exit_reason,
                exit_minute: elapsed_minutes,
                pnl_micros: pnl,
            });
        }
    }
    Err(EvaluationError::EmptyScenario(path.scenario_id.clone()))
}

fn invalidated(policy: &ExitPolicy, underlying_price_micros: i64) -> bool {
    policy
        .invalidation
        .as_ref()
        .is_some_and(|rule| match rule.direction {
            InvalidationDirection::UnderlyingBelow => {
                underlying_price_micros < rule.threshold_micros
            }
            InvalidationDirection::UnderlyingAbove => {
                underlying_price_micros > rule.threshold_micros
            }
        })
}

fn probability_for(
    outcomes: &[ScenarioOutcome],
    predicate: impl Fn(&ScenarioOutcome) -> bool,
) -> f64 {
    outcomes
        .iter()
        .filter(|outcome| predicate(outcome))
        .map(|outcome| outcome.probability)
        .sum()
}

fn weighted_quantile(outcomes: &[ScenarioOutcome], quantile: f64) -> i64 {
    let mut ordered = outcomes.to_vec();
    ordered.sort_by_key(|outcome| outcome.pnl_micros);
    let mut cumulative = 0.0;
    for outcome in &ordered {
        cumulative += outcome.probability;
        if cumulative + PROBABILITY_TOLERANCE >= quantile {
            return outcome.pnl_micros;
        }
    }
    ordered.last().map_or(0, |outcome| outcome.pnl_micros)
}

fn expected_shortfall(outcomes: &[ScenarioOutcome], tail_probability: f64) -> f64 {
    let mut ordered = outcomes.to_vec();
    ordered.sort_by_key(|outcome| outcome.pnl_micros);
    let mut remaining = tail_probability;
    let mut weighted_sum = 0.0;
    for outcome in ordered {
        if remaining <= PROBABILITY_TOLERANCE {
            break;
        }
        let weight = outcome.probability.min(remaining);
        weighted_sum += weight * analytical_micros(outcome.pnl_micros);
        remaining -= weight;
    }
    weighted_sum / tail_probability
}

fn calibrate(curve: &CalibrationCurve, raw_probability: f64) -> Option<CalibrationResult> {
    let bucket = curve.buckets.iter().find(|bucket| {
        raw_probability >= bucket.predicted_lower_inclusive
            && (raw_probability < bucket.predicted_upper_exclusive
                || (raw_probability - 1.0).abs() <= PROBABILITY_TOLERANCE
                    && (bucket.predicted_upper_exclusive - 1.0).abs() <= PROBABILITY_TOLERANCE)
    })?;
    if bucket.sample_size == 0 {
        return None;
    }
    Some(CalibrationResult {
        calibration_version: curve.calibration_version.clone(),
        raw_probability_profit: raw_probability,
        calibrated_probability_profit: bucket.observed_success,
        historical_sample_size: bucket.sample_size,
        absolute_calibration_error: (raw_probability - bucket.observed_success).abs(),
    })
}

fn validate_shared_inputs(
    scenarios: &ScenarioSet,
    policy: &ExitPolicy,
    curve: Option<&CalibrationCurve>,
) -> Result<(), EvaluationError> {
    if scenarios.paths.is_empty()
        || scenarios.horizon_seconds == 0
        || scenarios.underlying_symbol.trim().is_empty()
        || scenarios.generated_at < scenarios.decision_timestamp
        || scenarios.scenario_set_id != scenarios.expected_id()
        || scenarios.config_hash.0.len() != 64
        || !scenarios
            .config_hash
            .0
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || [
            &scenarios.underlying_model_version,
            &scenarios.volatility_model_version,
            &scenarios.repricer_version,
            &scenarios.fill_model_version,
            &scenarios.scenario_set_version,
        ]
        .iter()
        .any(|version| version.trim().is_empty())
    {
        return Err(EvaluationError::InvalidScenarioSet);
    }
    let total_probability: f64 = scenarios.paths.iter().map(|path| path.probability).sum();
    if !total_probability.is_finite()
        || (total_probability - 1.0).abs() > PROBABILITY_TOLERANCE
        || scenarios.paths.iter().any(|path| {
            !path.probability.is_finite()
                || path.probability <= 0.0
                || path.scenario_id.trim().is_empty()
                || path.steps.is_empty()
                || !strictly_increasing_steps(path)
                || path.steps.iter().any(|step| {
                    step.underlying_price_micros <= 0
                        || !step.iv_change.is_finite()
                        || !step.skew_change.is_finite()
                        || step.liquidity_regime.trim().is_empty()
                        || step.leg_sell_fill_micros.values().any(|fill| *fill < 0)
                        || step.leg_buy_fill_micros.values().any(|fill| *fill < 0)
                })
        })
    {
        return Err(EvaluationError::InvalidScenarioSet);
    }
    if policy.time_stop_minutes == 0
        || policy.policy_version.trim().is_empty()
        || policy.stop_confirmation_steps == 0
        || policy
            .profit_target_return_on_risk
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
        || policy
            .stop_loss_return_on_risk
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
    {
        return Err(EvaluationError::InvalidExitPolicy);
    }
    if let Some(curve) = curve {
        validate_calibration(curve)?;
    }
    Ok(())
}

fn validate_candidate_lineage(
    candidate: &SpreadCandidate,
    scenarios: &ScenarioSet,
) -> Result<(), EvaluationError> {
    if scenarios.prediction_id != candidate.prediction_id
        || scenarios.snapshot_id != candidate.snapshot_id
        || scenarios.underlying_symbol != candidate.underlying_symbol
    {
        return Err(EvaluationError::LineageMismatch);
    }
    Ok(())
}

// Fixed-point micros remain authoritative. Floating point is confined to probability-weighted
// analytics, where sub-micro precision cannot affect an executable price or order.
#[allow(clippy::cast_precision_loss)]
fn analytical_micros(value: i64) -> f64 {
    value as f64
}

fn strictly_increasing_steps(path: &ScenarioPath) -> bool {
    path.steps
        .windows(2)
        .all(|window| window[0].elapsed_minutes < window[1].elapsed_minutes)
}

fn validate_calibration(curve: &CalibrationCurve) -> Result<(), EvaluationError> {
    if curve.calibration_version.trim().is_empty() || curve.buckets.is_empty() {
        return Err(EvaluationError::InvalidCalibration);
    }
    let mut buckets: Vec<&CalibrationBucket> = curve.buckets.iter().collect();
    buckets.sort_by(|left, right| {
        left.predicted_lower_inclusive
            .total_cmp(&right.predicted_lower_inclusive)
    });
    let mut sampled = false;
    for (index, bucket) in buckets.iter().enumerate() {
        if !bucket.predicted_lower_inclusive.is_finite()
            || !bucket.predicted_upper_exclusive.is_finite()
            || !bucket.observed_success.is_finite()
            || !(0.0..=1.0).contains(&bucket.predicted_lower_inclusive)
            || bucket.predicted_upper_exclusive <= bucket.predicted_lower_inclusive
            || bucket.predicted_upper_exclusive > 1.0
            || !(0.0..=1.0).contains(&bucket.observed_success)
            || index > 0
                && buckets[index - 1].predicted_upper_exclusive > bucket.predicted_lower_inclusive
        {
            return Err(EvaluationError::InvalidCalibration);
        }
        sampled |= bucket.sample_size > 0;
    }
    if !sampled {
        return Err(EvaluationError::InvalidCalibration);
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum EvaluationError {
    #[error("scenario set does not match candidate prediction/snapshot lineage")]
    LineageMismatch,
    #[error("scenario set is invalid or probabilities do not sum to one")]
    InvalidScenarioSet,
    #[error("exit policy is invalid")]
    InvalidExitPolicy,
    #[error("calibration curve is invalid or overlapping")]
    InvalidCalibration,
    #[error("scenario {scenario_id} has no close fill for {symbol}")]
    MissingLegFill { scenario_id: String, symbol: String },
    #[error("scenario has no usable step: {0}")]
    EmptyScenario(String),
    #[error("fixed-point scenario arithmetic overflowed")]
    ArithmeticOverflow,
}
