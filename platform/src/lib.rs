//! Operational evidence, registry, gate, gateway, qualification, and twin-analysis contracts.

mod accelerator;
mod lanes;
mod performance;
pub use accelerator::*;
pub use lanes::*;
pub use performance::*;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use tasty6_core::{
    EvidenceBundleId, GateDecisionId, GateDisposition, LiveArmLease, LiveOrderId, SessionId,
    ValidatedSetupId, canonical_json,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResearchPopulation {
    DeclaredPrediction,
    CandidateGenerated,
    SimulationSelected,
    RejectedAbstainedExpired,
    GateEligible,
    WouldBeLive,
    Live,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchObservation {
    pub observation_id: String,
    pub population: ResearchPopulation,
    pub model_version: String,
    pub horizon_seconds: u32,
    pub playbook_version: Option<String>,
    pub regime: Option<String>,
    pub after_cost_pnl_micros: Option<i64>,
    pub maximum_loss_micros: Option<i64>,
    pub slippage_micros: Option<i64>,
    pub fees_micros: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResearchMetrics {
    pub population: ResearchPopulation,
    pub observations: u64,
    pub completed_trades: u64,
    pub wins: u64,
    pub losses: u64,
    pub win_rate: Option<f64>,
    pub average_win_micros: Option<f64>,
    pub average_loss_micros: Option<f64>,
    pub expectancy_micros: Option<f64>,
    pub expectancy_standard_error_micros: Option<f64>,
    pub expectancy_ci95_lower_micros: Option<f64>,
    pub expectancy_ci95_upper_micros: Option<f64>,
    pub pnl_p05_micros: Option<i64>,
    pub pnl_p25_micros: Option<i64>,
    pub pnl_median_micros: Option<i64>,
    pub pnl_p75_micros: Option<i64>,
    pub pnl_p95_micros: Option<i64>,
    pub expected_shortfall_5_micros: Option<f64>,
    pub total_pnl_micros: i64,
    pub total_defined_risk_micros: i64,
    pub return_on_defined_risk: Option<f64>,
    pub maximum_drawdown_micros: i64,
    pub total_slippage_micros: i64,
    pub total_fees_micros: i64,
}

#[must_use]
pub fn research_metrics(rows: &[ResearchObservation]) -> Vec<ResearchMetrics> {
    let mut populations = rows.iter().map(|row| row.population).collect::<Vec<_>>();
    populations.sort_unstable();
    populations.dedup();
    populations
        .into_iter()
        .map(|population| metrics_for(population, rows))
        .collect()
}

#[allow(clippy::cast_precision_loss)]
#[allow(clippy::too_many_lines)]
fn metrics_for(population: ResearchPopulation, rows: &[ResearchObservation]) -> ResearchMetrics {
    let selected = rows
        .iter()
        .filter(|row| row.population == population)
        .collect::<Vec<_>>();
    let pnls = selected
        .iter()
        .filter_map(|row| row.after_cost_pnl_micros)
        .collect::<Vec<_>>();
    let wins = pnls
        .iter()
        .filter(|value| **value > 0)
        .copied()
        .collect::<Vec<_>>();
    let losses = pnls
        .iter()
        .filter(|value| **value <= 0)
        .copied()
        .collect::<Vec<_>>();
    let average = |values: &[i64]| {
        let count = u32::try_from(values.len()).ok().map(f64::from)?;
        (count > 0.0).then(|| values.iter().map(|value| *value as f64).sum::<f64>() / count)
    };
    let total_pnl = pnls
        .iter()
        .fold(0_i64, |sum, value| sum.saturating_add(*value));
    let mut equity = 0_i64;
    let mut peak = 0_i64;
    let mut drawdown = 0_i64;
    for pnl in &pnls {
        equity = equity.saturating_add(*pnl);
        peak = peak.max(equity);
        drawdown = drawdown.max(peak.saturating_sub(equity));
    }
    let completed = u64::try_from(pnls.len()).unwrap_or(u64::MAX);
    let expectancy = average(&pnls);
    let standard_error = expectancy.and_then(|mean| {
        (pnls.len() > 1).then(|| {
            let denominator = f64::from(u32::try_from(pnls.len() - 1).unwrap_or(u32::MAX));
            let variance = pnls
                .iter()
                .map(|value| (*value as f64 - mean).powi(2))
                .sum::<f64>()
                / denominator;
            variance.sqrt() / f64::from(u32::try_from(pnls.len()).unwrap_or(u32::MAX)).sqrt()
        })
    });
    let mut sorted_pnls = pnls.clone();
    sorted_pnls.sort_unstable();
    let quantile = |percent: usize| {
        (!sorted_pnls.is_empty()).then(|| {
            let index = sorted_pnls.len().saturating_sub(1).saturating_mul(percent) / 100;
            sorted_pnls[index]
        })
    };
    let expected_shortfall = (!sorted_pnls.is_empty()).then(|| {
        let count = sorted_pnls.len().div_ceil(20);
        sorted_pnls[..count]
            .iter()
            .map(|value| *value as f64)
            .sum::<f64>()
            / f64::from(u32::try_from(count).unwrap_or(u32::MAX))
    });
    let total_defined_risk = selected
        .iter()
        .filter_map(|row| row.maximum_loss_micros)
        .filter(|value| *value > 0)
        .fold(0_i64, i64::saturating_add);
    ResearchMetrics {
        population,
        observations: u64::try_from(selected.len()).unwrap_or(u64::MAX),
        completed_trades: completed,
        wins: u64::try_from(wins.len()).unwrap_or(u64::MAX),
        losses: u64::try_from(losses.len()).unwrap_or(u64::MAX),
        win_rate: (completed > 0).then(|| {
            f64::from(u32::try_from(wins.len()).unwrap_or(u32::MAX))
                / f64::from(u32::try_from(pnls.len()).unwrap_or(u32::MAX))
        }),
        average_win_micros: average(&wins),
        average_loss_micros: average(&losses),
        expectancy_micros: expectancy,
        expectancy_standard_error_micros: standard_error,
        expectancy_ci95_lower_micros: expectancy
            .zip(standard_error)
            .map(|(mean, error)| mean - 1.96 * error),
        expectancy_ci95_upper_micros: expectancy
            .zip(standard_error)
            .map(|(mean, error)| mean + 1.96 * error),
        pnl_p05_micros: quantile(5),
        pnl_p25_micros: quantile(25),
        pnl_median_micros: quantile(50),
        pnl_p75_micros: quantile(75),
        pnl_p95_micros: quantile(95),
        expected_shortfall_5_micros: expected_shortfall,
        total_pnl_micros: total_pnl,
        total_defined_risk_micros: total_defined_risk,
        return_on_defined_risk: (total_defined_risk > 0)
            .then(|| total_pnl as f64 / total_defined_risk as f64),
        maximum_drawdown_micros: drawdown,
        total_slippage_micros: selected
            .iter()
            .filter_map(|row| row.slippage_micros)
            .fold(0_i64, i64::saturating_add),
        total_fees_micros: selected
            .iter()
            .filter_map(|row| row.fees_micros)
            .fold(0_i64, i64::saturating_add),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValidatedSetup {
    pub setup_id: ValidatedSetupId,
    pub setup_version: u32,
    pub model_version: String,
    pub feature_version: String,
    pub playbook_version: String,
    pub mover_definition: String,
    pub prediction_horizon_seconds: u32,
    pub minimum_confidence: f64,
    pub minimum_expected_return: f64,
    pub liquidity_policy_version: String,
    pub contract_policy_version: String,
    pub exit_policy_version: String,
    pub code_version: String,
    pub config_hash: String,
    pub training_data_cutoff: DateTime<Utc>,
    pub validation_dataset_hash: String,
    pub cost_model_version: String,
    pub fill_policy_version: String,
    pub calibration_version: String,
    pub risk_policy_version: String,
    pub label_policy_version: String,
    pub universe_version: String,
    pub validation_policy_version: String,
    pub evidence_bundle_id: EvidenceBundleId,
    pub sample_size: u64,
    pub expectancy_micros: f64,
    pub uncertainty_lower_micros: f64,
    pub uncertainty_upper_micros: f64,
    pub regime_stability: f64,
    pub calibration_error: f64,
    pub cost_stressed_expectancy_micros: f64,
    pub multiple_testing_method: String,
    pub chronological_holdout_hash: String,
    pub approval_timestamp: DateTime<Utc>,
    pub approval_provenance: String,
    pub effective_timestamp: DateTime<Utc>,
    pub review_date: DateTime<Utc>,
    pub expiry_date: DateTime<Utc>,
    #[serde(default)]
    pub retirement_date: Option<DateTime<Utc>>,
    #[serde(default)]
    pub retirement_reason: Option<String>,
}

impl ValidatedSetup {
    /// Validates promotion evidence without asserting that a profitable setup must exist.
    ///
    /// # Errors
    ///
    /// Returns a reason when identity, versioning, evidence, or promotion thresholds are invalid.
    pub fn validate(&self) -> Result<(), PlatformError> {
        let versions = [
            &self.model_version,
            &self.feature_version,
            &self.playbook_version,
            &self.liquidity_policy_version,
            &self.contract_policy_version,
            &self.exit_policy_version,
            &self.code_version,
            &self.cost_model_version,
            &self.fill_policy_version,
            &self.calibration_version,
            &self.risk_policy_version,
            &self.label_policy_version,
            &self.universe_version,
            &self.validation_policy_version,
        ];
        if self.setup_version == 0
            || self.prediction_horizon_seconds == 0
            || self.mover_definition.trim().is_empty()
            || self.approval_provenance.trim().is_empty()
            || versions.iter().any(|value| value.trim().is_empty())
            || !valid_hash(&self.config_hash)
            || !valid_hash(&self.validation_dataset_hash)
        {
            return Err(PlatformError::InvalidSetup("IDENTITY_OR_VERSION"));
        }
        if self.sample_size == 0
            || !self.minimum_confidence.is_finite()
            || !(0.0..=1.0).contains(&self.minimum_confidence)
            || !self.minimum_expected_return.is_finite()
            || !self.expectancy_micros.is_finite()
            || !self.uncertainty_lower_micros.is_finite()
            || !self.uncertainty_upper_micros.is_finite()
            || self.uncertainty_lower_micros > self.uncertainty_upper_micros
            || !self.regime_stability.is_finite()
            || !(0.0..=1.0).contains(&self.regime_stability)
            || !self.calibration_error.is_finite()
            || self.calibration_error < 0.0
            || !self.cost_stressed_expectancy_micros.is_finite()
            || self.multiple_testing_method.trim().is_empty()
            || !valid_hash(&self.chronological_holdout_hash)
        {
            return Err(PlatformError::InvalidSetup("EVIDENCE"));
        }
        if self.training_data_cutoff >= self.approval_timestamp
            || self.effective_timestamp < self.approval_timestamp
            || self.review_date <= self.effective_timestamp
            || self.expiry_date <= self.effective_timestamp
            || self.review_date > self.expiry_date
            || self.retirement_date.is_some() != self.retirement_reason.is_some()
            || self
                .retirement_reason
                .as_ref()
                .is_some_and(|reason| reason.trim().is_empty())
            || self
                .retirement_date
                .is_some_and(|retired_at| retired_at <= self.effective_timestamp)
        {
            return Err(PlatformError::InvalidSetup("LIFECYCLE"));
        }
        Ok(())
    }

    #[must_use]
    pub fn is_active(&self, at: DateTime<Utc>) -> bool {
        at >= self.effective_timestamp
            && at < self.expiry_date
            && self
                .retirement_date
                .is_none_or(|retired_at| at < retired_at)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PromotionPolicy {
    pub policy_version: String,
    pub minimum_sample_size: u64,
    pub minimum_expectancy_micros: f64,
    pub require_positive_uncertainty_lower_bound: bool,
    pub minimum_regime_stability: f64,
    pub maximum_calibration_error: f64,
    pub minimum_cost_stressed_expectancy_micros: f64,
    pub accepted_multiple_testing_methods: Vec<String>,
}

/// Applies a promotion policy fixed before final holdout evaluation.
///
/// # Errors
///
/// Returns all failed evidence requirements as one fail-closed promotion error.
pub fn assess_promotion(
    setup: &ValidatedSetup,
    policy: &PromotionPolicy,
) -> Result<(), PlatformError> {
    setup.validate()?;
    if policy.policy_version != setup.validation_policy_version
        || policy.minimum_sample_size == 0
        || !policy.minimum_expectancy_micros.is_finite()
        || !policy.minimum_regime_stability.is_finite()
        || !(0.0..=1.0).contains(&policy.minimum_regime_stability)
        || !policy.maximum_calibration_error.is_finite()
        || policy.maximum_calibration_error < 0.0
        || !policy.minimum_cost_stressed_expectancy_micros.is_finite()
        || policy.accepted_multiple_testing_methods.is_empty()
    {
        return Err(PlatformError::PromotionBlocked("INVALID_POLICY"));
    }
    if setup.sample_size < policy.minimum_sample_size {
        return Err(PlatformError::PromotionBlocked("SAMPLE_SIZE"));
    }
    if setup.expectancy_micros < policy.minimum_expectancy_micros {
        return Err(PlatformError::PromotionBlocked("EXPECTANCY"));
    }
    if policy.require_positive_uncertainty_lower_bound && setup.uncertainty_lower_micros <= 0.0 {
        return Err(PlatformError::PromotionBlocked("UNCERTAINTY"));
    }
    if setup.regime_stability < policy.minimum_regime_stability {
        return Err(PlatformError::PromotionBlocked("REGIME_STABILITY"));
    }
    if setup.calibration_error > policy.maximum_calibration_error {
        return Err(PlatformError::PromotionBlocked("CALIBRATION"));
    }
    if setup.cost_stressed_expectancy_micros < policy.minimum_cost_stressed_expectancy_micros {
        return Err(PlatformError::PromotionBlocked("COST_SENSITIVITY"));
    }
    if !policy
        .accepted_multiple_testing_methods
        .contains(&setup.multiple_testing_method)
    {
        return Err(PlatformError::PromotionBlocked("MULTIPLE_TESTING"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RegistryActionKind {
    Published,
    ReviewRequested,
    Expired,
    Retired,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegistryAction {
    pub action_id: String,
    pub setup_id: ValidatedSetupId,
    pub setup_version: u32,
    pub action: RegistryActionKind,
    pub occurred_at: DateTime<Utc>,
    pub reason: String,
    pub setup: Option<ValidatedSetup>,
}

/// Appends an immutable registry action, rejecting duplicate setup-version publication.
///
/// # Errors
///
/// Returns an error for invalid evidence, duplicate publication, conflicting action identity, or I/O.
pub fn append_registry_action(path: &Path, action: &RegistryAction) -> Result<(), PlatformError> {
    if action.reason.trim().is_empty() {
        return Err(PlatformError::InvalidRegistryAction);
    }
    if action.action == RegistryActionKind::Published {
        let setup = action
            .setup
            .as_ref()
            .ok_or(PlatformError::InvalidRegistryAction)?;
        setup.validate()?;
        if setup.setup_id != action.setup_id || setup.setup_version != action.setup_version {
            return Err(PlatformError::InvalidRegistryAction);
        }
    } else if action.setup.is_some() {
        return Err(PlatformError::InvalidRegistryAction);
    }
    let existing = read_registry(path)?;
    if existing.iter().any(|row| row.action_id == action.action_id) {
        return Err(PlatformError::DuplicateRegistryAction);
    }
    if action.action == RegistryActionKind::Published
        && existing.iter().any(|row| {
            row.action == RegistryActionKind::Published
                && row.setup_id == action.setup_id
                && row.setup_version == action.setup_version
        })
    {
        return Err(PlatformError::DuplicateSetupVersion);
    }
    if action.action != RegistryActionKind::Published {
        let publication = existing.iter().find(|row| {
            row.action == RegistryActionKind::Published
                && row.setup_id == action.setup_id
                && row.setup_version == action.setup_version
        });
        let Some(publication) = publication else {
            return Err(PlatformError::RegistryTransitionWithoutPublication);
        };
        if action.occurred_at < publication.occurred_at {
            return Err(PlatformError::InvalidRegistryAction);
        }
        if existing.iter().any(|row| {
            row.setup_id == action.setup_id
                && row.setup_version == action.setup_version
                && matches!(
                    row.action,
                    RegistryActionKind::Expired | RegistryActionKind::Retired
                )
        }) {
            return Err(PlatformError::RegistryVersionTerminal);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&canonical_json(action)?)?;
    file.write_all(b"\n")?;
    file.sync_data()?;
    Ok(())
}

/// Reads and validates every registry action.
///
/// # Errors
///
/// Returns an error for malformed or internally conflicting registry evidence.
pub fn read_registry(path: &Path) -> Result<Vec<RegistryAction>, PlatformError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut actions: Vec<RegistryAction> = Vec::new();
    let mut ids = BTreeSet::new();
    let mut versions = BTreeSet::new();
    for line in BufReader::new(fs::File::open(path)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let action: RegistryAction = serde_json::from_str(&line)?;
        if !ids.insert(action.action_id.clone()) {
            return Err(PlatformError::DuplicateRegistryAction);
        }
        if action.reason.trim().is_empty() {
            return Err(PlatformError::InvalidRegistryAction);
        }
        if action.action == RegistryActionKind::Published {
            let setup = action
                .setup
                .as_ref()
                .ok_or(PlatformError::InvalidRegistryAction)?;
            setup.validate()?;
            if setup.setup_id != action.setup_id || setup.setup_version != action.setup_version {
                return Err(PlatformError::InvalidRegistryAction);
            }
            if !versions.insert((action.setup_id, action.setup_version)) {
                return Err(PlatformError::DuplicateSetupVersion);
            }
        } else {
            if action.setup.is_some()
                || !versions.contains(&(action.setup_id, action.setup_version))
            {
                return Err(PlatformError::RegistryTransitionWithoutPublication);
            }
            if actions.iter().any(|row| {
                row.setup_id == action.setup_id
                    && row.setup_version == action.setup_version
                    && matches!(
                        row.action,
                        RegistryActionKind::Expired | RegistryActionKind::Retired
                    )
            }) {
                return Err(PlatformError::RegistryVersionTerminal);
            }
        }
        actions.push(action);
    }
    Ok(actions)
}

#[must_use]
pub fn active_setups(actions: &[RegistryAction], at: DateTime<Utc>) -> Vec<ValidatedSetup> {
    let terminal = actions
        .iter()
        .filter(|row| row.action != RegistryActionKind::Published)
        .map(|row| ((row.setup_id, row.setup_version), row.action))
        .collect::<BTreeMap<_, _>>();
    actions
        .iter()
        .filter_map(|row| row.setup.as_ref())
        .filter(|setup| {
            setup.is_active(at)
                && !matches!(
                    terminal.get(&(setup.setup_id, setup.setup_version)),
                    Some(RegistryActionKind::Expired | RegistryActionKind::Retired)
                )
        })
        .cloned()
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct GateInput {
    pub session_id: SessionId,
    pub setup_id: ValidatedSetupId,
    pub setup_version: u32,
    pub candidate_id: String,
    pub prediction_id: String,
    pub evaluated_at: DateTime<Utc>,
    pub signal_expires_at: DateTime<Utc>,
    pub confidence: f64,
    pub expected_after_cost_return: f64,
    pub quote_age_ms: u64,
    pub maximum_quote_age_ms: u64,
    pub liquidity_score: f64,
    pub minimum_liquidity_score: f64,
    pub spread_width_bps: u32,
    pub maximum_spread_width_bps: u32,
    pub contract_valid: bool,
    pub maximum_loss_micros: i64,
    pub remaining_risk_budget_micros: i64,
    pub position_risk_micros: i64,
    pub maximum_position_risk_micros: i64,
    pub total_exposure_micros: i64,
    pub maximum_total_exposure_micros: i64,
    pub concentration_exposure_micros: i64,
    pub maximum_concentration_exposure_micros: i64,
    pub correlated_exposure_micros: i64,
    pub maximum_correlated_exposure_micros: i64,
    pub simultaneous_positions: u32,
    pub maximum_simultaneous_positions: u32,
    pub recent_trade_count: u32,
    pub maximum_recent_trade_count: u32,
    pub daily_pnl_micros: i64,
    pub daily_loss_limit_micros: i64,
    pub feed_healthy: bool,
    pub journal_healthy: bool,
    pub clock_healthy: bool,
    pub risk_healthy: bool,
    pub broker_state_known: bool,
    pub kill_switch_inactive: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GateDecision {
    pub gate_decision_id: GateDecisionId,
    pub disposition: GateDisposition,
    pub setup_id: ValidatedSetupId,
    pub setup_version: u32,
    pub candidate_id: String,
    pub prediction_id: String,
    pub evaluated_at: DateTime<Utc>,
    pub reason_codes: Vec<String>,
}

#[must_use]
#[allow(clippy::too_many_lines)]
pub fn evaluate_gate(input: &GateInput, setups: &[ValidatedSetup]) -> GateDecision {
    let mut reasons = Vec::new();
    let numeric_inputs_valid = input.confidence.is_finite()
        && (0.0..=1.0).contains(&input.confidence)
        && input.expected_after_cost_return.is_finite()
        && input.liquidity_score.is_finite()
        && (0.0..=1.0).contains(&input.liquidity_score)
        && input.minimum_liquidity_score.is_finite()
        && (0.0..=1.0).contains(&input.minimum_liquidity_score)
        && input.maximum_quote_age_ms > 0
        && input.maximum_simultaneous_positions > 0
        && input.daily_loss_limit_micros > 0;
    if !numeric_inputs_valid {
        reasons.push("INVALID_GATE_INPUT".to_owned());
    }
    let setup = setups.iter().find(|setup| {
        setup.setup_id == input.setup_id
            && setup.setup_version == input.setup_version
            && setup.is_active(input.evaluated_at)
    });
    if setup.is_none() {
        reasons.push("NO_ACTIVE_VALIDATED_SETUP".to_owned());
    }
    if input.evaluated_at >= input.signal_expires_at {
        reasons.push("SIGNAL_EXPIRED".to_owned());
    }
    if let Some(setup) = setup {
        if input.confidence < setup.minimum_confidence {
            reasons.push("CONFIDENCE_BELOW_VALIDATED_THRESHOLD".to_owned());
        }
        if input.expected_after_cost_return < setup.minimum_expected_return {
            reasons.push("EXPECTED_RETURN_BELOW_VALIDATED_THRESHOLD".to_owned());
        }
    }
    if input.quote_age_ms > input.maximum_quote_age_ms {
        reasons.push("QUOTE_STALE".to_owned());
    }
    if input.liquidity_score < input.minimum_liquidity_score {
        reasons.push("LIQUIDITY_BELOW_POLICY".to_owned());
    }
    if input.maximum_spread_width_bps == 0
        || input.spread_width_bps > input.maximum_spread_width_bps
    {
        reasons.push("SPREAD_TOO_WIDE".to_owned());
    }
    if !input.contract_valid {
        reasons.push("CONTRACT_INVALID".to_owned());
    }
    if input.maximum_loss_micros <= 0
        || input.maximum_loss_micros > input.remaining_risk_budget_micros
    {
        reasons.push("RISK_BUDGET_EXCEEDED".to_owned());
    }
    let bounded_exposures = [
        (
            input.position_risk_micros,
            input.maximum_position_risk_micros,
            "POSITION_SIZE_LIMIT_REACHED",
        ),
        (
            input.total_exposure_micros,
            input.maximum_total_exposure_micros,
            "TOTAL_EXPOSURE_LIMIT_REACHED",
        ),
        (
            input.concentration_exposure_micros,
            input.maximum_concentration_exposure_micros,
            "CONCENTRATION_LIMIT_REACHED",
        ),
        (
            input.correlated_exposure_micros,
            input.maximum_correlated_exposure_micros,
            "CORRELATED_EXPOSURE_LIMIT_REACHED",
        ),
    ];
    reasons.extend(
        bounded_exposures
            .into_iter()
            .filter(|(actual, maximum, _)| *maximum <= 0 || *actual < 0 || actual > maximum)
            .map(|(_, _, reason)| reason.to_owned()),
    );
    if input.simultaneous_positions >= input.maximum_simultaneous_positions {
        reasons.push("POSITION_LIMIT_REACHED".to_owned());
    }
    if input.maximum_recent_trade_count == 0
        || input.recent_trade_count >= input.maximum_recent_trade_count
    {
        reasons.push("FREQUENCY_LIMIT_REACHED".to_owned());
    }
    if input.daily_loss_limit_micros > 0 && input.daily_pnl_micros <= -input.daily_loss_limit_micros
    {
        reasons.push("DAILY_LOSS_LIMIT_REACHED".to_owned());
    }
    let healthy = [
        (input.feed_healthy, "FEED_UNHEALTHY"),
        (input.journal_healthy, "JOURNAL_UNHEALTHY"),
        (input.clock_healthy, "CLOCK_UNHEALTHY"),
        (input.risk_healthy, "RISK_STATE_UNHEALTHY"),
        (input.broker_state_known, "BROKER_STATE_UNKNOWN"),
        (input.kill_switch_inactive, "KILL_SWITCH_ACTIVE"),
    ];
    reasons.extend(
        healthy
            .into_iter()
            .filter(|(value, _)| !value)
            .map(|(_, reason)| reason.to_owned()),
    );
    let disposition = if reasons.iter().any(|reason| reason == "SIGNAL_EXPIRED") {
        GateDisposition::Expired
    } else if reasons.is_empty() {
        GateDisposition::Promoted
    } else if reasons.iter().any(|reason| {
        matches!(
            reason.as_str(),
            "FEED_UNHEALTHY"
                | "JOURNAL_UNHEALTHY"
                | "CLOCK_UNHEALTHY"
                | "RISK_STATE_UNHEALTHY"
                | "BROKER_STATE_UNKNOWN"
                | "INVALID_GATE_INPUT"
        )
    }) {
        GateDisposition::Abstained
    } else {
        GateDisposition::Rejected
    };
    GateDecision {
        gate_decision_id: GateDecisionId::derived(&format!(
            "{}/{}/{}/{}",
            input.session_id, input.candidate_id, input.evaluated_at, input.setup_version
        )),
        disposition,
        setup_id: input.setup_id,
        setup_version: input.setup_version,
        candidate_id: input.candidate_id.clone(),
        prediction_id: input.prediction_id.clone(),
        evaluated_at: input.evaluated_at,
        reason_codes: reasons,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum KillSwitchMode {
    Inactive,
    BlockNew,
    CancelOpen,
    ManagedFlatten,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveOrderIntent {
    pub session_id: SessionId,
    pub gate_decision_id: GateDecisionId,
    pub candidate_id: String,
    pub prediction_id: String,
    pub pre_live_snapshot_id: String,
    pub account_hash: String,
    pub symbol: String,
    pub order_body: serde_json::Value,
    pub defined_risk: bool,
    pub quantity: u32,
    pub maximum_authorized_quantity: u32,
    pub maximum_loss_micros: i64,
    pub exit_policy_version: String,
    pub exit_owner: String,
    pub protective_order_policy_version: String,
    pub signal_expires_at: DateTime<Utc>,
}

impl LiveOrderIntent {
    /// Validates the minimum-size, defined-risk live ticket independently of its fingerprint.
    ///
    /// # Errors
    ///
    /// Returns a fail-closed reason when required identity, risk, ownership, or order fields are
    /// missing.
    pub fn validate(&self) -> Result<(), PlatformError> {
        if self.candidate_id.trim().is_empty()
            || self.prediction_id.trim().is_empty()
            || self.pre_live_snapshot_id.trim().is_empty()
            || self.account_hash.trim().is_empty()
            || self.symbol.trim().is_empty()
            || !self.order_body.is_object()
            || !self.defined_risk
            || self.quantity == 0
            || self.maximum_authorized_quantity == 0
            || self.quantity > self.maximum_authorized_quantity
            || self.maximum_loss_micros <= 0
            || self.exit_policy_version.trim().is_empty()
            || self.exit_owner.trim().is_empty()
            || self.protective_order_policy_version.trim().is_empty()
        {
            return Err(PlatformError::InvalidLiveOrderIntent);
        }
        Ok(())
    }

    /// Returns the SHA-256 identity for the exact order intent.
    ///
    /// # Errors
    ///
    /// Returns a serialization error if the canonical order cannot be encoded.
    pub fn fingerprint(&self) -> Result<String, PlatformError> {
        Ok(hex::encode(Sha256::digest(canonical_json(self)?)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OperationalApproval {
    pub approval_id: String,
    pub approved: bool,
    pub exact_order_fingerprint: String,
    pub approved_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub approval_provenance: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct GatewayHealth {
    pub reconciled: bool,
    pub reconciliation_deadline: DateTime<Utc>,
    pub broker_connected: bool,
    pub market_data_fresh: bool,
    pub risk_state_healthy: bool,
    pub kill_switch: KillSwitchMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DryRunResult {
    pub accepted: bool,
    pub exact_order_fingerprint: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RiskApproval {
    pub approved: bool,
    pub exact_order_fingerprint: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrokerSubmissionReceipt {
    pub broker_order_id: String,
    pub accepted_at: DateTime<Utc>,
}

pub trait BrokerWriteAdapter {
    /// Validates the exact order body without routing it.
    ///
    /// # Errors
    ///
    /// Returns a sanitized adapter or broker-preflight error.
    fn dry_run(&mut self, order: &LiveOrderIntent) -> Result<DryRunResult, PlatformError>;
    /// Performs exactly one broker submission attempt.
    ///
    /// # Errors
    ///
    /// Returns a sanitized adapter error; uncertain outcomes must be reconciled before retry.
    fn submit(
        &mut self,
        order: &LiveOrderIntent,
        submission_attempt_id: &str,
    ) -> Result<BrokerSubmissionReceipt, PlatformError>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveSubmissionResult {
    pub live_order_id: LiveOrderId,
    pub submission_attempt_id: String,
    pub order_fingerprint: String,
    pub receipt: BrokerSubmissionReceipt,
    pub simulated_twin_id: String,
    pub simulated_twin: SimulatedTwinSeed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimulatedTwinSeed {
    pub simulated_twin_id: String,
    pub prediction_id: String,
    pub candidate_id: String,
    pub pre_live_snapshot_id: String,
    pub intended_submission_at: DateTime<Utc>,
    pub order_fingerprint: String,
    pub seeded_from_actual_live_fill: bool,
}

impl LiveOrderIntent {
    /// Constructs the pre-live twin evidence before any broker submission occurs.
    #[must_use]
    pub fn simulated_twin_seed(
        &self,
        submission_attempt_id: &str,
        order_fingerprint: &str,
        intended_submission_at: DateTime<Utc>,
    ) -> SimulatedTwinSeed {
        SimulatedTwinSeed {
            simulated_twin_id: format!("twin/{submission_attempt_id}"),
            prediction_id: self.prediction_id.clone(),
            candidate_id: self.candidate_id.clone(),
            pre_live_snapshot_id: self.pre_live_snapshot_id.clone(),
            intended_submission_at,
            order_fingerprint: order_fingerprint.to_owned(),
            seeded_from_actual_live_fill: false,
        }
    }
}

/// Executes the final fail-closed gateway chain. Authorization is consumed before one attempt.
///
/// # Errors
///
/// Returns an error before broker submission if health, expiry, confirmation, dry-run, or risk fails.
#[allow(clippy::too_many_arguments)]
pub fn submit_confirmed_live<B: BrokerWriteAdapter>(
    broker: &mut B,
    order: &LiveOrderIntent,
    health: &GatewayHealth,
    gate: &GateDecision,
    lease: &mut LiveArmLease,
    operational_approval: &OperationalApproval,
    risk: &RiskApproval,
    final_ticket_confirmed: bool,
    now: DateTime<Utc>,
    submission_attempt_id: &str,
) -> Result<LiveSubmissionResult, PlatformError> {
    if let Err(error) = order.validate() {
        lease.revoke(now);
        return Err(error);
    }
    if !health.reconciled
        || now > health.reconciliation_deadline
        || !health.broker_connected
        || !health.market_data_fresh
        || !health.risk_state_healthy
        || health.kill_switch != KillSwitchMode::Inactive
    {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked("HEALTH_OR_RECONCILIATION"));
    }
    if gate.disposition != GateDisposition::Promoted
        || gate.gate_decision_id != order.gate_decision_id
        || gate.candidate_id != order.candidate_id
        || gate.prediction_id != order.prediction_id
    {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked("GATE_NOT_PROMOTED"));
    }
    if now >= order.signal_expires_at || !final_ticket_confirmed {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked("STALE_OR_UNCONFIRMED_TICKET"));
    }
    if submission_attempt_id.trim().is_empty() {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked(
            "MISSING_SUBMISSION_ATTEMPT_ID",
        ));
    }
    let fingerprint = match order.fingerprint() {
        Ok(fingerprint) => fingerprint,
        Err(error) => {
            lease.revoke(now);
            return Err(error);
        }
    };
    if !operational_approval.approved
        || operational_approval.approval_id.trim().is_empty()
        || operational_approval.approval_provenance.trim().is_empty()
        || operational_approval.exact_order_fingerprint != fingerprint
        || operational_approval.approved_at > now
        || now >= operational_approval.expires_at
    {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked(
            "OPERATIONAL_APPROVAL_REJECTED",
        ));
    }
    let dry_run = match broker.dry_run(order) {
        Ok(result) => result,
        Err(error) => {
            lease.revoke(now);
            return Err(error);
        }
    };
    if !dry_run.accepted || dry_run.exact_order_fingerprint != fingerprint {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked("BROKER_DRY_RUN_REJECTED"));
    }
    if !risk.approved || risk.exact_order_fingerprint != fingerprint {
        lease.revoke(now);
        return Err(PlatformError::GatewayBlocked("INDEPENDENT_RISK_REJECTED"));
    }
    let authorization =
        lease.consume(order.session_id, order.gate_decision_id, &fingerprint, now)?;
    if authorization.order_fingerprint != fingerprint {
        return Err(PlatformError::GatewayBlocked("ARM_INTENT_MISMATCH"));
    }
    let simulated_twin = order.simulated_twin_seed(submission_attempt_id, &fingerprint, now);
    let receipt = broker.submit(order, submission_attempt_id)?;
    Ok(LiveSubmissionResult {
        live_order_id: LiveOrderId::derived(&format!(
            "{}/{submission_attempt_id}",
            receipt.broker_order_id
        )),
        submission_attempt_id: submission_attempt_id.to_owned(),
        order_fingerprint: fingerprint,
        simulated_twin_id: simulated_twin.simulated_twin_id.clone(),
        simulated_twin,
        receipt,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TwinRecord {
    pub live_order_id: LiveOrderId,
    pub simulated_twin_id: String,
    pub fill_policy_version: String,
    pub cost_model_version: String,
    pub simulated_fill_micros: Option<i64>,
    pub live_fill_micros: Option<i64>,
    pub simulated_fees_micros: Option<i64>,
    pub live_fees_micros: Option<i64>,
    pub simulated_slippage_micros: Option<i64>,
    pub live_slippage_micros: Option<i64>,
    pub simulated_pnl_micros: Option<i64>,
    pub live_pnl_micros: Option<i64>,
    pub simulated_exit_value_micros: Option<i64>,
    pub live_exit_value_micros: Option<i64>,
    pub simulated_terminal_state: Option<String>,
    pub live_terminal_state: Option<String>,
    pub simulated_latency_ms: Option<u64>,
    pub live_latency_ms: Option<u64>,
    pub unresolved_incident_id: Option<String>,
    pub unresolved_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TwinComparison {
    pub live_order_id: LiveOrderId,
    pub completed: bool,
    pub fill_divergence_micros: Option<i64>,
    pub fee_divergence_micros: Option<i64>,
    pub slippage_divergence_micros: Option<i64>,
    pub pnl_divergence_micros: Option<i64>,
    pub exit_value_divergence_micros: Option<i64>,
    pub order_state_match: Option<bool>,
    pub latency_divergence_ms: Option<i64>,
    pub incident_id: Option<String>,
    pub reason: Option<String>,
    pub governance_status: String,
}

#[must_use]
pub fn compare_twin(record: &TwinRecord) -> TwinComparison {
    let complete = record.simulated_fill_micros.is_some()
        && record.live_fill_micros.is_some()
        && record.simulated_fees_micros.is_some()
        && record.live_fees_micros.is_some()
        && record.simulated_slippage_micros.is_some()
        && record.live_slippage_micros.is_some()
        && record.simulated_pnl_micros.is_some()
        && record.live_pnl_micros.is_some()
        && record.simulated_exit_value_micros.is_some()
        && record.live_exit_value_micros.is_some()
        && record
            .simulated_terminal_state
            .as_ref()
            .is_some_and(|state| !state.trim().is_empty())
        && record
            .live_terminal_state
            .as_ref()
            .is_some_and(|state| !state.trim().is_empty())
        && record.simulated_latency_ms.is_some()
        && record.live_latency_ms.is_some()
        && !record.simulated_twin_id.trim().is_empty()
        && !record.fill_policy_version.trim().is_empty()
        && !record.cost_model_version.trim().is_empty();
    TwinComparison {
        live_order_id: record.live_order_id,
        completed: complete,
        fill_divergence_micros: difference(record.live_fill_micros, record.simulated_fill_micros),
        fee_divergence_micros: difference(record.live_fees_micros, record.simulated_fees_micros),
        slippage_divergence_micros: difference(
            record.live_slippage_micros,
            record.simulated_slippage_micros,
        ),
        pnl_divergence_micros: difference(record.live_pnl_micros, record.simulated_pnl_micros),
        exit_value_divergence_micros: difference(
            record.live_exit_value_micros,
            record.simulated_exit_value_micros,
        ),
        order_state_match: record
            .live_terminal_state
            .as_ref()
            .zip(record.simulated_terminal_state.as_ref())
            .map(|(live, simulated)| live == simulated),
        latency_divergence_ms: match (record.live_latency_ms, record.simulated_latency_ms) {
            (Some(live), Some(simulated)) => i64::try_from(live)
                .ok()
                .zip(i64::try_from(simulated).ok())
                .map(|(left, right)| left.saturating_sub(right)),
            _ => None,
        },
        incident_id: (!complete)
            .then(|| record.unresolved_incident_id.clone())
            .flatten(),
        reason: (!complete)
            .then(|| record.unresolved_reason.clone())
            .flatten(),
        governance_status: "OFFLINE_EXPERIMENT_REQUIRED_FOR_FILL_POLICY_CHANGE".to_owned(),
    }
}

fn difference(left: Option<i64>, right: Option<i64>) -> Option<i64> {
    left.zip(right).map(|(a, b)| a.saturating_sub(b))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomationApproval {
    pub prior_safe_mode: String,
    pub expansion_dimension: String,
    pub evidence_threshold_met: bool,
    pub maximum_exposure_micros: i64,
    pub maximum_loss_micros: i64,
    pub operational_error_threshold: f64,
    pub fill_divergence_threshold_micros: i64,
    pub calibration_error_threshold: f64,
    pub rollback_demonstrated: bool,
}

/// Verifies that automated execution expands only one controlled dimension with proven rollback.
///
/// # Errors
///
/// Returns an explicit failed precondition; it never enables automation itself.
pub fn validate_automation_approval(approval: &AutomationApproval) -> Result<(), PlatformError> {
    let allowed = [
        "ELIGIBLE_SETUP_COUNT",
        "UNIVERSE",
        "FREQUENCY",
        "POSITION_SIZE",
    ];
    if !allowed.contains(&approval.expansion_dimension.as_str()) {
        return Err(PlatformError::AutomationBlocked(
            "INVALID_EXPANSION_DIMENSION",
        ));
    }
    if approval.prior_safe_mode.trim().is_empty()
        || !approval.evidence_threshold_met
        || approval.maximum_exposure_micros <= 0
        || approval.maximum_loss_micros <= 0
        || !approval.operational_error_threshold.is_finite()
        || approval.operational_error_threshold < 0.0
        || approval.fill_divergence_threshold_micros < 0
        || !approval.calibration_error_threshold.is_finite()
        || approval.calibration_error_threshold < 0.0
        || !approval.rollback_demonstrated
    {
        return Err(PlatformError::AutomationBlocked("PRECONDITIONS_NOT_MET"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QualificationSample {
    pub event_to_snapshot_ms: f64,
    pub snapshot_to_prediction_ms: f64,
    pub position_management_ms: f64,
    pub queue_depth: u64,
    pub memory_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QualificationReport {
    pub samples: u64,
    pub concurrent_positions: u64,
    pub unexplained_sequence_loss: u64,
    pub event_to_snapshot_p95_ms: f64,
    pub snapshot_to_prediction_p95_ms: f64,
    pub position_management_p95_ms: f64,
    pub maximum_queue_depth: u64,
    pub maximum_memory_bytes: u64,
    pub deterministic_recovery: bool,
    pub passed: bool,
    pub failures: Vec<String>,
}

#[must_use]
pub fn qualify(
    samples: &[QualificationSample],
    concurrent_positions: u64,
    unexplained_sequence_loss: u64,
    deterministic_recovery: bool,
) -> QualificationReport {
    let samples_valid = !samples.is_empty()
        && samples.iter().all(|sample| {
            sample.event_to_snapshot_ms.is_finite()
                && sample.event_to_snapshot_ms >= 0.0
                && sample.snapshot_to_prediction_ms.is_finite()
                && sample.snapshot_to_prediction_ms >= 0.0
                && sample.position_management_ms.is_finite()
                && sample.position_management_ms >= 0.0
        });
    let p95 = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        let index = values
            .len()
            .saturating_mul(95)
            .div_ceil(100)
            .saturating_sub(1);
        values.get(index).copied().unwrap_or(f64::INFINITY)
    };
    let event_p95 = p95(samples.iter().map(|row| row.event_to_snapshot_ms).collect());
    let prediction_p95 = p95(samples
        .iter()
        .map(|row| row.snapshot_to_prediction_ms)
        .collect());
    let position_p95 = p95(samples
        .iter()
        .map(|row| row.position_management_ms)
        .collect());
    let mut failures = Vec::new();
    if !samples_valid {
        failures.push("INVALID_QUALIFICATION_SAMPLES".to_owned());
    }
    if unexplained_sequence_loss != 0 {
        failures.push("UNEXPLAINED_SEQUENCE_LOSS".to_owned());
    }
    if event_p95 >= 10.0 {
        failures.push("EVENT_TO_SNAPSHOT_P95".to_owned());
    }
    if prediction_p95 >= 250.0 {
        failures.push("SNAPSHOT_TO_PREDICTION_P95".to_owned());
    }
    if position_p95 >= 20.0 {
        failures.push("POSITION_MANAGEMENT_P95".to_owned());
    }
    if concurrent_positions < 500 {
        failures.push("CONCURRENT_POSITION_CAPACITY".to_owned());
    }
    if !deterministic_recovery {
        failures.push("NONDETERMINISTIC_RECOVERY".to_owned());
    }
    QualificationReport {
        samples: u64::try_from(samples.len()).unwrap_or(u64::MAX),
        concurrent_positions,
        unexplained_sequence_loss,
        event_to_snapshot_p95_ms: event_p95,
        snapshot_to_prediction_p95_ms: prediction_p95,
        position_management_p95_ms: position_p95,
        maximum_queue_depth: samples.iter().map(|row| row.queue_depth).max().unwrap_or(0),
        maximum_memory_bytes: samples
            .iter()
            .map(|row| row.memory_bytes)
            .max()
            .unwrap_or(0),
        deterministic_recovery,
        passed: failures.is_empty(),
        failures,
    }
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("invalid validated setup: {0}")]
    InvalidSetup(&'static str),
    #[error("invalid registry action")]
    InvalidRegistryAction,
    #[error("duplicate registry action")]
    DuplicateRegistryAction,
    #[error("validated setup version is immutable and already exists")]
    DuplicateSetupVersion,
    #[error("registry transition refers to an unpublished setup version")]
    RegistryTransitionWithoutPublication,
    #[error("registry setup version is already terminal")]
    RegistryVersionTerminal,
    #[error("live gateway blocked: {0}")]
    GatewayBlocked(&'static str),
    #[error("invalid live order intent")]
    InvalidLiveOrderIntent,
    #[error("automation blocked: {0}")]
    AutomationBlocked(&'static str),
    #[error("setup promotion blocked: {0}")]
    PromotionBlocked(&'static str),
    #[error("broker adapter failed: {0}")]
    BrokerAdapter(&'static str),
    #[error(transparent)]
    Arm(#[from] tasty6_core::LiveArmError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use tasty6_core::{GateDisposition, LIVE_ARM_CONFIRMATION};

    fn instant() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap()
    }

    fn setup() -> ValidatedSetup {
        let at = instant();
        ValidatedSetup {
            setup_id: ValidatedSetupId::derived("setup"),
            setup_version: 1,
            model_version: "m1".to_owned(),
            feature_version: "f1".to_owned(),
            playbook_version: "p1".to_owned(),
            mover_definition: "mover-v1".to_owned(),
            prediction_horizon_seconds: 300,
            minimum_confidence: 0.6,
            minimum_expected_return: 0.05,
            liquidity_policy_version: "liq1".to_owned(),
            contract_policy_version: "contract1".to_owned(),
            exit_policy_version: "exit1".to_owned(),
            code_version: "code1".to_owned(),
            config_hash: "a".repeat(64),
            training_data_cutoff: at - Duration::days(30),
            validation_dataset_hash: "b".repeat(64),
            cost_model_version: "cost1".to_owned(),
            fill_policy_version: "fill1".to_owned(),
            calibration_version: "cal1".to_owned(),
            risk_policy_version: "risk1".to_owned(),
            label_policy_version: "label1".to_owned(),
            universe_version: "universe1".to_owned(),
            validation_policy_version: "validation1".to_owned(),
            evidence_bundle_id: EvidenceBundleId::derived("bundle"),
            sample_size: 1_000,
            expectancy_micros: 10_000.0,
            uncertainty_lower_micros: 1_000.0,
            uncertainty_upper_micros: 20_000.0,
            regime_stability: 0.8,
            calibration_error: 0.02,
            cost_stressed_expectancy_micros: 5_000.0,
            multiple_testing_method: "BENJAMINI_HOCHBERG".to_owned(),
            chronological_holdout_hash: "c".repeat(64),
            approval_timestamp: at - Duration::days(1),
            approval_provenance: "two-person-review".to_owned(),
            effective_timestamp: at - Duration::hours(1),
            review_date: at + Duration::days(30),
            expiry_date: at + Duration::days(90),
            retirement_date: None,
            retirement_reason: None,
        }
    }

    #[test]
    fn shadow_gate_promotes_only_when_every_check_passes() {
        let setup = setup();
        let input = GateInput {
            session_id: SessionId::derived("session"),
            setup_id: setup.setup_id,
            setup_version: 1,
            candidate_id: "candidate".to_owned(),
            prediction_id: "prediction".to_owned(),
            evaluated_at: instant(),
            signal_expires_at: instant() + Duration::minutes(1),
            confidence: 0.7,
            expected_after_cost_return: 0.1,
            quote_age_ms: 10,
            maximum_quote_age_ms: 500,
            liquidity_score: 0.9,
            minimum_liquidity_score: 0.5,
            spread_width_bps: 25,
            maximum_spread_width_bps: 100,
            contract_valid: true,
            maximum_loss_micros: 100,
            remaining_risk_budget_micros: 1_000,
            position_risk_micros: 100,
            maximum_position_risk_micros: 1_000,
            total_exposure_micros: 100,
            maximum_total_exposure_micros: 10_000,
            concentration_exposure_micros: 100,
            maximum_concentration_exposure_micros: 2_000,
            correlated_exposure_micros: 100,
            maximum_correlated_exposure_micros: 2_000,
            simultaneous_positions: 0,
            maximum_simultaneous_positions: 3,
            recent_trade_count: 0,
            maximum_recent_trade_count: 3,
            daily_pnl_micros: 0,
            daily_loss_limit_micros: 1_000,
            feed_healthy: true,
            journal_healthy: true,
            clock_healthy: true,
            risk_healthy: true,
            broker_state_known: true,
            kill_switch_inactive: true,
        };
        assert_eq!(
            evaluate_gate(&input, std::slice::from_ref(&setup)).disposition,
            GateDisposition::Promoted
        );
        let mut unhealthy = input;
        unhealthy.feed_healthy = false;
        assert_eq!(
            evaluate_gate(&unhealthy, &[]).disposition,
            GateDisposition::Abstained
        );

        let mut over_concentrated = unhealthy;
        over_concentrated.feed_healthy = true;
        over_concentrated.concentration_exposure_micros = 2_001;
        let decision = evaluate_gate(&over_concentrated, std::slice::from_ref(&setup));
        assert_eq!(decision.disposition, GateDisposition::Rejected);
        assert!(
            decision
                .reason_codes
                .contains(&"CONCENTRATION_LIMIT_REACHED".to_owned())
        );

        let mut invalid_numeric = over_concentrated;
        invalid_numeric.concentration_exposure_micros = 100;
        invalid_numeric.confidence = f64::NAN;
        let decision = evaluate_gate(&invalid_numeric, std::slice::from_ref(&setup));
        assert_eq!(decision.disposition, GateDisposition::Abstained);
        assert!(
            decision
                .reason_codes
                .contains(&"INVALID_GATE_INPUT".to_owned())
        );
    }

    #[test]
    fn setup_promotion_and_registry_lifecycle_fail_closed() {
        let setup = setup();
        let policy = PromotionPolicy {
            policy_version: "validation1".to_owned(),
            minimum_sample_size: 500,
            minimum_expectancy_micros: 1_000.0,
            require_positive_uncertainty_lower_bound: true,
            minimum_regime_stability: 0.7,
            maximum_calibration_error: 0.05,
            minimum_cost_stressed_expectancy_micros: 1_000.0,
            accepted_multiple_testing_methods: vec!["BENJAMINI_HOCHBERG".to_owned()],
        };
        assert!(assess_promotion(&setup, &policy).is_ok());

        let mut weak = setup.clone();
        weak.uncertainty_lower_micros = -1.0;
        assert!(matches!(
            assess_promotion(&weak, &policy),
            Err(PlatformError::PromotionBlocked("UNCERTAINTY"))
        ));

        let temporary = tempfile::tempdir().unwrap();
        let registry = temporary.path().join("registry.jsonl");
        let terminal = RegistryAction {
            action_id: "terminal-without-publication".to_owned(),
            setup_id: setup.setup_id,
            setup_version: setup.setup_version,
            action: RegistryActionKind::Retired,
            occurred_at: instant(),
            reason: "test".to_owned(),
            setup: None,
        };
        assert!(matches!(
            append_registry_action(&registry, &terminal),
            Err(PlatformError::RegistryTransitionWithoutPublication)
        ));

        let publication = RegistryAction {
            action_id: "publication".to_owned(),
            setup_id: setup.setup_id,
            setup_version: setup.setup_version,
            action: RegistryActionKind::Published,
            occurred_at: instant(),
            reason: "validated".to_owned(),
            setup: Some(setup.clone()),
        };
        append_registry_action(&registry, &publication).unwrap();
        append_registry_action(&registry, &terminal).unwrap();
        assert!(active_setups(&read_registry(&registry).unwrap(), instant()).is_empty());
        let second_terminal = RegistryAction {
            action_id: "second-terminal".to_owned(),
            action: RegistryActionKind::Expired,
            ..terminal
        };
        assert!(matches!(
            append_registry_action(&registry, &second_terminal),
            Err(PlatformError::RegistryVersionTerminal)
        ));
    }

    #[test]
    fn research_metrics_include_uncertainty_tail_and_defined_risk_evidence() {
        let pnls = [-100_i64, -50, 25, 75, 100];
        let rows = pnls
            .into_iter()
            .enumerate()
            .map(|(index, pnl)| ResearchObservation {
                observation_id: format!("observation-{index}"),
                population: ResearchPopulation::SimulationSelected,
                model_version: "model-v1".to_owned(),
                horizon_seconds: 300,
                playbook_version: Some("playbook-v1".to_owned()),
                regime: Some("REGULAR".to_owned()),
                after_cost_pnl_micros: Some(pnl),
                maximum_loss_micros: Some(200),
                slippage_micros: Some(2),
                fees_micros: Some(1),
            })
            .collect::<Vec<_>>();
        let metrics = research_metrics(&rows).remove(0);
        assert_eq!(metrics.completed_trades, 5);
        assert_eq!(metrics.pnl_p05_micros, Some(-100));
        assert_eq!(metrics.pnl_median_micros, Some(25));
        assert_eq!(metrics.pnl_p95_micros, Some(75));
        assert!(
            (metrics.expected_shortfall_5_micros.unwrap_or_default() + 100.0).abs() < f64::EPSILON
        );
        assert_eq!(metrics.total_defined_risk_micros, 1_000);
        assert!(metrics.expectancy_standard_error_micros.is_some());
        assert!(metrics.expectancy_ci95_lower_micros.is_some());
        assert!(metrics.expectancy_ci95_upper_micros.is_some());
    }

    struct MockBroker {
        submissions: u32,
    }

    impl BrokerWriteAdapter for MockBroker {
        fn dry_run(&mut self, order: &LiveOrderIntent) -> Result<DryRunResult, PlatformError> {
            Ok(DryRunResult {
                accepted: true,
                exact_order_fingerprint: order.fingerprint()?,
                reason: None,
            })
        }

        fn submit(
            &mut self,
            _order: &LiveOrderIntent,
            _submission_attempt_id: &str,
        ) -> Result<BrokerSubmissionReceipt, PlatformError> {
            self.submissions += 1;
            Ok(BrokerSubmissionReceipt {
                broker_order_id: "mock-order".to_owned(),
                accepted_at: instant(),
            })
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn gateway_requires_exact_single_use_arm_and_creates_twin() {
        let now = instant();
        let setup = setup();
        let gate_id = GateDecisionId::derived("gate");
        let gate = GateDecision {
            gate_decision_id: gate_id,
            disposition: GateDisposition::Promoted,
            setup_id: setup.setup_id,
            setup_version: 1,
            candidate_id: "candidate".to_owned(),
            prediction_id: "prediction".to_owned(),
            evaluated_at: now,
            reason_codes: Vec::new(),
        };
        let order = LiveOrderIntent {
            session_id: SessionId::derived("session"),
            gate_decision_id: gate_id,
            candidate_id: "candidate".to_owned(),
            prediction_id: "prediction".to_owned(),
            pre_live_snapshot_id: "snapshot".to_owned(),
            account_hash: "account-hash".to_owned(),
            symbol: "SPY".to_owned(),
            order_body: serde_json::json!({"definedRisk": true, "quantity": 1}),
            defined_risk: true,
            quantity: 1,
            maximum_authorized_quantity: 1,
            maximum_loss_micros: 100,
            exit_policy_version: "exit-v1".to_owned(),
            exit_owner: "TASTY6_LIVE_GATEWAY".to_owned(),
            protective_order_policy_version: "protect-v1".to_owned(),
            signal_expires_at: now + Duration::minutes(1),
        };
        let fingerprint = order.fingerprint().unwrap();
        let mut lease = LiveArmLease::issue(
            LIVE_ARM_CONFIRMATION,
            order.session_id,
            gate_id,
            &fingerprint,
            now,
            Duration::seconds(120),
        )
        .unwrap();
        let health = GatewayHealth {
            reconciled: true,
            reconciliation_deadline: now + Duration::minutes(5),
            broker_connected: true,
            market_data_fresh: true,
            risk_state_healthy: true,
            kill_switch: KillSwitchMode::Inactive,
        };
        let risk = RiskApproval {
            approved: true,
            exact_order_fingerprint: fingerprint.clone(),
            reason: None,
        };
        let operational_approval = OperationalApproval {
            approval_id: "approval-1".to_owned(),
            approved: true,
            exact_order_fingerprint: fingerprint.clone(),
            approved_at: now - Duration::seconds(1),
            expires_at: now + Duration::seconds(30),
            approval_provenance: "operator-go-no-go".to_owned(),
        };
        let mut broker = MockBroker { submissions: 0 };
        let result = submit_confirmed_live(
            &mut broker,
            &order,
            &health,
            &gate,
            &mut lease,
            &operational_approval,
            &risk,
            true,
            now,
            "attempt-1",
        )
        .unwrap();
        assert_eq!(broker.submissions, 1);
        assert_eq!(result.simulated_twin_id, "twin/attempt-1");
        assert_eq!(result.simulated_twin.prediction_id, "prediction");
        assert!(!result.simulated_twin.seeded_from_actual_live_fill);

        let mut lineage_lease = LiveArmLease::issue(
            LIVE_ARM_CONFIRMATION,
            order.session_id,
            gate_id,
            &fingerprint,
            now,
            Duration::seconds(120),
        )
        .unwrap();
        let mut wrong_gate = gate.clone();
        wrong_gate.candidate_id = "different-candidate".to_owned();
        assert!(matches!(
            submit_confirmed_live(
                &mut broker,
                &order,
                &health,
                &wrong_gate,
                &mut lineage_lease,
                &operational_approval,
                &risk,
                true,
                now,
                "attempt-lineage",
            ),
            Err(PlatformError::GatewayBlocked("GATE_NOT_PROMOTED"))
        ));
        assert!(!lineage_lease.is_active(now));
        assert_eq!(broker.submissions, 1);

        let mut new_lease = LiveArmLease::issue(
            LIVE_ARM_CONFIRMATION,
            order.session_id,
            gate_id,
            &fingerprint,
            now,
            Duration::seconds(120),
        )
        .unwrap();
        let mut wrong_approval = operational_approval.clone();
        wrong_approval.exact_order_fingerprint = "f".repeat(64);
        assert!(matches!(
            submit_confirmed_live(
                &mut broker,
                &order,
                &health,
                &gate,
                &mut new_lease,
                &wrong_approval,
                &risk,
                true,
                now,
                "attempt-2",
            ),
            Err(PlatformError::GatewayBlocked(
                "OPERATIONAL_APPROVAL_REJECTED"
            ))
        ));
        assert_eq!(broker.submissions, 1);
        assert!(
            submit_confirmed_live(
                &mut broker,
                &order,
                &health,
                &gate,
                &mut lease,
                &operational_approval,
                &risk,
                true,
                now,
                "attempt-2",
            )
            .is_err()
        );
        assert_eq!(broker.submissions, 1);
    }

    #[test]
    fn qualification_enforces_all_initial_targets() {
        let samples = vec![QualificationSample {
            event_to_snapshot_ms: 2.0,
            snapshot_to_prediction_ms: 40.0,
            position_management_ms: 3.0,
            queue_depth: 5,
            memory_bytes: 1_000,
        }];
        assert!(qualify(&samples, 500, 0, true).passed);
        assert!(!qualify(&samples, 499, 0, true).passed);
        assert!(!qualify(&[], 500, 0, true).passed);
        let invalid = vec![QualificationSample {
            event_to_snapshot_ms: f64::NAN,
            ..samples[0].clone()
        }];
        assert!(!qualify(&invalid, 500, 0, true).passed);
    }

    #[test]
    fn twin_and_automation_governance_require_complete_evidence() {
        let complete = TwinRecord {
            live_order_id: LiveOrderId::derived("live"),
            simulated_twin_id: "twin/live".to_owned(),
            fill_policy_version: "fill-v1".to_owned(),
            cost_model_version: "cost-v1".to_owned(),
            simulated_fill_micros: Some(100),
            live_fill_micros: Some(110),
            simulated_fees_micros: Some(5),
            live_fees_micros: Some(7),
            simulated_slippage_micros: Some(3),
            live_slippage_micros: Some(6),
            simulated_pnl_micros: Some(50),
            live_pnl_micros: Some(40),
            simulated_exit_value_micros: Some(150),
            live_exit_value_micros: Some(140),
            simulated_terminal_state: Some("FILLED".to_owned()),
            live_terminal_state: Some("FILLED".to_owned()),
            simulated_latency_ms: Some(10),
            live_latency_ms: Some(15),
            unresolved_incident_id: None,
            unresolved_reason: None,
        };
        let comparison = compare_twin(&complete);
        assert!(comparison.completed);
        assert_eq!(comparison.fill_divergence_micros, Some(10));
        assert_eq!(comparison.slippage_divergence_micros, Some(3));
        assert_eq!(comparison.pnl_divergence_micros, Some(-10));
        assert_eq!(comparison.exit_value_divergence_micros, Some(-10));
        assert_eq!(comparison.order_state_match, Some(true));

        let mut incomplete = complete;
        incomplete.live_fill_micros = None;
        incomplete.unresolved_incident_id = Some("incident-1".to_owned());
        incomplete.unresolved_reason = Some("broker fill pending".to_owned());
        assert!(!compare_twin(&incomplete).completed);

        let approval = AutomationApproval {
            prior_safe_mode: "LIVE_CONFIRMED".to_owned(),
            expansion_dimension: "POSITION_SIZE".to_owned(),
            evidence_threshold_met: true,
            maximum_exposure_micros: 1_000,
            maximum_loss_micros: 100,
            operational_error_threshold: 0.01,
            fill_divergence_threshold_micros: 10,
            calibration_error_threshold: 0.02,
            rollback_demonstrated: true,
        };
        assert!(validate_automation_approval(&approval).is_ok());
        let mut unsafe_approval = approval;
        unsafe_approval.rollback_demonstrated = false;
        assert!(validate_automation_approval(&unsafe_approval).is_err());
    }
}
