//! Deterministic, source-separated position management and exit decisions.

mod attribution;
mod hedge;
mod intel;
mod volatility_management;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tasty6_core::OrderState;
use tasty6_core::{CandidateId, EventId, MoverObservationId, PredictionId, SnapshotId};
use tasty6_options::{LegSide, STRATEGY_PLAYBOOK, SpreadCandidate, SpreadLeg};
use tasty6_simulation::ReconstructedExecution;

pub use attribution::*;
pub use hedge::*;
pub use intel::{
    IntelAction, IntelWave, POSITION_INTEL_VERSION, PositionIntelDecision, PositionIntelSnapshot,
    decide as decide_position_intel, map_intel_to_manager,
};
pub use volatility_management::*;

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
    /// Combined vertical until a legal short-lift; residual long afterwards.
    #[serde(default)]
    pub leg_phase: LegPhase,
    /// Original defined-risk cap, frozen at fill. `0` means use `maximum_loss_micros`.
    #[serde(default)]
    pub root_maximum_loss_micros: i64,
    #[serde(default)]
    pub split_attempted: bool,
    /// Long-leg liquidation value captured at the split instant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residual_long_mark_at_split_micros: Option<i64>,
    /// Playbook template that built this fill. Optional so historical journals still load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LegPhase {
    #[default]
    Vertical,
    ShortClosePending,
    ResidualLong,
    Flat,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legs: Vec<LegMark>,
    /// Wave continuation still intact. Required for debit runner conversion.
    #[serde(default)]
    pub continuation_intact: bool,
    /// Daily order cap can absorb the short close plus a later residual flatten.
    #[serde(default)]
    pub split_capacity_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intel_wave: Option<intel::IntelWave>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_strike_micros: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_strike_micros: Option<i64>,
    #[serde(default)]
    pub wave_risk_exit: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegMark {
    pub contract_id: String,
    pub side: LegSide,
    pub bid_micros: i64,
    pub ask_micros: i64,
    /// Conservative cash if this leg were closed now (long: +bid, short: −ask), already multiplied.
    pub liquidation_value_micros: i64,
    pub quote_age_ms: u64,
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
    CloseShortKeepLong,
    CloseResidualLong,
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
    ShortLiftRunner,
    ShortLiftDefense,
    ResidualRunnerTarget,
    ResidualStop,
    IntelFlatten,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intel: Option<intel::PositionIntelDecision>,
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
        legs: candidate.legs.clone(),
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
        leg_phase: LegPhase::Vertical,
        root_maximum_loss_micros: maximum_loss_micros,
        split_attempted: false,
        residual_long_mark_at_split_micros: None,
        template_id: STRATEGY_PLAYBOOK
            .template_for_kind(candidate.kind)
            .map(|template| template.template_id.clone()),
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

    /// Forgets a position after its owner has durably consumed or deliberately discarded the
    /// terminal evidence. The caller owns retention policy; this method only prevents the manager
    /// from retaining an unbounded duplicate of archived SIM state.
    pub fn forget(&mut self, position_id: &str) -> bool {
        self.records.remove(position_id).is_some()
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
        if matches!(
            decision.action,
            ManagerAction::ExitRequired | ManagerAction::CloseResidualLong
        ) {
            record.position.status = match record.position.source {
                PositionSource::Simulation => PositionStatus::Closed,
                PositionSource::Live => PositionStatus::ExitPending,
            };
            if record.position.status == PositionStatus::Closed {
                record.position.leg_phase = LegPhase::Flat;
            }
        } else if decision.action == ManagerAction::CloseShortKeepLong {
            record.position.leg_phase = LegPhase::ShortClosePending;
            record.position.split_attempted = true;
        }
        Ok(PositionUpdate {
            position: record.position.clone(),
            policy: Some(record.policy.clone()),
            mark,
            decision,
        })
    }

    /// Converts a vertical into a residual long after the short is closed at a conservative mark.
    ///
    /// # Errors
    ///
    /// Fails unless the position is pending a short lift, still has both legs, and the residual
    /// long mark is positive.
    pub fn lift_short_to_residual(
        &mut self,
        position_id: &str,
        short_close_cash_micros: i64,
        residual_long_mark_micros: i64,
    ) -> Result<ManagedPosition, PositionError> {
        let record = self
            .records
            .get_mut(position_id)
            .ok_or(PositionError::UnknownPosition)?;
        if record.position.leg_phase != LegPhase::ShortClosePending
            || record.position.legs.len() != 2
            || residual_long_mark_micros <= 0
        {
            return Err(PositionError::InvalidPosition);
        }
        let long = record
            .position
            .legs
            .iter()
            .find(|leg| leg.side == LegSide::Long)
            .cloned()
            .ok_or(PositionError::InvalidPosition)?;
        record.position.entry_cash_flow_micros = record
            .position
            .entry_cash_flow_micros
            .checked_add(short_close_cash_micros)
            .ok_or(PositionError::ArithmeticOverflow)?;
        record.position.legs = vec![long];
        record.position.structure = residual_structure(&record.position.structure);
        record.position.leg_phase = LegPhase::ResidualLong;
        record.position.residual_long_mark_at_split_micros = Some(residual_long_mark_micros);
        record.position.maximum_loss_micros = residual_long_mark_micros;
        Ok(record.position.clone())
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
    let root_loss = root_maximum_loss(position).max(1);
    let return_on_risk = pnl as f64 / root_loss as f64;
    let stop_return_on_risk = match policy.stop_return_reference {
        ReturnReference::TotalAfterCost => return_on_risk,
        ReturnReference::EntryLiquidation => {
            let reference_pnl = position
                .entry_liquidation_pnl_micros
                .ok_or(PositionError::MissingEntryLiquidationReference)?;
            return_on_risk - reference_pnl as f64 / root_loss as f64
        }
    };
    let residual = position.leg_phase == LegPhase::ResidualLong;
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
    if mark.portfolio_risk_exit
        || policy
            .profit_target_return_on_risk
            .is_some_and(|threshold| return_on_risk >= threshold)
        || policy
            .absolute_stop_loss_return_on_risk
            .is_some_and(|threshold| return_on_risk <= threshold)
        || policy
            .expiration_exit_at
            .is_some_and(|deadline| mark.marked_at >= deadline)
    {
        // Force-close, hit targets/stops, and expired holds must flatten even on a
        // slightly stale option mark. DXLink option quotes often land every few seconds.
    } else if mark.health != MarkHealth::Healthy || mark_age_ms > policy.maximum_mark_age_ms {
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
        || (residual && return_on_risk <= -0.40)
    {
        Some((ExitTrigger::StopLoss, "ABSOLUTE_STOP_LOSS_REACHED"))
    } else if !residual && mark.protection_exit == Some(ProtectionExitReason::LossReversal) {
        Some((ExitTrigger::LossProtection, "LOSS_PROTECTION_REVERSAL_EXIT"))
    } else if !residual && mark.protection_exit == Some(ProtectionExitReason::ChainRecovery) {
        Some((
            ExitTrigger::ProtectionRecovery,
            "PROTECTION_CHAIN_RECOVERED",
        ))
    } else if !residual
        && mark.confirm_stop
        && policy
            .stop_loss_return_on_risk
            .is_some_and(|threshold| stop_return_on_risk <= threshold)
    {
        Some((ExitTrigger::StopLoss, "REFERENCED_STOP_LOSS_REACHED"))
    } else if !residual && (mark.signal_valid == Some(false) || invalidated(policy, mark)) {
        Some((ExitTrigger::SignalInvalidation, "SIGNAL_INVALIDATED"))
    } else if !residual
        && policy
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
        && return_on_risk <= 0.0
        && return_on_risk > -0.05
    {
        // Scratch only the dead money. Real losers stay for stop / reversal / 15m ceiling.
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
    if let Some(snapshot) = intel_snapshot(position, mark, pnl, return_on_risk) {
        let intel = intel::decide(&snapshot);
        if let Some((action, trigger, reason)) = intel::map_intel_to_manager(&intel) {
            let mut decided = decision(
                position,
                mark,
                action,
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
            );
            decided
                .reason_codes
                .extend(intel.reason_codes.iter().cloned());
            decided.intel = Some(intel);
            return Ok(decided);
        }
        let mut held = decision(
            position,
            mark,
            ManagerAction::Hold,
            None,
            ExecutionInstruction::None,
            pnl,
            return_on_risk,
            stop_return_on_risk,
            mark_age_ms,
            "INTEL_HOLD",
        );
        held.reason_codes.extend(intel.reason_codes.iter().cloned());
        held.intel = Some(intel);
        return Ok(held);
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
        intel: None,
    }
}

fn intel_snapshot(
    position: &ManagedPosition,
    mark: &PositionMark,
    pnl: i64,
    return_on_risk: f64,
) -> Option<intel::PositionIntelSnapshot> {
    let long = mark
        .legs
        .iter()
        .find(|leg| leg.side == LegSide::Long)
        .cloned()?;
    Some(intel::PositionIntelSnapshot {
        structure: position.structure.clone(),
        phase: position.leg_phase,
        root_maximum_loss_micros: root_maximum_loss(position),
        pnl_micros: pnl,
        return_on_risk,
        short: mark
            .legs
            .iter()
            .find(|leg| leg.side == LegSide::Short)
            .cloned(),
        long,
        underlying_price_micros: mark.underlying_price_micros,
        long_strike_micros: mark.long_strike_micros.or_else(|| {
            position
                .legs
                .iter()
                .find(|leg| leg.side == LegSide::Long)
                .map(|leg| leg.strike_micros)
        })?,
        short_strike_micros: mark
            .short_strike_micros
            .or_else(|| {
                position
                    .legs
                    .iter()
                    .find(|leg| leg.side == LegSide::Short)
                    .map(|leg| leg.strike_micros)
            })
            .unwrap_or(0),
        wave: mark.intel_wave.clone(),
        split_capacity_available: mark.split_capacity_available
            && position.legs.len() == 2
            && position.leg_phase == LegPhase::Vertical
            && allows_residual_long_structure(&position.structure),
        split_attempted: position.split_attempted,
        residual_long_mark_at_split_micros: position.residual_long_mark_at_split_micros,
    })
}

fn root_maximum_loss(position: &ManagedPosition) -> i64 {
    if position.root_maximum_loss_micros > 0 {
        position.root_maximum_loss_micros
    } else {
        position.maximum_loss_micros
    }
}

fn allows_residual_long_structure(structure: &str) -> bool {
    let compact = structure.replace('_', "");
    !(compact.contains("IRON") || compact.contains("BUTTERFLY") || compact.contains("CALENDAR"))
}

fn residual_structure(structure: &str) -> String {
    if structure.contains("PUT") {
        "LONG_PUT".to_owned()
    } else {
        "LONG_CALL".to_owned()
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
        || position.legs.is_empty()
        || position.legs.len() > 4
        || (position.legs.len() == 1
            && (position.leg_phase != LegPhase::ResidualLong
                || position.legs[0].side != LegSide::Long))
        || (position.leg_phase == LegPhase::ResidualLong && position.legs.len() != 1)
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
            leg_phase: LegPhase::Vertical,
            root_maximum_loss_micros: 248_000_000,
            split_attempted: false,
            residual_long_mark_at_split_micros: None,
            template_id: None,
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
            legs: Vec::new(),
            continuation_intact: false,
            split_capacity_available: false,
            intel_wave: None,
            long_strike_micros: None,
            short_strike_micros: None,
            wave_risk_exit: false,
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
    fn forgotten_terminal_position_releases_manager_storage() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        manager.apply_mark(mark(&id, 330_000_000)).unwrap();
        assert!(manager.forget(&id));
        assert!(manager.records.is_empty());
        assert!(!manager.forget(&id));
    }

    fn split_mark(
        position_id: &str,
        long_value: i64,
        short_cost: i64,
        continuation: bool,
        capacity: bool,
    ) -> PositionMark {
        let mut marked = mark(position_id, long_value - short_cost);
        marked.legs = vec![
            LegMark {
                contract_id: "SPY-C185".to_owned(),
                side: tasty6_options::LegSide::Long,
                bid_micros: long_value / 100,
                ask_micros: long_value / 100 + 10_000,
                liquidation_value_micros: long_value,
                quote_age_ms: 200,
            },
            LegMark {
                contract_id: "SPY-C190".to_owned(),
                side: tasty6_options::LegSide::Short,
                bid_micros: short_cost / 100 - 10_000,
                ask_micros: short_cost / 100,
                liquidation_value_micros: -short_cost,
                quote_age_ms: 200,
            },
        ];
        marked.continuation_intact = continuation;
        marked.split_capacity_available = capacity;
        marked.long_strike_micros = Some(185_000_000);
        marked.short_strike_micros = Some(190_000_000);
        marked.intel_wave = continuation.then_some(crate::IntelWave {
            continuation: 0.70,
            remaining_mfe_bps: 80.0,
            reversal: 0.10,
            exhaustion: 0.10,
            regime_intact: true,
            risk_exit: false,
        });
        marked
    }

    fn runner_ready(
        position_id: &str,
        long_value: i64,
        short_cost: i64,
        capacity: bool,
    ) -> PositionMark {
        let mut marked = split_mark(position_id, long_value, short_cost, true, capacity);
        marked.underlying_price_micros = 189_500_000;
        marked
    }

    #[test]
    fn debit_runner_lifts_a_cheap_short_and_keeps_the_long() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager
            .apply_mark(runner_ready(&id, 400_000_000, 100_000_000, true))
            .unwrap();
        assert_eq!(update.decision.action, ManagerAction::CloseShortKeepLong);
        assert_eq!(update.decision.trigger, Some(ExitTrigger::ShortLiftRunner));
        assert_eq!(update.position.leg_phase, LegPhase::ShortClosePending);
        let residual = manager
            .lift_short_to_residual(&id, -100_000_000, 400_000_000)
            .unwrap();
        assert_eq!(residual.leg_phase, LegPhase::ResidualLong);
        assert_eq!(residual.legs.len(), 1);
        assert_eq!(residual.legs[0].side, tasty6_options::LegSide::Long);
        assert_eq!(residual.structure, "LONG_CALL");
        assert_eq!(residual.maximum_loss_micros, 400_000_000);
        assert_eq!(residual.root_maximum_loss_micros, 248_000_000);
    }

    #[test]
    fn expensive_short_does_not_split_a_working_debit() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager
            .apply_mark(split_mark(&id, 402_000_000, 201_000_000, true, true))
            .unwrap();
        assert_ne!(update.decision.action, ManagerAction::CloseShortKeepLong);
    }

    #[test]
    fn credit_defense_lifts_the_bleeding_short() {
        let mut manager = PositionManager::default();
        let mut position = position(PositionSource::Simulation);
        position.structure = "PUT_CREDIT_SPREAD".to_owned();
        position.entry_cash_flow_micros = 176_000_000;
        position.maximum_loss_micros = 324_000_000;
        position.root_maximum_loss_micros = 324_000_000;
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let mut defense = split_mark(&id, 80_000_000, 286_400_000, true, true);
        defense.underlying_price_micros = 184_000_000;
        defense.long_strike_micros = Some(175_000_000);
        defense.short_strike_micros = Some(185_000_000);
        let update = manager.apply_mark(defense).unwrap();
        assert_eq!(update.decision.action, ManagerAction::CloseShortKeepLong);
        assert_eq!(update.decision.trigger, Some(ExitTrigger::ShortLiftDefense));
    }

    #[test]
    fn working_credit_does_not_lift_the_long() {
        let mut manager = PositionManager::default();
        let mut position = position(PositionSource::Simulation);
        position.structure = "PUT_CREDIT_SPREAD".to_owned();
        position.entry_cash_flow_micros = 176_000_000;
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager
            .apply_mark(split_mark(&id, 10_000_000, 135_400_000, true, true))
            .unwrap();
        assert_ne!(update.decision.trigger, Some(ExitTrigger::ShortLiftDefense));
        assert_ne!(update.decision.trigger, Some(ExitTrigger::ShortLiftRunner));
    }

    #[test]
    fn dying_debit_does_not_split() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager
            .apply_mark(split_mark(&id, 240_000_000, 14_800_000, true, true))
            .unwrap();
        assert_ne!(update.decision.action, ManagerAction::CloseShortKeepLong);
    }

    #[test]
    fn missing_order_capacity_skips_the_split() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        let update = manager
            .apply_mark(split_mark(&id, 400_000_000, 100_000_000, true, false))
            .unwrap();
        assert_eq!(update.decision.action, ManagerAction::Hold);
    }

    #[test]
    fn residual_long_cashes_a_doubled_runner() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        manager
            .apply_mark(runner_ready(&id, 400_000_000, 100_000_000, true))
            .unwrap();
        manager
            .lift_short_to_residual(&id, -100_000_000, 400_000_000)
            .unwrap();
        let mut doubled = split_mark(&id, 800_000_000, 0, true, false);
        doubled.legs.truncate(1);
        doubled.close_cash_flow_micros = 800_000_000;
        let update = manager.apply_mark(doubled).unwrap();
        assert_eq!(update.decision.action, ManagerAction::CloseResidualLong);
        assert_eq!(
            update.decision.trigger,
            Some(ExitTrigger::ResidualRunnerTarget)
        );
        assert_eq!(update.position.status, PositionStatus::Closed);
    }

    #[test]
    fn residual_long_stops_at_half_the_leftover() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        manager
            .apply_mark(runner_ready(&id, 400_000_000, 100_000_000, true))
            .unwrap();
        manager
            .lift_short_to_residual(&id, -1_000_000, 400_000_000)
            .unwrap();
        let mut halved = split_mark(&id, 200_000_000, 0, true, false);
        halved.legs.truncate(1);
        halved.close_cash_flow_micros = 200_000_000;
        let update = manager.apply_mark(halved).unwrap();
        assert_eq!(update.decision.action, ManagerAction::CloseResidualLong);
        assert_eq!(update.decision.trigger, Some(ExitTrigger::ResidualStop));
    }

    #[test]
    fn residual_still_honors_the_root_absolute_stop() {
        let mut manager = PositionManager::default();
        let position = position(PositionSource::Simulation);
        let id = position.position_id.clone();
        manager.open(position, policy()).unwrap();
        manager
            .apply_mark(runner_ready(&id, 400_000_000, 100_000_000, true))
            .unwrap();
        manager
            .lift_short_to_residual(&id, -100_000_000, 400_000_000)
            .unwrap();
        let mut crushed = split_mark(&id, 50_000_000, 0, true, false);
        crushed.legs.truncate(1);
        crushed.close_cash_flow_micros = 50_000_000;
        let update = manager.apply_mark(crushed).unwrap();
        assert_eq!(update.decision.trigger, Some(ExitTrigger::StopLoss));
        assert_eq!(update.position.status, PositionStatus::Closed);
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
            legs: vec![
                SpreadLeg {
                    symbol: "SPY-LONG".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Call,
                    strike_micros: 100_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "SPY-SHORT".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Call,
                    strike_micros: 105_000_000,
                    quantity: 1,
                },
            ],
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
        assert_eq!(
            position.template_id.as_deref(),
            Some("BULL_CALL_DEBIT_INTRADAY")
        );
    }

    #[test]
    fn four_leg_iron_condor_opens_as_one_package() {
        use tasty6_core::{ExecutionAttemptId, SimulationOrderId};
        use tasty6_options::{LegSide, OptionRight, PriceEffect, SpreadKind, SpreadLeg};
        let candidate = SpreadCandidate {
            candidate_id: CandidateId::derived("iron-candidate"),
            prediction_id: PredictionId::derived("prediction"),
            snapshot_id: SnapshotId::derived("entry"),
            kind: SpreadKind::IronCondor,
            underlying_symbol: "SPY".to_owned(),
            expiration: "2026-09-18".to_owned(),
            multiplier: 100,
            legs: vec![
                SpreadLeg {
                    symbol: "P175".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Put,
                    strike_micros: 175_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "P180".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Put,
                    strike_micros: 180_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "C190".to_owned(),
                    side: LegSide::Short,
                    right: OptionRight::Call,
                    strike_micros: 190_000_000,
                    quantity: 1,
                },
                SpreadLeg {
                    symbol: "C195".to_owned(),
                    side: LegSide::Long,
                    right: OptionRight::Call,
                    strike_micros: 195_000_000,
                    quantity: 1,
                },
            ],
            price_effect: PriceEffect::Credit,
            entry_price_micros: 800_000,
            opening_cash_per_share_micros: 800_000,
            width_micros: 5_000_000,
            breakeven_micros: 179_200_000,
            max_loss_micros: 428_000_000,
            max_profit_micros: 72_000_000,
            entry_fees_micros: 4_000_000,
            exit_fees_micros: 4_000_000,
            fill_uncertainty_micros: 10_000,
            liquidity_score: 0.9,
            generator_version: "g2".to_owned(),
            cost_policy_version: "cost1".to_owned(),
        };
        let execution = ReconstructedExecution {
            order_id: SimulationOrderId::derived("iron-order"),
            execution_attempt_id: ExecutionAttemptId::derived("iron-attempt"),
            candidate_id: candidate.candidate_id,
            prediction_id: candidate.prediction_id,
            mover_observation_id: MoverObservationId::derived("mover"),
            snapshot_id: candidate.snapshot_id,
            state: OrderState::Filled,
            order_quantity: 1,
            filled_quantity: 1,
            event_count: 4,
            fill_count: 1,
            signed_cash_flow_micros: 76_000_000,
            commission_and_fees_micros: 4_000_000,
            fill_event_ids: vec![EventId::derived("fill")],
        };
        let position =
            simulated_position_from_fill(&execution, &candidate, at(0), "exit-v1").unwrap();
        assert_eq!(position.legs.len(), 4);
        assert_eq!(
            position.template_id.as_deref(),
            Some("IRON_CONDOR_INTRADAY")
        );
        let mut manager = PositionManager::default();
        manager.open(position, policy()).unwrap();
    }
}
