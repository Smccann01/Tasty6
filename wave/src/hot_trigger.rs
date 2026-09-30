use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tasty6_core::{HotTriggerId, SnapshotId};

use crate::{Direction, FAST_WAVE_AUTHORITY};

pub const HOT_TRIGGER_VERSION: &str = "FAST_WAVE_DIRECTIONAL_BREAKOUT_TRIGGER_V6_QUALITY";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HotTriggerPolicy {
    pub bucket_ms: i64,
    pub persistence_ms: i64,
    /// Opposing a live Wave position is a risk-management event, so it may confirm faster than a
    /// fresh entry while still requiring two independent 250 ms buckets.
    pub reversal_persistence_ms: i64,
    pub release_ms: i64,
    pub max_sample_gap_ms: i64,
    pub fire_score: f64,
    pub release_score: f64,
    pub minimum_breakout_strength: f64,
    pub minimum_velocity_alignment: f64,
}

impl Default for HotTriggerPolicy {
    fn default() -> Self {
        Self {
            bucket_ms: 250,
            persistence_ms: 750,
            reversal_persistence_ms: 250,
            release_ms: 500,
            max_sample_gap_ms: 500,
            fire_score: 0.20,
            release_score: 0.08,
            minimum_breakout_strength: 0.10,
            minimum_velocity_alignment: 0.10,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HotFeatureSample {
    pub source_snapshot_id: SnapshotId,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub price_velocity_z: f64,
    pub price_acceleration_z: f64,
    /// Signed distance beyond the causal pre-ignition range, in basis points.
    pub breakout_distance_bps: f64,
    /// Signed breakout distance normalized by recent one-tick price noise.
    pub breakout_strength: f64,
    pub underlying_volume_velocity_z: f64,
    pub option_volume_velocity_z: f64,
    pub delta_flow_imbalance: f64,
    pub iv_acceleration_z: Option<f64>,
}

impl HotFeatureSample {
    #[must_use]
    pub fn directional_score(&self) -> f64 {
        let iv = self.iv_acceleration_z.unwrap_or(0.0);
        0.40 * self.breakout_strength
            + 0.20 * self.price_velocity_z
            + 0.15 * self.price_acceleration_z
            + 0.10 * self.underlying_volume_velocity_z
            + 0.05 * self.option_volume_velocity_z
            + 0.08 * self.delta_flow_imbalance
            + 0.02 * iv
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HotTriggerAction {
    FireUp,
    FireDown,
    FireRange,
    Hold,
}

impl HotTriggerAction {
    #[must_use]
    pub const fn direction(self) -> Direction {
        match self {
            Self::FireUp => Direction::Up,
            Self::FireDown => Direction::Down,
            Self::FireRange | Self::Hold => Direction::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HotTrigger {
    pub hot_trigger_id: HotTriggerId,
    pub source_snapshot_id: SnapshotId,
    pub symbol: String,
    pub observed_at: DateTime<Utc>,
    pub ignition_at: DateTime<Utc>,
    pub action: HotTriggerAction,
    pub score: f64,
    pub persistence_ms: i64,
    pub reason_codes: Vec<String>,
    pub trigger_version: String,
    pub authority: String,
}

#[derive(Clone, Debug)]
struct SymbolState {
    direction: Direction,
    favorable_since: DateTime<Utc>,
    last_sample_at: DateTime<Utc>,
    weak_since: Option<DateTime<Utc>>,
    fired: bool,
    last_bucket: i64,
}

pub struct HotTriggerEngine {
    policy: HotTriggerPolicy,
    symbols: BTreeMap<String, SymbolState>,
}

impl HotTriggerEngine {
    #[must_use]
    pub fn new(policy: HotTriggerPolicy) -> Self {
        Self {
            policy,
            symbols: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn observe(&mut self, sample: &HotFeatureSample) -> HotTrigger {
        self.observe_with_position(sample, Direction::None)
    }

    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn observe_with_position(
        &mut self,
        sample: &HotFeatureSample,
        active_position_direction: Direction,
    ) -> HotTrigger {
        let score = sample.directional_score();
        let desired = desired_direction(&self.policy, sample, score);
        let bucket = sample
            .observed_at
            .timestamp_millis()
            .div_euclid(self.policy.bucket_ms);
        let state = self
            .symbols
            .entry(sample.symbol.clone())
            .or_insert(SymbolState {
                direction: desired,
                favorable_since: sample.observed_at,
                last_sample_at: sample.observed_at,
                weak_since: None,
                fired: false,
                last_bucket: bucket - 1,
            });
        let duplicate_or_old = bucket <= state.last_bucket;
        let gap = (sample.observed_at - state.last_sample_at).num_milliseconds();
        if duplicate_or_old {
            return make_trigger(
                sample,
                HotTriggerAction::Hold,
                score,
                0,
                "DUPLICATE_BUCKET",
                state.favorable_since,
            );
        }
        if gap > self.policy.max_sample_gap_ms
            || gap < 0
            || (desired != Direction::None && desired != state.direction)
        {
            state.direction = desired;
            state.favorable_since = sample.observed_at;
            state.fired = false;
            state.weak_since = None;
        }
        state.last_sample_at = sample.observed_at;
        state.last_bucket = bucket;

        if desired == Direction::None {
            if is_quiet_range(sample) && state.direction == Direction::None {
                let persistence_ms =
                    (sample.observed_at - state.favorable_since).num_milliseconds();
                if persistence_ms >= self.policy.persistence_ms {
                    return make_trigger(
                        sample,
                        HotTriggerAction::FireRange,
                        score,
                        persistence_ms,
                        "RANGE_QUIET_PERSISTED",
                        state.favorable_since,
                    );
                }
                return make_trigger(
                    sample,
                    HotTriggerAction::Hold,
                    score,
                    persistence_ms,
                    "RANGE_PERSISTENCE_NOT_MET",
                    state.favorable_since,
                );
            }
            let mut released = false;
            if score.abs() <= self.policy.release_score {
                let weak_since = *state.weak_since.get_or_insert(sample.observed_at);
                if (sample.observed_at - weak_since).num_milliseconds() >= self.policy.release_ms {
                    state.direction = Direction::None;
                    state.fired = false;
                    released = true;
                }
            } else {
                state.weak_since = None;
            }
            return make_trigger(
                sample,
                HotTriggerAction::Hold,
                score,
                0,
                if released {
                    "TRIGGER_RELEASED"
                } else {
                    "PERSISTENCE_NOT_MET"
                },
                state.favorable_since,
            );
        }

        state.weak_since = None;
        let persistence_ms = (sample.observed_at - state.favorable_since).num_milliseconds();
        let reversing_live_position = active_position_direction != Direction::None
            && desired != Direction::None
            && desired != active_position_direction;
        let required_persistence_ms = if reversing_live_position {
            self.policy.reversal_persistence_ms
        } else {
            self.policy.persistence_ms
        };
        if persistence_ms >= required_persistence_ms && !state.fired {
            state.fired = true;
            let action = if desired == Direction::Up {
                HotTriggerAction::FireUp
            } else {
                HotTriggerAction::FireDown
            };
            return make_trigger(
                sample,
                action,
                score,
                persistence_ms,
                if reversing_live_position {
                    "OPPOSITE_BREAKOUT_REVERSAL_PERSISTED"
                } else if desired == Direction::Up {
                    "BREAKOUT_UP_PERSISTED"
                } else {
                    "BREAKOUT_DOWN_PERSISTED"
                },
                state.favorable_since,
            );
        }
        make_trigger(
            sample,
            HotTriggerAction::Hold,
            score,
            persistence_ms,
            "PERSISTENCE_NOT_MET",
            state.favorable_since,
        )
    }
}

fn is_quiet_range(sample: &HotFeatureSample) -> bool {
    sample.breakout_strength.abs() < 0.08
        && sample.breakout_distance_bps.abs() < 2.0
        && sample.price_velocity_z.abs() < 0.12
}

fn desired_direction(
    policy: &HotTriggerPolicy,
    sample: &HotFeatureSample,
    score: f64,
) -> Direction {
    let breakout_up = sample.breakout_strength >= policy.minimum_breakout_strength
        && sample.breakout_distance_bps > 0.0
        && sample.price_velocity_z >= policy.minimum_velocity_alignment;
    let breakout_down = sample.breakout_strength <= -policy.minimum_breakout_strength
        && sample.breakout_distance_bps < 0.0
        && sample.price_velocity_z <= -policy.minimum_velocity_alignment;
    if breakout_up && score >= policy.fire_score {
        Direction::Up
    } else if breakout_down && score <= -policy.fire_score {
        Direction::Down
    } else {
        Direction::None
    }
}

fn make_trigger(
    sample: &HotFeatureSample,
    action: HotTriggerAction,
    score: f64,
    persistence_ms: i64,
    reason: &str,
    ignition_at: DateTime<Utc>,
) -> HotTrigger {
    let id = HotTriggerId::derived(&format!(
        "{}|{}|{}|{action:?}",
        sample.symbol,
        sample.source_snapshot_id,
        sample.observed_at.timestamp_millis()
    ));
    HotTrigger {
        hot_trigger_id: id,
        source_snapshot_id: sample.source_snapshot_id,
        symbol: sample.symbol.clone(),
        observed_at: sample.observed_at,
        ignition_at,
        action,
        score,
        persistence_ms,
        reason_codes: vec![reason.to_owned()],
        trigger_version: HOT_TRIGGER_VERSION.to_owned(),
        authority: FAST_WAVE_AUTHORITY.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample(at: DateTime<Utc>, velocity: f64) -> HotFeatureSample {
        HotFeatureSample {
            source_snapshot_id: SnapshotId::derived(&at.to_rfc3339()),
            symbol: "SPY".to_owned(),
            observed_at: at,
            price_velocity_z: velocity,
            price_acceleration_z: velocity,
            breakout_distance_bps: velocity,
            breakout_strength: velocity,
            underlying_volume_velocity_z: velocity,
            option_volume_velocity_z: velocity,
            delta_flow_imbalance: velocity,
            iv_acceleration_z: None,
        }
    }

    #[test]
    fn fires_once_after_one_second_of_persistent_acceleration() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        for tick in 0..3 {
            let trigger = engine.observe(&sample(
                start + chrono::Duration::milliseconds(tick * 250),
                2.0,
            ));
            assert_eq!(trigger.action, HotTriggerAction::Hold);
        }
        let trigger = engine.observe(&sample(start + chrono::Duration::milliseconds(750), 2.0));
        assert_eq!(trigger.action, HotTriggerAction::FireUp);
        assert_eq!(trigger.ignition_at, start);
        let duplicate = engine.observe(&sample(start + chrono::Duration::milliseconds(1_000), 2.0));
        assert_eq!(duplicate.action, HotTriggerAction::Hold);
    }

    #[test]
    fn a_gap_restarts_persistence() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        let _ = engine.observe(&sample(start, -2.0));
        let trigger = engine.observe(&sample(start + chrono::Duration::milliseconds(750), -2.0));
        assert_eq!(trigger.action, HotTriggerAction::Hold);
        assert_eq!(trigger.persistence_ms, 0);
    }

    #[test]
    fn a_moderate_persistent_breakout_is_enough_to_fire() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        let moderate = |at: DateTime<Utc>| {
            let mut current = sample(at, 1.0);
            current.breakout_strength = 0.30;
            current.breakout_distance_bps = 4.0;
            current
        };
        for tick in 0..3 {
            let trigger = engine.observe(&moderate(
                start + chrono::Duration::milliseconds(tick * 250),
            ));
            assert_eq!(trigger.action, HotTriggerAction::Hold);
        }
        let trigger = engine.observe(&moderate(start + chrono::Duration::milliseconds(750)));
        assert_eq!(trigger.action, HotTriggerAction::FireUp);
    }

    #[test]
    fn a_one_tick_range_break_fires_after_persistence() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        let tick = |at: DateTime<Utc>| {
            let mut current = sample(at, 0.5);
            current.breakout_strength = 0.02;
            current.breakout_distance_bps = 0.12;
            current.price_velocity_z = 0.5;
            current
        };
        for step in 0..=4 {
            let trigger = engine.observe(&tick(start + chrono::Duration::milliseconds(step * 250)));
            assert_eq!(trigger.action, HotTriggerAction::Hold);
        }
    }

    #[test]
    fn a_quiet_tape_fires_range_after_persistence() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        let quiet = |at: DateTime<Utc>| {
            let mut current = sample(at, 0.0);
            current.breakout_strength = 0.01;
            current.breakout_distance_bps = 0.2;
            current.price_velocity_z = 0.02;
            current
        };
        for tick in 0..3 {
            let trigger =
                engine.observe(&quiet(start + chrono::Duration::milliseconds(tick * 250)));
            assert_eq!(trigger.action, HotTriggerAction::Hold);
        }
        let trigger = engine.observe(&quiet(start + chrono::Duration::milliseconds(750)));
        assert_eq!(trigger.action, HotTriggerAction::FireRange);
        assert!(
            trigger
                .reason_codes
                .contains(&"RANGE_QUIET_PERSISTED".to_owned())
        );
    }

    #[test]
    fn acceleration_without_a_range_breakout_stays_on_hold() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        for tick in 0..=8 {
            let mut current = sample(start + chrono::Duration::milliseconds(tick * 250), 3.0);
            current.breakout_distance_bps = 0.0;
            current.breakout_strength = 0.0;
            let trigger = engine.observe(&current);
            assert_eq!(trigger.action, HotTriggerAction::Hold);
        }
    }

    #[test]
    fn downside_breakout_fires_after_persistence() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        for tick in 0..3 {
            let trigger = engine.observe(&sample(
                start + chrono::Duration::milliseconds(tick * 250),
                -2.0,
            ));
            assert_eq!(trigger.action, HotTriggerAction::Hold);
        }
        let trigger = engine.observe(&sample(start + chrono::Duration::milliseconds(750), -2.0));
        assert_eq!(trigger.action, HotTriggerAction::FireDown);
        assert!(
            trigger
                .reason_codes
                .contains(&"BREAKOUT_DOWN_PERSISTED".to_owned())
        );
    }

    #[test]
    fn weak_signal_releases_after_two_bad_buckets() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        for tick in 0..=3 {
            let _ = engine.observe(&sample(
                start + chrono::Duration::milliseconds(tick * 250),
                2.0,
            ));
        }
        let first_weak =
            engine.observe(&sample(start + chrono::Duration::milliseconds(1_000), 0.0));
        assert!(
            !first_weak
                .reason_codes
                .contains(&"TRIGGER_RELEASED".to_owned())
        );
        let released = engine.observe(&sample(start + chrono::Duration::milliseconds(1_500), 0.0));
        assert!(
            released
                .reason_codes
                .contains(&"TRIGGER_RELEASED".to_owned())
        );
    }

    #[test]
    fn opposing_live_position_uses_half_second_reversal_confirmation() {
        let start = Utc.timestamp_opt(1_750_000_000, 0).unwrap();
        let mut engine = HotTriggerEngine::new(HotTriggerPolicy::default());
        let first = engine.observe_with_position(&sample(start, -2.0), Direction::Up);
        assert_eq!(first.action, HotTriggerAction::Hold);
        let trigger = engine.observe_with_position(
            &sample(start + chrono::Duration::milliseconds(250), -2.0),
            Direction::Up,
        );
        assert_eq!(trigger.action, HotTriggerAction::FireDown);
        assert_eq!(trigger.persistence_ms, 250);
        assert!(
            trigger
                .reason_codes
                .contains(&"OPPOSITE_BREAKOUT_REVERSAL_PERSISTED".to_owned())
        );
    }
}
