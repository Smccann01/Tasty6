#![allow(clippy::cast_precision_loss)]

use crate::{
    ContractUiView, ForecastCompatibilityEvidence, LegSide, SpreadEvaluation, SpreadLegUiView,
    TradeQualificationInput, TradeQualificationResult,
};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowHierarchicalScore {
    pub forecast_quality: f64,
    pub barrier_compatibility: f64,
    pub structure_economics: f64,
    pub execution_quality: f64,
    pub portfolio_risk: Option<f64>,
    pub total: f64,
    pub authority: &'static str,
    pub policy_version: &'static str,
}

/// Candidate-specific view of the replay-learner lane. This remains counterfactual: the baseline
/// selector is authoritative and the enhanced lane cannot add risk or originate an order.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimLearningOpportunityDecision {
    pub policy_version: String,
    pub authority: String,
    pub baseline_eligible: bool,
    pub enhanced_lane_eligible: bool,
    pub disposition: String,
    pub reason_codes: Vec<String>,
    pub structure_recommendation_id: Option<String>,
    pub structure_evidence_state: Option<String>,
}

/// Read-only strategy evidence for the operating UI. Path events and P&L are copied from the
/// frozen contract/spread evaluations; this layer only performs versioned cross-strategy ranking.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyOpportunityUiView {
    pub opportunity_id: String,
    pub strategy_key: String,
    pub candidate_id: String,
    pub forecast_acceptance_id: String,
    pub scenario_set_id: String,
    pub authority_level: &'static str,
    pub kind: &'static str,
    pub expiration: String,
    pub legs: Vec<SpreadLegUiView>,
    pub probability_target: Option<f64>,
    pub probability_stop: Option<f64>,
    pub expected_pnl: f64,
    pub expected_return_on_risk: f64,
    pub expected_shortfall05: Option<f64>,
    pub max_loss: f64,
    pub max_profit: Option<f64>,
    pub liquidity_score: f64,
    pub fill_uncertainty: f64,
    pub ranking_labels: Vec<String>,
    pub ranking_score: f64,
    pub ranking_policy_version: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast_fit: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cone_relation: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forecast_compatibility: Option<ForecastCompatibilityEvidence>,
    /// Complete causal request copied into the transient projection so an independent shadow
    /// sidecar can reproduce and audit the engine verdict. This is never order authority.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trade_qualification_input: Option<TradeQualificationInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trade_qualification: Option<TradeQualificationResult>,
    /// Observational hierarchy only. It cannot alter candidate eligibility or SIM selection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_hierarchical_score: Option<ShadowHierarchicalScore>,
    /// Compact baseline-versus-enhanced SIM comparison. Never consumed as order authority.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sim_learning: Option<SimLearningOpportunityDecision>,
}

/// Produces one comparable opportunity population from single-leg and defined-risk evidence that
/// share the current immutable `ScenarioSet`. No missing path events are estimated here.
#[must_use]
pub fn project_strategy_opportunities(
    contracts: &[ContractUiView],
    spreads: &[SpreadEvaluation],
    forecast_acceptance_id: &str,
) -> Vec<StrategyOpportunityUiView> {
    let mut opportunities = contracts
        .iter()
        .map(|contract| single_contract_opportunity(contract, forecast_acceptance_id))
        .chain(
            spreads
                .iter()
                .map(|spread| spread_opportunity(spread, forecast_acceptance_id)),
        )
        .collect::<Vec<_>>();
    if opportunities.is_empty() {
        return opportunities;
    }

    let expected_values = opportunities
        .iter()
        .map(|item| item.expected_pnl)
        .collect::<Vec<_>>();
    let returns = opportunities
        .iter()
        .map(|item| item.expected_return_on_risk)
        .collect::<Vec<_>>();
    for opportunity in &mut opportunities {
        opportunity.ranking_score = 0.50 * normalize(opportunity.expected_pnl, &expected_values)
            + 0.35 * normalize(opportunity.expected_return_on_risk, &returns)
            + 0.15 * (opportunity.liquidity_score / 100.0).clamp(0.0, 1.0);
    }

    label_maximum(&mut opportunities, "BEST_DIRECTIONAL_EDGE", |item| {
        item.probability_target
            .zip(item.probability_stop)
            .map_or(0.0, |(target, stop)| target - stop)
    });
    label_maximum(&mut opportunities, "HIGHEST_EXPECTED_VALUE", |item| {
        item.expected_pnl
    });
    label_maximum(&mut opportunities, "BEST_RISK_EFFICIENCY", |item| {
        item.expected_return_on_risk
    });
    label_maximum(&mut opportunities, "BEST_BALANCED", |item| {
        item.ranking_score
    });
    opportunities.sort_by(|left, right| {
        right
            .ranking_score
            .total_cmp(&left.ranking_score)
            .then_with(|| left.strategy_key.cmp(&right.strategy_key))
    });
    opportunities
}

pub const FORECAST_FIT_POLICY_VERSION: &str = "strategy_opportunity_forecast_fit_v1";
const PUBLISHED_CYCLE_LIMIT: usize = 24;

/// Marks forecast-family fit, bumps MATCH/ALTERNATE scores, re-sorts, and caps the published cycle.
#[must_use]
pub fn apply_forecast_cycle(
    mut opportunities: Vec<StrategyOpportunityUiView>,
    advised_kind: Option<&str>,
    alternate_kind: Option<&str>,
    p10: Option<f64>,
    p50: Option<f64>,
    p90: Option<f64>,
) -> Vec<StrategyOpportunityUiView> {
    if opportunities.is_empty() {
        return opportunities;
    }
    if advised_kind.is_some() {
        for opportunity in &mut opportunities {
            opportunity.forecast_fit = Some(match opportunity.kind {
                kind if Some(kind) == advised_kind => "MATCH",
                kind if Some(kind) == alternate_kind => "ALTERNATE",
                _ => "MISMATCH",
            });
            opportunity.ranking_score *= match opportunity.forecast_fit {
                Some("MATCH") => 1.15,
                Some("ALTERNATE") => 1.05,
                _ => 1.0,
            };
            opportunity.ranking_policy_version = FORECAST_FIT_POLICY_VERSION;
            opportunity.cone_relation = cone_relation(opportunity, p10, p50, p90);
        }
        opportunities.sort_by(|left, right| {
            fit_rank(left.forecast_fit)
                .cmp(&fit_rank(right.forecast_fit))
                .then_with(|| right.ranking_score.total_cmp(&left.ranking_score))
                .then_with(|| left.strategy_key.cmp(&right.strategy_key))
        });
        label_maximum(&mut opportunities, "BEST_BALANCED", |item| {
            item.ranking_score
        });
    } else {
        for opportunity in &mut opportunities {
            opportunity.cone_relation = cone_relation(opportunity, p10, p50, p90);
        }
    }
    cap_published_cycle(opportunities)
}

fn fit_rank(fit: Option<&str>) -> u8 {
    match fit {
        Some("MATCH") => 0,
        Some("ALTERNATE") => 1,
        _ => 2,
    }
}

fn cone_relation(
    opportunity: &StrategyOpportunityUiView,
    p10: Option<f64>,
    p50: Option<f64>,
    p90: Option<f64>,
) -> Option<&'static str> {
    let strike = opportunity.legs.first()?.strike;
    let p50 = p50?;
    let p10 = p10?;
    let p90 = p90?;
    if strike >= p10 && strike <= p90 {
        Some("INSIDE_80")
    } else if strike > p50 {
        Some("ABOVE_P50")
    } else {
        Some("BELOW_P50")
    }
}

fn cap_published_cycle(
    opportunities: Vec<StrategyOpportunityUiView>,
) -> Vec<StrategyOpportunityUiView> {
    if opportunities.len() <= PUBLISHED_CYCLE_LIMIT {
        return opportunities;
    }
    let mut kept = Vec::new();
    let mut seen = BTreeSet::new();
    for opportunity in &opportunities {
        if opportunity.ranking_labels.is_empty() {
            continue;
        }
        if seen.insert(opportunity.strategy_key.clone()) {
            kept.push(opportunity.clone());
        }
    }
    for opportunity in opportunities {
        if kept.len() >= PUBLISHED_CYCLE_LIMIT {
            break;
        }
        if seen.insert(opportunity.strategy_key.clone()) {
            kept.push(opportunity);
        }
    }
    kept
}

fn single_contract_opportunity(
    contract: &ContractUiView,
    forecast_acceptance_id: &str,
) -> StrategyOpportunityUiView {
    let kind = if contract.side == "CALL" {
        "LONG_CALL"
    } else {
        "LONG_PUT"
    };
    let strategy_key = format!("{kind}:{}:{}", contract.expiration, contract.contract_id);
    StrategyOpportunityUiView {
        opportunity_id: format!("{}:{}", contract.scenario_set_id, strategy_key),
        strategy_key,
        candidate_id: contract.candidate_id.to_string(),
        forecast_acceptance_id: forecast_acceptance_id.to_owned(),
        scenario_set_id: contract.scenario_set_id.clone(),
        authority_level: contract.authority_level,
        kind,
        expiration: contract.expiration.clone(),
        legs: vec![SpreadLegUiView {
            contract_id: contract.contract_id.clone(),
            action: "BUY",
            side: contract.side,
            strike: contract.strike,
            quantity: 1,
        }],
        probability_target: contract.p_target_before_stop_after_cost,
        probability_stop: None,
        expected_pnl: contract.expected_pnl,
        expected_return_on_risk: contract.expected_return,
        expected_shortfall05: None,
        max_loss: contract.max_loss,
        max_profit: None,
        liquidity_score: contract.liquidity_score,
        fill_uncertainty: (contract.ask - contract.bid).max(0.0) * 100.0,
        ranking_labels: Vec::new(),
        ranking_score: 0.0,
        ranking_policy_version: "strategy_opportunity_balanced_v1",
        forecast_fit: None,
        cone_relation: None,
        forecast_compatibility: None,
        trade_qualification_input: None,
        trade_qualification: None,
        shadow_hierarchical_score: None,
        sim_learning: None,
    }
}

fn spread_opportunity(
    evaluation: &SpreadEvaluation,
    forecast_acceptance_id: &str,
) -> StrategyOpportunityUiView {
    let candidate = &evaluation.candidate;
    let kind = spread_kind(candidate.kind);
    let strategy_key = format!(
        "{kind}:{}:{}",
        candidate.expiration,
        candidate
            .legs
            .iter()
            .map(|leg| format!(
                "{}:{}",
                match leg.side {
                    LegSide::Long => "BUY",
                    LegSide::Short => "SELL",
                },
                leg.symbol
            ))
            .collect::<Vec<_>>()
            .join(":")
    );
    StrategyOpportunityUiView {
        opportunity_id: format!("{}:{strategy_key}", evaluation.scenario_set_id),
        strategy_key,
        candidate_id: candidate.candidate_id.to_string(),
        forecast_acceptance_id: forecast_acceptance_id.to_owned(),
        scenario_set_id: evaluation.scenario_set_id.to_string(),
        authority_level: "SCENARIO_EVALUATED",
        kind,
        expiration: candidate.expiration.clone(),
        legs: candidate
            .legs
            .iter()
            .map(|leg| SpreadLegUiView {
                contract_id: leg.symbol.clone(),
                action: match leg.side {
                    LegSide::Long => "BUY",
                    LegSide::Short => "SELL",
                },
                side: option_side(leg.right),
                strike: dollars(leg.strike_micros),
                quantity: leg.quantity,
            })
            .collect(),
        probability_target: Some(evaluation.probability_target),
        probability_stop: Some(evaluation.probability_stop),
        expected_pnl: evaluation.expected_pnl_micros / 1_000_000.0,
        expected_return_on_risk: evaluation.expected_return_on_risk,
        expected_shortfall05: Some(evaluation.expected_shortfall_05_micros / 1_000_000.0),
        max_loss: dollars(candidate.max_loss_micros),
        max_profit: Some(dollars(candidate.max_profit_micros)),
        liquidity_score: candidate.liquidity_score,
        fill_uncertainty: dollars(candidate.fill_uncertainty_micros),
        ranking_labels: Vec::new(),
        ranking_score: 0.0,
        ranking_policy_version: "strategy_opportunity_balanced_v1",
        forecast_fit: None,
        cone_relation: None,
        forecast_compatibility: None,
        trade_qualification_input: None,
        trade_qualification: None,
        shadow_hierarchical_score: None,
        sim_learning: None,
    }
}

/// Scores the causal decision hierarchy without feeding it back into execution. Portfolio risk is
/// intentionally absent here because it belongs to the later SIM risk-policy gate.
#[must_use]
pub fn score_shadow_hierarchy(
    opportunity: &StrategyOpportunityUiView,
    forecast_quality: f64,
) -> ShadowHierarchicalScore {
    let compatibility = opportunity
        .forecast_compatibility
        .as_ref()
        .map_or(0.5, |evidence| match evidence.fit {
            crate::ForecastFit::High => 1.0,
            crate::ForecastFit::Medium => 0.70,
            crate::ForecastFit::Low => 0.20,
            crate::ForecastFit::Indeterminate => 0.50,
        });
    let target_advantage = opportunity
        .probability_target
        .zip(opportunity.probability_stop)
        .map_or(0.5, |(target, stop)| (0.5 + target - stop).clamp(0.0, 1.0));
    let structure = (0.60 * opportunity.expected_return_on_risk.clamp(0.0, 1.0)
        + 0.40 * target_advantage)
        .clamp(0.0, 1.0);
    let execution = opportunity
        .trade_qualification
        .as_ref()
        .map_or(0.0, |qualification| {
            qualification.overall_score.clamp(0.0, 1.0)
        });
    let stages = [
        forecast_quality.clamp(0.0, 1.0),
        compatibility,
        structure,
        execution,
    ];
    let total = stages
        .iter()
        .copied()
        .product::<f64>()
        .powf(1.0 / stages.len() as f64);
    ShadowHierarchicalScore {
        forecast_quality: stages[0],
        barrier_compatibility: stages[1],
        structure_economics: stages[2],
        execution_quality: stages[3],
        portfolio_risk: None,
        total,
        authority: "SHADOW_ONLY_NO_EXECUTION_AUTHORITY",
        policy_version: "TASTY6_HIERARCHICAL_CANDIDATE_SHADOW_V1",
    }
}

fn label_maximum(
    opportunities: &mut [StrategyOpportunityUiView],
    label: &str,
    metric: impl Fn(&StrategyOpportunityUiView) -> f64,
) {
    for opportunity in opportunities.iter_mut() {
        opportunity.ranking_labels.retain(|item| item != label);
    }
    let selected = opportunities
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| {
            metric(left)
                .total_cmp(&metric(right))
                .then_with(|| right.strategy_key.cmp(&left.strategy_key))
        })
        .map(|(index, _)| index);
    if let Some(index) = selected {
        opportunities[index].ranking_labels.push(label.to_owned());
    }
}

fn normalize(value: f64, population: &[f64]) -> f64 {
    let minimum = population.iter().copied().fold(f64::INFINITY, f64::min);
    let maximum = population.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !minimum.is_finite() || !maximum.is_finite() || (maximum - minimum).abs() < f64::EPSILON {
        return 0.5;
    }
    ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0)
}

const fn spread_kind(kind: crate::SpreadKind) -> &'static str {
    kind.as_label()
}

const fn option_side(right: crate::OptionRight) -> &'static str {
    match right {
        crate::OptionRight::Call => "CALL",
        crate::OptionRight::Put => "PUT",
    }
}

fn dollars(value: i64) -> f64 {
    value as f64 / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty6_core::CandidateId;

    fn contract(id: &str, side: &'static str, target_probability: f64, ev: f64) -> ContractUiView {
        ContractUiView {
            candidate_id: CandidateId::derived(id),
            scenario_set_id: "scenario-1".to_owned(),
            authority_level: "SCENARIO_EVALUATED",
            contract_id: id.to_owned(),
            comparison_pair_id: "pair-1".to_owned(),
            side,
            strike: 100.0,
            expiration: "2026-09-18".to_owned(),
            bid: 1.0,
            ask: 1.1,
            breakeven: 101.1,
            p_target_before_stop_after_cost: Some(target_probability),
            expected_pnl: ev,
            expected_return: ev / 110.0,
            max_loss: 111.0,
            delta: 0.5,
            gamma: 0.1,
            theta: -0.1,
            vega: 0.1,
            implied_volatility: 0.3,
            quote_age_seconds: 0,
            greeks_age_seconds: 0,
            liquidity_score: 90.0,
            candidate_score: 0.1,
            pricing_model_version: "pricing-v1".to_owned(),
            cost_policy_version: "cost-v1".to_owned(),
            scenario_policy_version: "scenario-v1".to_owned(),
            pnl_forecast: Vec::new(),
        }
    }

    #[test]
    fn labels_cross_strategy_rankings_by_directional_edge_and_economics() {
        let projected = project_strategy_opportunities(
            &[
                contract("call", "CALL", 0.7, 14.0),
                contract("put", "PUT", 0.4, 25.0),
            ],
            &[],
            "forecast-acceptance-test",
        );
        assert_eq!(projected.len(), 2);
        assert!(
            projected
                .iter()
                .all(|item| item.forecast_acceptance_id == "forecast-acceptance-test")
        );
        assert!(projected.iter().any(|item| {
            item.ranking_labels
                .contains(&"BEST_DIRECTIONAL_EDGE".to_owned())
        }));
        assert!(projected.iter().any(|item| {
            item.ranking_labels
                .contains(&"HIGHEST_EXPECTED_VALUE".to_owned())
        }));
    }

    #[test]
    fn forecast_cycle_prefers_advised_family_without_dropping_mismatches() {
        let projected = project_strategy_opportunities(
            &[
                contract("call", "CALL", 0.7, 14.0),
                contract("put", "PUT", 0.4, 40.0),
            ],
            &[],
            "forecast-acceptance-test",
        );
        let cycled = apply_forecast_cycle(
            projected,
            Some("LONG_PUT"),
            Some("BEAR_PUT_DEBIT"),
            Some(98.0),
            Some(99.0),
            Some(101.0),
        );
        assert_eq!(cycled[0].kind, "LONG_PUT");
        assert_eq!(cycled[0].forecast_fit, Some("MATCH"));
        assert_eq!(cycled[1].forecast_fit, Some("MISMATCH"));
        assert_eq!(
            cycled[0].ranking_policy_version,
            FORECAST_FIT_POLICY_VERSION
        );
        assert_eq!(cycled[0].cone_relation, Some("INSIDE_80"));
        assert!(cycled.iter().all(|item| {
            let mut labels = item.ranking_labels.clone();
            labels.sort();
            labels.windows(2).all(|pair| pair[0] != pair[1])
        }));
        assert_eq!(
            cycled
                .iter()
                .filter(|item| item
                    .ranking_labels
                    .iter()
                    .any(|label| label == "BEST_BALANCED"))
                .count(),
            1
        );
    }
}
