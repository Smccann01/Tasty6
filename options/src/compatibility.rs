//! Forecast-to-structure compatibility evidence.
//!
//! The shadow policy records counterfactual decisions only. Separately versioned soft and hard
//! policies can be constructed only from an unexpired, qualified calibration artifact: soft mode
//! changes SIM eligibility while preserving the full evaluation control population; hard mode may
//! prune qualified spread work before expensive scenario evaluation.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

pub const FORECAST_COMPATIBILITY_POLICY_V1: &str = "TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1";
pub const FORECAST_COMPATIBILITY_SOFT_POLICY_V1: &str = "TASTYCAST_FORECAST_COMPATIBILITY_SOFT_V1";
pub const FORECAST_COMPATIBILITY_HARD_POLICY_V1: &str = "TASTYCAST_FORECAST_COMPATIBILITY_HARD_V1";
pub const FORECAST_COMPATIBILITY_ACTIVATION_SCHEMA_V1: u16 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatibilityGateMode {
    Shadow,
    Soft,
    Hard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatibilityDisposition {
    Pass,
    ShadowReject,
    Reject,
    Indeterminate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ForecastFit {
    High,
    Medium,
    Low,
    Indeterminate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatibilityObjective {
    ReachEconomicBreakeven,
    DefendEconomicBreakeven,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityBarrierEvidence {
    pub level: &'static str,
    pub side: &'static str,
    pub price: f64,
    pub normalized_distance: f64,
    pub horizon_seconds: u32,
    pub raw_probability_touch: f64,
    pub probability_touch: f64,
    pub probability_terminal_cross: f64,
    pub touch_time_p50_seconds: Option<f64>,
    pub confidence_lower: Option<f64>,
    pub confidence_upper: Option<f64>,
    pub authority: String,
    pub model_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenger_probability_touch: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenger_touch_time_p50_seconds: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenger_authority: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenger_model_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastCompatibilityEvidence {
    pub compatibility_id: String,
    pub forecast_id: String,
    pub snapshot_id: String,
    pub candidate_id: String,
    pub structure_kind: String,
    pub objective: CompatibilityObjective,
    pub fit: ForecastFit,
    pub disposition: CompatibilityDisposition,
    pub gate_mode: CompatibilityGateMode,
    /// May alter SOFT/HARD candidate eligibility. SHADOW evidence is never gate eligible.
    pub gate_eligible: bool,
    /// May enter the bounded, isolated counterfactual research population. This authority is
    /// deliberately independent of execution gating so SHADOW rejections remain observable.
    pub research_eligible: bool,
    pub primary_barrier: Option<CompatibilityBarrierEvidence>,
    pub secondary_barrier: Option<CompatibilityBarrierEvidence>,
    pub reason_codes: Vec<String>,
    pub policy_version: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastCompatibilitySummary {
    pub gate_mode: CompatibilityGateMode,
    pub policy_version: &'static str,
    pub authority: String,
    pub observations: usize,
    pub passes: usize,
    pub shadow_rejections: usize,
    pub indeterminate: usize,
    pub gate_eligible: bool,
    pub evidence: Vec<ForecastCompatibilityEvidence>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarrierCalibrationBin {
    pub horizon_seconds: u32,
    pub side: String,
    pub normalized_distance: f64,
    pub sample_count: u64,
    pub calibrated_probability_touch: f64,
    pub confidence_lower: f64,
    pub confidence_upper: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastCompatibilityActivation {
    pub schema_version: u16,
    pub status: String,
    pub mode: CompatibilityGateMode,
    pub policy_version: String,
    pub calibration_version: String,
    pub qualification_report_sha256: String,
    pub generated_at: DateTime<Utc>,
    pub training_cutoff_date: String,
    pub expires_at: DateTime<Utc>,
    pub evidence_days: u64,
    pub compatibility_samples: u64,
    pub matured_rejections: u64,
    pub minimum_bin_samples: u64,
    pub bins: Vec<BarrierCalibrationBin>,
}

impl ForecastCompatibilitySummary {
    #[must_use]
    pub fn from_evidence(evidence: Vec<ForecastCompatibilityEvidence>) -> Self {
        let passes = evidence
            .iter()
            .filter(|item| item.disposition == CompatibilityDisposition::Pass)
            .count();
        let shadow_rejections = evidence
            .iter()
            .filter(|item| {
                matches!(
                    item.disposition,
                    CompatibilityDisposition::ShadowReject | CompatibilityDisposition::Reject
                )
            })
            .count();
        let indeterminate = evidence
            .iter()
            .filter(|item| item.disposition == CompatibilityDisposition::Indeterminate)
            .count();
        let mode = evidence
            .first()
            .map_or(CompatibilityGateMode::Shadow, |item| item.gate_mode);
        let policy_version = evidence
            .first()
            .map_or(FORECAST_COMPATIBILITY_POLICY_V1, |item| item.policy_version);
        let all_barriers_calibrated = !evidence.is_empty()
            && evidence.iter().all(|item| {
                item.primary_barrier.as_ref().is_some_and(|barrier| {
                    matches!(
                        barrier.authority.as_str(),
                        "CALIBRATED" | "VALIDATED" | "OBSERVED_AT_DECISION"
                    ) && barrier.confidence_lower.is_some()
                        && barrier.confidence_upper.is_some()
                })
            });
        let authority = match (mode, all_barriers_calibrated) {
            (CompatibilityGateMode::Shadow, true) => "SHADOW_ONLY_CALIBRATED",
            (CompatibilityGateMode::Shadow, false) => "SHADOW_ONLY_UNCALIBRATED",
            (_, true) => "QUALIFIED_CALIBRATED",
            (_, false) => "INELIGIBLE_UNCALIBRATED",
        };
        let gate_eligible = mode != CompatibilityGateMode::Shadow
            && !evidence.is_empty()
            && evidence.iter().any(|item| item.gate_eligible);
        Self {
            gate_mode: mode,
            policy_version,
            authority: authority.to_owned(),
            observations: evidence.len(),
            passes,
            shadow_rejections,
            indeterminate,
            gate_eligible,
            evidence,
        }
    }
}

/// Applies a qualified causal calibration surface to one interpolated real-strike barrier.
/// Extrapolation is forbidden; missing brackets leave the analytical evidence untouched.
#[must_use]
pub fn apply_barrier_calibration(
    mut barrier: CompatibilityBarrierEvidence,
    activation: &ForecastCompatibilityActivation,
) -> CompatibilityBarrierEvidence {
    if ForecastCompatibilityPolicy::from_activation(activation).is_err() {
        return barrier;
    }
    let mut bins = activation
        .bins
        .iter()
        .filter(|bin| {
            bin.horizon_seconds == barrier.horizon_seconds
                && bin.side == barrier.side
                && bin.sample_count >= activation.minimum_bin_samples
        })
        .collect::<Vec<_>>();
    bins.sort_by(|left, right| {
        left.normalized_distance
            .total_cmp(&right.normalized_distance)
    });
    let calibrated = bins.windows(2).find_map(|window| {
        let left = window[0];
        let right = window[1];
        if barrier.normalized_distance < left.normalized_distance
            || barrier.normalized_distance > right.normalized_distance
        {
            return None;
        }
        let span = right.normalized_distance - left.normalized_distance;
        let weight = if span.abs() <= f64::EPSILON {
            0.0
        } else {
            (barrier.normalized_distance - left.normalized_distance) / span
        };
        Some((
            lerp(
                left.calibrated_probability_touch,
                right.calibrated_probability_touch,
                weight,
            ),
            lerp(left.confidence_lower, right.confidence_lower, weight),
            lerp(left.confidence_upper, right.confidence_upper, weight),
        ))
    });
    if let Some((probability, lower, upper)) = calibrated {
        barrier.probability_touch = probability.clamp(0.0, 1.0);
        barrier.confidence_lower = Some(lower.clamp(0.0, 1.0));
        barrier.confidence_upper = Some(upper.clamp(0.0, 1.0));
        "CALIBRATED".clone_into(&mut barrier.authority);
        barrier.model_version = format!(
            "{}+{}",
            barrier.model_version, activation.calibration_version
        );
    }
    barrier
}

fn lerp(left: f64, right: f64, weight: f64) -> f64 {
    left + (right - left) * weight.clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastCompatibilityPolicy {
    pub mode: CompatibilityGateMode,
    pub policy_version: &'static str,
    pub minimum_reach_probability: f64,
    pub high_reach_probability: f64,
    pub maximum_defense_touch_probability: f64,
    pub high_defense_touch_probability: f64,
    pub minimum_bin_samples: u64,
}

impl ForecastCompatibilityPolicy {
    #[must_use]
    pub const fn shadow_v1() -> Self {
        Self {
            mode: CompatibilityGateMode::Shadow,
            policy_version: FORECAST_COMPATIBILITY_POLICY_V1,
            minimum_reach_probability: 0.08,
            high_reach_probability: 0.55,
            maximum_defense_touch_probability: 0.65,
            high_defense_touch_probability: 0.25,
            minimum_bin_samples: 0,
        }
    }

    /// Constructs a promoted policy only from a qualified, internally consistent activation.
    ///
    /// # Errors
    /// Returns an error when the artifact attempts to activate shadow mode, has no calibrated
    /// population, or does not use the exact version assigned to its gate mode.
    pub fn from_activation(
        activation: &ForecastCompatibilityActivation,
    ) -> Result<Self, &'static str> {
        let expected = match activation.mode {
            CompatibilityGateMode::Shadow => return Err("shadow does not require activation"),
            CompatibilityGateMode::Soft => FORECAST_COMPATIBILITY_SOFT_POLICY_V1,
            CompatibilityGateMode::Hard => FORECAST_COMPATIBILITY_HARD_POLICY_V1,
        };
        if activation.schema_version != FORECAST_COMPATIBILITY_ACTIVATION_SCHEMA_V1
            || activation.status != "QUALIFIED"
            || activation.policy_version != expected
            || activation.calibration_version.trim().is_empty()
            || activation.qualification_report_sha256.len() != 64
            || !activation
                .qualification_report_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            || activation.generated_at > Utc::now()
            || activation.expires_at <= Utc::now()
            || NaiveDate::parse_from_str(&activation.training_cutoff_date, "%Y-%m-%d").is_err()
            || activation.evidence_days == 0
            || activation.compatibility_samples == 0
            || activation.matured_rejections == 0
            || activation.minimum_bin_samples == 0
            || activation.bins.is_empty()
        {
            return Err("invalid compatibility activation");
        }
        if activation.bins.iter().any(|bin| {
            bin.sample_count < activation.minimum_bin_samples
                || !matches!(bin.side.as_str(), "UPSIDE" | "DOWNSIDE")
                || !bin.normalized_distance.is_finite()
                || bin.normalized_distance <= 0.0
                || !valid_probability(bin.calibrated_probability_touch)
                || !valid_probability(bin.confidence_lower)
                || !valid_probability(bin.confidence_upper)
                || bin.confidence_lower > bin.calibrated_probability_touch
                || bin.calibrated_probability_touch > bin.confidence_upper
        }) {
            return Err("invalid compatibility calibration bin");
        }
        Ok(Self {
            mode: activation.mode,
            policy_version: match activation.mode {
                CompatibilityGateMode::Soft => FORECAST_COMPATIBILITY_SOFT_POLICY_V1,
                CompatibilityGateMode::Hard => FORECAST_COMPATIBILITY_HARD_POLICY_V1,
                CompatibilityGateMode::Shadow => unreachable!(),
            },
            minimum_reach_probability: 0.08,
            high_reach_probability: 0.55,
            maximum_defense_touch_probability: 0.65,
            high_defense_touch_probability: 0.25,
            minimum_bin_samples: activation.minimum_bin_samples,
        })
    }
}

const fn valid_probability(value: f64) -> bool {
    value.is_finite() && value >= 0.0 && value <= 1.0
}

/// Classifies one complete expression; downstream code applies the result according to gate mode.
#[must_use]
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn assess_forecast_compatibility(
    forecast_id: &str,
    snapshot_id: &str,
    candidate_id: &str,
    structure_kind: &str,
    objective: CompatibilityObjective,
    primary_barrier: Option<CompatibilityBarrierEvidence>,
    secondary_barrier: Option<CompatibilityBarrierEvidence>,
    policy: ForecastCompatibilityPolicy,
) -> ForecastCompatibilityEvidence {
    let compatibility_id = format!(
        "compatibility/{forecast_id}/{snapshot_id}/{candidate_id}/{}",
        policy.policy_version
    );
    let Some(barrier) = primary_barrier.as_ref() else {
        return ForecastCompatibilityEvidence {
            compatibility_id,
            forecast_id: forecast_id.to_owned(),
            snapshot_id: snapshot_id.to_owned(),
            candidate_id: candidate_id.to_owned(),
            structure_kind: structure_kind.to_owned(),
            objective,
            fit: ForecastFit::Indeterminate,
            disposition: CompatibilityDisposition::Indeterminate,
            gate_mode: policy.mode,
            gate_eligible: false,
            research_eligible: false,
            primary_barrier,
            secondary_barrier,
            reason_codes: vec!["BARRIER_EVIDENCE_OUTSIDE_MODELED_SURFACE".to_owned()],
            policy_version: policy.policy_version,
        };
    };
    let calibrated = matches!(
        barrier.authority.as_str(),
        "CALIBRATED" | "VALIDATED" | "OBSERVED_AT_DECISION"
    ) && barrier.confidence_lower.is_some()
        && barrier.confidence_upper.is_some();
    let probability = barrier.probability_touch;
    let reject_reach_probability = barrier.confidence_upper.unwrap_or(probability);
    let reject_defense_probability = barrier.confidence_lower.unwrap_or(probability);
    let reject_disposition = if policy.mode == CompatibilityGateMode::Shadow {
        CompatibilityDisposition::ShadowReject
    } else {
        CompatibilityDisposition::Reject
    };
    let (fit, disposition, reason) = match objective {
        CompatibilityObjective::ReachEconomicBreakeven => {
            if reject_reach_probability < policy.minimum_reach_probability {
                (
                    ForecastFit::Low,
                    reject_disposition,
                    "ECONOMIC_BREAKEVEN_NOT_MEANINGFULLY_REACHABLE",
                )
            } else if probability >= policy.high_reach_probability {
                (
                    ForecastFit::High,
                    CompatibilityDisposition::Pass,
                    "ECONOMIC_BREAKEVEN_HIGH_REACHABILITY",
                )
            } else {
                (
                    ForecastFit::Medium,
                    CompatibilityDisposition::Pass,
                    "ECONOMIC_BREAKEVEN_PLAUSIBLY_REACHABLE",
                )
            }
        }
        CompatibilityObjective::DefendEconomicBreakeven => {
            if reject_defense_probability > policy.maximum_defense_touch_probability {
                (
                    ForecastFit::Low,
                    reject_disposition,
                    "CREDIT_BREAKEVEN_TOUCH_RISK_HIGH",
                )
            } else if probability <= policy.high_defense_touch_probability {
                (
                    ForecastFit::High,
                    CompatibilityDisposition::Pass,
                    "CREDIT_BREAKEVEN_TOUCH_RISK_LOW",
                )
            } else {
                (
                    ForecastFit::Medium,
                    CompatibilityDisposition::Pass,
                    "CREDIT_BREAKEVEN_TOUCH_RISK_MODERATE",
                )
            }
        }
    };
    let mut reason_codes = vec![reason.to_owned()];
    if !calibrated {
        reason_codes.push("UNCALIBRATED_BARRIER_SHADOW_ONLY".to_owned());
    }
    ForecastCompatibilityEvidence {
        compatibility_id,
        forecast_id: forecast_id.to_owned(),
        snapshot_id: snapshot_id.to_owned(),
        candidate_id: candidate_id.to_owned(),
        structure_kind: structure_kind.to_owned(),
        objective,
        fit,
        disposition,
        gate_mode: policy.mode,
        gate_eligible: policy.mode != CompatibilityGateMode::Shadow && calibrated,
        research_eligible: matches!(
            disposition,
            CompatibilityDisposition::ShadowReject | CompatibilityDisposition::Reject
        ),
        primary_barrier,
        secondary_barrier,
        reason_codes,
        policy_version: policy.policy_version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn barrier(probability_touch: f64, authority: &str) -> CompatibilityBarrierEvidence {
        CompatibilityBarrierEvidence {
            level: "ECONOMIC_BREAKEVEN",
            side: "UPSIDE",
            price: 190.0,
            normalized_distance: 1.0,
            horizon_seconds: 300,
            raw_probability_touch: probability_touch,
            probability_touch,
            probability_terminal_cross: probability_touch / 2.0,
            touch_time_p50_seconds: Some(180.0),
            confidence_lower: None,
            confidence_upper: None,
            authority: authority.to_owned(),
            model_version: "barrier-v1".to_owned(),
            challenger_probability_touch: None,
            challenger_touch_time_p50_seconds: None,
            challenger_authority: None,
            challenger_model_version: None,
        }
    }

    #[test]
    fn remote_debit_is_only_a_shadow_rejection_when_uncalibrated() {
        let evidence = assess_forecast_compatibility(
            "forecast",
            "snapshot",
            "candidate",
            "LONG_CALL",
            CompatibilityObjective::ReachEconomicBreakeven,
            Some(barrier(0.04, "ANALYTICAL_BASELINE_UNCALIBRATED")),
            None,
            ForecastCompatibilityPolicy::shadow_v1(),
        );
        assert_eq!(evidence.fit, ForecastFit::Low);
        assert_eq!(evidence.disposition, CompatibilityDisposition::ShadowReject);
        assert!(!evidence.gate_eligible);
        assert!(evidence.research_eligible);
        assert!(
            evidence
                .reason_codes
                .contains(&"UNCALIBRATED_BARRIER_SHADOW_ONLY".to_owned())
        );
    }

    #[test]
    fn low_touch_risk_is_compatible_with_a_credit_expression() {
        let evidence = assess_forecast_compatibility(
            "forecast",
            "snapshot",
            "candidate",
            "BULL_PUT_CREDIT",
            CompatibilityObjective::DefendEconomicBreakeven,
            Some(barrier(0.12, "ANALYTICAL_BASELINE_UNCALIBRATED")),
            None,
            ForecastCompatibilityPolicy::shadow_v1(),
        );
        assert_eq!(evidence.fit, ForecastFit::High);
        assert_eq!(evidence.disposition, CompatibilityDisposition::Pass);
    }

    #[test]
    fn missing_surface_passes_to_full_evaluation_as_indeterminate() {
        let evidence = assess_forecast_compatibility(
            "forecast",
            "snapshot",
            "candidate",
            "BEAR_PUT_DEBIT",
            CompatibilityObjective::ReachEconomicBreakeven,
            None,
            None,
            ForecastCompatibilityPolicy::shadow_v1(),
        );
        assert_eq!(evidence.fit, ForecastFit::Indeterminate);
        assert_eq!(
            evidence.disposition,
            CompatibilityDisposition::Indeterminate
        );
        assert!(!evidence.gate_eligible);
        assert!(!evidence.research_eligible);
    }

    #[test]
    fn summary_counts_do_not_claim_gate_authority() {
        let evidence = vec![
            assess_forecast_compatibility(
                "forecast",
                "snapshot",
                "one",
                "LONG_CALL",
                CompatibilityObjective::ReachEconomicBreakeven,
                Some(barrier(0.04, "ANALYTICAL_BASELINE_UNCALIBRATED")),
                None,
                ForecastCompatibilityPolicy::shadow_v1(),
            ),
            assess_forecast_compatibility(
                "forecast",
                "snapshot",
                "two",
                "BULL_PUT_CREDIT",
                CompatibilityObjective::DefendEconomicBreakeven,
                Some(barrier(0.12, "ANALYTICAL_BASELINE_UNCALIBRATED")),
                None,
                ForecastCompatibilityPolicy::shadow_v1(),
            ),
        ];
        let summary = ForecastCompatibilitySummary::from_evidence(evidence);
        assert_eq!(summary.observations, 2);
        assert_eq!(summary.passes, 1);
        assert_eq!(summary.shadow_rejections, 1);
        assert!(!summary.gate_eligible);
    }

    #[test]
    fn calibrated_barrier_cannot_promote_a_shadow_policy() {
        let mut calibrated = barrier(0.70, "CALIBRATED");
        calibrated.confidence_lower = Some(0.65);
        calibrated.confidence_upper = Some(0.75);
        let evidence = assess_forecast_compatibility(
            "forecast",
            "snapshot",
            "candidate",
            "LONG_CALL",
            CompatibilityObjective::ReachEconomicBreakeven,
            Some(calibrated),
            None,
            ForecastCompatibilityPolicy::shadow_v1(),
        );
        assert!(!evidence.gate_eligible);
        assert!(!evidence.research_eligible);
        let summary = ForecastCompatibilitySummary::from_evidence(vec![evidence]);
        assert_eq!(summary.authority, "SHADOW_ONLY_CALIBRATED");
        assert!(!summary.gate_eligible);
    }

    fn soft_activation() -> ForecastCompatibilityActivation {
        ForecastCompatibilityActivation {
            schema_version: FORECAST_COMPATIBILITY_ACTIVATION_SCHEMA_V1,
            status: "QUALIFIED".to_owned(),
            mode: CompatibilityGateMode::Soft,
            policy_version: FORECAST_COMPATIBILITY_SOFT_POLICY_V1.to_owned(),
            calibration_version: "calibration-v1".to_owned(),
            qualification_report_sha256: "a".repeat(64),
            generated_at: Utc::now() - Duration::minutes(1),
            training_cutoff_date: Utc::now().date_naive().to_string(),
            expires_at: Utc::now() + Duration::days(7),
            evidence_days: 5,
            compatibility_samples: 2_000,
            matured_rejections: 200,
            minimum_bin_samples: 200,
            bins: vec![
                BarrierCalibrationBin {
                    horizon_seconds: 300,
                    side: "UPSIDE".to_owned(),
                    normalized_distance: 0.5,
                    sample_count: 300,
                    calibrated_probability_touch: 0.04,
                    confidence_lower: 0.02,
                    confidence_upper: 0.06,
                },
                BarrierCalibrationBin {
                    horizon_seconds: 300,
                    side: "UPSIDE".to_owned(),
                    normalized_distance: 1.0,
                    sample_count: 300,
                    calibrated_probability_touch: 0.02,
                    confidence_lower: 0.01,
                    confidence_upper: 0.04,
                },
            ],
        }
    }

    #[test]
    fn qualified_soft_policy_uses_uncertainty_and_can_reject_for_sim_only() {
        let activation = soft_activation();
        let policy = ForecastCompatibilityPolicy::from_activation(&activation).unwrap();
        let mut raw = barrier(0.10, "ANALYTICAL_BASELINE_UNCALIBRATED");
        raw.normalized_distance = 0.75;
        let calibrated = apply_barrier_calibration(raw, &activation);
        let evidence = assess_forecast_compatibility(
            "forecast",
            "snapshot",
            "candidate",
            "LONG_CALL",
            CompatibilityObjective::ReachEconomicBreakeven,
            Some(calibrated),
            None,
            policy,
        );
        assert_eq!(evidence.gate_mode, CompatibilityGateMode::Soft);
        assert_eq!(evidence.disposition, CompatibilityDisposition::Reject);
        assert!(evidence.gate_eligible);
    }

    #[test]
    fn expired_activation_fails_closed() {
        let mut activation = soft_activation();
        activation.expires_at = Utc::now() - Duration::seconds(1);
        assert!(ForecastCompatibilityPolicy::from_activation(&activation).is_err());
    }
}
