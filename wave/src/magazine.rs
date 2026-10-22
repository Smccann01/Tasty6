use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{
    ArmedTicketId, ConfigHash, GateDecisionId, MagazineGenerationId, SnapshotId,
    SpreadEvaluationId, StagedCandidateId,
};

use crate::{Direction, FAST_WAVE_AUTHORITY, RemainingExcursionCurve};

pub const MAGAZINE_POLICY_VERSION: &str = "FAST_WAVE_MAGAZINE_V3";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CandidateLifecycleState {
    Staged,
    Armed,
    Blocked,
    Fired,
    Expired,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ContractLegRef {
    pub contract_key: String,
    pub quantity: i32,
    pub bid_micros: i64,
    pub ask_micros: i64,
    pub quote_observed_at: DateTime<Utc>,
    pub greeks_observed_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConsiderSnapshot {
    pub gate_decision_id: GateDecisionId,
    pub passed: bool,
    pub reason_codes: Vec<String>,
    pub evaluated_at: DateTime<Utc>,
    pub policy_version: String,
    pub config_hash: ConfigHash,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StagedCandidate {
    pub staged_candidate_id: StagedCandidateId,
    pub generation_id: MagazineGenerationId,
    pub source_evaluation_id: SpreadEvaluationId,
    pub source_snapshot_id: SnapshotId,
    pub symbol: String,
    pub direction: Direction,
    pub structure: String,
    pub legs: Vec<ContractLegRef>,
    pub max_loss_micros: i64,
    pub expected_net_edge: f64,
    pub remaining_move_required_bps: f64,
    pub remaining_excursion: RemainingExcursionCurve,
    pub cached_veto_accepted: bool,
    pub consider: ConsiderSnapshot,
    pub staged_at: DateTime<Utc>,
    pub policy_version: String,
    pub authority: String,
}

impl StagedCandidate {
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        generation_id: MagazineGenerationId,
        source_evaluation_id: SpreadEvaluationId,
        source_snapshot_id: SnapshotId,
        symbol: String,
        direction: Direction,
        structure: String,
        legs: Vec<ContractLegRef>,
        max_loss_micros: i64,
        expected_net_edge: f64,
        remaining_move_required_bps: f64,
        remaining_excursion: RemainingExcursionCurve,
        cached_veto_accepted: bool,
        consider: ConsiderSnapshot,
        staged_at: DateTime<Utc>,
    ) -> Self {
        let key =
            format!("{generation_id}|{source_evaluation_id}|{symbol}|{direction:?}|{structure}");
        Self {
            staged_candidate_id: StagedCandidateId::derived(&key),
            generation_id,
            source_evaluation_id,
            source_snapshot_id,
            symbol,
            direction,
            structure,
            legs,
            max_loss_micros,
            expected_net_edge,
            remaining_move_required_bps,
            remaining_excursion,
            cached_veto_accepted,
            consider,
            staged_at,
            policy_version: MAGAZINE_POLICY_VERSION.to_owned(),
            authority: FAST_WAVE_AUTHORITY.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MagazineFreshnessPolicy {
    pub quote_ttl_ms: i64,
    pub ticket_ttl_ms: i64,
    pub consider_ttl_ms: i64,
    pub greeks_ttl_ms: i64,
}

impl Default for MagazineFreshnessPolicy {
    fn default() -> Self {
        Self {
            // DXLink option quotes often land every few seconds, not every 250ms. Fifteen seconds
            // keeps a warm ticket usable across that cadence. Fire last-look is eight seconds.
            quote_ttl_ms: 15_000,
            ticket_ttl_ms: 15_000,
            consider_ttl_ms: 15_000,
            // DXLink publishes authoritative option Greeks roughly every five minutes. Tickets
            // still require a two-second fire last-look quote; this cadence buffer avoids treating
            // a healthy sparse-Greek stream as a dead feed.
            greeks_ttl_ms: 330_000,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ArmBlockReason {
    DirectionMissing,
    EmptyLegs,
    ConsiderRejected,
    CachedVetoClosed,
    RemainingExcursionInvalid,
    FutureTimestamp,
    QuoteStale,
    GreeksStale,
    ConsiderStale,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArmedTicket {
    pub armed_ticket_id: ArmedTicketId,
    pub candidate: StagedCandidate,
    pub armed_at: DateTime<Utc>,
    pub armed_until: DateTime<Utc>,
    pub state: CandidateLifecycleState,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockedCandidate {
    pub candidate: StagedCandidate,
    pub blocked_at: DateTime<Utc>,
    pub reasons: Vec<ArmBlockReason>,
    pub state: CandidateLifecycleState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StagedCandidateRecord {
    pub candidate: StagedCandidate,
    pub evaluated_at: DateTime<Utc>,
    pub reasons: Vec<ArmBlockReason>,
    pub state: CandidateLifecycleState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ArmResult {
    Armed(ArmedTicket),
    Staged(StagedCandidateRecord),
    Blocked(BlockedCandidate),
}

#[must_use]
pub fn arm_candidate(
    candidate: StagedCandidate,
    now: DateTime<Utc>,
    policy: MagazineFreshnessPolicy,
) -> ArmResult {
    let mut reasons = Vec::new();
    if candidate.direction == Direction::None && !range_structure(&candidate.structure) {
        reasons.push(ArmBlockReason::DirectionMissing);
    }
    if candidate.legs.is_empty() {
        reasons.push(ArmBlockReason::EmptyLegs);
    }
    if !candidate.consider.passed {
        reasons.push(ArmBlockReason::ConsiderRejected);
    }
    if !candidate.cached_veto_accepted {
        reasons.push(ArmBlockReason::CachedVetoClosed);
    }
    if !candidate.remaining_excursion.is_valid() {
        reasons.push(ArmBlockReason::RemainingExcursionInvalid);
    }
    if candidate.consider.evaluated_at > now
        || candidate
            .legs
            .iter()
            .any(|leg| leg.quote_observed_at > now || leg.greeks_observed_at > now)
    {
        reasons.push(ArmBlockReason::FutureTimestamp);
    }
    if candidate
        .legs
        .iter()
        .any(|leg| (now - leg.quote_observed_at).num_milliseconds() > policy.quote_ttl_ms)
    {
        reasons.push(ArmBlockReason::QuoteStale);
    }
    if candidate
        .legs
        .iter()
        .any(|leg| (now - leg.greeks_observed_at).num_milliseconds() > policy.greeks_ttl_ms)
    {
        reasons.push(ArmBlockReason::GreeksStale);
    }
    if (now - candidate.consider.evaluated_at).num_milliseconds() > policy.consider_ttl_ms {
        reasons.push(ArmBlockReason::ConsiderStale);
    }
    if !reasons.is_empty() {
        let only_refreshable = reasons.iter().all(|reason| {
            matches!(
                reason,
                ArmBlockReason::QuoteStale
                    | ArmBlockReason::GreeksStale
                    | ArmBlockReason::ConsiderStale
            )
        });
        if only_refreshable {
            return ArmResult::Staged(StagedCandidateRecord {
                candidate,
                evaluated_at: now,
                reasons,
                state: CandidateLifecycleState::Staged,
            });
        }
        return ArmResult::Blocked(BlockedCandidate {
            candidate,
            blocked_at: now,
            reasons,
            state: CandidateLifecycleState::Blocked,
        });
    }
    let armed_ticket_id = ArmedTicketId::derived(&format!(
        "{}|{}|{}",
        candidate.staged_candidate_id,
        candidate.generation_id,
        now.timestamp_millis()
    ));
    ArmResult::Armed(ArmedTicket {
        armed_ticket_id,
        candidate,
        armed_at: now,
        armed_until: now + chrono::Duration::milliseconds(policy.ticket_ttl_ms),
        state: CandidateLifecycleState::Armed,
        authority: FAST_WAVE_AUTHORITY.to_owned(),
    })
}

fn range_structure(structure: &str) -> bool {
    matches!(
        structure,
        "IRON_CONDOR"
            | "IRON_BUTTERFLY"
            | "CALL_BUTTERFLY"
            | "PUT_BUTTERFLY"
            | "CALL_CALENDAR_DEBIT"
            | "PUT_CALENDAR_DEBIT"
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MagazineSnapshot {
    pub generation_id: MagazineGenerationId,
    pub built_at: DateTime<Utc>,
    pub published_at: DateTime<Utc>,
    pub tickets: Vec<ArmedTicket>,
    pub staged: Vec<StagedCandidateRecord>,
    pub blocked: Vec<BlockedCandidate>,
    pub policy_version: String,
    pub authority: String,
}

impl MagazineSnapshot {
    #[must_use]
    pub fn ticket(
        &self,
        symbol: &str,
        direction: Direction,
        now: DateTime<Utc>,
    ) -> Option<&ArmedTicket> {
        self.tickets.iter().find(|ticket| {
            ticket.candidate.symbol == symbol
                && ticket.candidate.direction == direction
                && ticket.armed_at <= now
                && now <= ticket.armed_until
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn candidate(now: DateTime<Utc>) -> StagedCandidate {
        StagedCandidate::new(
            MagazineGenerationId::derived("generation"),
            SpreadEvaluationId::derived("evaluation"),
            SnapshotId::derived("snapshot"),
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
            1.5,
            8.0,
            RemainingExcursionCurve::linear(25.0, 120.0),
            true,
            ConsiderSnapshot {
                gate_decision_id: GateDecisionId::derived("gate"),
                passed: true,
                reason_codes: vec!["CONSIDER_GREEN".to_owned()],
                evaluated_at: now,
                policy_version: "CONSIDER_V1".to_owned(),
                config_hash: ConfigHash("config".to_owned()),
            },
            now,
        )
    }

    #[test]
    fn fresh_green_candidate_arms_with_bounded_ttl() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let result = arm_candidate(candidate(now), now, MagazineFreshnessPolicy::default());
        let ArmResult::Armed(ticket) = result else {
            panic!("candidate must arm")
        };
        assert_eq!((ticket.armed_until - now).num_milliseconds(), 15_000);
    }

    #[test]
    fn quote_inside_option_cadence_still_arms() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut within_cadence = candidate(now);
        within_cadence.legs[0].quote_observed_at = now - chrono::Duration::milliseconds(8_000);
        assert!(matches!(
            arm_candidate(within_cadence, now, MagazineFreshnessPolicy::default()),
            ArmResult::Armed(_)
        ));
    }

    #[test]
    fn stale_quote_returns_to_staged_instead_of_reusing_optimistically() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut stale = candidate(now);
        stale.legs[0].quote_observed_at = now - chrono::Duration::milliseconds(15_001);
        let ArmResult::Staged(staged) =
            arm_candidate(stale, now, MagazineFreshnessPolicy::default())
        else {
            panic!("stale candidate must remain staged")
        };
        assert!(staged.reasons.contains(&ArmBlockReason::QuoteStale));
    }

    #[test]
    fn provider_cadence_greeks_arm_but_older_evidence_stages() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut within_cadence = candidate(now);
        within_cadence.legs[0].greeks_observed_at = now - chrono::Duration::milliseconds(301_000);
        assert!(matches!(
            arm_candidate(within_cadence, now, MagazineFreshnessPolicy::default()),
            ArmResult::Armed(_)
        ));

        let mut stale = candidate(now);
        stale.legs[0].greeks_observed_at = now - chrono::Duration::milliseconds(330_001);
        let ArmResult::Staged(staged) =
            arm_candidate(stale, now, MagazineFreshnessPolicy::default())
        else {
            panic!("Greeks older than the provider cadence buffer must stage")
        };
        assert!(staged.reasons.contains(&ArmBlockReason::GreeksStale));
    }

    #[test]
    fn closed_cached_veto_keeps_a_complete_candidate_blocked() {
        let now = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut blocked = candidate(now);
        blocked.cached_veto_accepted = false;
        let ArmResult::Blocked(blocked) =
            arm_candidate(blocked, now, MagazineFreshnessPolicy::default())
        else {
            panic!("closed veto must never arm")
        };
        assert_eq!(blocked.reasons, vec![ArmBlockReason::CachedVetoClosed]);
    }
}
