use crate::{FailureAttribution, FailureAttributionRecord, WaveOutcome};
use std::collections::BTreeSet;
use tasty6_core::AttackCandidateId;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum FailureSignal {
    LateEntry,
    BadContract,
    EarlyExit,
    LateExit,
    LiquidityRejected,
    InsufficientRemainingEdge,
    SpreadConsumedEdge,
    SlippageConsumedEdge,
    CommissionConsumedEdge,
    IvCollapse,
    ReversalTooFast,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FailureEvidence {
    pub direction_correct: bool,
    pub traded: bool,
    pub profitable_after_cost: bool,
    pub signals: BTreeSet<FailureSignal>,
}

/// Produces one stable primary attribution. The priority is detector, direction, opportunity,
/// execution costs, then entry/contract/exit quality.
#[must_use]
pub fn attribute_failure(wave: &WaveOutcome, evidence: &FailureEvidence) -> FailureAttribution {
    if wave.false_ignition {
        FailureAttribution::FalseIgnition
    } else if !evidence.direction_correct {
        FailureAttribution::WrongDirection
    } else if evidence.signals.contains(&FailureSignal::LiquidityRejected) {
        FailureAttribution::LiquidityReject
    } else if evidence
        .signals
        .contains(&FailureSignal::InsufficientRemainingEdge)
    {
        FailureAttribution::InsufficientRemainingEdge
    } else if evidence
        .signals
        .contains(&FailureSignal::SpreadConsumedEdge)
    {
        FailureAttribution::SpreadConsumedEdge
    } else if evidence
        .signals
        .contains(&FailureSignal::SlippageConsumedEdge)
    {
        FailureAttribution::SlippageConsumedEdge
    } else if evidence
        .signals
        .contains(&FailureSignal::CommissionConsumedEdge)
    {
        FailureAttribution::CommissionConsumedEdge
    } else if evidence.signals.contains(&FailureSignal::IvCollapse) {
        FailureAttribution::IvCollapse
    } else if evidence.signals.contains(&FailureSignal::ReversalTooFast) {
        FailureAttribution::ReversalTooFast
    } else if evidence.signals.contains(&FailureSignal::LateEntry) {
        FailureAttribution::GoodWaveLateEntry
    } else if evidence.signals.contains(&FailureSignal::BadContract) {
        FailureAttribution::GoodWaveBadContract
    } else if evidence.signals.contains(&FailureSignal::EarlyExit) {
        FailureAttribution::GoodWaveEarlyExit
    } else if evidence.signals.contains(&FailureSignal::LateExit) {
        FailureAttribution::GoodWaveLateExit
    } else if evidence.traded && evidence.profitable_after_cost {
        FailureAttribution::GoodWaveGoodTrade
    } else if !wave.underlying_capture_possible {
        FailureAttribution::CorrectDirectionInsufficientExcursion
    } else {
        FailureAttribution::InsufficientRemainingEdge
    }
}

/// Produces lineage-complete research evidence around the stable primary attribution.
#[must_use]
pub fn attribute_failure_record(
    wave: &WaveOutcome,
    candidate_id: Option<AttackCandidateId>,
    evidence: &FailureEvidence,
    attribution_version: impl Into<String>,
) -> FailureAttributionRecord {
    let attribution = attribute_failure(wave, evidence);
    FailureAttributionRecord {
        wave_id: wave.wave_id,
        candidate_id,
        reason_codes: vec![format!("{attribution:?}").to_ascii_uppercase()],
        attribution,
        attribution_version: attribution_version.into(),
    }
}
