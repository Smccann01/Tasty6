//! Conservative SIM-only integration of replay learners.
//!
//! This module deliberately produces a second, one-way permission lane. The served forecast is
//! never rewritten: replay evidence may reduce confidence or veto a hypothetical SIM candidate,
//! but it cannot originate a trade, increase size, or relax an existing gate.

use crate::factor_residual::{AdaptiveFactorResidual, FactorSnapshot};
use crate::intelligence::ForecastAuthorityState;
use crate::v4_skill::{SkillCellStatus, SkillMatrixArtifact};
use crate::{BarrierSide, TastyCastForecast};
use serde::{Deserialize, Serialize};

pub const SIM_LEARNING_POLICY_VERSION: &str = "TASTYCAST_SIM_LEARNING_V1";
pub const SIM_LEARNING_AUTHORITY: &str = "SIM_ONLY_VETO_OR_REWEIGHT_NO_RISK_INCREASE";
const PRIMARY_HORIZON_SECONDS: u32 = 300;
const MINIMUM_SHADOW_EVIDENCE_DAYS: u64 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimLearningDisposition {
    Allow,
    AllowReducedConfidence,
    RejectDirectionUncertain,
    RejectTargetUnreachable,
    RejectInvalidationFirst,
    RejectVolatilityScenario,
    RejectStructureProfile,
    RejectAfterCostEdge,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimLearningComponentMode {
    ObserveOnly,
    ReweightOnly,
    ConfidenceOnly,
    RankOnly,
    SimVeto,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimLearningEvidenceState {
    Missing,
    Insufficient,
    Warming,
    QualifiedForSim,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimLearningComponentDecision {
    pub component: String,
    pub mode: SimLearningComponentMode,
    pub evidence_state: SimLearningEvidenceState,
    pub evidence_days: Option<u64>,
    pub effect: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct SimLearningDecision {
    pub policy_version: String,
    pub authority: String,
    pub baseline_authoritative: bool,
    pub can_originate_trade: bool,
    pub can_increase_size_or_risk: bool,
    pub enhanced_lane_allowed: bool,
    pub disposition: SimLearningDisposition,
    pub reason_codes: Vec<String>,
    pub components: Vec<SimLearningComponentDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_probability_up: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_expected_return: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factor_residual_correction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenger_probability_up: Option<f64>,
}

#[derive(Clone, Copy)]
pub struct SimLearningArtifacts<'a> {
    pub factor_residual: &'a AdaptiveFactorResidual,
    pub skill_matrix: Option<&'a SkillMatrixArtifact>,
    pub barrier_evidence_days: Option<u64>,
    pub competing_risk_evidence_days: Option<u64>,
    pub joint_price_iv_evidence_days: Option<u64>,
}

/// Evaluates replay learners as a bounded, counterfactual SIM permission lane.
///
/// The returned decision is evidence only. This function does not mutate the forecast.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn evaluate_sim_learning(
    forecast: &TastyCastForecast,
    artifacts: SimLearningArtifacts<'_>,
) -> SimLearningDecision {
    let horizon = forecast
        .horizon(PRIMARY_HORIZON_SECONDS)
        .or_else(|| forecast.horizons.first());
    let baseline_probability_up = horizon.map(|item| item.probability_up);
    let baseline_expected_return = horizon.map(|item| item.expected_return);
    let target_side = if baseline_probability_up.unwrap_or(0.5) >= 0.5 {
        BarrierSide::Upside
    } else {
        BarrierSide::Downside
    };
    let mut components = Vec::with_capacity(5);
    let mut reasons = Vec::new();
    let mut disposition = SimLearningDisposition::Allow;

    let skill_summary = artifacts.skill_matrix.map(|matrix| {
        let reviewable = matrix
            .cells
            .iter()
            .filter(|cell| {
                cell.status == SkillCellStatus::Reviewable
                    && cell
                        .horizon_seconds
                        .is_none_or(|seconds| seconds == PRIMARY_HORIZON_SECONDS)
                    && cell
                        .brier_skill_vs_best_incumbent
                        .is_some_and(|skill| skill > 0.0)
                    && cell
                        .brier_delta_vs_best_ci95_upper
                        .is_some_and(|upper| upper < 0.0)
            })
            .count();
        let warming = matrix
            .cells
            .iter()
            .filter(|cell| cell.status == SkillCellStatus::Warming)
            .count();
        (matrix.evidence_days, reviewable, warming)
    });
    components.push(SimLearningComponentDecision {
        component: "V4_MODEL_SKILL_MATRIX".to_owned(),
        mode: SimLearningComponentMode::ReweightOnly,
        evidence_state: match skill_summary {
            None => SimLearningEvidenceState::Missing,
            Some((_, reviewable, _)) if reviewable > 0 => SimLearningEvidenceState::QualifiedForSim,
            Some((_, _, warming)) if warming > 0 => SimLearningEvidenceState::Warming,
            Some(_) => SimLearningEvidenceState::Insufficient,
        },
        evidence_days: skill_summary.map(|(days, _, _)| days),
        effect: skill_summary.map_or_else(
            || "NO_PRIOR_DAY_MATRIX".to_owned(),
            |(_, reviewable, _)| format!("{reviewable}_REVIEWABLE_POSITIVE_CELLS"),
        ),
        metric: skill_summary.map(|(_, reviewable, _)| reviewable as f64),
    });

    let snapshot = forecast.market_state.as_ref().map(|state| {
        FactorSnapshot::from_forecast(
            forecast,
            state.value("symbol.return_300s"),
            state.value("context.spy.return_300s"),
        )
    });
    let correction = snapshot
        .as_ref()
        .and_then(|snapshot| artifacts.factor_residual.correction(snapshot));
    let correction_opposes =
        correction
            .zip(baseline_expected_return)
            .is_some_and(|(correction, baseline)| {
                baseline.abs() > f64::EPSILON
                    && (baseline + correction).signum() != baseline.signum()
            });
    components.push(SimLearningComponentDecision {
        component: "FACTOR_RESIDUAL".to_owned(),
        mode: SimLearningComponentMode::ConfidenceOnly,
        evidence_state: if correction.is_some() {
            SimLearningEvidenceState::QualifiedForSim
        } else if snapshot.is_some() {
            SimLearningEvidenceState::Insufficient
        } else {
            SimLearningEvidenceState::Missing
        },
        evidence_days: None,
        effect: if correction_opposes {
            "DIRECTION_REVERSAL_BLOCKED_REDUCE_CONFIDENCE".to_owned()
        } else if correction.is_some() {
            "CHALLENGER_RETURN_ONLY_BASELINE_UNCHANGED".to_owned()
        } else {
            "NO_QUALIFIED_FACTOR_BIN".to_owned()
        },
        metric: correction,
    });
    if correction_opposes {
        disposition = SimLearningDisposition::RejectDirectionUncertain;
        reasons.push("FACTOR_RESIDUAL_WOULD_REVERSE_DIRECTION".to_owned());
    }

    let barrier_days = artifacts.barrier_evidence_days;
    let barrier_metric = forecast.barrier_surface.as_ref().and_then(|surface| {
        surface
            .barriers
            .iter()
            .filter(|barrier| barrier.side == target_side && barrier.challenger.is_some())
            .min_by(|left, right| {
                (left.normalized_distance - 1.0)
                    .abs()
                    .total_cmp(&(right.normalized_distance - 1.0).abs())
            })
            .and_then(|barrier| {
                barrier
                    .challenger
                    .as_ref()?
                    .probabilities
                    .iter()
                    .find(|item| item.horizon_seconds == PRIMARY_HORIZON_SECONDS)
            })
            .map(|item| item.probability_touch)
    });
    components.push(component_with_days(
        "BARRIER_HAZARD_CHALLENGER",
        SimLearningComponentMode::RankOnly,
        barrier_days,
        barrier_metric,
        "TARGET_REACHABILITY_RANK_ONLY",
    ));

    let competing_days = artifacts.competing_risk_evidence_days;
    let competing = forecast
        .competing_risks
        .iter()
        .filter(|item| {
            item.target_side == target_side && item.horizon_seconds == PRIMARY_HORIZON_SECONDS
        })
        .min_by(|left, right| {
            (left.normalized_distance - 1.0)
                .abs()
                .total_cmp(&(right.normalized_distance - 1.0).abs())
        });
    let competing_qualified = days_qualified(competing_days) && competing.is_some();
    components.push(SimLearningComponentDecision {
        component: "COMPETING_RISK_CHALLENGER".to_owned(),
        mode: SimLearningComponentMode::SimVeto,
        evidence_state: evidence_state(competing_days, competing.is_some()),
        evidence_days: competing_days,
        effect: competing.map_or_else(
            || "NO_MATCHING_TARGET_STOP_CELL".to_owned(),
            |item| {
                format!(
                    "TARGET_FIRST={:.4};STOP_FIRST={:.4}",
                    item.probability_target_first, item.probability_stop_first
                )
            },
        ),
        metric: competing.map(|item| item.probability_target_first - item.probability_stop_first),
    });
    if disposition == SimLearningDisposition::Allow
        && competing_qualified
        && competing
            .is_some_and(|item| item.probability_stop_first >= item.probability_target_first)
    {
        disposition = SimLearningDisposition::RejectInvalidationFirst;
        reasons.push("COMPETING_RISK_STOP_NOT_BELOW_TARGET".to_owned());
    }

    let joint_days = artifacts.joint_price_iv_evidence_days;
    let joint = forecast
        .joint_price_iv
        .iter()
        .find(|item| item.horizon_seconds == PRIMARY_HORIZON_SECONDS);
    components.push(SimLearningComponentDecision {
        component: "JOINT_PRICE_IV_SKEW".to_owned(),
        mode: SimLearningComponentMode::RankOnly,
        evidence_state: evidence_state(joint_days, joint.is_some()),
        evidence_days: joint_days,
        effect: joint.map_or_else(
            || "NO_MATCHING_JOINT_SCENARIO".to_owned(),
            |item| {
                format!(
                    "IV_CHANGE={:.6};SKEW_CHANGE={:.6};CORR={:.6}",
                    item.expected_iv_change_points, item.expected_skew_change, item.correlation
                )
            },
        ),
        metric: joint.map(|item| item.expected_iv_change_points),
    });

    if disposition == SimLearningDisposition::Allow
        && forecast.uncertainty_state.as_ref().is_some_and(|state| {
            state.authority_state == ForecastAuthorityState::Abstain || state.low_consensus
        })
    {
        disposition = SimLearningDisposition::RejectDirectionUncertain;
        reasons.push("BASELINE_UNCERTAINTY_NOT_NORMAL".to_owned());
    } else if disposition == SimLearningDisposition::Allow
        && (correction.is_some()
            || components.iter().any(|component| {
                component.evidence_state == SimLearningEvidenceState::QualifiedForSim
            }))
    {
        disposition = SimLearningDisposition::AllowReducedConfidence;
        reasons.push("REPLAY_LEARNERS_PRESENT_NO_VETO".to_owned());
    }

    let challenger_probability_up = correction.zip(horizon).map(|(correction, horizon)| {
        let sigma = (horizon.return_quantiles.p75 - horizon.expected_return).max(1e-9)
            / 0.674_489_750_196_081_7;
        let adjusted = (horizon.expected_return + correction).clamp(-0.08, 0.08);
        (1.0 / (1.0 + (-1.702 * adjusted / sigma).exp())).clamp(0.001, 0.999)
    });
    let enhanced_lane_allowed = matches!(
        disposition,
        SimLearningDisposition::Allow | SimLearningDisposition::AllowReducedConfidence
    );
    SimLearningDecision {
        policy_version: SIM_LEARNING_POLICY_VERSION.to_owned(),
        authority: SIM_LEARNING_AUTHORITY.to_owned(),
        baseline_authoritative: true,
        can_originate_trade: false,
        can_increase_size_or_risk: false,
        enhanced_lane_allowed,
        disposition,
        reason_codes: reasons,
        components,
        baseline_probability_up,
        baseline_expected_return,
        factor_residual_correction: correction,
        challenger_probability_up,
    }
}

fn days_qualified(days: Option<u64>) -> bool {
    days.is_some_and(|days| days >= MINIMUM_SHADOW_EVIDENCE_DAYS)
}

fn evidence_state(days: Option<u64>, present: bool) -> SimLearningEvidenceState {
    if !present || days.is_none() {
        SimLearningEvidenceState::Missing
    } else if days_qualified(days) {
        SimLearningEvidenceState::QualifiedForSim
    } else {
        SimLearningEvidenceState::Warming
    }
}

fn component_with_days(
    component: &str,
    mode: SimLearningComponentMode,
    days: Option<u64>,
    metric: Option<f64>,
    effect: &str,
) -> SimLearningComponentDecision {
    SimLearningComponentDecision {
        component: component.to_owned(),
        mode,
        evidence_state: evidence_state(days, metric.is_some()),
        evidence_days: days,
        effect: if metric.is_some() {
            effect.to_owned()
        } else {
            "NO_MATCHING_CHALLENGER_CELL".to_owned()
        },
        metric,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intelligence::{
        COMPETING_RISK_AUTHORITY, CausalFeature, CompetingRiskForecast, MarketStateSnapshot,
        attach_market_state,
    };
    use crate::{TastyCastConfig, forecast_at};
    use chrono::{DateTime, Duration};
    use tasty6_core::SnapshotId;
    use tasty6_prediction::PriceSample;

    fn forecast_with_state() -> TastyCastForecast {
        let start = DateTime::parse_from_rfc3339("2026-09-29T14:30:00Z")
            .unwrap()
            .to_utc();
        let samples = (0..80)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::from(index)),
                price: 100.0 + 0.001 * f64::from(index),
                snapshot_id: SnapshotId::derived(&format!("sim-learning-{index}")),
            })
            .collect::<Vec<_>>();
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &samples,
            samples.last().unwrap().timestamp,
        )
        .unwrap();
        let decision = forecast.decision_timestamp;
        attach_market_state(
            &mut forecast,
            MarketStateSnapshot {
                version: crate::intelligence::MARKET_STATE_VERSION.to_owned(),
                decision_timestamp: decision,
                features: vec![
                    CausalFeature {
                        name: "context.spy.return_300s".to_owned(),
                        value: Some(0.001),
                        source_timestamp: decision,
                        source_age_ms: 0,
                    },
                    CausalFeature {
                        name: "symbol.return_300s".to_owned(),
                        value: Some(0.005),
                        source_timestamp: decision,
                        source_age_ms: 0,
                    },
                ],
            },
        )
        .unwrap();
        forecast
    }

    #[test]
    fn factor_lane_never_mutates_baseline_and_blocks_direction_reversal() {
        let forecast = forecast_with_state();
        let original = forecast.clone();
        let state = forecast.market_state.as_ref().unwrap();
        let snapshot = FactorSnapshot::from_forecast(
            &forecast,
            state.value("symbol.return_300s"),
            state.value("context.spy.return_300s"),
        );
        let baseline_return = forecast.horizon(300).unwrap().expected_return;
        let mut residual = AdaptiveFactorResidual::new();
        for _ in 0..residual.minimum_bin_samples {
            residual.observe(&snapshot, -baseline_return.abs() - 0.02);
        }
        let decision = evaluate_sim_learning(
            &forecast,
            SimLearningArtifacts {
                factor_residual: &residual,
                skill_matrix: None,
                barrier_evidence_days: None,
                competing_risk_evidence_days: None,
                joint_price_iv_evidence_days: None,
            },
        );
        assert_eq!(forecast, original);
        assert!(!decision.enhanced_lane_allowed);
        assert_eq!(
            decision.disposition,
            SimLearningDisposition::RejectDirectionUncertain
        );
        assert!(!decision.can_originate_trade);
        assert!(!decision.can_increase_size_or_risk);
    }

    #[test]
    fn competing_risk_veto_requires_prior_day_evidence_floor() {
        let mut forecast = forecast_with_state();
        let target_side = if forecast.horizon(300).unwrap().probability_up >= 0.5 {
            BarrierSide::Upside
        } else {
            BarrierSide::Downside
        };
        forecast.competing_risks.push(CompetingRiskForecast {
            authority: COMPETING_RISK_AUTHORITY.to_owned(),
            model_version: "test".to_owned(),
            horizon_seconds: 300,
            target_side,
            normalized_distance: 1.0,
            probability_target_first: 0.30,
            probability_stop_first: 0.50,
            probability_neither: 0.20,
        });
        let residual = AdaptiveFactorResidual::new();
        let warming = evaluate_sim_learning(
            &forecast,
            SimLearningArtifacts {
                factor_residual: &residual,
                skill_matrix: None,
                barrier_evidence_days: None,
                competing_risk_evidence_days: Some(4),
                joint_price_iv_evidence_days: None,
            },
        );
        assert!(warming.enhanced_lane_allowed);
        let qualified = evaluate_sim_learning(
            &forecast,
            SimLearningArtifacts {
                factor_residual: &residual,
                skill_matrix: None,
                barrier_evidence_days: None,
                competing_risk_evidence_days: Some(5),
                joint_price_iv_evidence_days: None,
            },
        );
        assert_eq!(
            qualified.disposition,
            SimLearningDisposition::RejectInvalidationFirst
        );
        assert!(!qualified.enhanced_lane_allowed);
    }
}
