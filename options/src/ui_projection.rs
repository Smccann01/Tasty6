#![allow(clippy::cast_precision_loss)]

use crate::{
    CandidateInputAuthority, CandidateRunOutput, ExitPolicy, OptionAnalyticsSnapshot, OptionQuote,
    OptionRight, PriceEffect, ScenarioSet, SpreadEvaluation, SpreadKind, SpreadLeg,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::{CandidateId, PredictionId, SnapshotId};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractUiProjection {
    pub prediction_id: PredictionId,
    pub snapshot_id: SnapshotId,
    pub scenario_set_id: String,
    pub contracts: Vec<ContractUiView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractUiView {
    pub candidate_id: CandidateId,
    pub scenario_set_id: String,
    pub authority_level: &'static str,
    pub contract_id: String,
    pub comparison_pair_id: String,
    pub side: &'static str,
    pub strike: f64,
    pub expiration: String,
    pub bid: f64,
    pub ask: f64,
    pub breakeven: f64,
    pub p_profit_at_horizon_after_cost: f64,
    /// Absent unless the configured forecast horizon is the actual expiration horizon.
    pub p_profit_at_expiration_after_cost: Option<f64>,
    pub p_target_before_stop_after_cost: Option<f64>,
    pub expected_pnl: f64,
    pub expected_return: f64,
    /// Maximum defined loss for one long contract, including the opening fee.
    pub max_loss: f64,
    pub delta: f64,
    pub gamma: f64,
    pub theta: f64,
    pub vega: f64,
    pub implied_volatility: f64,
    pub quote_age_seconds: i64,
    pub greeks_age_seconds: i64,
    pub liquidity_score: f64,
    pub candidate_score: f64,
    pub pricing_model_version: String,
    pub cost_policy_version: String,
    pub scenario_policy_version: String,
    pub pnl_forecast: Vec<PnlForecastUiPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PnlForecastUiPoint {
    pub minute: u32,
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
}

pub struct ContractProjectionInput<'a> {
    pub authority: CandidateInputAuthority,
    pub underlying_price_micros: i64,
    pub quotes: &'a [OptionQuote],
    pub snapshots: &'a BTreeMap<String, OptionAnalyticsSnapshot>,
    pub scenario_set: &'a ScenarioSet,
    pub exit_policy: &'a ExitPolicy,
    pub entry_fee_micros_per_contract: i64,
    pub exit_fee_micros_per_contract: i64,
    pub cost_policy_version: &'a str,
}

/// Converts a frozen `ScenarioSet` into paired, after-cost single-contract distributions. Stale
/// research inputs are deliberately rejected: they remain valid experiment evidence but cannot be
/// rendered as current scenario authority in the operating UI.
///
/// # Errors
///
/// Returns an error when lineage, cost, freshness, pairing, or scenario grids are incomplete.
pub fn project_contracts_for_ui(
    input: &ContractProjectionInput<'_>,
) -> Result<ContractUiProjection, ContractProjectionError> {
    validate_contract_projection_input(input)?;
    let mut calls = input
        .quotes
        .iter()
        .filter(|quote| quote.right == OptionRight::Call)
        .collect::<Vec<_>>();
    let mut puts = input
        .quotes
        .iter()
        .filter(|quote| quote.right == OptionRight::Put)
        .collect::<Vec<_>>();
    let distance =
        |quote: &&OptionQuote| (quote.strike_micros - input.underlying_price_micros).unsigned_abs();
    calls.sort_by_key(distance);
    puts.sort_by_key(distance);
    let pair_count = calls.len().min(puts.len());
    if pair_count == 0 {
        return Err(ContractProjectionError::IncompleteCallPutPairs);
    }
    let mut contracts = Vec::with_capacity(pair_count * 2);
    for index in 0..pair_count {
        let pair_id = format!("{}-PAIR-{}", input.scenario_set.scenario_set_id, index + 1);
        contracts.push(project_contract(input, calls[index], &pair_id)?);
        contracts.push(project_contract(input, puts[index], &pair_id)?);
    }
    Ok(ContractUiProjection {
        prediction_id: input.scenario_set.prediction_id,
        snapshot_id: input.scenario_set.snapshot_id,
        scenario_set_id: input.scenario_set.scenario_set_id.to_string(),
        contracts,
    })
}

fn validate_contract_projection_input(
    input: &ContractProjectionInput<'_>,
) -> Result<(), ContractProjectionError> {
    if input.authority != CandidateInputAuthority::Fresh {
        return Err(ContractProjectionError::StaleResearchOnly);
    }
    if input.scenario_set.expected_id() != input.scenario_set.scenario_set_id
        || input.underlying_price_micros <= 0
        || input.entry_fee_micros_per_contract < 0
        || input.exit_fee_micros_per_contract < 0
        || input.cost_policy_version.trim().is_empty()
        || input.quotes.is_empty()
        || input.scenario_set.paths.is_empty()
    {
        return Err(ContractProjectionError::InvalidInput);
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn project_contract(
    input: &ContractProjectionInput<'_>,
    quote: &OptionQuote,
    pair_id: &str,
) -> Result<ContractUiView, ContractProjectionError> {
    let snapshot = input
        .snapshots
        .get(&quote.symbol)
        .ok_or_else(|| ContractProjectionError::MissingSnapshot(quote.symbol.clone()))?;
    let quote_age = (input.scenario_set.decision_timestamp
        - snapshot
            .quote_source_at
            .ok_or_else(|| ContractProjectionError::MissingSourceTime(quote.symbol.clone()))?)
    .num_seconds();
    let greeks_age = (input.scenario_set.decision_timestamp
        - snapshot
            .greeks_source_at
            .ok_or_else(|| ContractProjectionError::MissingSourceTime(quote.symbol.clone()))?)
    .num_seconds();
    if quote_age < 0 || greeks_age < 0 {
        return Err(ContractProjectionError::MissingSourceTime(
            quote.symbol.clone(),
        ));
    }
    let total_fees = input
        .entry_fee_micros_per_contract
        .saturating_add(input.exit_fee_micros_per_contract);
    let debit = quote
        .ask_micros
        .saturating_mul(i64::from(quote.multiplier))
        .saturating_add(input.entry_fee_micros_per_contract);
    if debit <= 0 {
        return Err(ContractProjectionError::InvalidInput);
    }
    let minute_grid = input.scenario_set.paths[0]
        .steps
        .iter()
        .map(|step| step.elapsed_minutes)
        .collect::<Vec<_>>();
    if minute_grid.is_empty() {
        return Err(ContractProjectionError::InvalidScenarioGrid);
    }
    let mut pnl_forecast = vec![PnlForecastUiPoint {
        minute: 0,
        p10: 0.0,
        p25: 0.0,
        p50: 0.0,
        p75: 0.0,
        p90: 0.0,
    }];
    for (step_index, minute) in minute_grid.iter().copied().enumerate() {
        let outcomes = contract_outcomes(input, quote, step_index, total_fees)?;
        pnl_forecast.push(PnlForecastUiPoint {
            minute,
            p10: weighted_return_on_debit(&outcomes, 0.10, debit),
            p25: weighted_return_on_debit(&outcomes, 0.25, debit),
            p50: weighted_return_on_debit(&outcomes, 0.50, debit),
            p75: weighted_return_on_debit(&outcomes, 0.75, debit),
            p90: weighted_return_on_debit(&outcomes, 0.90, debit),
        });
    }
    let final_outcomes = contract_outcomes(input, quote, minute_grid.len() - 1, total_fees)?;
    let expected_pnl_micros = final_outcomes
        .iter()
        .map(|(pnl, probability)| *pnl as f64 * probability)
        .sum::<f64>();
    let probability_profit = final_outcomes
        .iter()
        .filter(|(pnl, _)| *pnl > 0)
        .map(|(_, probability)| probability)
        .sum::<f64>();
    let target_probability = target_before_stop_probability(input, quote, total_fees, debit)?;
    let expected_return = expected_pnl_micros / debit as f64;
    let candidate_id = CandidateId::derived(&format!(
        "contract-ui/{}/{}/{}",
        input.scenario_set.scenario_set_id, quote.symbol, pair_id
    ));
    let premium = micros_i64(quote.ask_micros);
    Ok(ContractUiView {
        candidate_id,
        scenario_set_id: input.scenario_set.scenario_set_id.to_string(),
        authority_level: "SCENARIO_EVALUATED",
        contract_id: quote.symbol.clone(),
        comparison_pair_id: pair_id.to_owned(),
        side: option_right(quote.right),
        strike: micros_i64(quote.strike_micros),
        expiration: quote.expiration.clone(),
        bid: micros_i64(quote.bid_micros),
        ask: premium,
        breakeven: match quote.right {
            OptionRight::Call => micros_i64(quote.strike_micros) + premium,
            OptionRight::Put => micros_i64(quote.strike_micros) - premium,
        },
        p_profit_at_horizon_after_cost: probability_profit,
        p_profit_at_expiration_after_cost: None,
        p_target_before_stop_after_cost: target_probability,
        expected_pnl: micros(expected_pnl_micros),
        expected_return,
        max_loss: micros_i64(debit),
        delta: snapshot.delta,
        gamma: snapshot.gamma,
        theta: snapshot.theta_per_day,
        vega: snapshot.vega_per_iv_point,
        implied_volatility: snapshot.implied_volatility,
        quote_age_seconds: quote_age,
        greeks_age_seconds: greeks_age,
        liquidity_score: quote.liquidity_score,
        candidate_score: expected_return * quote.liquidity_score / 100.0,
        pricing_model_version: input.scenario_set.repricer_version.clone(),
        cost_policy_version: input.cost_policy_version.to_owned(),
        scenario_policy_version: input.scenario_set.scenario_set_version.clone(),
        pnl_forecast,
    })
}

fn contract_outcomes(
    input: &ContractProjectionInput<'_>,
    quote: &OptionQuote,
    step_index: usize,
    total_fees: i64,
) -> Result<Vec<(i64, f64)>, ContractProjectionError> {
    input
        .scenario_set
        .paths
        .iter()
        .map(|path| {
            let step = path
                .steps
                .get(step_index)
                .ok_or(ContractProjectionError::InvalidScenarioGrid)?;
            if path.steps.get(step_index).map(|item| item.elapsed_minutes)
                != input.scenario_set.paths[0]
                    .steps
                    .get(step_index)
                    .map(|item| item.elapsed_minutes)
            {
                return Err(ContractProjectionError::InvalidScenarioGrid);
            }
            let fill = step
                .leg_sell_fill_micros
                .get(&quote.symbol)
                .ok_or_else(|| ContractProjectionError::MissingFill(quote.symbol.clone()))?;
            let pnl = fill
                .saturating_sub(quote.ask_micros)
                .saturating_mul(i64::from(quote.multiplier))
                .saturating_sub(total_fees);
            Ok((pnl, path.probability))
        })
        .collect()
}

fn target_before_stop_probability(
    input: &ContractProjectionInput<'_>,
    quote: &OptionQuote,
    total_fees: i64,
    debit: i64,
) -> Result<Option<f64>, ContractProjectionError> {
    let Some(target) = input.exit_policy.profit_target_return_on_risk else {
        return Ok(None);
    };
    let stop = input.exit_policy.stop_loss_return_on_risk;
    let mut probability = 0.0;
    for path in &input.scenario_set.paths {
        for step in &path.steps {
            let fill = step
                .leg_sell_fill_micros
                .get(&quote.symbol)
                .ok_or_else(|| ContractProjectionError::MissingFill(quote.symbol.clone()))?;
            let pnl = fill
                .saturating_sub(quote.ask_micros)
                .saturating_mul(i64::from(quote.multiplier))
                .saturating_sub(total_fees);
            let return_on_debit = pnl as f64 / debit as f64;
            if return_on_debit >= target {
                probability += path.probability;
                break;
            }
            if stop.is_some_and(|value| return_on_debit <= -value) {
                break;
            }
        }
    }
    Ok(Some(probability))
}

fn weighted_quantile(values: &[(i64, f64)], quantile: f64) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by_key(|(value, _)| *value);
    let total = ordered.iter().map(|(_, weight)| weight).sum::<f64>();
    let threshold = quantile * total;
    let mut cumulative = 0.0;
    for (value, weight) in &ordered {
        cumulative += weight;
        if cumulative + f64::EPSILON >= threshold {
            return *value as f64;
        }
    }
    ordered.last().map_or(0.0, |(value, _)| *value as f64)
}

fn weighted_return_on_debit(values: &[(i64, f64)], quantile: f64, debit: i64) -> f64 {
    weighted_quantile(values, quantile) / debit as f64
}

const fn option_right(right: OptionRight) -> &'static str {
    match right {
        OptionRight::Call => "CALL",
        OptionRight::Put => "PUT",
    }
}

fn micros(value: f64) -> f64 {
    value / 1_000_000.0
}

fn micros_i64(value: i64) -> f64 {
    value as f64 / 1_000_000.0
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum ContractProjectionError {
    #[error("stale option evidence is research-only and cannot be projected as current authority")]
    StaleResearchOnly,
    #[error("contract projection input is invalid")]
    InvalidInput,
    #[error("contract projection requires at least one complete call/put pair")]
    IncompleteCallPutPairs,
    #[error("contract snapshot is missing for {0}")]
    MissingSnapshot(String),
    #[error("provider source time is missing or future-dated for {0}")]
    MissingSourceTime(String),
    #[error("frozen scenario grids differ across paths")]
    InvalidScenarioGrid,
    #[error("frozen scenario fill is missing for {0}")]
    MissingFill(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpreadUiProjection {
    pub prediction_id: PredictionId,
    pub snapshot_id: SnapshotId,
    pub spreads: Vec<SpreadUiView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpreadUiView {
    pub evaluation_id: String,
    pub candidate_id: CandidateId,
    pub forecast_acceptance_id: String,
    pub scenario_set_id: String,
    pub authority_level: &'static str,
    pub kind: &'static str,
    pub expiration: String,
    pub price_effect: &'static str,
    pub net_price: f64,
    pub width: f64,
    pub breakeven: f64,
    pub max_loss: f64,
    pub max_profit: f64,
    pub long_leg: SpreadLegUiView,
    pub short_leg: SpreadLegUiView,
    pub raw_probability_profit: f64,
    pub calibrated_probability_profit: Option<f64>,
    pub calibration_sample_size: Option<u64>,
    pub calibration_error: Option<f64>,
    pub probability_target: f64,
    pub probability_stop: f64,
    pub probability_invalidation: f64,
    pub probability_time_exit: f64,
    pub expected_pnl: f64,
    pub median_pnl: f64,
    pub pnl_quantiles: PnlQuantilesUiView,
    pub expected_shortfall05: f64,
    pub expected_return_on_risk: f64,
    pub payoff_zones: PayoffZonesUiView,
    pub liquidity_score: f64,
    pub fill_uncertainty: f64,
    pub balanced_score: Option<f64>,
    pub ranking_labels: Vec<String>,
    pub versions: SpreadVersionsUiView,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpreadLegUiView {
    pub contract_id: String,
    pub action: &'static str,
    pub side: &'static str,
    pub strike: f64,
    pub quantity: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PnlQuantilesUiView {
    pub p05: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p95: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayoffZonesUiView {
    pub max_profit: f64,
    pub profit_below_max: f64,
    pub loss_above_max_loss: f64,
    pub max_loss: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpreadVersionsUiView {
    pub generator: String,
    pub cost_policy: String,
    pub scenario_set: String,
    pub exit_policy: String,
    pub calibration: String,
    pub ranking_policy: String,
}

/// Produces the strict UI fragment from eligible, calibrated spread evidence.
///
/// # Errors
///
/// Returns an error if a ranking references missing evaluation evidence or an eligible evaluation
/// lacks calibration evidence.
pub fn project_spreads_for_ui(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    output: &CandidateRunOutput,
    forecast_acceptance_id: &str,
) -> Result<SpreadUiProjection, SpreadProjectionError> {
    let evaluations: BTreeMap<_, _> = output
        .evaluations
        .iter()
        .map(|evaluation| (evaluation.candidate.candidate_id, evaluation))
        .collect();
    let scores: BTreeMap<_, _> = output
        .rankings
        .balanced_scores
        .iter()
        .map(|score| (score.candidate_id, score.total))
        .collect();
    let labels = ranking_labels(output);
    let mut spreads = output
        .rankings
        .eligible_candidate_ids
        .iter()
        .map(|candidate_id| {
            let evaluation = evaluations
                .get(candidate_id)
                .copied()
                .ok_or(SpreadProjectionError::MissingEvaluation(*candidate_id))?;
            Ok(project_evaluation(
                evaluation,
                scores.get(candidate_id).copied(),
                labels.get(candidate_id),
                &output.rankings.policy_version,
                forecast_acceptance_id,
            ))
        })
        .collect::<Result<Vec<_>, _>>()?;
    spreads.sort_by(|left, right| {
        right
            .balanced_score
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&left.balanced_score.unwrap_or(f64::NEG_INFINITY))
            .then_with(|| left.candidate_id.cmp(&right.candidate_id))
    });
    Ok(SpreadUiProjection {
        prediction_id,
        snapshot_id,
        spreads,
    })
}

/// Projects fresh scenario-evaluated spread distributions before empirical calibration exists.
///
/// These rows are suitable for SIM observation and selection only. They retain the raw modeled
/// probability and deliberately serialize all calibration fields as `null` so the browser cannot
/// mistake model output for historically calibrated evidence.
#[must_use]
pub fn project_uncalibrated_spreads_for_ui(
    prediction_id: PredictionId,
    snapshot_id: SnapshotId,
    evaluations: &[SpreadEvaluation],
    forecast_acceptance_id: &str,
) -> SpreadUiProjection {
    let mut labels = BTreeMap::<CandidateId, BTreeSet<String>>::new();
    if let Some(evaluation) = evaluations.iter().max_by(|left, right| {
        left.probability_profit
            .total_cmp(&right.probability_profit)
            .then_with(|| {
                right
                    .candidate
                    .candidate_id
                    .cmp(&left.candidate.candidate_id)
            })
    }) {
        labels
            .entry(evaluation.candidate.candidate_id)
            .or_default()
            .insert("HIGHEST_POP".to_owned());
    }
    if let Some(evaluation) = evaluations.iter().max_by(|left, right| {
        left.expected_pnl_micros
            .total_cmp(&right.expected_pnl_micros)
            .then_with(|| {
                right
                    .candidate
                    .candidate_id
                    .cmp(&left.candidate.candidate_id)
            })
    }) {
        labels
            .entry(evaluation.candidate.candidate_id)
            .or_default()
            .insert("HIGHEST_EXPECTED_VALUE".to_owned());
    }
    if let Some(evaluation) = evaluations.iter().max_by(|left, right| {
        left.expected_return_on_risk
            .total_cmp(&right.expected_return_on_risk)
            .then_with(|| {
                right
                    .candidate
                    .candidate_id
                    .cmp(&left.candidate.candidate_id)
            })
    }) {
        labels
            .entry(evaluation.candidate.candidate_id)
            .or_default()
            .insert("BEST_RISK_EFFICIENCY".to_owned());
    }

    let score = |evaluation: &SpreadEvaluation| {
        evaluation.probability_profit
            + evaluation.expected_return_on_risk.clamp(-1.0, 1.0)
            + evaluation.probability_target
            - evaluation.probability_stop
            + evaluation.candidate.liquidity_score / 100.0
            - (evaluation.candidate.fill_uncertainty_micros as f64
                / evaluation.candidate.max_loss_micros.max(1) as f64)
    };
    if let Some(evaluation) = evaluations.iter().max_by(|left, right| {
        score(left).total_cmp(&score(right)).then_with(|| {
            right
                .candidate
                .candidate_id
                .cmp(&left.candidate.candidate_id)
        })
    }) {
        labels
            .entry(evaluation.candidate.candidate_id)
            .or_default()
            .insert("BEST_BALANCED".to_owned());
    }

    let mut spreads = evaluations
        .iter()
        .map(|evaluation| {
            project_evaluation(
                evaluation,
                Some(score(evaluation)),
                labels.get(&evaluation.candidate.candidate_id),
                "uncalibrated_sim_observation_v1",
                forecast_acceptance_id,
            )
        })
        .collect::<Vec<_>>();
    spreads.sort_by(|left, right| {
        right
            .balanced_score
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&left.balanced_score.unwrap_or(f64::NEG_INFINITY))
            .then_with(|| left.candidate_id.cmp(&right.candidate_id))
    });
    SpreadUiProjection {
        prediction_id,
        snapshot_id,
        spreads,
    }
}

fn project_evaluation(
    evaluation: &SpreadEvaluation,
    balanced_score: Option<f64>,
    labels: Option<&BTreeSet<String>>,
    ranking_policy_version: &str,
    forecast_acceptance_id: &str,
) -> SpreadUiView {
    let candidate = &evaluation.candidate;
    let calibration = evaluation.calibration.as_ref();
    let authority_level = if evaluation.calibration.is_some() {
        "CALIBRATED"
    } else {
        "SCENARIO_EVALUATED"
    };
    SpreadUiView {
        evaluation_id: evaluation.evaluation_id.to_string(),
        candidate_id: candidate.candidate_id,
        forecast_acceptance_id: forecast_acceptance_id.to_owned(),
        scenario_set_id: evaluation.scenario_set_id.to_string(),
        authority_level,
        kind: kind(candidate.kind),
        expiration: candidate.expiration.clone(),
        price_effect: price_effect(candidate.price_effect),
        net_price: dollars_i64(candidate.entry_price_micros),
        width: dollars_i64(candidate.width_micros),
        breakeven: dollars_i64(candidate.breakeven_micros),
        max_loss: dollars_i64(candidate.max_loss_micros),
        max_profit: dollars_i64(candidate.max_profit_micros),
        long_leg: leg(&candidate.long_leg, "BUY"),
        short_leg: leg(&candidate.short_leg, "SELL"),
        raw_probability_profit: calibration.map_or(evaluation.probability_profit, |value| {
            value.raw_probability_profit
        }),
        calibrated_probability_profit: calibration.map(|value| value.calibrated_probability_profit),
        calibration_sample_size: calibration.map(|value| value.historical_sample_size),
        calibration_error: calibration.map(|value| value.absolute_calibration_error),
        probability_target: evaluation.probability_target,
        probability_stop: evaluation.probability_stop,
        probability_invalidation: evaluation.probability_invalidation,
        probability_time_exit: evaluation.probability_time_exit,
        expected_pnl: dollars_f64(evaluation.expected_pnl_micros),
        median_pnl: dollars_i64(evaluation.median_pnl_micros),
        pnl_quantiles: PnlQuantilesUiView {
            p05: dollars_i64(evaluation.pnl_quantiles.p05_micros),
            p25: dollars_i64(evaluation.pnl_quantiles.p25_micros),
            p50: dollars_i64(evaluation.pnl_quantiles.p50_micros),
            p75: dollars_i64(evaluation.pnl_quantiles.p75_micros),
            p95: dollars_i64(evaluation.pnl_quantiles.p95_micros),
        },
        expected_shortfall05: dollars_f64(evaluation.expected_shortfall_05_micros),
        expected_return_on_risk: evaluation.expected_return_on_risk,
        payoff_zones: PayoffZonesUiView {
            max_profit: evaluation.payoff_zones.max_profit,
            profit_below_max: evaluation.payoff_zones.profit_below_max,
            loss_above_max_loss: evaluation.payoff_zones.loss_above_max_loss,
            max_loss: evaluation.payoff_zones.max_loss,
        },
        liquidity_score: candidate.liquidity_score,
        fill_uncertainty: dollars_i64(candidate.fill_uncertainty_micros),
        balanced_score,
        ranking_labels: labels.map_or_else(Vec::new, |values| values.iter().cloned().collect()),
        versions: SpreadVersionsUiView {
            generator: candidate.generator_version.clone(),
            cost_policy: candidate.cost_policy_version.clone(),
            scenario_set: evaluation.scenario_set_version.clone(),
            exit_policy: evaluation.exit_policy_version.clone(),
            calibration: calibration.map_or_else(
                || "UNCALIBRATED".to_owned(),
                |value| value.calibration_version.clone(),
            ),
            ranking_policy: ranking_policy_version.to_owned(),
        },
    }
}

fn ranking_labels(output: &CandidateRunOutput) -> BTreeMap<CandidateId, BTreeSet<String>> {
    let mut labels = BTreeMap::<CandidateId, BTreeSet<String>>::new();
    for candidate_id in &output.rankings.pareto_frontier {
        labels
            .entry(*candidate_id)
            .or_default()
            .insert("PARETO_FRONTIER".to_owned());
    }
    for (candidate_id, label) in [
        (output.rankings.highest_pop, "HIGHEST_POP"),
        (
            output.rankings.highest_expected_value,
            "HIGHEST_EXPECTED_VALUE",
        ),
        (output.rankings.best_risk_efficiency, "BEST_RISK_EFFICIENCY"),
        (
            output.rankings.best_downside_adjusted,
            "BEST_DOWNSIDE_ADJUSTED",
        ),
        (output.rankings.best_balanced, "BEST_BALANCED"),
    ] {
        if let Some(candidate_id) = candidate_id {
            labels
                .entry(candidate_id)
                .or_default()
                .insert(label.to_owned());
        }
    }
    labels
}

fn leg(value: &SpreadLeg, action: &'static str) -> SpreadLegUiView {
    SpreadLegUiView {
        contract_id: value.symbol.clone(),
        action,
        side: match value.right {
            OptionRight::Call => "CALL",
            OptionRight::Put => "PUT",
        },
        strike: dollars_i64(value.strike_micros),
        quantity: value.quantity,
    }
}

const fn kind(value: SpreadKind) -> &'static str {
    match value {
        SpreadKind::BullCallDebit => "BULL_CALL_DEBIT",
        SpreadKind::BullPutCredit => "BULL_PUT_CREDIT",
        SpreadKind::BearPutDebit => "BEAR_PUT_DEBIT",
        SpreadKind::BearCallCredit => "BEAR_CALL_CREDIT",
    }
}

const fn price_effect(value: PriceEffect) -> &'static str {
    match value {
        PriceEffect::Debit => "DEBIT",
        PriceEffect::Credit => "CREDIT",
    }
}

#[allow(clippy::cast_precision_loss)]
fn dollars_i64(value: i64) -> f64 {
    value as f64 / 1_000_000.0
}

fn dollars_f64(value: f64) -> f64 {
    value / 1_000_000.0
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum SpreadProjectionError {
    #[error("eligible spread has no evaluation: {0}")]
    MissingEvaluation(CandidateId),
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use crate::{ScenarioPath, ScenarioStep};
    use chrono::{TimeZone, Utc};
    use tasty6_core::{ConfigHash, ScenarioSetId};

    #[allow(clippy::too_many_lines)]
    fn projection_input(
        authority: CandidateInputAuthority,
    ) -> (
        Vec<OptionQuote>,
        BTreeMap<String, OptionAnalyticsSnapshot>,
        ScenarioSet,
        ExitPolicy,
        CandidateInputAuthority,
    ) {
        let at = Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap();
        let prediction_id = PredictionId::derived("contract-ui-prediction");
        let snapshot_id = SnapshotId::derived("contract-ui-snapshot");
        let config_hash = ConfigHash("a".repeat(64));
        let mut scenario_set = ScenarioSet {
            scenario_set_id: ScenarioSetId::derived("temporary"),
            prediction_id,
            snapshot_id,
            underlying_symbol: "AMD".to_owned(),
            decision_timestamp: at,
            horizon_seconds: 60,
            config_hash,
            generated_at: at,
            underlying_model_version: "model-v1".to_owned(),
            volatility_model_version: "vol-v1".to_owned(),
            repricer_version: "repricer-v1".to_owned(),
            fill_model_version: "fill-v1".to_owned(),
            scenario_set_version: "scenarios-v1".to_owned(),
            paths: vec![
                ScenarioPath {
                    scenario_id: "down".to_owned(),
                    probability: 0.4,
                    steps: vec![ScenarioStep {
                        elapsed_minutes: 1,
                        underlying_price_micros: 99_000_000,
                        iv_change: 0.0,
                        skew_change: 0.0,
                        liquidity_regime: "NORMAL".to_owned(),
                        leg_sell_fill_micros: BTreeMap::from([
                            ("CALL".to_owned(), 500_000),
                            ("PUT".to_owned(), 1_800_000),
                        ]),
                        leg_buy_fill_micros: BTreeMap::new(),
                    }],
                },
                ScenarioPath {
                    scenario_id: "up".to_owned(),
                    probability: 0.6,
                    steps: vec![ScenarioStep {
                        elapsed_minutes: 1,
                        underlying_price_micros: 102_000_000,
                        iv_change: 0.0,
                        skew_change: 0.0,
                        liquidity_regime: "NORMAL".to_owned(),
                        leg_sell_fill_micros: BTreeMap::from([
                            ("CALL".to_owned(), 2_000_000),
                            ("PUT".to_owned(), 400_000),
                        ]),
                        leg_buy_fill_micros: BTreeMap::new(),
                    }],
                },
            ],
        };
        scenario_set.scenario_set_id = scenario_set.expected_id();
        let quote = |symbol: &str, right| OptionQuote {
            symbol: symbol.to_owned(),
            underlying_symbol: "AMD".to_owned(),
            expiration: "2026-09-18".to_owned(),
            right,
            strike_micros: 100_000_000,
            bid_micros: 900_000,
            ask_micros: 1_000_000,
            multiplier: 100,
            liquidity_score: 90.0,
        };
        let snapshot = |symbol: &str, delta| OptionAnalyticsSnapshot {
            symbol: symbol.to_owned(),
            days_to_expiration: 2,
            quote_received_at: at,
            quote_source_at: Some(at - chrono::Duration::seconds(2)),
            quote_timestamp_basis: "PROVIDER_QUOTE_SIDE_TIME".to_owned(),
            greeks_received_at: at,
            greeks_source_at: Some(at - chrono::Duration::seconds(3)),
            greeks_timestamp_basis: "PROVIDER_GREEKS_TIME".to_owned(),
            bid: 0.9,
            ask: 1.0,
            implied_volatility: 0.3,
            delta,
            gamma: 0.04,
            theta_per_day: -0.08,
            vega_per_iv_point: 0.12,
            multiplier: 100,
        };
        (
            vec![
                quote("CALL", OptionRight::Call),
                quote("PUT", OptionRight::Put),
            ],
            BTreeMap::from([
                ("CALL".to_owned(), snapshot("CALL", 0.5)),
                ("PUT".to_owned(), snapshot("PUT", -0.5)),
            ]),
            scenario_set,
            ExitPolicy {
                profit_target_return_on_risk: Some(0.30),
                stop_loss_return_on_risk: Some(0.20),
                invalidation: None,
                time_stop_minutes: 1,
                policy_version: "exit-v1".to_owned(),
                grace_seconds: 0,
                stop_confirmation_steps: 1,
            },
            authority,
        )
    }

    #[test]
    fn contract_projection_is_paired_after_cost_and_does_not_invent_expiration_pop() {
        let (quotes, snapshots, scenario_set, exit_policy, authority) =
            projection_input(CandidateInputAuthority::Fresh);
        let result = project_contracts_for_ui(&ContractProjectionInput {
            authority,
            underlying_price_micros: 100_000_000,
            quotes: &quotes,
            snapshots: &snapshots,
            scenario_set: &scenario_set,
            exit_policy: &exit_policy,
            entry_fee_micros_per_contract: 1_000_000,
            exit_fee_micros_per_contract: 1_000_000,
            cost_policy_version: "cost-v1",
        })
        .unwrap();
        assert_eq!(result.contracts.len(), 2);
        assert_eq!(
            result.contracts[0].comparison_pair_id,
            result.contracts[1].comparison_pair_id
        );
        assert!(
            result
                .contracts
                .iter()
                .all(|contract| contract.p_profit_at_expiration_after_cost.is_none())
        );
        assert_eq!(result.contracts[0].quote_age_seconds, 2);
        assert!(result.contracts[0].pnl_forecast[0].p50.abs() < f64::EPSILON);
    }

    #[test]
    fn stale_research_contracts_never_claim_current_ui_authority() {
        let (quotes, snapshots, scenario_set, exit_policy, authority) =
            projection_input(CandidateInputAuthority::ResearchOnlyStale);
        let result = project_contracts_for_ui(&ContractProjectionInput {
            authority,
            underlying_price_micros: 100_000_000,
            quotes: &quotes,
            snapshots: &snapshots,
            scenario_set: &scenario_set,
            exit_policy: &exit_policy,
            entry_fee_micros_per_contract: 0,
            exit_fee_micros_per_contract: 0,
            cost_policy_version: "cost-v1",
        });
        assert_eq!(result, Err(ContractProjectionError::StaleResearchOnly));
    }
}
