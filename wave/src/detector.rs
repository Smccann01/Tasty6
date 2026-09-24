use crate::{
    ActionScore, ActionState, Direction, MarketCondition, WAVE_AUTHORITY, WaveObservation,
    WaveSignals, WaveState,
};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use tasty6_core::{ConfigHash, SnapshotId, WaveId};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct WaveDetectorPolicy {
    pub confirmation_ticks: u32,
    pub ignition_action_score: f64,
    pub minimum_directional_strength: f64,
    pub expansion_threshold: f64,
    pub continuation_threshold: f64,
    pub exhaustion_threshold: f64,
    pub reversal_threshold: f64,
    pub detector_version: String,
}

impl Default for WaveDetectorPolicy {
    fn default() -> Self {
        Self {
            confirmation_ticks: 2,
            ignition_action_score: 70.0,
            minimum_directional_strength: 0.35,
            expansion_threshold: 0.60,
            continuation_threshold: 0.55,
            exhaustion_threshold: 0.65,
            reversal_threshold: 0.70,
            detector_version: "WAVE_STATE_DETECTOR_V1".to_owned(),
        }
    }
}

#[derive(Clone, Debug)]
struct SymbolState {
    state: WaveState,
    wave_id: Option<WaveId>,
    wave_started_at: Option<DateTime<Utc>>,
    original_direction: Direction,
    state_age_ticks: u32,
    pending_state: Option<WaveState>,
    pending_ticks: u32,
    last_observed_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
pub struct WaveStateDetector {
    policy: WaveDetectorPolicy,
    symbols: BTreeMap<String, SymbolState>,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum WaveDetectorError {
    #[error("wave detector policy is invalid")]
    InvalidPolicy,
    #[error("wave signal contains a non-finite value")]
    NonFiniteSignal,
    #[error("wave signal is outside its frozen range")]
    SignalOutOfRange,
    #[error("action evidence is malformed or exceeds Wave Trader authority")]
    InvalidActionEvidence,
    #[error("action score and wave evidence do not identify the same symbol")]
    SymbolMismatch,
    #[error("wave observations must be chronological per symbol")]
    BackwardTime,
}

impl WaveStateDetector {
    /// Creates a deterministic state engine with transition hysteresis.
    ///
    /// # Errors
    ///
    /// Rejects policies whose thresholds cannot define a stable state machine.
    pub fn new(policy: WaveDetectorPolicy) -> Result<Self, WaveDetectorError> {
        if policy.confirmation_ticks == 0
            || !(0.0..=100.0).contains(&policy.ignition_action_score)
            || ![
                policy.minimum_directional_strength,
                policy.expansion_threshold,
                policy.continuation_threshold,
                policy.exhaustion_threshold,
                policy.reversal_threshold,
            ]
            .into_iter()
            .all(|value| (0.0..=1.0).contains(&value))
            || policy.detector_version.trim().is_empty()
        {
            return Err(WaveDetectorError::InvalidPolicy);
        }
        Ok(Self {
            policy,
            symbols: BTreeMap::new(),
        })
    }

    /// Applies one causal evidence frame. A transition is published only after persistence.
    ///
    /// # Errors
    ///
    /// Rejects backward time and malformed signals.
    #[allow(clippy::too_many_lines)]
    pub fn observe(
        &mut self,
        action: &ActionScore,
        signals: &WaveSignals,
        source_snapshot_id: SnapshotId,
        config_hash: &ConfigHash,
    ) -> Result<WaveObservation, WaveDetectorError> {
        if action.symbol.trim().is_empty()
            || action.authority != WAVE_AUTHORITY
            || !(0.0..=100.0).contains(&action.score)
            || !(0.0..=100.0).contains(&action.liquidity_score)
            || action.scoring_version.trim().is_empty()
            || config_hash.0.trim().is_empty()
        {
            return Err(WaveDetectorError::InvalidActionEvidence);
        }
        if ![
            signals.directional_strength,
            signals.expansion_score,
            signals.flow_persistence,
            signals.exhaustion_score,
            signals.reversal_score,
            signals.volatility_compression_release,
        ]
        .into_iter()
        .all(f64::is_finite)
        {
            return Err(WaveDetectorError::NonFiniteSignal);
        }
        if !(-1.0..=1.0).contains(&signals.directional_strength)
            || ![
                signals.expansion_score,
                signals.flow_persistence,
                signals.exhaustion_score,
                signals.reversal_score,
                signals.volatility_compression_release,
            ]
            .into_iter()
            .all(|value| (0.0..=1.0).contains(&value))
        {
            return Err(WaveDetectorError::SignalOutOfRange);
        }
        let symbol = action.symbol.to_ascii_uppercase();
        let record = self
            .symbols
            .entry(symbol.clone())
            .or_insert_with(|| SymbolState {
                state: WaveState::Dormant,
                wave_id: None,
                wave_started_at: None,
                original_direction: Direction::None,
                state_age_ticks: 0,
                pending_state: None,
                pending_ticks: 0,
                last_observed_at: action.observed_at,
            });
        if action.observed_at < record.last_observed_at {
            return Err(WaveDetectorError::BackwardTime);
        }
        if record.state == WaveState::Terminated {
            *record = SymbolState {
                state: WaveState::Dormant,
                wave_id: None,
                wave_started_at: None,
                original_direction: Direction::None,
                state_age_ticks: 0,
                pending_state: None,
                pending_ticks: 0,
                last_observed_at: action.observed_at,
            };
        }
        let desired = desired_state(record, action, signals, &self.policy);
        let mut transitioned = false;
        if desired == record.state {
            record.pending_state = None;
            record.pending_ticks = 0;
            record.state_age_ticks = record.state_age_ticks.saturating_add(1);
        } else {
            if record.pending_state == Some(desired) {
                record.pending_ticks = record.pending_ticks.saturating_add(1);
            } else {
                record.pending_state = Some(desired);
                record.pending_ticks = 1;
            }
            if record.pending_ticks >= self.policy.confirmation_ticks {
                record.state = desired;
                record.state_age_ticks = 1;
                record.pending_state = None;
                record.pending_ticks = 0;
                transitioned = true;
            }
        }
        if transitioned
            && matches!(
                record.state,
                WaveState::IgnitionUp | WaveState::IgnitionDown
            )
        {
            let direction = record.state.direction();
            record.wave_started_at = Some(action.observed_at);
            record.original_direction = direction;
            record.wave_id = Some(WaveId::derived(&format!(
                "wave/{symbol}/{direction:?}/{}/{}/{}/{}",
                action.observed_at, source_snapshot_id, self.policy.detector_version, config_hash.0
            )));
        }
        record.last_observed_at = action.observed_at;
        let condition = condition_for(record.state, signals.volatility_compression_release);
        let mut reason_codes = vec![state_reason(record.state).to_owned()];
        if record.pending_state.is_some() {
            reason_codes.push("TRANSITION_AWAITING_HYSTERESIS".to_owned());
        }
        if transitioned {
            reason_codes.push("STATE_TRANSITION_CONFIRMED".to_owned());
        }
        Ok(WaveObservation {
            wave_id: record.wave_id,
            symbol,
            observed_at: action.observed_at,
            wave_started_at: record.wave_started_at,
            state: record.state,
            direction: record.state.direction(),
            condition,
            state_age_ticks: record.state_age_ticks,
            reason_codes,
            detector_version: self.policy.detector_version.clone(),
            config_hash: config_hash.clone(),
            source_snapshot_id,
            authority: WAVE_AUTHORITY.to_owned(),
        })
    }
}

fn desired_state(
    record: &SymbolState,
    action: &ActionScore,
    signals: &WaveSignals,
    policy: &WaveDetectorPolicy,
) -> WaveState {
    let signal_direction = if signals.directional_strength >= policy.minimum_directional_strength {
        Direction::Up
    } else if signals.directional_strength <= -policy.minimum_directional_strength {
        Direction::Down
    } else {
        Direction::None
    };
    if matches!(record.state, WaveState::Dormant | WaveState::Chop) {
        if action.score >= policy.ignition_action_score
            && action.state == ActionState::Surging
            && signal_direction != Direction::None
            && action.direction_bias == signal_direction
        {
            return directional_state(signal_direction, WaveStateFamily::Ignition);
        }
        return if action.state == ActionState::Building && action.direction_bias == Direction::None
        {
            WaveState::Chop
        } else {
            WaveState::Dormant
        };
    }
    if signals.reversal_score >= policy.reversal_threshold
        && signal_direction == record.original_direction.opposite()
    {
        return directional_state(signal_direction, WaveStateFamily::Reversal);
    }
    if signals.exhaustion_score >= policy.exhaustion_threshold {
        return directional_state(record.original_direction, WaveStateFamily::Exhaustion);
    }
    if matches!(
        record.state,
        WaveState::ReversalUp | WaveState::ReversalDown
    ) && (action.state == ActionState::Quiet || signals.flow_persistence < 0.25)
    {
        return WaveState::Terminated;
    }
    if matches!(
        record.state,
        WaveState::ExhaustionUp | WaveState::ExhaustionDown
    ) && action.state == ActionState::Quiet
        && signals.flow_persistence < 0.25
    {
        return WaveState::Terminated;
    }
    if signals.expansion_score >= policy.expansion_threshold
        && matches!(
            record.state,
            WaveState::IgnitionUp | WaveState::IgnitionDown
        )
    {
        return directional_state(record.original_direction, WaveStateFamily::Expansion);
    }
    if signals.flow_persistence >= policy.continuation_threshold
        && matches!(
            record.state,
            WaveState::ExpansionUp | WaveState::ExpansionDown
        )
    {
        return directional_state(record.original_direction, WaveStateFamily::Continuation);
    }
    record.state
}

#[derive(Clone, Copy)]
enum WaveStateFamily {
    Ignition,
    Expansion,
    Continuation,
    Exhaustion,
    Reversal,
}

const fn directional_state(direction: Direction, family: WaveStateFamily) -> WaveState {
    match (direction, family) {
        (Direction::Up, WaveStateFamily::Ignition) => WaveState::IgnitionUp,
        (Direction::Down, WaveStateFamily::Ignition) => WaveState::IgnitionDown,
        (Direction::Up, WaveStateFamily::Expansion) => WaveState::ExpansionUp,
        (Direction::Down, WaveStateFamily::Expansion) => WaveState::ExpansionDown,
        (Direction::Up, WaveStateFamily::Continuation) => WaveState::ContinuationUp,
        (Direction::Down, WaveStateFamily::Continuation) => WaveState::ContinuationDown,
        (Direction::Up, WaveStateFamily::Exhaustion) => WaveState::ExhaustionUp,
        (Direction::Down, WaveStateFamily::Exhaustion) => WaveState::ExhaustionDown,
        (Direction::Up, WaveStateFamily::Reversal) => WaveState::ReversalUp,
        (Direction::Down, WaveStateFamily::Reversal) => WaveState::ReversalDown,
        (Direction::None, _) => WaveState::Chop,
    }
}

const fn condition_for(state: WaveState, squeeze: f64) -> MarketCondition {
    match state {
        WaveState::IgnitionUp | WaveState::IgnitionDown => MarketCondition::Ignition,
        WaveState::ExpansionUp | WaveState::ExpansionDown if squeeze >= 0.6 => {
            MarketCondition::SqueezeExpansion
        }
        WaveState::ExpansionUp | WaveState::ExpansionDown => MarketCondition::BreakoutExpansion,
        WaveState::ContinuationUp | WaveState::ContinuationDown => {
            MarketCondition::MomentumContinuation
        }
        WaveState::ExhaustionUp
        | WaveState::ExhaustionDown
        | WaveState::ReversalUp
        | WaveState::ReversalDown => MarketCondition::ExhaustionReversal,
        WaveState::Dormant | WaveState::Chop | WaveState::Terminated => MarketCondition::ChopNoEdge,
    }
}

const fn state_reason(state: WaveState) -> &'static str {
    match state {
        WaveState::Dormant => "WAVE_DORMANT",
        WaveState::IgnitionUp | WaveState::IgnitionDown => "WAVE_IGNITION",
        WaveState::ExpansionUp | WaveState::ExpansionDown => "WAVE_EXPANSION",
        WaveState::ContinuationUp | WaveState::ContinuationDown => "WAVE_CONTINUATION",
        WaveState::ExhaustionUp | WaveState::ExhaustionDown => "WAVE_EXHAUSTION",
        WaveState::ReversalUp | WaveState::ReversalDown => "WAVE_REVERSAL",
        WaveState::Chop => "WAVE_CHOP",
        WaveState::Terminated => "WAVE_TERMINATED",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use tasty6_core::ActionSnapshotId;

    fn action(at: DateTime<Utc>, direction: Direction, score: f64) -> ActionScore {
        ActionScore {
            action_snapshot_id: ActionSnapshotId::derived(&at.to_string()),
            symbol: "AMD".to_owned(),
            observed_at: at,
            score,
            state: if score >= 70.0 {
                ActionState::Surging
            } else {
                ActionState::Quiet
            },
            direction_bias: direction,
            liquidity_score: 90.0,
            reason_codes: Vec::new(),
            scoring_version: "v1".to_owned(),
            authority: WAVE_AUTHORITY.to_owned(),
        }
    }

    fn signals(direction: f64) -> WaveSignals {
        WaveSignals {
            directional_strength: direction,
            expansion_score: 0.2,
            flow_persistence: 0.4,
            exhaustion_score: 0.0,
            reversal_score: 0.0,
            volatility_compression_release: 0.0,
        }
    }

    #[test]
    fn ignition_requires_persistence_and_has_stable_identity() {
        let mut detector = WaveStateDetector::new(WaveDetectorPolicy::default()).unwrap();
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let snapshot = SnapshotId::derived("snapshot");
        let config = ConfigHash("config".to_owned());
        let first = detector
            .observe(
                &action(at, Direction::Up, 90.0),
                &signals(0.9),
                snapshot,
                &config,
            )
            .unwrap();
        assert_eq!(first.state, WaveState::Dormant);
        let second = detector
            .observe(
                &action(at + Duration::seconds(5), Direction::Up, 90.0),
                &signals(0.9),
                snapshot,
                &config,
            )
            .unwrap();
        assert_eq!(second.state, WaveState::IgnitionUp);
        assert!(second.wave_id.is_some());
        let third = detector
            .observe(
                &action(at + Duration::seconds(10), Direction::Up, 90.0),
                &signals(0.9),
                snapshot,
                &config,
            )
            .unwrap();
        assert_eq!(third.wave_id, second.wave_id);
    }
}
