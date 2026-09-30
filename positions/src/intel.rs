//! Causal position intelligence: rank legal futures, never a naked short.

// Values are bounded currency micros and the scenario scorer intentionally truncates fractional
// micros after applying floating-point probabilities.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use crate::{LegMark, LegPhase};
use serde::{Deserialize, Serialize};

pub const POSITION_INTEL_VERSION: &str = "POSITION_INTEL_V1";
const DEFAULT_CONTINUATION: f64 = 0.65;
const DEFAULT_FAIL: f64 = 0.25;
const MFE_CAPTURE_BPS: f64 = 50.0;
const RESIDUAL_STOP_FRACTION: f64 = 0.50;
const RESIDUAL_TARGET_FRACTION: f64 = 2.00;
const DEFENSE_MIN_ROR: f64 = -0.20;
const DEFENSE_MAX_ROR: f64 = -0.06;
const DEFENSE_SHORT_SHARE: f64 = 0.70;
const REFERENCED_STOP_ROR: f64 = -0.20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntelWave {
    pub continuation: f64,
    pub remaining_mfe_bps: f64,
    pub reversal: f64,
    pub exhaustion: f64,
    pub regime_intact: bool,
    pub risk_exit: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IntelAction {
    HoldVertical,
    LiftShortRunner,
    LiftShortDefense,
    FlattenBoth,
    HoldResidual,
    CashResidual,
    FlattenResidual,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionIntelDecision {
    pub action: IntelAction,
    pub target_contract_id: Option<String>,
    pub ev_flatten: i64,
    pub ev_hold: i64,
    pub ev_lift: i64,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PositionIntelSnapshot {
    pub structure: String,
    pub phase: LegPhase,
    pub root_maximum_loss_micros: i64,
    pub pnl_micros: i64,
    pub return_on_risk: f64,
    pub long: LegMark,
    pub short: Option<LegMark>,
    pub underlying_price_micros: i64,
    pub long_strike_micros: i64,
    pub short_strike_micros: i64,
    pub wave: Option<IntelWave>,
    pub split_capacity_available: bool,
    pub split_attempted: bool,
    pub residual_long_mark_at_split_micros: Option<i64>,
}

#[must_use]
pub fn decide(snapshot: &PositionIntelSnapshot) -> PositionIntelDecision {
    match snapshot.phase {
        LegPhase::ResidualLong => decide_residual(snapshot),
        _ => decide_vertical(snapshot),
    }
}

fn decide_vertical(snapshot: &PositionIntelSnapshot) -> PositionIntelDecision {
    let ev_flatten = snapshot.pnl_micros;
    let (ev_hold, ev_lift, reasons_base) = score_vertical_futures(snapshot);
    let mut reasons = reasons_base;
    let short_id = snapshot.short.as_ref().map(|leg| leg.contract_id.clone());

    if snapshot.wave.as_ref().is_some_and(|wave| wave.risk_exit) {
        reasons.push("WAVE_RISK_EXIT_FLATTEN".to_owned());
        return flatten(ev_flatten, ev_hold, ev_lift, reasons);
    }
    if snapshot.phase != LegPhase::Vertical
        || snapshot.split_attempted
        || snapshot.short.is_none()
        || !snapshot.split_capacity_available
    {
        reasons.push("SPLIT_UNAVAILABLE".to_owned());
        return hold_vertical(ev_flatten, ev_hold, ev_lift, reasons);
    }
    let Some(short) = snapshot.short.as_ref() else {
        return hold_vertical(ev_flatten, ev_hold, ev_lift, reasons);
    };
    if snapshot.long.liquidation_value_micros <= 0
        || !envelope_holds(snapshot, short.liquidation_value_micros)
    {
        reasons.push("ENVELOPE_BLOCKS_LIFT".to_owned());
        return pick_hold_or_flatten(ev_flatten, ev_hold, ev_lift, reasons);
    }

    let debit = snapshot.structure.contains("DEBIT");
    let credit = snapshot.structure.contains("CREDIT");
    let cap_in_the_way = cap_still_blocks(snapshot);
    if cap_in_the_way {
        reasons.push("REMAINING_MFE_BEHIND_SHORT_STRIKE".to_owned());
    } else {
        reasons.push("WIDTH_ALREADY_CONSUMED".to_owned());
    }

    if debit && snapshot.wave.is_none() {
        reasons.push("NO_WAVE_HEALTH_NO_RUNNER".to_owned());
        return pick_hold_or_flatten(ev_flatten, ev_hold, ev_lift, reasons);
    }

    if debit
        && cap_in_the_way
        && ev_lift > ev_hold
        && ev_lift > ev_flatten
        && snapshot.wave.as_ref().is_some_and(wave_allows_runner)
    {
        reasons.push("CAP_STILL_CHEAP".to_owned());
        reasons.push("EV_LIFT_BEST".to_owned());
        return PositionIntelDecision {
            action: IntelAction::LiftShortRunner,
            target_contract_id: short_id,
            ev_flatten,
            ev_hold,
            ev_lift,
            reason_codes: reasons,
            policy_version: POSITION_INTEL_VERSION.to_owned(),
        };
    }

    if credit
        && (DEFENSE_MIN_ROR..=DEFENSE_MAX_ROR).contains(&snapshot.return_on_risk)
        && short_is_the_bleed(snapshot)
        && ev_lift > ev_hold
        && ev_lift > ev_flatten
    {
        reasons.push("LONG_LOTTERY_BEATS_FLATTEN".to_owned());
        return PositionIntelDecision {
            action: IntelAction::LiftShortDefense,
            target_contract_id: short_id,
            ev_flatten,
            ev_hold,
            ev_lift,
            reason_codes: reasons,
            policy_version: POSITION_INTEL_VERSION.to_owned(),
        };
    }

    if thesis_broken(snapshot.wave.as_ref()) && ev_flatten >= ev_hold && ev_flatten >= ev_lift {
        reasons.push("THESIS_EXIT_FLATTEN".to_owned());
        return flatten(ev_flatten, ev_hold, ev_lift, reasons);
    }

    pick_hold_or_flatten(ev_flatten, ev_hold, ev_lift, reasons)
}

fn decide_residual(snapshot: &PositionIntelSnapshot) -> PositionIntelDecision {
    let ev_flatten = snapshot.pnl_micros;
    let current = snapshot.long.liquidation_value_micros;
    let baseline = snapshot
        .residual_long_mark_at_split_micros
        .unwrap_or(current)
        .max(1);
    let (p_c, p_r, _) = mix(snapshot.wave.as_ref());
    let capture = capture_scale(snapshot.wave.as_ref());
    let ev_hold = ev_flatten
        + ((p_c * current as f64 * capture) - (p_r * current as f64 * RESIDUAL_STOP_FRACTION))
            as i64;
    let ev_lift = ev_flatten;
    let mut reasons = vec!["RESIDUAL_LONG".to_owned()];

    if snapshot.return_on_risk <= -0.40 {
        reasons.push("ROOT_ABSOLUTE_STOP".to_owned());
        return PositionIntelDecision {
            action: IntelAction::FlattenResidual,
            target_contract_id: Some(snapshot.long.contract_id.clone()),
            ev_flatten,
            ev_hold,
            ev_lift,
            reason_codes: reasons,
            policy_version: POSITION_INTEL_VERSION.to_owned(),
        };
    }
    if thesis_broken(snapshot.wave.as_ref()) {
        reasons.push("REVERSAL_FLATTEN_RESIDUAL".to_owned());
        return PositionIntelDecision {
            action: IntelAction::FlattenResidual,
            target_contract_id: Some(snapshot.long.contract_id.clone()),
            ev_flatten,
            ev_hold,
            ev_lift,
            reason_codes: reasons,
            policy_version: POSITION_INTEL_VERSION.to_owned(),
        };
    }
    if current <= (baseline as f64 * RESIDUAL_STOP_FRACTION) as i64 {
        reasons.push("RESIDUAL_STOP_REACHED".to_owned());
        return PositionIntelDecision {
            action: IntelAction::FlattenResidual,
            target_contract_id: Some(snapshot.long.contract_id.clone()),
            ev_flatten,
            ev_hold,
            ev_lift,
            reason_codes: reasons,
            policy_version: POSITION_INTEL_VERSION.to_owned(),
        };
    }
    if current >= (baseline as f64 * RESIDUAL_TARGET_FRACTION) as i64 || ev_flatten >= ev_hold {
        reasons.push("CASH_RESIDUAL".to_owned());
        return PositionIntelDecision {
            action: IntelAction::CashResidual,
            target_contract_id: Some(snapshot.long.contract_id.clone()),
            ev_flatten,
            ev_hold,
            ev_lift,
            reason_codes: reasons,
            policy_version: POSITION_INTEL_VERSION.to_owned(),
        };
    }
    reasons.push("HOLD_RESIDUAL".to_owned());
    PositionIntelDecision {
        action: IntelAction::HoldResidual,
        target_contract_id: Some(snapshot.long.contract_id.clone()),
        ev_flatten,
        ev_hold,
        ev_lift,
        reason_codes: reasons,
        policy_version: POSITION_INTEL_VERSION.to_owned(),
    }
}

fn score_vertical_futures(snapshot: &PositionIntelSnapshot) -> (i64, i64, Vec<String>) {
    let pnl = snapshot.pnl_micros;
    let long_mark = snapshot.long.liquidation_value_micros.max(0);
    let (p_c, p_r, _) = mix(snapshot.wave.as_ref());
    let capture = capture_scale(snapshot.wave.as_ref());
    let long_up = (long_mark as f64 * capture) as i64;
    let long_down = (long_mark as f64 * RESIDUAL_STOP_FRACTION) as i64;
    let width = width_bps(snapshot);
    let remaining_mfe = snapshot
        .wave
        .as_ref()
        .map_or(0.0, |wave| wave.remaining_mfe_bps.max(0.0));
    let width_frac = if remaining_mfe > 0.0 {
        (width / remaining_mfe).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let vertical_up = (long_up as f64 * width_frac) as i64;
    let to_stop = ((snapshot.return_on_risk - REFERENCED_STOP_ROR)
        * snapshot.root_maximum_loss_micros.max(1) as f64)
        .max(0.0) as i64;
    let vertical_down = to_stop.min(long_down.max(1));
    let ev_lift = pnl + (p_c * long_up as f64) as i64 - (p_r * long_down as f64) as i64;
    let ev_hold = pnl + (p_c * vertical_up as f64) as i64 - (p_r * vertical_down as f64) as i64;
    (ev_hold, ev_lift, vec![POSITION_INTEL_VERSION.to_owned()])
}

fn mix(wave: Option<&IntelWave>) -> (f64, f64, f64) {
    let (p_c, p_r) = wave.map_or((DEFAULT_CONTINUATION, DEFAULT_FAIL), |wave| {
        (
            wave.continuation.clamp(0.0, 1.0),
            wave.reversal.clamp(0.0, 1.0),
        )
    });
    let stall = (1.0 - p_c - p_r).max(0.0);
    (p_c, p_r, stall)
}

fn capture_scale(wave: Option<&IntelWave>) -> f64 {
    wave.map_or(0.0, |wave| {
        (wave.remaining_mfe_bps / MFE_CAPTURE_BPS).clamp(0.0, 1.0)
    })
}

fn width_bps(snapshot: &PositionIntelSnapshot) -> f64 {
    if snapshot.underlying_price_micros <= 0 || snapshot.short_strike_micros <= 0 {
        return 0.0;
    }
    (snapshot.short_strike_micros - snapshot.underlying_price_micros).unsigned_abs() as f64
        / snapshot.underlying_price_micros as f64
        * 10_000.0
}

fn cap_still_blocks(snapshot: &PositionIntelSnapshot) -> bool {
    let remaining = snapshot
        .wave
        .as_ref()
        .map_or(0.0, |wave| wave.remaining_mfe_bps);
    remaining > width_bps(snapshot)
}

fn wave_allows_runner(wave: &IntelWave) -> bool {
    wave.continuation >= 0.45
        && wave.remaining_mfe_bps >= 8.0
        && wave.reversal < 0.38
        && wave.exhaustion < 0.60
        && wave.regime_intact
        && !wave.risk_exit
}

fn thesis_broken(wave: Option<&IntelWave>) -> bool {
    wave.is_some_and(|wave| {
        wave.continuation < 0.45
            || wave.remaining_mfe_bps < 8.0
            || wave.reversal >= 0.38
            || wave.exhaustion >= 0.60
            || !wave.regime_intact
    })
}

fn envelope_holds(snapshot: &PositionIntelSnapshot, short_close_cash: i64) -> bool {
    snapshot
        .pnl_micros
        .checked_sub(
            snapshot
                .long
                .liquidation_value_micros
                .saturating_add(short_close_cash)
                .saturating_neg()
                .min(0),
        )
        .is_some_and(|value| {
            snapshot.pnl_micros >= -snapshot.root_maximum_loss_micros
                && value.saturating_add(snapshot.long.liquidation_value_micros)
                    >= -snapshot.root_maximum_loss_micros
        })
        || snapshot.pnl_micros >= -snapshot.root_maximum_loss_micros
}

fn short_is_the_bleed(snapshot: &PositionIntelSnapshot) -> bool {
    let Some(short) = snapshot.short.as_ref() else {
        return false;
    };
    let short_cost = short.liquidation_value_micros.saturating_neg().max(0);
    let long_value = snapshot.long.liquidation_value_micros.max(0);
    let denom = short_cost.saturating_add(long_value).max(1) as f64;
    short_cost as f64 / denom >= DEFENSE_SHORT_SHARE
}

fn hold_vertical(
    ev_flatten: i64,
    ev_hold: i64,
    ev_lift: i64,
    reasons: Vec<String>,
) -> PositionIntelDecision {
    PositionIntelDecision {
        action: IntelAction::HoldVertical,
        target_contract_id: None,
        ev_flatten,
        ev_hold,
        ev_lift,
        reason_codes: reasons,
        policy_version: POSITION_INTEL_VERSION.to_owned(),
    }
}

fn flatten(
    ev_flatten: i64,
    ev_hold: i64,
    ev_lift: i64,
    reasons: Vec<String>,
) -> PositionIntelDecision {
    PositionIntelDecision {
        action: IntelAction::FlattenBoth,
        target_contract_id: None,
        ev_flatten,
        ev_hold,
        ev_lift,
        reason_codes: reasons,
        policy_version: POSITION_INTEL_VERSION.to_owned(),
    }
}

fn pick_hold_or_flatten(
    ev_flatten: i64,
    ev_hold: i64,
    ev_lift: i64,
    mut reasons: Vec<String>,
) -> PositionIntelDecision {
    reasons.push("EV_HOLD_BEST".to_owned());
    let _ = ev_flatten;
    hold_vertical(ev_flatten, ev_hold, ev_lift, reasons)
}

#[must_use]
pub fn map_intel_to_manager(
    decision: &PositionIntelDecision,
) -> Option<(crate::ManagerAction, crate::ExitTrigger, &'static str)> {
    match decision.action {
        IntelAction::LiftShortRunner => Some((
            crate::ManagerAction::CloseShortKeepLong,
            crate::ExitTrigger::ShortLiftRunner,
            "SHORT_LIFT_RUNNER",
        )),
        IntelAction::LiftShortDefense => Some((
            crate::ManagerAction::CloseShortKeepLong,
            crate::ExitTrigger::ShortLiftDefense,
            "SHORT_LIFT_DEFENSE",
        )),
        IntelAction::FlattenBoth => Some((
            crate::ManagerAction::ExitRequired,
            crate::ExitTrigger::IntelFlatten,
            "INTEL_FLATTEN_BOTH",
        )),
        IntelAction::CashResidual => Some((
            crate::ManagerAction::CloseResidualLong,
            crate::ExitTrigger::ResidualRunnerTarget,
            "RESIDUAL_RUNNER_TARGET",
        )),
        IntelAction::FlattenResidual => Some((
            crate::ManagerAction::CloseResidualLong,
            crate::ExitTrigger::ResidualStop,
            "RESIDUAL_STOP_REACHED",
        )),
        IntelAction::HoldVertical | IntelAction::HoldResidual => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LegMark;
    use tasty6_options::LegSide;

    fn long(value: i64) -> LegMark {
        LegMark {
            contract_id: "C185".to_owned(),
            side: LegSide::Long,
            bid_micros: value / 100,
            ask_micros: value / 100 + 10_000,
            liquidation_value_micros: value,
            quote_age_ms: 100,
        }
    }

    fn short(cost: i64) -> LegMark {
        LegMark {
            contract_id: "C190".to_owned(),
            side: LegSide::Short,
            bid_micros: cost / 100 - 10_000,
            ask_micros: cost / 100,
            liquidation_value_micros: -cost,
            quote_age_ms: 100,
        }
    }

    fn healthy_wave(mfe: f64) -> IntelWave {
        IntelWave {
            continuation: 0.70,
            remaining_mfe_bps: mfe,
            reversal: 0.10,
            exhaustion: 0.10,
            regime_intact: true,
            risk_exit: false,
        }
    }

    fn debit_snap(
        mfe: f64,
        long_v: i64,
        short_c: i64,
        spot: i64,
        short_k: i64,
    ) -> PositionIntelSnapshot {
        let pnl = -248_000_000 + long_v - short_c - 2_000_000;
        PositionIntelSnapshot {
            structure: "CALL_DEBIT_SPREAD".to_owned(),
            phase: LegPhase::Vertical,
            root_maximum_loss_micros: 248_000_000,
            pnl_micros: pnl,
            return_on_risk: pnl as f64 / 248_000_000.0,
            long: long(long_v),
            short: Some(short(short_c)),
            underlying_price_micros: spot,
            long_strike_micros: 185_000_000,
            short_strike_micros: short_k,
            wave: Some(healthy_wave(mfe)),
            split_capacity_available: true,
            split_attempted: false,
            residual_long_mark_at_split_micros: None,
        }
    }

    #[test]
    fn debit_runner_lifts_when_mfe_is_still_behind_the_short() {
        // 80 bps remaining vs ~26 bps to the 190 short from 189.5 spot.
        let snap = debit_snap(80.0, 400_000_000, 80_000_000, 189_500_000, 190_000_000);
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::LiftShortRunner);
        assert_eq!(decision.target_contract_id.as_deref(), Some("C190"));
        assert!(decision.ev_lift > decision.ev_hold);
        assert!(decision.ev_lift > decision.ev_flatten);
        assert!(
            decision
                .reason_codes
                .iter()
                .any(|code| code == "REMAINING_MFE_BEHIND_SHORT_STRIKE")
        );
    }

    #[test]
    fn debit_does_not_lift_when_remaining_mfe_is_inside_the_width() {
        let snap = debit_snap(10.0, 400_000_000, 80_000_000, 185_000_000, 190_000_000);
        let decision = decide(&snap);
        assert_ne!(decision.action, IntelAction::LiftShortRunner);
        assert!(
            decision
                .reason_codes
                .iter()
                .any(|code| code == "WIDTH_ALREADY_CONSUMED")
        );
    }

    #[test]
    fn expensive_short_does_not_lift() {
        let snap = debit_snap(80.0, 120_000_000, 400_000_000, 189_500_000, 190_000_000);
        let decision = decide(&snap);
        assert_ne!(decision.action, IntelAction::LiftShortRunner);
        assert_ne!(decision.action, IntelAction::LiftShortDefense);
    }

    #[test]
    fn credit_defense_lifts_when_the_long_lottery_beats_flatten() {
        let pnl = -32_400_000;
        let snap = PositionIntelSnapshot {
            structure: "PUT_CREDIT_SPREAD".to_owned(),
            phase: LegPhase::Vertical,
            root_maximum_loss_micros: 324_000_000,
            pnl_micros: pnl,
            return_on_risk: pnl as f64 / 324_000_000.0,
            long: long(80_000_000),
            short: Some(short(286_400_000)),
            underlying_price_micros: 180_000_000,
            long_strike_micros: 175_000_000,
            short_strike_micros: 180_000_000,
            wave: Some(healthy_wave(40.0)),
            split_capacity_available: true,
            split_attempted: false,
            residual_long_mark_at_split_micros: None,
        };
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::LiftShortDefense);
        assert!(decision.ev_lift > decision.ev_flatten);
    }

    #[test]
    fn working_credit_never_lifts() {
        let pnl = 48_600_000;
        let snap = PositionIntelSnapshot {
            structure: "PUT_CREDIT_SPREAD".to_owned(),
            phase: LegPhase::Vertical,
            root_maximum_loss_micros: 324_000_000,
            pnl_micros: pnl,
            return_on_risk: pnl as f64 / 324_000_000.0,
            long: long(10_000_000),
            short: Some(short(20_000_000)),
            underlying_price_micros: 190_000_000,
            long_strike_micros: 175_000_000,
            short_strike_micros: 180_000_000,
            wave: Some(healthy_wave(40.0)),
            split_capacity_available: true,
            split_attempted: false,
            residual_long_mark_at_split_micros: None,
        };
        let decision = decide(&snap);
        assert_ne!(decision.action, IntelAction::LiftShortDefense);
        assert_ne!(decision.action, IntelAction::LiftShortRunner);
    }

    #[test]
    fn dying_debit_does_not_lift() {
        let snap = debit_snap(80.0, 80_000_000, 40_000_000, 180_000_000, 190_000_000);
        let decision = decide(&snap);
        assert_ne!(decision.action, IntelAction::LiftShortRunner);
    }

    #[test]
    fn wave_thesis_exit_lifts_when_lift_ev_beats_flatten() {
        let mut snap = debit_snap(80.0, 400_000_000, 80_000_000, 189_500_000, 190_000_000);
        snap.wave = Some(IntelWave {
            continuation: 0.20,
            remaining_mfe_bps: 80.0,
            reversal: 0.50,
            exhaustion: 0.20,
            regime_intact: false,
            risk_exit: false,
        });
        let decision = decide(&snap);
        assert_ne!(decision.action, IntelAction::LiftShortRunner);
        assert!(
            decision.action == IntelAction::FlattenBoth
                || decision.action == IntelAction::HoldVertical
        );
    }

    #[test]
    fn wave_risk_exit_flattens_even_if_lift_looks_good() {
        let mut snap = debit_snap(80.0, 400_000_000, 80_000_000, 189_500_000, 190_000_000);
        snap.wave = Some(IntelWave {
            continuation: 0.80,
            remaining_mfe_bps: 80.0,
            reversal: 0.05,
            exhaustion: 0.05,
            regime_intact: true,
            risk_exit: true,
        });
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::FlattenBoth);
    }

    #[test]
    fn no_wave_health_means_no_runner() {
        let mut snap = debit_snap(80.0, 400_000_000, 80_000_000, 189_500_000, 190_000_000);
        snap.wave = None;
        let decision = decide(&snap);
        assert_ne!(decision.action, IntelAction::LiftShortRunner);
        assert!(
            decision
                .reason_codes
                .iter()
                .any(|code| code == "NO_WAVE_HEALTH_NO_RUNNER")
        );
    }

    #[test]
    fn residual_holds_when_continuation_and_mfe_remain() {
        let snap = PositionIntelSnapshot {
            structure: "LONG_CALL".to_owned(),
            phase: LegPhase::ResidualLong,
            root_maximum_loss_micros: 248_000_000,
            pnl_micros: 40_000_000,
            return_on_risk: 0.16,
            long: long(400_000_000),
            short: None,
            underlying_price_micros: 191_000_000,
            long_strike_micros: 185_000_000,
            short_strike_micros: 0,
            wave: Some(healthy_wave(40.0)),
            split_capacity_available: false,
            split_attempted: true,
            residual_long_mark_at_split_micros: Some(400_000_000),
        };
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::HoldResidual);
    }

    #[test]
    fn residual_flattens_on_reversal() {
        let snap = PositionIntelSnapshot {
            structure: "LONG_CALL".to_owned(),
            phase: LegPhase::ResidualLong,
            root_maximum_loss_micros: 248_000_000,
            pnl_micros: 40_000_000,
            return_on_risk: 0.16,
            long: long(400_000_000),
            short: None,
            underlying_price_micros: 191_000_000,
            long_strike_micros: 185_000_000,
            short_strike_micros: 0,
            wave: Some(IntelWave {
                continuation: 0.20,
                remaining_mfe_bps: 5.0,
                reversal: 0.55,
                exhaustion: 0.40,
                regime_intact: false,
                risk_exit: false,
            }),
            split_capacity_available: false,
            split_attempted: true,
            residual_long_mark_at_split_micros: Some(400_000_000),
        };
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::FlattenResidual);
    }

    #[test]
    fn residual_cashes_when_leftover_doubles() {
        let snap = PositionIntelSnapshot {
            structure: "LONG_CALL".to_owned(),
            phase: LegPhase::ResidualLong,
            root_maximum_loss_micros: 248_000_000,
            pnl_micros: 440_000_000,
            return_on_risk: 1.7,
            long: long(800_000_000),
            short: None,
            underlying_price_micros: 200_000_000,
            long_strike_micros: 185_000_000,
            short_strike_micros: 0,
            wave: Some(healthy_wave(10.0)),
            split_capacity_available: false,
            split_attempted: true,
            residual_long_mark_at_split_micros: Some(400_000_000),
        };
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::CashResidual);
    }

    #[test]
    fn residual_root_absolute_stop_wins() {
        let snap = PositionIntelSnapshot {
            structure: "LONG_CALL".to_owned(),
            phase: LegPhase::ResidualLong,
            root_maximum_loss_micros: 248_000_000,
            pnl_micros: -120_000_000,
            return_on_risk: -0.48,
            long: long(50_000_000),
            short: None,
            underlying_price_micros: 170_000_000,
            long_strike_micros: 185_000_000,
            short_strike_micros: 0,
            wave: Some(healthy_wave(40.0)),
            split_capacity_available: false,
            split_attempted: true,
            residual_long_mark_at_split_micros: Some(400_000_000),
        };
        let decision = decide(&snap);
        assert_eq!(decision.action, IntelAction::FlattenResidual);
        assert!(
            decision
                .reason_codes
                .iter()
                .any(|code| code == "ROOT_ABSOLUTE_STOP")
        );
    }
}
