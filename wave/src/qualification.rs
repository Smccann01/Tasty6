use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tasty6_core::{ConfigHash, WaveId};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExperimentArm {
    TastyCastControl,
    WaveTraderChallenger,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpportunityResult {
    pub trading_date: NaiveDate,
    pub tape_id: String,
    pub wave_id: WaveId,
    pub arm: ExperimentArm,
    pub selected: bool,
    pub realized_after_cost_pnl_micros: i64,
    pub maximum_loss_micros: i64,
    pub mfe_capture_ratio: Option<f64>,
    pub mae_bps: f64,
    pub false_ignition: bool,
    pub late_entry: bool,
    pub spread_cost_micros: i64,
    pub slippage_micros: i64,
    pub hold_seconds: u32,
    #[serde(default)]
    pub missed_valid_wave: bool,
    #[serde(default)]
    pub time_to_profit_seconds: Option<u32>,
    #[serde(default)]
    pub reversal_exit: bool,
    #[serde(default)]
    pub stop_exit: bool,
    #[serde(default = "unspecified_regime")]
    pub regime: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrozenCampaign {
    pub campaign_id: String,
    pub configuration_hash: ConfigHash,
    pub tape_manifest_hash: String,
    pub action_policy_version: String,
    pub wave_detector_version: String,
    pub forecast_version: String,
    pub option_selector_version: String,
    pub cost_policy_version: String,
    pub qualification_policy_version: String,
    pub minimum_sessions: u32,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArmMetrics {
    pub arm: ExperimentArm,
    pub sessions: u32,
    pub opportunities: u64,
    pub trades: u64,
    pub total_pnl_micros: i64,
    pub after_cost_expectancy_micros: Option<f64>,
    pub win_rate: Option<f64>,
    pub average_mfe_capture_ratio: Option<f64>,
    pub average_mae_bps: Option<f64>,
    pub false_ignition_rate: f64,
    pub late_entry_rate: f64,
    pub spread_cost_to_positive_gross_edge: Option<f64>,
    pub slippage_to_positive_gross_edge: Option<f64>,
    pub average_hold_seconds: Option<f64>,
    pub tail_loss_micros: Option<i64>,
    pub missed_valid_wave_rate: f64,
    pub average_time_to_profit_seconds: Option<f64>,
    pub reversal_exit_rate: Option<f64>,
    pub stop_frequency: Option<f64>,
    pub average_trades_per_session: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PromotionDisposition {
    InsufficientEvidence,
    KeepControl,
    EligibleForGovernedPromotion,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QualificationReport {
    pub campaign_id: String,
    pub configuration_hash: ConfigHash,
    pub tape_manifest_hash: String,
    pub control: ArmMetrics,
    pub challenger: ArmMetrics,
    pub paired_session_expectancy_delta_micros: Option<f64>,
    pub favorable_session_fraction: Option<f64>,
    pub regime_expectancy_delta_micros: BTreeMap<String, f64>,
    pub disposition: PromotionDisposition,
    pub reason_codes: Vec<String>,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaveActivation {
    pub activation_id: String,
    pub campaign_id: String,
    pub configuration_hash: ConfigHash,
    pub qualification_report_hash: String,
    pub tape_manifest_hash: String,
    pub activated_at: DateTime<Utc>,
    pub action_policy_version: String,
    pub wave_detector_version: String,
    pub forecast_version: String,
    pub option_selector_version: String,
    pub cost_policy_version: String,
    pub qualification_policy_version: String,
    pub execution_scope: String,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QualificationPolicy {
    pub minimum_expectancy_improvement_micros: f64,
    pub minimum_favorable_session_fraction: f64,
    pub maximum_false_ignition_rate: f64,
    pub maximum_average_mae_bps: f64,
    pub maximum_tail_loss_micros: i64,
    pub minimum_capture_ratio_improvement: f64,
    pub maximum_regime_expectancy_degradation_micros: f64,
}

impl Default for QualificationPolicy {
    fn default() -> Self {
        Self {
            minimum_expectancy_improvement_micros: 1.0,
            minimum_favorable_session_fraction: 0.60,
            maximum_false_ignition_rate: 0.35,
            maximum_average_mae_bps: 30.0,
            maximum_tail_loss_micros: 500_000_000,
            minimum_capture_ratio_improvement: 0.0,
            maximum_regime_expectancy_degradation_micros: 500_000.0,
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum QualificationError {
    #[error("campaign manifest is invalid")]
    InvalidCampaign,
    #[error("qualification policy is invalid")]
    InvalidPolicy,
    #[error("outcome evidence is malformed")]
    InvalidOutcome,
    #[error("the two arms do not contain identical opportunity keys")]
    UnpairedEvidence,
    #[error("duplicate arm evidence exists for one opportunity")]
    DuplicateEvidence,
    #[error("qualification evidence is not eligible for governed activation")]
    NotEligible,
    #[error("qualification report does not match the frozen campaign")]
    CampaignMismatch,
}

/// Issues a content-bound SIM activation only from a qualifying report for the exact frozen
/// campaign. There is no force flag or manual override path, and the artifact grants no broker
/// authority.
///
/// # Errors
///
/// Rejects non-eligible, mismatched, or non-authoritative qualification evidence.
pub fn issue_governed_activation(
    campaign: &FrozenCampaign,
    report: &QualificationReport,
    activated_at: DateTime<Utc>,
) -> Result<WaveActivation, QualificationError> {
    if report.disposition != PromotionDisposition::EligibleForGovernedPromotion
        || report.authority != "QUALIFICATION_REPORT_NO_AUTOMATIC_PROMOTION_AUTHORITY"
        || !report
            .reason_codes
            .iter()
            .any(|reason| reason == "ALL_WAVE_PROMOTION_EVIDENCE_GATES_PASSED")
    {
        return Err(QualificationError::NotEligible);
    }
    if campaign.campaign_id != report.campaign_id
        || campaign.configuration_hash != report.configuration_hash
        || campaign.tape_manifest_hash != report.tape_manifest_hash
        || campaign.configuration_hash.0.trim().is_empty()
        || campaign.authority != "FROZEN_RESEARCH_CAMPAIGN"
    {
        return Err(QualificationError::CampaignMismatch);
    }
    let report_bytes =
        serde_json::to_vec(report).map_err(|_| QualificationError::CampaignMismatch)?;
    let report_hash = hex_digest(&report_bytes);
    let identity = format!(
        "wave-activation/{}/{}/{}/{activated_at}",
        campaign.campaign_id, campaign.configuration_hash.0, report_hash
    );
    Ok(WaveActivation {
        activation_id: hex_digest(identity.as_bytes()),
        campaign_id: campaign.campaign_id.clone(),
        configuration_hash: campaign.configuration_hash.clone(),
        qualification_report_hash: report_hash,
        tape_manifest_hash: campaign.tape_manifest_hash.clone(),
        activated_at,
        action_policy_version: campaign.action_policy_version.clone(),
        wave_detector_version: campaign.wave_detector_version.clone(),
        forecast_version: campaign.forecast_version.clone(),
        option_selector_version: campaign.option_selector_version.clone(),
        cost_policy_version: campaign.cost_policy_version.clone(),
        qualification_policy_version: campaign.qualification_policy_version.clone(),
        execution_scope: "SIM_OPERATING_SELECTION_GATE".to_owned(),
        authority: "QUALIFIED_SIM_ACTIVATION_NO_BROKER_WRITE_AUTHORITY".to_owned(),
    })
}

/// Verifies the activation's content-derived identity and SIM-only authority before runtime use.
///
/// # Errors
///
/// Rejects altered, incomplete, empty, or authority-escalating activation artifacts.
pub fn validate_wave_activation(activation: &WaveActivation) -> Result<(), QualificationError> {
    let identity = format!(
        "wave-activation/{}/{}/{}/{}",
        activation.campaign_id,
        activation.configuration_hash.0,
        activation.qualification_report_hash,
        activation.activated_at
    );
    if activation.activation_id != hex_digest(identity.as_bytes())
        || activation.campaign_id.trim().is_empty()
        || activation.configuration_hash.0.trim().is_empty()
        || activation.qualification_report_hash.len() != 64
        || activation.tape_manifest_hash.trim().is_empty()
        || [
            &activation.action_policy_version,
            &activation.wave_detector_version,
            &activation.forecast_version,
            &activation.option_selector_version,
            &activation.cost_policy_version,
            &activation.qualification_policy_version,
        ]
        .into_iter()
        .any(|value| value.trim().is_empty())
        || activation.execution_scope != "SIM_OPERATING_SELECTION_GATE"
        || activation.authority != "QUALIFIED_SIM_ACTIVATION_NO_BROKER_WRITE_AUTHORITY"
    {
        return Err(QualificationError::CampaignMismatch);
    }
    Ok(())
}

fn hex_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Compares control and challenger on identical chronological opportunities and costs. The output
/// can establish promotion eligibility but has no authority to activate a model or route an order.
///
/// # Errors
///
/// Rejects malformed campaigns, outcomes, policies, duplicate rows, or unmatched evidence.
#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
pub fn qualify_campaign(
    campaign: &FrozenCampaign,
    outcomes: &[OpportunityResult],
    policy: &QualificationPolicy,
) -> Result<QualificationReport, QualificationError> {
    validate(campaign, outcomes, policy)?;
    let control = metrics(outcomes, ExperimentArm::TastyCastControl);
    let challenger = metrics(outcomes, ExperimentArm::WaveTraderChallenger);
    let mut control_days: BTreeMap<NaiveDate, Vec<&OpportunityResult>> = BTreeMap::new();
    let mut challenger_days: BTreeMap<NaiveDate, Vec<&OpportunityResult>> = BTreeMap::new();
    for row in outcomes {
        match row.arm {
            ExperimentArm::TastyCastControl => {
                control_days.entry(row.trading_date).or_default().push(row);
            }
            ExperimentArm::WaveTraderChallenger => {
                challenger_days
                    .entry(row.trading_date)
                    .or_default()
                    .push(row);
            }
        }
    }
    let paired_deltas = control_days
        .iter()
        .filter_map(|(date, control_rows)| {
            let challenger_rows = challenger_days.get(date)?;
            Some(mean_pnl(challenger_rows) - mean_pnl(control_rows))
        })
        .collect::<Vec<_>>();
    let paired_session_expectancy_delta_micros = mean(&paired_deltas);
    let favorable_session_fraction = (!paired_deltas.is_empty()).then(|| {
        let favorable = paired_deltas.iter().filter(|delta| **delta > 0.0).count();
        favorable as f64 / paired_deltas.len() as f64
    });
    let regime_expectancy_delta_micros = regime_deltas(outcomes);
    let enough_sessions = control.sessions >= campaign.minimum_sessions
        && challenger.sessions >= campaign.minimum_sessions;
    let mut reasons = Vec::new();
    if !enough_sessions {
        reasons.push("INSUFFICIENT_CHRONOLOGICAL_SESSIONS".to_owned());
    }
    if paired_session_expectancy_delta_micros
        .is_none_or(|delta| delta < policy.minimum_expectancy_improvement_micros)
    {
        reasons.push("EXPECTANCY_IMPROVEMENT_NOT_DEMONSTRATED".to_owned());
    }
    if favorable_session_fraction
        .is_none_or(|fraction| fraction < policy.minimum_favorable_session_fraction)
    {
        reasons.push("SESSION_STABILITY_NOT_DEMONSTRATED".to_owned());
    }
    if challenger.false_ignition_rate > policy.maximum_false_ignition_rate {
        reasons.push("FALSE_IGNITION_RATE_EXCEEDED".to_owned());
    }
    if challenger
        .average_mae_bps
        .is_none_or(|mae| mae > policy.maximum_average_mae_bps)
    {
        reasons.push("MAE_LIMIT_EXCEEDED".to_owned());
    }
    if challenger
        .tail_loss_micros
        .is_none_or(|loss| loss.abs() > policy.maximum_tail_loss_micros)
    {
        reasons.push("TAIL_LOSS_LIMIT_EXCEEDED".to_owned());
    }
    if challenger.average_mfe_capture_ratio.unwrap_or_default()
        - control.average_mfe_capture_ratio.unwrap_or_default()
        < policy.minimum_capture_ratio_improvement
    {
        reasons.push("CAPTURE_RATIO_IMPROVEMENT_NOT_DEMONSTRATED".to_owned());
    }
    if regime_expectancy_delta_micros
        .values()
        .any(|delta| *delta < -policy.maximum_regime_expectancy_degradation_micros)
    {
        reasons.push("UNACCEPTABLE_REGIME_SPECIFIC_COLLAPSE".to_owned());
    }
    let disposition = if !enough_sessions {
        PromotionDisposition::InsufficientEvidence
    } else if reasons.is_empty() {
        PromotionDisposition::EligibleForGovernedPromotion
    } else {
        PromotionDisposition::KeepControl
    };
    if reasons.is_empty() {
        reasons.push("ALL_WAVE_PROMOTION_EVIDENCE_GATES_PASSED".to_owned());
    }
    Ok(QualificationReport {
        campaign_id: campaign.campaign_id.clone(),
        configuration_hash: campaign.configuration_hash.clone(),
        tape_manifest_hash: campaign.tape_manifest_hash.clone(),
        control,
        challenger,
        paired_session_expectancy_delta_micros,
        favorable_session_fraction,
        regime_expectancy_delta_micros,
        disposition,
        reason_codes: reasons,
        authority: "QUALIFICATION_REPORT_NO_AUTOMATIC_PROMOTION_AUTHORITY".to_owned(),
    })
}

fn validate(
    campaign: &FrozenCampaign,
    outcomes: &[OpportunityResult],
    policy: &QualificationPolicy,
) -> Result<(), QualificationError> {
    if campaign.campaign_id.trim().is_empty()
        || campaign.configuration_hash.0.trim().is_empty()
        || campaign.tape_manifest_hash.trim().is_empty()
        || campaign.minimum_sessions == 0
        || [
            &campaign.action_policy_version,
            &campaign.wave_detector_version,
            &campaign.forecast_version,
            &campaign.option_selector_version,
            &campaign.cost_policy_version,
            &campaign.qualification_policy_version,
        ]
        .into_iter()
        .any(|value| value.trim().is_empty())
        || campaign.authority != "FROZEN_RESEARCH_CAMPAIGN"
    {
        return Err(QualificationError::InvalidCampaign);
    }
    if !policy.minimum_expectancy_improvement_micros.is_finite()
        || !(0.0..=1.0).contains(&policy.minimum_favorable_session_fraction)
        || !(0.0..=1.0).contains(&policy.maximum_false_ignition_rate)
        || !policy.maximum_average_mae_bps.is_finite()
        || policy.maximum_average_mae_bps < 0.0
        || policy.maximum_tail_loss_micros <= 0
        || !policy.minimum_capture_ratio_improvement.is_finite()
        || !policy
            .maximum_regime_expectancy_degradation_micros
            .is_finite()
        || policy.maximum_regime_expectancy_degradation_micros < 0.0
    {
        return Err(QualificationError::InvalidPolicy);
    }
    if outcomes.is_empty()
        || outcomes.iter().any(|row| {
            row.maximum_loss_micros <= 0
                || row.tape_id.trim().is_empty()
                || row.mae_bps < 0.0
                || !row.mae_bps.is_finite()
                || row
                    .mfe_capture_ratio
                    .is_some_and(|value| !value.is_finite() || value > 1.0)
                || row.spread_cost_micros < 0
                || row.slippage_micros < 0
                || row.hold_seconds > 600
                || row
                    .time_to_profit_seconds
                    .is_some_and(|seconds| seconds > row.hold_seconds)
                || row.regime.trim().is_empty()
                || (!row.selected
                    && (row.realized_after_cost_pnl_micros != 0
                        || row.mfe_capture_ratio.is_some()
                        || row.spread_cost_micros != 0
                        || row.slippage_micros != 0
                        || row.hold_seconds != 0
                        || row.time_to_profit_seconds.is_some()
                        || row.reversal_exit
                        || row.stop_exit))
                || (row.selected && row.missed_valid_wave)
        })
    {
        return Err(QualificationError::InvalidOutcome);
    }
    let mut seen = BTreeSet::new();
    let mut regimes = BTreeMap::new();
    let mut wave_truth = BTreeMap::new();
    for row in outcomes {
        if !seen.insert((row.tape_id.clone(), row.trading_date, row.wave_id, row.arm)) {
            return Err(QualificationError::DuplicateEvidence);
        }
        let key = (row.tape_id.clone(), row.trading_date, row.wave_id);
        if regimes
            .insert(key, row.regime.clone())
            .is_some_and(|existing| existing != row.regime)
        {
            return Err(QualificationError::UnpairedEvidence);
        }
        if wave_truth
            .insert(
                (row.tape_id.clone(), row.trading_date, row.wave_id),
                row.false_ignition,
            )
            .is_some_and(|existing| existing != row.false_ignition)
        {
            return Err(QualificationError::UnpairedEvidence);
        }
    }
    let control = outcomes
        .iter()
        .filter(|row| row.arm == ExperimentArm::TastyCastControl)
        .map(|row| (row.tape_id.clone(), row.trading_date, row.wave_id))
        .collect::<BTreeSet<_>>();
    let challenger = outcomes
        .iter()
        .filter(|row| row.arm == ExperimentArm::WaveTraderChallenger)
        .map(|row| (row.tape_id.clone(), row.trading_date, row.wave_id))
        .collect::<BTreeSet<_>>();
    if control != challenger {
        return Err(QualificationError::UnpairedEvidence);
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn metrics(outcomes: &[OpportunityResult], arm: ExperimentArm) -> ArmMetrics {
    let rows = outcomes
        .iter()
        .filter(|row| row.arm == arm)
        .collect::<Vec<_>>();
    let trades = rows
        .iter()
        .filter(|row| row.selected)
        .copied()
        .collect::<Vec<_>>();
    let wins = trades
        .iter()
        .filter(|row| row.realized_after_cost_pnl_micros > 0)
        .count();
    let positive_gross_edge = trades
        .iter()
        .map(|row| {
            row.realized_after_cost_pnl_micros
                .saturating_add(row.spread_cost_micros)
                .saturating_add(row.slippage_micros)
        })
        .filter(|value| *value > 0)
        .sum::<i64>();
    let captures = trades
        .iter()
        .filter_map(|row| row.mfe_capture_ratio)
        .collect::<Vec<_>>();
    let pnl = trades
        .iter()
        .map(|row| row.realized_after_cost_pnl_micros as f64)
        .collect::<Vec<_>>();
    let times_to_profit = trades
        .iter()
        .filter_map(|row| row.time_to_profit_seconds.map(f64::from))
        .collect::<Vec<_>>();
    let sessions = rows
        .iter()
        .map(|row| row.trading_date)
        .collect::<BTreeSet<_>>()
        .len();
    ArmMetrics {
        arm,
        sessions: u32::try_from(
            rows.iter()
                .map(|row| row.trading_date)
                .collect::<BTreeSet<_>>()
                .len(),
        )
        .unwrap_or(u32::MAX),
        opportunities: u64::try_from(rows.len()).unwrap_or(u64::MAX),
        trades: u64::try_from(trades.len()).unwrap_or(u64::MAX),
        total_pnl_micros: trades
            .iter()
            .map(|row| row.realized_after_cost_pnl_micros)
            .sum(),
        after_cost_expectancy_micros: mean(&pnl),
        win_rate: (!trades.is_empty()).then(|| wins as f64 / trades.len() as f64),
        average_mfe_capture_ratio: mean(&captures),
        average_mae_bps: mean(&trades.iter().map(|row| row.mae_bps).collect::<Vec<_>>()),
        false_ignition_rate: rows.iter().filter(|row| row.false_ignition).count() as f64
            / rows.len() as f64,
        late_entry_rate: rows.iter().filter(|row| row.late_entry).count() as f64
            / rows.len() as f64,
        spread_cost_to_positive_gross_edge: (positive_gross_edge > 0).then(|| {
            trades.iter().map(|row| row.spread_cost_micros).sum::<i64>() as f64
                / positive_gross_edge as f64
        }),
        slippage_to_positive_gross_edge: (positive_gross_edge > 0).then(|| {
            trades.iter().map(|row| row.slippage_micros).sum::<i64>() as f64
                / positive_gross_edge as f64
        }),
        average_hold_seconds: mean(
            &trades
                .iter()
                .map(|row| f64::from(row.hold_seconds))
                .collect::<Vec<_>>(),
        ),
        tail_loss_micros: trades
            .iter()
            .map(|row| row.realized_after_cost_pnl_micros)
            .min(),
        missed_valid_wave_rate: rows.iter().filter(|row| row.missed_valid_wave).count() as f64
            / rows.len() as f64,
        average_time_to_profit_seconds: mean(&times_to_profit),
        reversal_exit_rate: (!trades.is_empty()).then(|| {
            trades.iter().filter(|row| row.reversal_exit).count() as f64 / trades.len() as f64
        }),
        stop_frequency: (!trades.is_empty()).then(|| {
            trades.iter().filter(|row| row.stop_exit).count() as f64 / trades.len() as f64
        }),
        average_trades_per_session: if sessions == 0 {
            0.0
        } else {
            trades.len() as f64 / sessions as f64
        },
    }
}

#[allow(clippy::cast_precision_loss)]
fn regime_deltas(outcomes: &[OpportunityResult]) -> BTreeMap<String, f64> {
    let regimes = outcomes
        .iter()
        .map(|row| row.regime.clone())
        .collect::<BTreeSet<_>>();
    regimes
        .into_iter()
        .filter_map(|regime| {
            let control = outcomes
                .iter()
                .filter(|row| row.regime == regime && row.arm == ExperimentArm::TastyCastControl)
                .map(|row| row.realized_after_cost_pnl_micros as f64)
                .collect::<Vec<_>>();
            let challenger = outcomes
                .iter()
                .filter(|row| {
                    row.regime == regime && row.arm == ExperimentArm::WaveTraderChallenger
                })
                .map(|row| row.realized_after_cost_pnl_micros as f64)
                .collect::<Vec<_>>();
            Some((regime, mean(&challenger)? - mean(&control)?))
        })
        .collect()
}

fn unspecified_regime() -> String {
    "UNSPECIFIED".to_owned()
}

#[allow(clippy::cast_precision_loss)]
fn mean_pnl(rows: &[&OpportunityResult]) -> f64 {
    rows.iter()
        .map(|row| row.realized_after_cost_pnl_micros as f64)
        .sum::<f64>()
        / rows.len() as f64
}

#[allow(clippy::cast_precision_loss)]
fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn campaign(minimum_sessions: u32) -> FrozenCampaign {
        FrozenCampaign {
            campaign_id: "wave-campaign-1".to_owned(),
            configuration_hash: ConfigHash("frozen".to_owned()),
            tape_manifest_hash: "tape-manifest-sha256".to_owned(),
            action_policy_version: "action-v1".to_owned(),
            wave_detector_version: "detector-v1".to_owned(),
            forecast_version: "forecast-v1".to_owned(),
            option_selector_version: "selector-v1".to_owned(),
            cost_policy_version: "cost-v1".to_owned(),
            qualification_policy_version: "qualification-v1".to_owned(),
            minimum_sessions,
            authority: "FROZEN_RESEARCH_CAMPAIGN".to_owned(),
        }
    }

    fn row(date: NaiveDate, wave: &str, arm: ExperimentArm, pnl: i64) -> OpportunityResult {
        OpportunityResult {
            trading_date: date,
            tape_id: format!("tape-{date}"),
            wave_id: WaveId::derived(wave),
            arm,
            selected: true,
            realized_after_cost_pnl_micros: pnl,
            maximum_loss_micros: 10_000_000,
            mfe_capture_ratio: Some(if arm == ExperimentArm::WaveTraderChallenger {
                0.7
            } else {
                0.5
            }),
            mae_bps: 10.0,
            false_ignition: false,
            late_entry: false,
            spread_cost_micros: 10_000,
            slippage_micros: 5_000,
            hold_seconds: 120,
            missed_valid_wave: false,
            time_to_profit_seconds: Some(30),
            reversal_exit: false,
            stop_exit: false,
            regime: "TREND".to_owned(),
        }
    }

    #[test]
    fn qualification_requires_identical_opportunities() {
        let date = NaiveDate::from_ymd_opt(2026, 9, 23).unwrap();
        let result = qualify_campaign(
            &campaign(1),
            &[row(date, "a", ExperimentArm::TastyCastControl, 10)],
            &QualificationPolicy::default(),
        );
        assert_eq!(result, Err(QualificationError::UnpairedEvidence));
    }

    #[test]
    fn strong_multi_session_challenger_only_becomes_eligible() {
        let first = NaiveDate::from_ymd_opt(2026, 9, 22).unwrap();
        let second = NaiveDate::from_ymd_opt(2026, 9, 23).unwrap();
        let outcomes = vec![
            row(first, "a", ExperimentArm::TastyCastControl, 100_000),
            row(first, "a", ExperimentArm::WaveTraderChallenger, 300_000),
            row(second, "b", ExperimentArm::TastyCastControl, -100_000),
            row(second, "b", ExperimentArm::WaveTraderChallenger, 200_000),
        ];
        let report =
            qualify_campaign(&campaign(2), &outcomes, &QualificationPolicy::default()).unwrap();
        assert_eq!(
            report.disposition,
            PromotionDisposition::EligibleForGovernedPromotion
        );
        assert_eq!(
            report.authority,
            "QUALIFICATION_REPORT_NO_AUTOMATIC_PROMOTION_AUTHORITY"
        );
        let activation = issue_governed_activation(
            &campaign(2),
            &report,
            DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        )
        .unwrap();
        validate_wave_activation(&activation).unwrap();
        assert_eq!(activation.execution_scope, "SIM_OPERATING_SELECTION_GATE");
        assert_eq!(activation.activation_id.len(), 64);
    }

    #[test]
    fn no_manual_activation_bypass_exists_for_failed_report() {
        let first = NaiveDate::from_ymd_opt(2026, 9, 23).unwrap();
        let outcomes = vec![
            row(first, "a", ExperimentArm::TastyCastControl, 300_000),
            row(first, "a", ExperimentArm::WaveTraderChallenger, -300_000),
        ];
        let report =
            qualify_campaign(&campaign(1), &outcomes, &QualificationPolicy::default()).unwrap();
        assert_eq!(
            issue_governed_activation(&campaign(1), &report, Utc::now()),
            Err(QualificationError::NotEligible)
        );
    }
}
