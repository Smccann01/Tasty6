//! Shadow-only forecast-to-trade qualification.
//!
//! This policy does not predict the underlying from option Greeks. It verifies that a proposed
//! structure has the expected response to the already-accepted underlying forecast, survives
//! conservative execution costs, and is supported by fresh authoritative option evidence.

use serde::{Deserialize, Serialize};

pub const TRADE_QUALIFICATION_POLICY_V1: &str = "TASTY6_TRADE_QUALIFICATION_SHADOW_V1";
const PROBABILITY_COMPARISON_EPSILON: f64 = 1.0e-12;
// DXLink's authoritative option-Greek events arrive on an approximately five-minute cadence.
// Quotes remain independently strict; this buffer prevents a healthy provider cadence from
// creating a four-minute qualification blackout between Greek observations.
const LIVE_PROVIDER_GREEKS_MAX_AGE_SECONDS: i64 = 330;

fn probability_at_least(value: f64, threshold: f64) -> bool {
    value.is_finite() && value + PROBABILITY_COMPARISON_EPSILON >= threshold
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TradeDirection {
    Bullish,
    Bearish,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualificationDisposition {
    ShadowPass,
    ShadowReject,
    Indeterminate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualificationStatus {
    Pass,
    Warn,
    Fail,
    Indeterminate,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GreekExposure {
    pub net_delta: f64,
    pub net_gamma: f64,
    pub net_theta_per_day: f64,
    pub net_vega_per_iv_point: f64,
    pub expected_directional_pnl: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeQualificationInput {
    pub opportunity_id: String,
    pub candidate_id: String,
    pub forecast_acceptance_id: String,
    pub scenario_set_id: String,
    pub direction: TradeDirection,
    pub probability_up: f64,
    pub expected_underlying_move: f64,
    pub modeled_probability_profit: f64,
    pub probability_target: Option<f64>,
    pub probability_stop: Option<f64>,
    pub expected_pnl: f64,
    pub expected_return_on_risk: f64,
    pub expected_shortfall_05: Option<f64>,
    pub max_loss: f64,
    pub liquidity_score: f64,
    pub fill_uncertainty: f64,
    pub quote_age_seconds: Option<i64>,
    pub greeks_age_seconds: Option<i64>,
    pub compatibility_fit: Option<String>,
    pub compatibility_disposition: Option<String>,
    pub greek_exposure: Option<GreekExposure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QualificationCheck {
    pub key: String,
    pub status: QualificationStatus,
    pub score: f64,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeQualificationResult {
    pub qualification_id: String,
    pub opportunity_id: String,
    pub candidate_id: String,
    pub forecast_acceptance_id: String,
    pub scenario_set_id: String,
    pub disposition: QualificationDisposition,
    pub authority: String,
    pub overall_score: f64,
    pub stressed_expected_pnl: f64,
    pub direction_probability: f64,
    pub greek_exposure: Option<GreekExposure>,
    pub checks: Vec<QualificationCheck>,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TradeQualificationPolicy {
    pub minimum_direction_probability: f64,
    pub minimum_modeled_probability_profit: f64,
    pub minimum_expected_return_on_risk: f64,
    pub minimum_directional_delta: f64,
    pub minimum_liquidity_score: f64,
    pub maximum_fill_uncertainty_to_risk: f64,
    pub maximum_quote_age_seconds: i64,
    pub maximum_greeks_age_seconds: i64,
}

impl TradeQualificationPolicy {
    #[must_use]
    pub const fn shadow_v1() -> Self {
        Self {
            minimum_direction_probability: 0.58,
            minimum_modeled_probability_profit: 0.55,
            minimum_expected_return_on_risk: 0.02,
            minimum_directional_delta: 0.05,
            minimum_liquidity_score: 50.0,
            maximum_fill_uncertainty_to_risk: 0.15,
            maximum_quote_age_seconds: 10,
            maximum_greeks_age_seconds: LIVE_PROVIDER_GREEKS_MAX_AGE_SECONDS,
        }
    }
}

/// Produces an observational qualification result. `SHADOW_REJECT` is evidence only and must not
/// affect order eligibility until an independently qualified activation promotes this policy.
#[must_use]
#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
pub fn qualify_trade(
    input: &TradeQualificationInput,
    policy: TradeQualificationPolicy,
) -> TradeQualificationResult {
    let direction_probability = match input.direction {
        TradeDirection::Bullish => input.probability_up,
        TradeDirection::Bearish => 1.0 - input.probability_up,
    }
    .clamp(0.0, 1.0);
    let mut checks = Vec::with_capacity(6);
    let mut reasons = Vec::new();

    push_check(
        &mut checks,
        &mut reasons,
        "FORECAST_SETUP",
        direction_probability >= policy.minimum_direction_probability,
        normalized_threshold(
            direction_probability,
            policy.minimum_direction_probability,
            1.0,
        ),
        format!(
            "direction {:.1}% · required {:.1}%",
            direction_probability * 100.0,
            policy.minimum_direction_probability * 100.0
        ),
    );

    let scenario_pass = input.expected_pnl > 0.0
        && input.expected_return_on_risk >= policy.minimum_expected_return_on_risk
        && probability_at_least(
            input.modeled_probability_profit,
            policy.minimum_modeled_probability_profit,
        )
        && input
            .probability_target
            .zip(input.probability_stop)
            .is_none_or(|(target, stop)| target >= stop);
    push_check(
        &mut checks,
        &mut reasons,
        "SCENARIO_ECONOMICS",
        scenario_pass,
        f64::midpoint(
            input.modeled_probability_profit,
            input.expected_return_on_risk.max(0.0),
        )
        .clamp(0.0, 1.0),
        format!(
            "POP {:.1}% · EV ${:.2} · EV/risk {:.1}%",
            input.modeled_probability_profit * 100.0,
            input.expected_pnl,
            input.expected_return_on_risk * 100.0
        ),
    );

    if let Some(greeks) = &input.greek_exposure {
        let signed_delta = match input.direction {
            TradeDirection::Bullish => greeks.net_delta,
            TradeDirection::Bearish => -greeks.net_delta,
        };
        let greek_pass = signed_delta >= policy.minimum_directional_delta
            && greeks.expected_directional_pnl > 0.0;
        push_check(
            &mut checks,
            &mut reasons,
            "GREEK_RESPONSE",
            greek_pass,
            normalized_threshold(signed_delta, policy.minimum_directional_delta, 0.75),
            format!(
                "net Δ {:+.3} · Γ {:+.4} · Θ/day {:+.3} · forecast response ${:+.2}",
                greeks.net_delta,
                greeks.net_gamma,
                greeks.net_theta_per_day,
                greeks.expected_directional_pnl
            ),
        );
    } else {
        checks.push(QualificationCheck {
            key: "GREEK_RESPONSE".to_owned(),
            status: QualificationStatus::Indeterminate,
            score: 0.0,
            summary: "authoritative leg Greeks unavailable".to_owned(),
        });
        reasons.push("GREEK_RESPONSE_INDETERMINATE".to_owned());
    }

    let fill_ratio = if input.max_loss > 0.0 {
        input.fill_uncertainty / input.max_loss
    } else {
        f64::INFINITY
    };
    let stressed_expected_pnl = input.expected_pnl - input.fill_uncertainty;
    let execution_pass = fill_ratio <= policy.maximum_fill_uncertainty_to_risk
        && input.liquidity_score >= policy.minimum_liquidity_score
        && stressed_expected_pnl > 0.0;
    push_check(
        &mut checks,
        &mut reasons,
        "EXECUTION_COST",
        execution_pass,
        (1.0 - fill_ratio / policy.maximum_fill_uncertainty_to_risk).clamp(0.0, 1.0),
        format!(
            "stressed EV ${stressed_expected_pnl:.2} · fill/risk {:.1}% · liquidity {:.0}",
            fill_ratio * 100.0,
            input.liquidity_score
        ),
    );

    let fresh = input
        .quote_age_seconds
        .is_some_and(|age| (0..=policy.maximum_quote_age_seconds).contains(&age))
        && input
            .greeks_age_seconds
            .is_some_and(|age| (0..=policy.maximum_greeks_age_seconds).contains(&age));
    push_check(
        &mut checks,
        &mut reasons,
        "EVIDENCE_FRESHNESS",
        fresh,
        if fresh { 1.0 } else { 0.0 },
        format!(
            "quote {} · Greeks {}",
            age_label(input.quote_age_seconds),
            age_label(input.greeks_age_seconds)
        ),
    );

    let reachability = match (
        input.compatibility_fit.as_deref(),
        input.compatibility_disposition.as_deref(),
    ) {
        (Some("LOW"), _) | (_, Some("SHADOW_REJECT" | "REJECT")) => Some(false),
        (Some("HIGH" | "MEDIUM"), Some("PASS")) => Some(true),
        _ => None,
    };
    if let Some(value) = reachability {
        push_check(
            &mut checks,
            &mut reasons,
            "FORECAST_COMPATIBILITY",
            value,
            if value { 1.0 } else { 0.0 },
            format!(
                "fit {} · disposition {}",
                input.compatibility_fit.as_deref().unwrap_or("UNKNOWN"),
                input
                    .compatibility_disposition
                    .as_deref()
                    .unwrap_or("UNKNOWN")
            ),
        );
    } else {
        checks.push(QualificationCheck {
            key: "FORECAST_COMPATIBILITY".to_owned(),
            status: QualificationStatus::Indeterminate,
            score: 0.0,
            summary: "calibrated reachability evidence unavailable".to_owned(),
        });
        reasons.push("FORECAST_COMPATIBILITY_INDETERMINATE".to_owned());
    }

    let decisive = checks
        .iter()
        .filter(|check| check.status != QualificationStatus::Indeterminate)
        .collect::<Vec<_>>();
    let overall_score = if decisive.is_empty() {
        0.0
    } else {
        decisive.iter().map(|check| check.score).sum::<f64>() / decisive.len() as f64
    };
    let has_fail = checks
        .iter()
        .any(|check| check.status == QualificationStatus::Fail);
    let has_indeterminate = checks
        .iter()
        .any(|check| check.status == QualificationStatus::Indeterminate);
    let disposition = if has_fail {
        QualificationDisposition::ShadowReject
    } else if has_indeterminate {
        QualificationDisposition::Indeterminate
    } else {
        QualificationDisposition::ShadowPass
    };
    if reasons.is_empty() {
        reasons.push("ALL_SHADOW_CHECKS_PASSED".to_owned());
    }

    TradeQualificationResult {
        qualification_id: format!(
            "qualification/{}/{}/{}",
            input.forecast_acceptance_id, input.scenario_set_id, input.candidate_id
        ),
        opportunity_id: input.opportunity_id.clone(),
        candidate_id: input.candidate_id.clone(),
        forecast_acceptance_id: input.forecast_acceptance_id.clone(),
        scenario_set_id: input.scenario_set_id.clone(),
        disposition,
        authority: "SHADOW_ONLY_UNVALIDATED".to_owned(),
        overall_score,
        stressed_expected_pnl,
        direction_probability,
        greek_exposure: input.greek_exposure.clone(),
        checks,
        reason_codes: reasons,
        policy_version: TRADE_QUALIFICATION_POLICY_V1.to_owned(),
    }
}

fn push_check(
    checks: &mut Vec<QualificationCheck>,
    reasons: &mut Vec<String>,
    key: &'static str,
    pass: bool,
    score: f64,
    summary: String,
) {
    checks.push(QualificationCheck {
        key: key.to_owned(),
        status: if pass {
            QualificationStatus::Pass
        } else {
            QualificationStatus::Fail
        },
        score: score.clamp(0.0, 1.0),
        summary,
    });
    if !pass {
        reasons.push(format!("{key}_FAILED"));
    }
}

fn normalized_threshold(value: f64, threshold: f64, ceiling: f64) -> f64 {
    if !value.is_finite() || ceiling <= threshold {
        return 0.0;
    }
    ((value - threshold) / (ceiling - threshold)).clamp(0.0, 1.0)
}

fn age_label(age: Option<i64>) -> String {
    age.map_or_else(|| "missing".to_owned(), |value| format!("{value}s"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> TradeQualificationInput {
        TradeQualificationInput {
            opportunity_id: "opportunity-1".to_owned(),
            candidate_id: "candidate-1".to_owned(),
            forecast_acceptance_id: "acceptance-1".to_owned(),
            scenario_set_id: "scenario-1".to_owned(),
            direction: TradeDirection::Bullish,
            probability_up: 0.72,
            expected_underlying_move: 1.25,
            modeled_probability_profit: 0.67,
            probability_target: Some(0.52),
            probability_stop: Some(0.18),
            expected_pnl: 42.0,
            expected_return_on_risk: 0.18,
            expected_shortfall_05: Some(-80.0),
            max_loss: 240.0,
            liquidity_score: 82.0,
            fill_uncertainty: 12.0,
            quote_age_seconds: Some(1),
            greeks_age_seconds: Some(3),
            compatibility_fit: Some("HIGH".to_owned()),
            compatibility_disposition: Some("PASS".to_owned()),
            greek_exposure: Some(GreekExposure {
                net_delta: 0.24,
                net_gamma: 0.03,
                net_theta_per_day: -0.08,
                net_vega_per_iv_point: 0.05,
                expected_directional_pnl: 31.0,
            }),
        }
    }

    #[test]
    fn aligned_candidate_passes_in_shadow() {
        let result = qualify_trade(&input(), TradeQualificationPolicy::shadow_v1());
        assert_eq!(result.disposition, QualificationDisposition::ShadowPass);
        assert_eq!(result.reason_codes, vec!["ALL_SHADOW_CHECKS_PASSED"]);
    }

    #[test]
    fn wrong_delta_and_negative_stressed_ev_are_rejected() {
        let mut value = input();
        value.greek_exposure.as_mut().unwrap().net_delta = -0.20;
        value
            .greek_exposure
            .as_mut()
            .unwrap()
            .expected_directional_pnl = -25.0;
        value.fill_uncertainty = 60.0;
        let result = qualify_trade(&value, TradeQualificationPolicy::shadow_v1());
        assert_eq!(result.disposition, QualificationDisposition::ShadowReject);
        assert!(
            result
                .reason_codes
                .contains(&"GREEK_RESPONSE_FAILED".to_owned())
        );
        assert!(
            result
                .reason_codes
                .contains(&"EXECUTION_COST_FAILED".to_owned())
        );
    }

    #[test]
    fn displayed_pop_boundary_and_provider_greek_cadence_remain_eligible() {
        let mut value = input();
        value.modeled_probability_profit = 0.55 - f64::EPSILON;
        value.greeks_age_seconds = Some(301);
        let result = qualify_trade(&value, TradeQualificationPolicy::shadow_v1());
        assert_eq!(result.disposition, QualificationDisposition::ShadowPass);

        value.greeks_age_seconds = Some(LIVE_PROVIDER_GREEKS_MAX_AGE_SECONDS + 1);
        let stale = qualify_trade(&value, TradeQualificationPolicy::shadow_v1());
        assert!(
            stale
                .reason_codes
                .contains(&"EVIDENCE_FRESHNESS_FAILED".to_owned())
        );
    }
}
