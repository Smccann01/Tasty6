//! Deterministic, source-separated position management and exit decisions.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tasty6_core::OrderState;
use tasty6_core::{CandidateId, EventId, MoverObservationId, PredictionId, SnapshotId};
use tasty6_options::{SpreadCandidate, SpreadLeg};
use tasty6_simulation::ReconstructedExecution;

const MAX_EXACT_F64_INTEGER: u64 = 9_007_199_254_740_992;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PositionSource {
    Simulation,
    Live,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PositionStatus {
    Open,
    ExitPending,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MarkHealth {
    Healthy,
    Stale,
    Disconnected,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InvalidationDirection {
    UnderlyingBelow,
    UnderlyingAbove,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InvalidationRule {
    pub direction: InvalidationDirection,
    pub threshold_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PositionPolicy {
    pub policy_version: String,
    pub profit_target_return_on_risk: Option<f64>,
    pub stop_loss_return_on_risk: Option<f64>,
    /// Selects whether the ordinary stop uses total after-cost return or movement from the
    /// conservative liquidation value captured immediately after the fill. Profit targets always
    /// use total after-cost return.
    #[serde(default)]
    pub stop_return_reference: ReturnReference,
    /// Catastrophic total after-cost loss floor. This remains absolute even when ordinary exits
    /// use the post-fill excursion reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_stop_loss_return_on_risk: Option<f64>,
    pub invalidation: Option<InvalidationRule>,
    pub time_exit_at: Option<DateTime<Utc>>,
    pub expiration_exit_at: Option<DateTime<Utc>>,
    pub maximum_mark_age_ms: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReturnReference {
    #[default]
    TotalAfterCost,
    EntryLiquidation,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManagedPosition {
    pub position_id: String,
    pub source: PositionSource,
    pub symbol: String,
    pub structure: String,
    pub legs: Vec<SpreadLeg>,
    pub quantity: i32,
    pub multiplier: u32,
    pub opened_at: DateTime<Utc>,
    /// Signed cash flow after entry fills and fees. Debits are negative; credits are positive.
    pub entry_cash_flow_micros: i64,
    /// Conservative after-cost P&L if the filled position were immediately liquidated.
    /// Stored in fixed-point micros so authoritative position evidence remains exactly comparable.
    /// New fast-SIM positions require this value; it remains optional for historical journals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_liquidation_pnl_micros: Option<i64>,
    pub maximum_loss_micros: i64,
    pub exit_fees_micros: i64,
    pub prediction_id: PredictionId,
    pub candidate_id: CandidateId,
    pub mover_observation_id: MoverObservationId,
    pub entry_snapshot_id: SnapshotId,
    pub fill_event_ids: Vec<EventId>,
    pub exit_policy_version: String,
    pub status: PositionStatus,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PositionMark {
    pub position_id: String,
    pub snapshot_id: SnapshotId,
    pub marked_at: DateTime<Utc>,
    pub source_timestamp: DateTime<Utc>,
    /// Signed cash flow received/paid if the position were closed at this mark.
    pub close_cash_flow_micros: i64,
    pub exit_fees_micros: i64,
    pub underlying_price_micros: i64,
    pub health: MarkHealth,
    pub signal_valid: Option<bool>,
    pub portfolio_risk_exit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_exit: Option<ProtectionExitReason>,
    #[serde(default = "default_confirm_stop")]
    pub confirm_stop: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProtectionExitReason {
    LossReversal,
    ChainRecovery,
}

const fn default_confirm_stop() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ManagerAction {
    Hold,
    ExitRequired,
    ManagementBlocked,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExitTrigger {
    ProfitTarget,
    StopLoss,
    SignalInvalidation,
    TimeExit,
    ExpirationRisk,
    PortfolioRisk,
    LossProtection,
    ProtectionRecovery,
    DataUnhealthy,
    AlreadyClosed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExecutionInstruction {
    None,
    AutoExitSimulation,
    ProposeLiveExitRequiresArm,
    AwaitHealthyMark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PositionDecision {
    pub position_id: String,
    pub snapshot_id: SnapshotId,
    pub decided_at: DateTime<Utc>,
    pub action: ManagerAction,
    pub trigger: Option<ExitTrigger>,
    pub execution_instruction: ExecutionInstruction,
    pub after_cost_pnl_micros: i64,
    pub return_on_risk: f64,
    /// Return used by the ordinary stop. For the fast lane this is movement since the post-fill
    /// liquidation baseline; actual accounting and the profit target remain in `return_on_risk`.
    #[serde(default)]
    pub stop_return_on_risk: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_liquidation_return_on_risk: Option<f64>,
    pub mark_age_ms: u64,
    pub policy_version: String,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PositionUpdate {
    pub position: ManagedPosition,
    /// Exact policy evaluated for this mark. Optional only so historical journals written before
    /// this field existed remain replayable; all new manager updates publish it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<PositionPolicy>,
    pub mark: PositionMark,
    pub decision: PositionDecision,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PositionRecord {
    position: ManagedPosition,
    policy: PositionPolicy,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PositionManager {
    records: BTreeMap<String, PositionRecord>,
}

/// Creates an independently managed simulated position from one reconstructable exchange fill.
///
/// # Errors
///
/// Returns an error unless lineage matches, the execution is completely filled, and fixed-point
/// risk/accounting arithmetic remains valid.
pub fn simulated_position_from_fill(
    execution: &ReconstructedExecution,
    candidate: &SpreadCandidate,
    opened_at: DateTime<Utc>,
    exit_policy_version: &str,
) -> Result<ManagedPosition, PositionError> {
    if execution.state != OrderState::Filled
        || execution.filled_quantity == 0
        || execution.filled_quantity != execution.order_quantity
        || execution.candidate_id != candidate.candidate_id
        || execution.prediction_id != candidate.prediction_id
        || execution.snapshot_id != candidate.snapshot_id
        || execution.fill_event_ids.is_empty()
        || exit_policy_version.trim().is_empty()
    {
        return Err(PositionError::InvalidExecutionHandoff);
    }
    let quantity =
        i32::try_from(execution.filled_quantity).map_err(|_| PositionError::ArithmeticOverflow)?;
    let maximum_loss_micros = candidate
        .max_loss_micros
        .checked_mul(i64::from(execution.filled_quantity))
        .ok_or(PositionError::ArithmeticOverflow)?;
    let position = ManagedPosition {
        position_id: format!("SIM/{}", execution.order_id),
        source: PositionSource::Simulation,
        symbol: candidate.underlying_symbol.clone(),
        structure: format!("{:?}", candidate.kind).to_ascii_uppercase(),
        legs: vec![candidate.long_leg.clone(), candidate.short_leg.clone()],
        quantity,
        multiplier: candidate.multiplier,
        opened_at,
        entry_cash_flow_micros: execution.signed_cash_flow_micros,
        entry_liquidation_pnl_micros: None,
        maximum_loss_micros,
        exit_fees_micros: candidate
            .exit_fees_micros
            .checked_mul(i64::from(execution.filled_quantity))
            .ok_or(PositionError::ArithmeticOverflow)?,
        prediction_id: execution.prediction_id,
        candidate_id: execution.candidate_id,
        mover_observation_id: execution.mover_observation_id,
        entry_snapshot_id: execution.snapshot_id,
        fill_event_ids: execution.fill_event_ids.clone(),
        exit_policy_version: exit_policy_version.to_owned(),
        status: PositionStatus::Open,
    };
    validate_position(&position)?;
    Ok(position)
}

impl PositionManager {
    /// Opens one source-specific position under an immutable policy.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid economics, lineage, policy, or duplicate identity.
    pub fn open(
        &mut self,
        position: ManagedPosition,
        policy: PositionPolicy,
    ) -> Result<(), PositionError> {
        validate_position(&position)?;
        validate_policy(&policy)?;
        if position.exit_policy_version != policy.policy_version {
            return Err(PositionError::PolicyVersionMismatch);
        }
        if self.records.contains_key(&position.position_id) {
            return Err(PositionError::DuplicatePosition);
        }
        self.records.insert(
            position.position_id.clone(),
            PositionRecord { position, policy },
        );
        Ok(())
    }

    /// Evaluates an authoritative liquidation mark and advances only the managed position state.
    /// SIM exits close immediately at the supplied conservative mark. LIVE exits stop at
    /// `EXIT_PENDING`; an isolated gateway still needs order-bound ARM and risk confirmation.
    ///
    /// # Errors
    ///
    /// Returns an error for unknown/mismatched positions, invalid marks, or backward timestamps.
    pub fn apply_mark(&mut self, mark: PositionMark) -> Result<PositionUpdate, PositionError> {
        validate_mark(&mark)?;
        let record = self
            .records
            .get_mut(&mark.position_id)
            .ok_or(PositionError::UnknownPosition)?;
        if mark.marked_at < record.position.opened_at {
            return Err(PositionError::BackwardMarkTime);
        }
        let decision = evaluate(&record.position, &record.policy, &mark)?;
        if decision.action == ManagerAction::ExitRequired {
            record.position.status = match record.position.source {
                PositionSource::Simulation => PositionStatus::Closed,
                PositionSource::Live => PositionStatus::ExitPending,
            };
        }
        Ok(PositionUpdate {
            position: record.position.clone(),
            policy: Some(record.policy.clone()),
            mark,
            decision,
        })
    }

    #[must_use]
    pub fn open_symbols(&self) -> Vec<String> {
        self.records
            .values()
            .filter(|record| record.position.status != PositionStatus::Closed)
            .map(|record| record.position.symbol.clone())
            .collect()
    }
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn evaluate(
    position: &ManagedPosition,
    policy: &PositionPolicy,
    mark: &PositionMark,
) -> Result<PositionDecision, PositionError> {
    let age = mark.marked_at - mark.source_timestamp;
    let mark_age_ms =
        u64::try_from(age.num_milliseconds()).map_err(|_| PositionError::BackwardSourceTime)?;
    let pnl = position
        .entry_cash_flow_micros
        .checked_add(mark.close_cash_flow_micros)
        .and_then(|value| value.checked_sub(mark.exit_fees_micros))
        .ok_or(PositionError::ArithmeticOverflow)?;
    // Validation bounds all monetary integers to the exact-integer range of f64 before this ratio.
    let return_on_risk = pnl as f64 / position.maximum_loss_micros as f64;
    let stop_return_on_risk = match policy.stop_return_reference {
        ReturnReference::TotalAfterCost => return_on_risk,
        ReturnReference::EntryLiquidation => {
            let reference_pnl = position
                .entry_liquidation_pnl_micros
                .ok_or(PositionError::MissingEntryLiquidationReference)?;
            return_on_risk - reference_pnl as f64 / position.maximum_loss_micros as f64
        }
    };
    if position.status == PositionStatus::Closed {
        return Ok(decision(
            position,
            mark,
            ManagerAction::Closed,
            Some(ExitTrigger::AlreadyClosed),
            ExecutionInstruction::None,
            pnl,
            return_on_risk,
            stop_return_on_risk,
            mark_age_ms,
            "POSITION_ALREADY_CLOSED",
        ));
    }
    if mark.health != MarkHealth::Healthy || mark_age_ms > policy.maximum_mark_age_ms {
        return Ok(decision(
            position,
            mark,
            ManagerAction::ManagementBlocked,
            Some(ExitTrigger::DataUnhealthy),
            ExecutionInstruction::AwaitHealthyMark,
            pnl,
            return_on_risk,
            stop_return_on_risk,
            mark_age_ms,
            "AUTHORITATIVE_MARK_UNHEALTHY",
        ));
    }
    let trigger = if mark.portfolio_risk_exit {
        Some((ExitTrigger::PortfolioRisk, "PORTFOLIO_RISK_EXIT"))
    } else if policy
        .absolute_stop_loss_return_on_risk
        .is_some_and(|threshold| return_on_risk <= threshold)
    {
        Some((ExitTrigger::StopLoss, "ABSOLUTE_STOP_LOSS_REACHED"))
    } else if mark.protection_exit == Some(ProtectionExitReason::LossReversal) {
        Some((ExitTrigger::LossProtection, "LOSS_PROTECTION_REVERSAL_EXIT"))
    } else if mark.protection_exit == Some(ProtectionExitReason::ChainRecovery) {
        Some((
            ExitTrigger::ProtectionRecovery,
            "PROTECTION_CHAIN_RECOVERED",
        ))
    } else if mark.confirm_stop
        && policy
            .stop_loss_return_on_risk
            .is_some_and(|threshold| stop_return_on_risk <= threshold)
    {
        Some((ExitTrigger::StopLoss, "REFERENCED_STOP_LOSS_REACHED"))
    } else if mark.signal_valid == Some(false) || invalidated(policy, mark) {
        Some((ExitTrigger::SignalInvalidation, "SIGNAL_INVALIDATED"))
    } else if policy
        .profit_target_return_on_risk
        .is_some_and(|threshold| return_on_risk >= threshold)
    {
        Some((
            ExitTrigger::ProfitTarget,
            "AFTER_COST_PROFIT_TARGET_REACHED",
        ))
    } else if policy
        .expiration_exit_at
        .is_some_and(|deadline| mark.marked_at >= deadline)
    {
        Some((ExitTrigger::ExpirationRisk, "EXPIRATION_EXIT_REACHED"))
    } else if policy
        .time_exit_at
        .is_some_and(|deadline| mark.marked_at >= deadline)
    {
        Some((ExitTrigger::TimeExit, "TIME_EXIT_REACHED"))
    } else {
        None
    };
    if let Some((trigger, reason)) = trigger {
        return Ok(decision(
            position,
            mark,
            ManagerAction::ExitRequired,
            Some(trigger),
            match position.source {
                PositionSource::Simulation => ExecutionInstruction::AutoExitSimulation,
                PositionSource::Live => ExecutionInstruction::ProposeLiveExitRequiresArm,
            },
            pnl,
            return_on_risk,
            stop_return_on_risk,
            mark_age_ms,
            reason,
        ));
    }
    Ok(decision(
        position,
        mark,
        ManagerAction::Hold,
        None,
        ExecutionInstruction::None,
        pnl,
        return_on_risk,
        stop_return_on_risk,
        mark_age_ms,
        "EXIT_THRESHOLDS_NOT_REACHED",
    ))
}

#[allow(clippy::cast_precision_loss, clippy::too_many_arguments)]
fn decision(
    position: &ManagedPosition,
    mark: &PositionMark,
    action: ManagerAction,
    trigger: Option<ExitTrigger>,
    execution_instruction: ExecutionInstruction,
    pnl: i64,
    return_on_risk: f64,
    stop_return_on_risk: f64,
    mark_age_ms: u64,
    reason: &str,
) -> PositionDecision {
    PositionDecision {
        position_id: position.position_id.clone(),
        snapshot_id: mark.snapshot_id,
        decided_at: mark.marked_at,
        action,
        trigger,
        execution_instruction,
        after_cost_pnl_micros: pnl,
        return_on_risk,
        stop_return_on_risk,
        entry_liquidation_return_on_risk: position
            .entry_liquidation_pnl_micros
            .map(|pnl| pnl as f64 / position.maximum_loss_micros as f64),
        mark_age_ms,
        policy_version: position.exit_policy_version.clone(),
        reason_codes: vec![reason.to_owned()],
    }
}

fn invalidated(policy: &PositionPolicy, mark: &PositionMark) -> bool {
    policy
        .invalidation
        .as_ref()
        .is_some_and(|rule| match rule.direction {
            InvalidationDirection::UnderlyingBelow => {
                mark.underlying_price_micros <= rule.threshold_micros
            }
            InvalidationDirection::UnderlyingAbove => {
                mark.underlying_price_micros >= rule.threshold_micros
            }
        })
}

fn validate_position(position: &ManagedPosition) -> Result<(), PositionError> {
    if position.position_id.trim().is_empty()
        || position.symbol.trim().is_empty()
        || position.structure.trim().is_empty()
        || position.legs.len() != 2
        || position
            .legs
            .iter()
            .any(|leg| leg.symbol.trim().is_empty() || leg.quantity == 0)
        || position.quantity == 0
        || position.multiplier == 0
        || position.maximum_loss_micros <= 0
        || position.exit_fees_micros < 0
        || position.entry_cash_flow_micros.unsigned_abs() > MAX_EXACT_F64_INTEGER
        || position
            .entry_liquidation_pnl_micros
            .is_some_and(|value| value.unsigned_abs() > MAX_EXACT_F64_INTEGER)
        || position.maximum_loss_micros.unsigned_abs() > MAX_EXACT_F64_INTEGER
        || position.fill_event_ids.is_empty()
        || position.exit_policy_version.trim().is_empty()
        || position.status != PositionStatus::Open
    {
        return Err(PositionError::InvalidPosition);
    }
    Ok(())
}

fn validate_policy(policy: &PositionPolicy) -> Result<(), PositionError> {
    if policy.policy_version.trim().is_empty()
        || policy.maximum_mark_age_ms == 0
        || policy
            .profit_target_return_on_risk
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
        || policy
            .stop_loss_return_on_risk
            .is_some_and(|value| !value.is_finite() || value >= 0.0)
        || policy
            .absolute_stop_loss_return_on_risk
            .is_some_and(|value| {
                !value.is_finite()
                    || value >= 0.0
                    || policy
                        .stop_loss_return_on_risk
                        .is_some_and(|ordinary| value >= ordinary)
            })
        || (policy.stop_return_reference == ReturnReference::EntryLiquidation
            && policy.absolute_stop_loss_return_on_risk.is_none())
        || policy
            .invalidation
            .as_ref()
            .is_some_and(|rule| rule.threshold_micros <= 0)
    {
        return Err(PositionError::InvalidPolicy);
    }
    Ok(())
}

fn validate_mark(mark: &PositionMark) -> Result<(), PositionError> {
    if mark.position_id.trim().is_empty()
        || mark.exit_fees_micros < 0
        || mark.underlying_price_micros <= 0
        || mark.close_cash_flow_micros.unsigned_abs() > MAX_EXACT_F64_INTEGER
        || mark.exit_fees_micros.unsigned_abs() > MAX_EXACT_F64_INTEGER
        || mark.underlying_price_micros.unsigned_abs() > MAX_EXACT_F64_INTEGER
    {
        return Err(PositionError::InvalidMark);
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum PositionError {
    #[error("position is invalid")]
    InvalidPosition,
    #[error("position policy is invalid")]
    InvalidPolicy,
    #[error("position mark is invalid")]
    InvalidMark,
    #[error("position policy version does not match the position")]
    PolicyVersionMismatch,
    #[error("position identity already exists")]
    DuplicatePosition,
    #[error("position identity is unknown")]
    UnknownPosition,
    #[error("position mark precedes its open time")]
    BackwardMarkTime,
    #[error("position mark source time is in the future")]
    BackwardSourceTime,
    #[error("position accounting overflowed")]
    ArithmeticOverflow,
    #[error("simulated execution cannot be handed off as a position")]
    InvalidExecutionHandoff,
    #[error("entry-liquidation referenced policy has no post-fill reference")]
    MissingEntryLiquidationReference,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + second, 0).unwrap()
    }

    fn position(source: PositionSource) -> ManagedPosition {
        ManagedPosition {
            position_id: format!("{source:?}-position"),
            source,
            symbol: "SPY".to_owned(),
            structure: "CALL_DEBIT_SPREAD".to_owned(),
            legs: vec![
                tasty6_options::SpreadLeg {
                    symbol: "SPY-C185".to_owned(),
                    side: tasty6_options::LegSide::Long,
                    right: tasty6_options::OptionRight::Call,
                    strike_micros: 185_000_000,
                    quantity: 1,
                },
                tasty6_options::SpreadLeg {
                    symbol: "SPY-C190".to_owned(),
                    side: tasty6_options::LegSide::Short,
                    right: tasty6_options::OptionRight::Call,
                    strike_micros: 190_000_000,
                    quantity: 1,
                },
            ],
            quantity: 1,
            multiplier: 100,
            opened_at: at(0),
            entry_cash_flow_micros: -248_000_000,
            entry_liquidation_pnl_micros: None,
            maximum_loss_micros: 248_000_000,
            exit_fees_micros: 2_000_000,
            prediction_id: PredictionId::derived("prediction"),
            candidate_id: CandidateId::derived("candidate"),
            mover_observation_id: MoverObservationId::derived("mover"),
            entry_snapshot_id: SnapshotId::derived("entry"),
            fill_event_ids: vec![EventId::derived("fill")],
            exit_policy_version: "exit-v1".to_owned(),
            status: PositionStatus::Open,
        }
    }

    fn policy() -> PositionPolicy {
        PositionPolicy {
            policy_version: "exit-v1".to_owned(),
            profit_target_return_on_risk: Some(0.30),
            stop_loss_return_on_risk: Some(-0.20),
            stop_return_reference: ReturnReference::TotalAfterCost,
            absolute_stop_loss_return_on_risk: None,
            invalidation: Some(InvalidationRule {
                direction: InvalidationDirection::UnderlyingBelow,
                threshold_micros: 183_700_000,
            }),
            time_exit_at: Some(at(900)),
            expiration_exit_at: Some(at(3_600)),
            maximum_mark_age_ms: 1_000,
        }
    }

    fn mark(position_id: &str, close_cash_flow_micros: i64) -> PositionMark {
        PositionMark {
            position_id: position_id.to_owned(),
            snapshot_id: SnapshotId::derived("mark"),
            marked_at: at(60),
            source_timestamp: at(60),
            close_cash_flow_micros,
            exit_fees_micros: 2_000_000,
            underlying_price_micros: 185_000_000,
            health: MarkHealth::Healthy,
            signal_valid: Some(true),
            portfolio_risk_exit: false,
            protection_exit: None,
            confirm_stop: true,
        }
    }

    #[test]
    fn simulation_profit_target_closes_automatically_after_costs() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager.apply_mark(mark(&id, 330_000_000)).unwrap();
        assert_eq!(update.decision.action, ManagerAction::ExitRequired);
        assert_eq!(update.decision.trigger, Some(ExitTrigger::ProfitTarget));
        assert_eq!(
            update.decision.execution_instruction,
            ExecutionInstruction::AutoExitSimulation
        );
        assert_eq!(update.position.status, PositionStatus::Closed);
        assert_eq!(update.decision.after_cost_pnl_micros, 80_000_000);
        assert_eq!(update.policy, Some(policy()));
    }

    #[test]
    fn unconfirmed_stop_does_not_exit() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let mut first = mark(&id, 190_000_000);
        first.confirm_stop = false;
        let update = manager.apply_mark(first).unwrap();
        assert_eq!(update.decision.action, ManagerAction::Hold);
        assert_eq!(update.position.status, PositionStatus::Open);
    }

    #[test]
    fn one_shot_loss_protection_closes_before_reversal_submission() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let mut protected = mark(&id, 215_000_000);
        protected.protection_exit = Some(ProtectionExitReason::LossReversal);
        protected.confirm_stop = false;
        let update = manager.apply_mark(protected).unwrap();
        assert_eq!(update.decision.trigger, Some(ExitTrigger::LossProtection));
        assert_eq!(update.position.status, PositionStatus::Closed);
        assert_eq!(
            update.decision.execution_instruction,
            ExecutionInstruction::AutoExitSimulation
        );
    }

    #[test]
    fn protection_recovery_closes_the_reversal() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let mut recovered = mark(&id, 270_000_000);
        recovered.protection_exit = Some(ProtectionExitReason::ChainRecovery);
        let update = manager.apply_mark(recovered).unwrap();
        assert_eq!(
            update.decision.trigger,
            Some(ExitTrigger::ProtectionRecovery)
        );
        assert_eq!(update.position.status, PositionStatus::Closed);
    }

    #[test]
    fn entry_liquidation_reference_does_not_treat_spread_friction_as_a_stop() {
        let mut manager = PositionManager::default();
        let mut position = position(PositionSource::Simulation);
        position.entry_liquidation_pnl_micros = Some(-34_720_000);
        let id = position.position_id.clone();
        let mut policy = policy();
        policy.stop_return_reference = ReturnReference::EntryLiquidation;
        policy.absolute_stop_loss_return_on_risk = Some(-0.40);
        manager.open(position, policy).unwrap();

        // Total after-cost return is already -14%, but excursion from the fill baseline is zero.
        let update = manager.apply_mark(mark(&id, 215_280_000)).unwrap();
        assert_eq!(update.decision.action, ManagerAction::Hold);
        assert!((update.decision.return_on_risk + 0.14).abs() < 1e-9);
        assert!(update.decision.stop_return_on_risk.abs() < 1e-9);
    }

    #[test]
    fn entry_liquidation_reference_exits_on_fast_adverse_excursion() {
        let mut manager = PositionManager::default();
        let mut position = position(PositionSource::Simulation);
        position.entry_liquidation_pnl_micros = Some(-34_720_000);
        let id = position.position_id.clone();
        let mut policy = policy();
        policy.stop_return_reference = ReturnReference::EntryLiquidation;
        policy.absolute_stop_loss_return_on_risk = Some(-0.40);
        manager.open(position, policy).unwrap();

        // Total return is -35%; relative to the -14% baseline the trade moved -21%.
        let update = manager.apply_mark(mark(&id, 163_200_000)).unwrap();
        assert_eq!(update.decision.action, ManagerAction::ExitRequired);
        assert_eq!(update.decision.trigger, Some(ExitTrigger::StopLoss));
        assert!((update.decision.stop_return_on_risk + 0.21).abs() < 1e-9);
    }

    #[test]
    fn profit_target_remains_total_after_cost_when_stop_uses_entry_reference() {
        let mut manager = PositionManager::default();
        let mut position = position(PositionSource::Simulation);
        position.entry_liquidation_pnl_micros = Some(-34_720_000);
        let id = position.position_id.clone();
        let mut policy = policy();
        policy.stop_return_reference = ReturnReference::EntryLiquidation;
        policy.absolute_stop_loss_return_on_risk = Some(-0.40);
        manager.open(position, policy).unwrap();

        // Excursion from the -14% baseline exceeds +30%, but actual after-cost return is only 20%.
        let update = manager.apply_mark(mark(&id, 300_000_000)).unwrap();
        assert_eq!(update.decision.action, ManagerAction::Hold);
        assert!(update.decision.return_on_risk < 0.30);
        assert!(update.decision.stop_return_on_risk > 0.30);
    }

    #[test]
    fn stop_precedes_target_and_live_requires_arm_proposal() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Live);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager.apply_mark(mark(&id, 190_000_000)).unwrap();
        assert_eq!(update.decision.trigger, Some(ExitTrigger::StopLoss));
        assert_eq!(
            update.decision.execution_instruction,
            ExecutionInstruction::ProposeLiveExitRequiresArm
        );
        assert_eq!(update.position.status, PositionStatus::ExitPending);
    }

    #[test]
    fn stale_mark_blocks_management_instead_of_fabricating_an_exit_fill() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let mut stale = mark(&id, 100_000_000);
        stale.health = MarkHealth::Stale;
        let update = manager.apply_mark(stale).unwrap();
        assert_eq!(update.decision.action, ManagerAction::ManagementBlocked);
        assert_eq!(update.decision.trigger, Some(ExitTrigger::DataUnhealthy));
        assert_eq!(update.position.status, PositionStatus::Open);
    }

    #[test]
    fn risk_invalidation_time_and_expiration_have_deterministic_precedence() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let mut risky = mark(&id, 250_000_000);
        risky.portfolio_risk_exit = true;
        risky.signal_valid = Some(false);
        risky.marked_at = at(4_000);
        risky.source_timestamp = at(4_000);
        let update = manager.apply_mark(risky).unwrap();
        assert_eq!(update.decision.trigger, Some(ExitTrigger::PortfolioRisk));
    }

    #[test]
    fn open_symbols_exclude_closed_simulation_positions() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        assert_eq!(manager.open_symbols(), vec!["SPY"]);
        manager.apply_mark(mark(&id, 330_000_000)).unwrap();
        assert!(manager.open_symbols().is_empty());
    }

    #[test]
    fn filled_exchange_execution_becomes_a_lineage_complete_position() {
        use tasty6_core::{ExecutionAttemptId, SimulationOrderId};
        use tasty6_options::{LegSide, OptionRight, PriceEffect, SpreadKind, SpreadLeg};
        let candidate = SpreadCandidate {
            candidate_id: CandidateId::derived("candidate"),
            prediction_id: PredictionId::derived("prediction"),
            snapshot_id: SnapshotId::derived("entry"),
            kind: SpreadKind::BullCallDebit,
            underlying_symbol: "SPY".to_owned(),
            expiration: "2026-09-18".to_owned(),
            multiplier: 100,
            long_leg: SpreadLeg {
                symbol: "SPY-LONG".to_owned(),
                side: LegSide::Long,
                right: OptionRight::Call,
                strike_micros: 100_000_000,
                quantity: 1,
            },
            short_leg: SpreadLeg {
                symbol: "SPY-SHORT".to_owned(),
                side: LegSide::Short,
                right: OptionRight::Call,
                strike_micros: 105_000_000,
                quantity: 1,
            },
            price_effect: PriceEffect::Debit,
            entry_price_micros: 2_000_000,
            opening_cash_per_share_micros: -2_000_000,
            width_micros: 5_000_000,
            breakeven_micros: 102_000_000,
            max_loss_micros: 200_000_000,
            max_profit_micros: 300_000_000,
            entry_fees_micros: 1_000_000,
            exit_fees_micros: 1_000_000,
            fill_uncertainty_micros: 10_000,
            liquidity_score: 0.9,
            generator_version: "g1".to_owned(),
            cost_policy_version: "cost1".to_owned(),
        };
        let execution = ReconstructedExecution {
            order_id: SimulationOrderId::derived("order"),
            execution_attempt_id: ExecutionAttemptId::derived("attempt"),
            candidate_id: candidate.candidate_id,
            prediction_id: candidate.prediction_id,
            mover_observation_id: MoverObservationId::derived("mover"),
            snapshot_id: candidate.snapshot_id,
            state: OrderState::Filled,
            order_quantity: 1,
            filled_quantity: 1,
            event_count: 4,
            fill_count: 1,
            signed_cash_flow_micros: -201_000_000,
            commission_and_fees_micros: 1_000_000,
            fill_event_ids: vec![EventId::derived("fill")],
        };
        let position =
            simulated_position_from_fill(&execution, &candidate, at(0), "exit-v1").unwrap();
        assert_eq!(position.entry_cash_flow_micros, -201_000_000);
        assert_eq!(position.maximum_loss_micros, 200_000_000);
        assert_eq!(position.source, PositionSource::Simulation);
    }
}
