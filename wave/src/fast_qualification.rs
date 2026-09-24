use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use tasty6_core::{ConfigHash, WaveId};
use thiserror::Error;

use crate::{
    FIRE_POLICY_VERSION, FrozenCampaign, HOT_TRIGGER_VERSION, MAGAZINE_POLICY_VERSION,
    PromotionDisposition,
};

pub const FAST_ENTRY_QUALIFICATION_POLICY_VERSION: &str = "FAST_ENTRY_QUALIFICATION_V1";
pub const FAST_ENTRY_REPORT_AUTHORITY: &str =
    "FAST_ENTRY_QUALIFICATION_REPORT_NO_AUTOMATIC_PROMOTION_AUTHORITY";
pub const FAST_ENTRY_ACTIVATION_AUTHORITY: &str =
    "QUALIFIED_FAST_ENTRY_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY";

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FastEntryOutcome {
    pub trading_date: NaiveDate,
    pub tape_id: String,
    pub wave_id: WaveId,
    pub ingest_to_decision_ms: u64,
    pub hot_evaluation_micros: u64,
    pub qualified_to_submit_ms: Option<u64>,
    pub filled_first_twenty_percent: bool,
    pub capture_ratio: Option<f64>,
    pub control_capture_ratio: Option<f64>,
    pub false_fire: bool,
    pub mae_bps: f64,
    pub stale_ticket_rejected: bool,
    pub submitted: bool,
    pub filled: bool,
    pub realized_after_cost_pnl_micros: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FastEntryQualificationPolicy {
    pub maximum_p95_ingest_to_decision_ms: u64,
    pub maximum_p99_hot_evaluation_micros: u64,
    pub maximum_p95_qualified_to_submit_ms: u64,
    pub minimum_first_twenty_percent_fill_rate: f64,
    pub minimum_capture_ratio_improvement: f64,
    pub maximum_false_fire_rate: f64,
    pub maximum_average_mae_bps: f64,
    pub maximum_stale_ticket_rejection_rate: f64,
    pub minimum_after_cost_expectancy_micros: f64,
    pub maximum_tail_loss_micros: i64,
    pub minimum_sessions: u32,
}

impl Default for FastEntryQualificationPolicy {
    fn default() -> Self {
        Self {
            maximum_p95_ingest_to_decision_ms: 100,
            maximum_p99_hot_evaluation_micros: 5_000,
            maximum_p95_qualified_to_submit_ms: 100,
            minimum_first_twenty_percent_fill_rate: 0.60,
            minimum_capture_ratio_improvement: 0.0,
            maximum_false_fire_rate: 0.35,
            maximum_average_mae_bps: 30.0,
            maximum_stale_ticket_rejection_rate: 0.50,
            minimum_after_cost_expectancy_micros: 0.0,
            maximum_tail_loss_micros: 500_000_000,
            minimum_sessions: 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FastEntryQualificationReport {
    pub campaign_id: String,
    pub configuration_hash: ConfigHash,
    pub tape_manifest_hash: String,
    pub sessions: u32,
    pub opportunities: u64,
    pub submissions: u64,
    pub p95_ingest_to_decision_ms: Option<u64>,
    pub p99_hot_evaluation_micros: Option<u64>,
    pub p95_qualified_to_submit_ms: Option<u64>,
    pub first_twenty_percent_fill_rate: Option<f64>,
    pub average_capture_ratio_improvement: Option<f64>,
    pub false_fire_rate: f64,
    pub average_mae_bps: Option<f64>,
    pub stale_ticket_rejection_rate: f64,
    pub after_cost_expectancy_micros: Option<f64>,
    pub tail_loss_micros: Option<i64>,
    pub disposition: PromotionDisposition,
    pub reason_codes: Vec<String>,
    pub qualification_policy_version: String,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FastWaveActivation {
    pub activation_id: String,
    pub campaign_id: String,
    pub configuration_hash: ConfigHash,
    pub qualification_report_hash: String,
    pub tape_manifest_hash: String,
    pub activated_at: DateTime<Utc>,
    pub hot_trigger_version: String,
    pub magazine_policy_version: String,
    pub fire_policy_version: String,
    pub qualification_policy_version: String,
    pub execution_scope: String,
    pub authority: String,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum FastEntryQualificationError {
    #[error("fast-entry campaign, policy, or outcome evidence is invalid")]
    InvalidEvidence,
    #[error("fast-entry evidence is not eligible for governed activation")]
    NotEligible,
    #[error("fast-entry qualification report does not match the frozen campaign")]
    CampaignMismatch,
}

/// Produces a fail-closed fast-entry report from chronological outcome evidence.
///
/// # Errors
///
/// Rejects malformed campaigns, policies, or outcome rows.
#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
pub fn qualify_fast_entry(
    campaign: &FrozenCampaign,
    outcomes: &[FastEntryOutcome],
    policy: FastEntryQualificationPolicy,
) -> Result<FastEntryQualificationReport, FastEntryQualificationError> {
    validate_inputs(campaign, outcomes, policy)?;
    let sessions = u32::try_from(
        outcomes
            .iter()
            .map(|row| row.trading_date)
            .collect::<BTreeSet<_>>()
            .len(),
    )
    .unwrap_or(u32::MAX);
    let submitted = outcomes
        .iter()
        .filter(|row| row.submitted)
        .collect::<Vec<_>>();
    let submissions = u64::try_from(submitted.len()).unwrap_or(u64::MAX);
    let p95_ingest_to_decision_ms =
        percentile(outcomes.iter().map(|row| row.ingest_to_decision_ms), 95);
    let p99_hot_evaluation_micros =
        percentile(outcomes.iter().map(|row| row.hot_evaluation_micros), 99);
    let p95_qualified_to_submit_ms = percentile(
        submitted
            .iter()
            .filter_map(|row| row.qualified_to_submit_ms),
        95,
    );
    let filled = submitted
        .iter()
        .copied()
        .filter(|row| row.filled)
        .collect::<Vec<_>>();
    let first_twenty_percent_fill_rate = ratio(
        filled
            .iter()
            .filter(|row| row.filled_first_twenty_percent)
            .count(),
        filled.len(),
    );
    let capture_improvements = filled
        .iter()
        .filter_map(|row| Some(row.capture_ratio? - row.control_capture_ratio?))
        .collect::<Vec<_>>();
    let average_capture_ratio_improvement = mean(&capture_improvements);
    let false_fire_rate = ratio(
        outcomes.iter().filter(|row| row.false_fire).count(),
        outcomes.len(),
    )
    .unwrap_or_default();
    let average_mae_bps = mean(&filled.iter().map(|row| row.mae_bps).collect::<Vec<_>>());
    let stale_ticket_rejection_rate = ratio(
        outcomes
            .iter()
            .filter(|row| row.stale_ticket_rejected)
            .count(),
        outcomes.len(),
    )
    .unwrap_or_default();
    let pnls = filled
        .iter()
        .map(|row| row.realized_after_cost_pnl_micros)
        .collect::<Vec<_>>();
    let after_cost_expectancy_micros =
        mean(&pnls.iter().map(|pnl| *pnl as f64).collect::<Vec<_>>());
    let tail_loss_micros = pnls.iter().copied().min().map(|pnl| pnl.min(0));

    let mut reasons = Vec::new();
    let required_sessions = policy.minimum_sessions.max(campaign.minimum_sessions);
    if sessions < required_sessions {
        reasons.push("INSUFFICIENT_CHRONOLOGICAL_SESSIONS".to_owned());
    }
    if p95_ingest_to_decision_ms
        .is_none_or(|value| value > policy.maximum_p95_ingest_to_decision_ms)
    {
        reasons.push("INGEST_TO_DECISION_LATENCY_EXCEEDED".to_owned());
    }
    if p99_hot_evaluation_micros
        .is_none_or(|value| value > policy.maximum_p99_hot_evaluation_micros)
    {
        reasons.push("HOT_EVALUATION_LATENCY_EXCEEDED".to_owned());
    }
    if p95_qualified_to_submit_ms
        .is_none_or(|value| value > policy.maximum_p95_qualified_to_submit_ms)
    {
        reasons.push("QUALIFIED_TO_SUBMIT_LATENCY_EXCEEDED".to_owned());
    }
    if first_twenty_percent_fill_rate
        .is_none_or(|value| value < policy.minimum_first_twenty_percent_fill_rate)
    {
        reasons.push("EARLY_WAVE_FILL_RATE_NOT_DEMONSTRATED".to_owned());
    }
    if average_capture_ratio_improvement
        .is_none_or(|value| value < policy.minimum_capture_ratio_improvement)
    {
        reasons.push("CAPTURE_RATIO_IMPROVEMENT_NOT_DEMONSTRATED".to_owned());
    }
    if false_fire_rate > policy.maximum_false_fire_rate {
        reasons.push("FALSE_FIRE_RATE_EXCEEDED".to_owned());
    }
    if average_mae_bps.is_none_or(|value| value > policy.maximum_average_mae_bps) {
        reasons.push("MAE_LIMIT_EXCEEDED".to_owned());
    }
    if stale_ticket_rejection_rate > policy.maximum_stale_ticket_rejection_rate {
        reasons.push("STALE_TICKET_REJECTION_RATE_EXCEEDED".to_owned());
    }
    if after_cost_expectancy_micros
        .is_none_or(|value| value < policy.minimum_after_cost_expectancy_micros)
    {
        reasons.push("AFTER_COST_EXPECTANCY_NOT_DEMONSTRATED".to_owned());
    }
    if tail_loss_micros.is_none_or(|value| value < -policy.maximum_tail_loss_micros) {
        reasons.push("TAIL_LOSS_LIMIT_EXCEEDED".to_owned());
    }
    let disposition = if sessions < required_sessions {
        PromotionDisposition::InsufficientEvidence
    } else if reasons.is_empty() {
        PromotionDisposition::EligibleForGovernedPromotion
    } else {
        PromotionDisposition::KeepControl
    };
    if reasons.is_empty() {
        reasons.push("ALL_FAST_ENTRY_PROMOTION_GATES_PASSED".to_owned());
    }
    Ok(FastEntryQualificationReport {
        campaign_id: campaign.campaign_id.clone(),
        configuration_hash: campaign.configuration_hash.clone(),
        tape_manifest_hash: campaign.tape_manifest_hash.clone(),
        sessions,
        opportunities: u64::try_from(outcomes.len()).unwrap_or(u64::MAX),
        submissions,
        p95_ingest_to_decision_ms,
        p99_hot_evaluation_micros,
        p95_qualified_to_submit_ms,
        first_twenty_percent_fill_rate,
        average_capture_ratio_improvement,
        false_fire_rate,
        average_mae_bps,
        stale_ticket_rejection_rate,
        after_cost_expectancy_micros,
        tail_loss_micros,
        disposition,
        reason_codes: reasons,
        qualification_policy_version: FAST_ENTRY_QUALIFICATION_POLICY_VERSION.to_owned(),
        authority: FAST_ENTRY_REPORT_AUTHORITY.to_owned(),
    })
}

/// Issues a content-bound SIM-only activation from an eligible fast-entry report.
///
/// # Errors
///
/// Rejects non-eligible or campaign-mismatched reports.
pub fn issue_fast_wave_activation(
    campaign: &FrozenCampaign,
    report: &FastEntryQualificationReport,
    activated_at: DateTime<Utc>,
) -> Result<FastWaveActivation, FastEntryQualificationError> {
    if report.disposition != PromotionDisposition::EligibleForGovernedPromotion
        || report.authority != FAST_ENTRY_REPORT_AUTHORITY
        || !report
            .reason_codes
            .iter()
            .any(|reason| reason == "ALL_FAST_ENTRY_PROMOTION_GATES_PASSED")
    {
        return Err(FastEntryQualificationError::NotEligible);
    }
    if campaign.campaign_id != report.campaign_id
        || campaign.configuration_hash != report.configuration_hash
        || campaign.tape_manifest_hash != report.tape_manifest_hash
    {
        return Err(FastEntryQualificationError::CampaignMismatch);
    }
    let report_hash = digest(
        &serde_json::to_vec(report).map_err(|_| FastEntryQualificationError::CampaignMismatch)?,
    );
    let identity = activation_identity(
        &campaign.campaign_id,
        &campaign.configuration_hash,
        &report_hash,
        activated_at,
    );
    Ok(FastWaveActivation {
        activation_id: digest(identity.as_bytes()),
        campaign_id: campaign.campaign_id.clone(),
        configuration_hash: campaign.configuration_hash.clone(),
        qualification_report_hash: report_hash,
        tape_manifest_hash: campaign.tape_manifest_hash.clone(),
        activated_at,
        hot_trigger_version: campaign.wave_detector_version.clone(),
        magazine_policy_version: campaign.option_selector_version.clone(),
        fire_policy_version: campaign.cost_policy_version.clone(),
        qualification_policy_version: FAST_ENTRY_QUALIFICATION_POLICY_VERSION.to_owned(),
        execution_scope: "FAST_ENTRY_SIM_SELECTION_GATE".to_owned(),
        authority: FAST_ENTRY_ACTIVATION_AUTHORITY.to_owned(),
    })
}

/// Validates the content identity and bounded authority of a fast-entry activation.
///
/// # Errors
///
/// Rejects altered, incomplete, or authority-escalating artifacts.
pub fn validate_fast_wave_activation(
    activation: &FastWaveActivation,
) -> Result<(), FastEntryQualificationError> {
    let identity = activation_identity(
        &activation.campaign_id,
        &activation.configuration_hash,
        &activation.qualification_report_hash,
        activation.activated_at,
    );
    if activation.activation_id != digest(identity.as_bytes())
        || activation.campaign_id.trim().is_empty()
        || activation.configuration_hash.0.trim().is_empty()
        || activation.qualification_report_hash.len() != 64
        || activation.tape_manifest_hash.trim().is_empty()
        || activation.hot_trigger_version != HOT_TRIGGER_VERSION
        || activation.magazine_policy_version != MAGAZINE_POLICY_VERSION
        || activation.fire_policy_version != FIRE_POLICY_VERSION
        || activation.qualification_policy_version != FAST_ENTRY_QUALIFICATION_POLICY_VERSION
        || activation.execution_scope != "FAST_ENTRY_SIM_SELECTION_GATE"
        || activation.authority != FAST_ENTRY_ACTIVATION_AUTHORITY
    {
        return Err(FastEntryQualificationError::CampaignMismatch);
    }
    Ok(())
}

fn validate_inputs(
    campaign: &FrozenCampaign,
    outcomes: &[FastEntryOutcome],
    policy: FastEntryQualificationPolicy,
) -> Result<(), FastEntryQualificationError> {
    if campaign.campaign_id.trim().is_empty()
        || campaign.configuration_hash.0.trim().is_empty()
        || campaign.tape_manifest_hash.trim().is_empty()
        || campaign.minimum_sessions == 0
        || campaign.wave_detector_version != HOT_TRIGGER_VERSION
        || campaign.option_selector_version != MAGAZINE_POLICY_VERSION
        || campaign.cost_policy_version != FIRE_POLICY_VERSION
        || campaign.qualification_policy_version != FAST_ENTRY_QUALIFICATION_POLICY_VERSION
        || campaign.authority != "FROZEN_RESEARCH_CAMPAIGN"
        || outcomes.is_empty()
        || policy.minimum_sessions == 0
        || policy.maximum_tail_loss_micros <= 0
        || ![
            policy.minimum_first_twenty_percent_fill_rate,
            policy.maximum_false_fire_rate,
            policy.maximum_stale_ticket_rejection_rate,
        ]
        .into_iter()
        .all(|value| (0.0..=1.0).contains(&value))
        || !policy.minimum_capture_ratio_improvement.is_finite()
        || !policy.maximum_average_mae_bps.is_finite()
        || policy.maximum_average_mae_bps < 0.0
        || !policy.minimum_after_cost_expectancy_micros.is_finite()
        || outcomes
            .iter()
            .map(|row| (row.tape_id.as_str(), row.wave_id))
            .collect::<BTreeSet<_>>()
            .len()
            != outcomes.len()
        || outcomes.iter().any(|row| {
            row.tape_id.trim().is_empty()
                || !row.mae_bps.is_finite()
                || row.mae_bps < 0.0
                || row.capture_ratio.is_some_and(|value| !value.is_finite())
                || row
                    .control_capture_ratio
                    .is_some_and(|value| !value.is_finite())
                || (row.submitted && row.qualified_to_submit_ms.is_none())
                || (!row.submitted && row.qualified_to_submit_ms.is_some())
                || (row.filled && !row.submitted)
                || (row.filled_first_twenty_percent && !row.filled)
                || (row.stale_ticket_rejected && row.submitted)
                || (row.capture_ratio.is_some() != row.control_capture_ratio.is_some())
                || (row.filled && row.capture_ratio.is_none())
                || (!row.filled && row.realized_after_cost_pnl_micros != 0)
        })
    {
        return Err(FastEntryQualificationError::InvalidEvidence);
    }
    Ok(())
}

fn activation_identity(
    campaign_id: &str,
    configuration_hash: &ConfigHash,
    report_hash: &str,
    activated_at: DateTime<Utc>,
) -> String {
    format!(
        "fast-wave-activation/{campaign_id}/{}/{report_hash}/{activated_at}",
        configuration_hash.0
    )
}

fn percentile(values: impl Iterator<Item = u64>, percentile: usize) -> Option<u64> {
    let mut values = values.collect::<Vec<_>>();
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    values
        .get(((values.len() - 1) * percentile).div_ceil(100))
        .copied()
}

#[allow(clippy::cast_precision_loss)]
fn ratio(numerator: usize, denominator: usize) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

#[allow(clippy::cast_precision_loss)]
fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FIRE_POLICY_VERSION, HOT_TRIGGER_VERSION, MAGAZINE_POLICY_VERSION};
    use chrono::TimeZone;

    fn campaign() -> FrozenCampaign {
        FrozenCampaign {
            campaign_id: "fast-entry-campaign".to_owned(),
            configuration_hash: ConfigHash("config".to_owned()),
            tape_manifest_hash: "tape".to_owned(),
            action_policy_version: "action".to_owned(),
            wave_detector_version: HOT_TRIGGER_VERSION.to_owned(),
            forecast_version: "cached-veto".to_owned(),
            option_selector_version: MAGAZINE_POLICY_VERSION.to_owned(),
            cost_policy_version: FIRE_POLICY_VERSION.to_owned(),
            qualification_policy_version: FAST_ENTRY_QUALIFICATION_POLICY_VERSION.to_owned(),
            minimum_sessions: 1,
            authority: "FROZEN_RESEARCH_CAMPAIGN".to_owned(),
        }
    }

    #[test]
    fn qualified_report_issues_a_distinct_fast_activation() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let outcomes = (0..20)
            .map(|day| FastEntryOutcome {
                trading_date: (start + chrono::Duration::days(day)).date_naive(),
                tape_id: format!("tape-{day}"),
                wave_id: WaveId::derived(&format!("wave-{day}")),
                ingest_to_decision_ms: 10,
                hot_evaluation_micros: 100,
                qualified_to_submit_ms: Some(20),
                filled_first_twenty_percent: true,
                capture_ratio: Some(0.7),
                control_capture_ratio: Some(0.4),
                false_fire: false,
                mae_bps: 5.0,
                stale_ticket_rejected: false,
                submitted: true,
                filled: true,
                realized_after_cost_pnl_micros: 10_000,
            })
            .collect::<Vec<_>>();
        let report = qualify_fast_entry(
            &campaign(),
            &outcomes,
            FastEntryQualificationPolicy::default(),
        )
        .unwrap();
        assert_eq!(
            report.disposition,
            PromotionDisposition::EligibleForGovernedPromotion
        );
        let activation = issue_fast_wave_activation(&campaign(), &report, start).unwrap();
        validate_fast_wave_activation(&activation).unwrap();
        let encoded = serde_json::to_value(&activation).unwrap();
        assert!(serde_json::from_value::<crate::WaveActivation>(encoded).is_err());
    }
}
