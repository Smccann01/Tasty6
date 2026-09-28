use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{ArmedTicketId, FireDecisionId, HotTriggerId, WaveId};

use crate::{ArmedTicket, FAST_WAVE_AUTHORITY, HotTrigger, HotTriggerAction};

pub const FIRE_POLICY_VERSION: &str = "FAST_WAVE_FIRE_V3_OPTION_CADENCE";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FireGatePolicy {
    pub quote_ttl_ms: i64,
    pub cached_veto_ttl_ms: i64,
    pub max_entry_age_ms: i64,
    pub max_entry_fraction: f64,
    pub minimum_remaining_seconds: f64,
}

impl Default for FireGatePolicy {
    fn default() -> Self {
        Self {
            // DXLink option quotes often land every few seconds. Two seconds treated a healthy
            // sparse quote as stale and held every fire. Eight seconds is still a last-look.
            quote_ttl_ms: 8_000,
            cached_veto_ttl_ms: 20_000,
            max_entry_age_ms: 30_000,
            max_entry_fraction: 0.20,
            minimum_remaining_seconds: 60.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedVeto {
    pub accepted: bool,
    pub data_healthy: bool,
    pub observed_at: DateTime<Utc>,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DynamicFireState {
    pub now: DateTime<Utc>,
    pub quote_observed_at: DateTime<Utc>,
    pub risk_open: bool,
    pub consider_recheck_passed: bool,
    pub already_fired_for_wave: bool,
    pub wave_id: WaveId,
    pub wave_started_at: DateTime<Utc>,
    pub predicted_total_seconds: f64,
    pub predicted_remaining_seconds: f64,
    pub remaining_move_bps: f64,
    pub processing_latency_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FireDisposition {
    FireSim,
    Hold,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FireDecision {
    pub fire_decision_id: FireDecisionId,
    pub hot_trigger_id: HotTriggerId,
    pub armed_ticket_id: ArmedTicketId,
    pub wave_id: WaveId,
    pub decided_at: DateTime<Utc>,
    pub disposition: FireDisposition,
    pub reason_codes: Vec<String>,
    pub decision_latency_ms: i64,
    pub policy_version: String,
    pub authority: String,
}

#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn decide_fire(
    trigger: &HotTrigger,
    ticket: &ArmedTicket,
    veto: &CachedVeto,
    dynamic: &DynamicFireState,
    policy: FireGatePolicy,
) -> FireDecision {
    let mut reasons = Vec::new();
    let _trigger_direction = trigger.action.direction();
    if trigger.action == HotTriggerAction::Hold {
        reasons.push("TRIGGER_HOLD".to_owned());
    }
    if trigger.symbol != ticket.candidate.symbol {
        reasons.push("TICKET_TRIGGER_MISMATCH".to_owned());
    }
    if dynamic.now < ticket.armed_at || dynamic.now > ticket.armed_until {
        reasons.push("TICKET_EXPIRED".to_owned());
    }
    let quote_age_ms = (dynamic.now - dynamic.quote_observed_at).num_milliseconds();
    if quote_age_ms < 0 || quote_age_ms > policy.quote_ttl_ms {
        reasons.push("QUOTE_STALE".to_owned());
    }
    let veto_age_ms = (dynamic.now - veto.observed_at).num_milliseconds();
    if veto_age_ms < 0 || veto_age_ms > policy.cached_veto_ttl_ms {
        reasons.push("TASTYCAST_VETO_STALE".to_owned());
    }
    if !veto.accepted || !veto.data_healthy {
        reasons.push("TASTYCAST_ABSTAIN_OR_DATA_FAIL".to_owned());
    }
    if !dynamic.risk_open {
        reasons.push("RISK_CLOSED".to_owned());
    }
    if !dynamic.consider_recheck_passed {
        reasons.push("CONSIDER_RECHECK_FAILED".to_owned());
    }
    if dynamic.already_fired_for_wave {
        reasons.push("WAVE_ALREADY_FIRED".to_owned());
    }
    let wave_age_ms = (dynamic.now - dynamic.wave_started_at).num_milliseconds();
    let fraction_limit_ms =
        (dynamic.predicted_total_seconds * policy.max_entry_fraction * 1_000.0) as i64;
    if wave_age_ms < 0 || wave_age_ms > policy.max_entry_age_ms.min(fraction_limit_ms) {
        reasons.push("LATE_WAVE_NO_TRADE".to_owned());
    }
    if dynamic.predicted_remaining_seconds < policy.minimum_remaining_seconds {
        reasons.push("REMAINING_TIME_INSUFFICIENT".to_owned());
    }
    let disposition = if reasons.is_empty() {
        reasons.push("ALL_FAST_FIRE_GATES_PASSED".to_owned());
        FireDisposition::FireSim
    } else {
        FireDisposition::Hold
    };
    FireDecision {
        fire_decision_id: FireDecisionId::derived(&format!(
            "{}|{}|{}|{}",
            trigger.hot_trigger_id,
            ticket.armed_ticket_id,
            dynamic.wave_id,
            dynamic.now.timestamp_millis()
        )),
        hot_trigger_id: trigger.hot_trigger_id,
        armed_ticket_id: ticket.armed_ticket_id,
        wave_id: dynamic.wave_id,
        decided_at: dynamic.now,
        disposition,
        reason_codes: reasons,
        decision_latency_ms: dynamic.processing_latency_ms.max(0),
        policy_version: FIRE_POLICY_VERSION.to_owned(),
        authority: FAST_WAVE_AUTHORITY.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ConsiderSnapshot, ContractLegRef, HotTriggerAction, MagazineFreshnessPolicy,
        StagedCandidate, arm_candidate,
    };
    use crate::{Direction, RemainingExcursionCurve};
    use chrono::TimeZone;
    use tasty6_core::{
        ConfigHash, GateDecisionId, MagazineGenerationId, SnapshotId, SpreadEvaluationId,
    };

    fn fixture(now: DateTime<Utc>) -> (HotTrigger, ArmedTicket, CachedVeto, DynamicFireState) {
        let snapshot_id = SnapshotId::derived("snapshot");
        let staged = StagedCandidate::new(
            MagazineGenerationId::derived("generation"),
            SpreadEvaluationId::derived("evaluation"),
            snapshot_id,
            "SPY".to_owned(),
            Direction::Up,
            "BULL_CALL_DEBIT".to_owned(),
            vec![ContractLegRef {
                contract_key: "SPY-C-500".to_owned(),
                quantity: 1,
                bid_micros: 100,
                ask_micros: 110,
                quote_observed_at: now,
                greeks_observed_at: now,
            }],
            100_000,
            1.0,
            5.0,
            RemainingExcursionCurve::linear(20.0, 120.0),
            true,
            ConsiderSnapshot {
                gate_decision_id: GateDecisionId::derived("gate"),
                passed: true,
                reason_codes: vec![],
                evaluated_at: now,
                policy_version: "v1".to_owned(),
                config_hash: ConfigHash("hash".to_owned()),
            },
            now,
        );
        let crate::ArmResult::Armed(ticket) =
            arm_candidate(staged, now, MagazineFreshnessPolicy::default())
        else {
            panic!()
        };
        let trigger = HotTrigger {
            hot_trigger_id: HotTriggerId::derived("trigger"),
            source_snapshot_id: snapshot_id,
            symbol: "SPY".to_owned(),
            observed_at: now,
            ignition_at: now - chrono::Duration::seconds(1),
            action: HotTriggerAction::FireUp,
            score: 2.0,
            persistence_ms: 1_000,
            reason_codes: vec![],
            trigger_version: "v1".to_owned(),
            authority: FAST_WAVE_AUTHORITY.to_owned(),
        };
        let veto = CachedVeto {
            accepted: true,
            data_healthy: true,
            observed_at: now,
            reason_codes: vec![],
        };
        let dynamic = DynamicFireState {
            now,
            quote_observed_at: now,
            risk_open: true,
            consider_recheck_passed: true,
            already_fired_for_wave: false,
            wave_id: WaveId::derived("wave"),
            wave_started_at: now - chrono::Duration::seconds(3),
            predicted_total_seconds: 120.0,
            predicted_remaining_seconds: 117.0,
            remaining_move_bps: 12.0,
            processing_latency_ms: 0,
        };
        (trigger, ticket, veto, dynamic)
    }

    #[test]
    fn all_gates_green_fires_sim() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let (trigger, ticket, veto, dynamic) = fixture(now);
        let decision = decide_fire(
            &trigger,
            &ticket,
            &veto,
            &dynamic,
            FireGatePolicy::default(),
        );
        assert_eq!(decision.disposition, FireDisposition::FireSim);
        assert_eq!(decision.decision_latency_ms, 0);
    }

    #[test]
    fn leftover_directional_move_does_not_have_to_cover_full_breakeven() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let (trigger, mut ticket, veto, mut dynamic) = fixture(now);
        ticket.candidate.remaining_move_required_bps = 25.0;
        dynamic.remaining_move_bps = 0.0;
        let decision = decide_fire(
            &trigger,
            &ticket,
            &veto,
            &dynamic,
            FireGatePolicy::default(),
        );
        assert_eq!(decision.disposition, FireDisposition::FireSim);
        assert!(
            !decision
                .reason_codes
                .iter()
                .any(|reason| reason == "REMAINING_EXCURSION_INSUFFICIENT")
        );
    }

    #[test]
    fn an_option_quote_a_few_seconds_old_still_passes_last_look() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let (trigger, ticket, veto, mut dynamic) = fixture(now);
        dynamic.quote_observed_at = now - chrono::Duration::seconds(5);
        let decision = decide_fire(
            &trigger,
            &ticket,
            &veto,
            &dynamic,
            FireGatePolicy::default(),
        );
        assert_eq!(decision.disposition, FireDisposition::FireSim);
        assert!(
            !decision
                .reason_codes
                .iter()
                .any(|reason| reason == "QUOTE_STALE")
        );
    }

    #[test]
    fn stale_veto_and_late_wave_fail_closed() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let (trigger, ticket, mut veto, mut dynamic) = fixture(now);
        veto.observed_at = now - chrono::Duration::seconds(21);
        dynamic.wave_started_at = now - chrono::Duration::seconds(30);
        let decision = decide_fire(
            &trigger,
            &ticket,
            &veto,
            &dynamic,
            FireGatePolicy::default(),
        );
        assert_eq!(decision.disposition, FireDisposition::Hold);
        assert!(
            decision
                .reason_codes
                .iter()
                .any(|reason| reason == "TASTYCAST_VETO_STALE")
        );
        assert!(
            decision
                .reason_codes
                .iter()
                .any(|reason| reason == "LATE_WAVE_NO_TRADE")
        );
    }
}
