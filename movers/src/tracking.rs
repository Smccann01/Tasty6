use crate::{MoverDirection, MoverObservation, MoverStatus};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Bounded detailed-tracking policy. Discovery may observe a much larger universe; only this
/// roster receives prediction and option-chain work.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DailyTrackingConfig {
    pub up_slots: u32,
    pub down_slots: u32,
    pub promotion_rank: u32,
    pub retention_rank: u32,
    pub minimum_persistence_frames: u32,
    pub minimum_hold_seconds: u32,
    pub maximum_freshness_ms: u64,
}

impl Default for DailyTrackingConfig {
    fn default() -> Self {
        Self {
            up_slots: 10,
            down_slots: 10,
            promotion_rank: 10,
            retention_rank: 20,
            minimum_persistence_frames: 3,
            minimum_hold_seconds: 300,
            maximum_freshness_ms: 30_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrackingReason {
    OpenPosition,
    TopUp,
    TopDown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrackedMover {
    pub symbol: String,
    pub trading_session_date: String,
    pub direction: MoverDirection,
    pub direction_rank: Option<u32>,
    pub reason: TrackingReason,
    pub entered_at: DateTime<Utc>,
    pub last_observed_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrackingUpdate {
    pub trading_session_date: String,
    pub admitted: Vec<String>,
    pub released: Vec<String>,
    pub roster: Vec<TrackedMover>,
}

/// Stateful daily selector with persistence on entry and hysteresis on exit.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DailyMoverTracker {
    config: DailyTrackingConfig,
    trading_session_date: Option<String>,
    roster: BTreeMap<String, TrackedMover>,
}

impl DailyMoverTracker {
    /// Creates a daily selector.
    ///
    /// # Panics
    ///
    /// Panics when a programmer supplies an invalid static tracking policy.
    #[must_use]
    pub fn new(config: DailyTrackingConfig) -> Self {
        assert!(config.up_slots > 0 && config.down_slots > 0);
        assert!(config.promotion_rank > 0);
        assert!(config.retention_rank >= config.promotion_rank);
        assert!(config.minimum_persistence_frames > 0);
        assert!(config.maximum_freshness_ms > 0);
        Self {
            config,
            trading_session_date: None,
            roster: BTreeMap::new(),
        }
    }

    /// Reconciles the detailed roster against one complete session-window mover frame. Symbols
    /// with open positions are always admitted and never released by rank rotation.
    #[must_use]
    pub fn update(
        &mut self,
        trading_session_date: &str,
        at: DateTime<Utc>,
        observations: &[MoverObservation],
        open_position_symbols: &BTreeSet<String>,
    ) -> TrackingUpdate {
        let normalized_pins = open_position_symbols
            .iter()
            .map(|symbol| symbol.trim().to_ascii_uppercase())
            .filter(|symbol| !symbol.is_empty())
            .collect::<BTreeSet<_>>();
        let prior = self.roster.keys().cloned().collect::<BTreeSet<_>>();
        if self.trading_session_date.as_deref() != Some(trading_session_date) {
            self.roster.clear();
            self.trading_session_date = Some(trading_session_date.to_owned());
        }

        let latest = observations
            .iter()
            .filter(|observation| {
                observation.trading_session_date == trading_session_date
                    && observation.window.name == "session"
            })
            .map(|observation| (observation.symbol.to_ascii_uppercase(), observation))
            .collect::<BTreeMap<_, _>>();

        let minimum_hold = Duration::seconds(i64::from(self.config.minimum_hold_seconds));
        let retention_rank = self.config.retention_rank;
        let maximum_freshness_ms = self.config.maximum_freshness_ms;
        self.roster.retain(|symbol, tracked| {
            if normalized_pins.contains(symbol) {
                return true;
            }
            if at - tracked.entered_at < minimum_hold {
                return true;
            }
            latest.get(symbol).is_some_and(|observation| {
                eligible(observation, maximum_freshness_ms)
                    && observation
                        .direction_rank
                        .is_some_and(|rank| rank <= retention_rank)
            })
        });

        for symbol in &normalized_pins {
            let observation = latest.get(symbol).copied();
            let tracked = self
                .roster
                .entry(symbol.clone())
                .or_insert_with(|| TrackedMover {
                    symbol: symbol.clone(),
                    trading_session_date: trading_session_date.to_owned(),
                    direction: MoverDirection::Flat,
                    direction_rank: None,
                    reason: TrackingReason::OpenPosition,
                    entered_at: at,
                    last_observed_at: None,
                });
            tracked.reason = TrackingReason::OpenPosition;
            if let Some(observation) = observation {
                tracked.direction = observation.direction;
                tracked.direction_rank = observation.direction_rank;
                tracked.last_observed_at = Some(observation.decision_timestamp);
            }
        }

        self.admit_direction(
            MoverDirection::Up,
            TrackingReason::TopUp,
            self.config.up_slots,
            at,
            trading_session_date,
            &latest,
        );
        self.admit_direction(
            MoverDirection::Down,
            TrackingReason::TopDown,
            self.config.down_slots,
            at,
            trading_session_date,
            &latest,
        );

        let mut roster = self.roster.values().cloned().collect::<Vec<_>>();
        roster.sort_by(|left, right| {
            left.reason
                .cmp(&right.reason)
                .then_with(|| left.direction.cmp(&right.direction))
                .then_with(|| left.direction_rank.cmp(&right.direction_rank))
                .then_with(|| left.symbol.cmp(&right.symbol))
        });
        let current = self.roster.keys().cloned().collect::<BTreeSet<_>>();
        TrackingUpdate {
            trading_session_date: trading_session_date.to_owned(),
            admitted: current.difference(&prior).cloned().collect(),
            released: prior.difference(&current).cloned().collect(),
            roster,
        }
    }

    fn admit_direction(
        &mut self,
        direction: MoverDirection,
        reason: TrackingReason,
        slots: u32,
        at: DateTime<Utc>,
        trading_session_date: &str,
        latest: &BTreeMap<String, &MoverObservation>,
    ) {
        let occupied = self
            .roster
            .values()
            .filter(|tracked| tracked.direction == direction)
            .count();
        let Ok(occupied) = u32::try_from(occupied) else {
            return;
        };
        let mut remaining = slots.saturating_sub(occupied);
        if remaining == 0 {
            return;
        }
        let mut candidates = latest
            .values()
            .copied()
            .filter(|observation| {
                observation.direction == direction
                    && observation
                        .direction_rank
                        .is_some_and(|rank| rank <= self.config.promotion_rank)
                    && observation.rank_persistence >= self.config.minimum_persistence_frames
                    && eligible(observation, self.config.maximum_freshness_ms)
                    && !self.roster.contains_key(&observation.symbol)
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| {
            left.direction_rank
                .cmp(&right.direction_rank)
                .then_with(|| left.symbol.cmp(&right.symbol))
        });
        for observation in candidates {
            if remaining == 0 {
                break;
            }
            self.roster.insert(
                observation.symbol.clone(),
                TrackedMover {
                    symbol: observation.symbol.clone(),
                    trading_session_date: trading_session_date.to_owned(),
                    direction,
                    direction_rank: observation.direction_rank,
                    reason,
                    entered_at: at,
                    last_observed_at: Some(observation.decision_timestamp),
                },
            );
            remaining -= 1;
        }
    }
}

fn eligible(observation: &MoverObservation, maximum_freshness_ms: u64) -> bool {
    observation.status != MoverStatus::Ineligible
        && observation
            .data_freshness_ms
            .is_some_and(|freshness| freshness <= maximum_freshness_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MoverWindow, move_direction};
    use tasty6_core::{ConfigHash, MoverObservationId, SnapshotId};

    fn observation(
        symbol: &str,
        session: &str,
        direction_rank: u32,
        absolute_return: f64,
        persistence: u32,
        at: DateTime<Utc>,
    ) -> MoverObservation {
        MoverObservation {
            mover_observation_id: MoverObservationId::derived(&format!("{symbol}/{session}")),
            snapshot_id: SnapshotId::derived(&format!("snapshot/{symbol}/{session}")),
            symbol: symbol.to_owned(),
            decision_timestamp: at,
            trading_session_date: session.to_owned(),
            window: MoverWindow {
                name: "session".to_owned(),
                seconds: 23_400,
            },
            price: Some(100.0),
            absolute_return: Some(absolute_return),
            relative_return: None,
            volume_ratio: None,
            realized_volatility_change: None,
            implied_volatility_change: None,
            direction: move_direction(Some(absolute_return)),
            rank: Some(direction_rank),
            previous_rank: None,
            rank_velocity: None,
            direction_rank: Some(direction_rank),
            previous_direction_rank: None,
            direction_rank_velocity: None,
            rank_persistence: persistence,
            spread_quality: Some(1.0),
            data_freshness_ms: Some(0),
            score: Some(absolute_return.abs()),
            status: MoverStatus::Mover,
            reason_codes: Vec::new(),
            config_hash: ConfigHash("0".repeat(64)),
            code_version: "test".to_owned(),
        }
    }

    #[test]
    fn promotes_persistent_leaders_and_resets_non_positions_each_session() {
        let at = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let observations = vec![
            observation("UP", "2027-01-15", 1, 0.03, 3, at),
            observation("DOWN", "2027-01-15", 1, -0.02, 3, at),
        ];
        let mut tracker = DailyMoverTracker::new(DailyTrackingConfig::default());
        let first = tracker.update("2027-01-15", at, &observations, &BTreeSet::new());
        assert_eq!(first.admitted, vec!["DOWN", "UP"]);
        assert_eq!(first.roster.len(), 2);

        let next = tracker.update("2027-01-16", at + Duration::days(1), &[], &BTreeSet::new());
        assert!(next.roster.is_empty());
        assert_eq!(next.released, vec!["DOWN", "UP"]);
    }

    #[test]
    fn holds_rank_churn_then_releases_outside_hysteresis() {
        let at = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let mut tracker = DailyMoverTracker::new(DailyTrackingConfig::default());
        let leader = observation("UP", "2027-01-15", 1, 0.03, 3, at);
        let _ = tracker.update("2027-01-15", at, &[leader], &BTreeSet::new());

        let dropped = observation("UP", "2027-01-15", 21, 0.003, 0, at + Duration::seconds(1));
        let held = tracker.update(
            "2027-01-15",
            at + Duration::seconds(1),
            std::slice::from_ref(&dropped),
            &BTreeSet::new(),
        );
        assert_eq!(held.roster.len(), 1);

        let released = tracker.update(
            "2027-01-15",
            at + Duration::seconds(301),
            &[dropped],
            &BTreeSet::new(),
        );
        assert!(released.roster.is_empty());
        assert_eq!(released.released, vec!["UP"]);
    }

    #[test]
    fn open_position_symbol_is_never_evicted_by_rotation() {
        let at = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let mut tracker = DailyMoverTracker::new(DailyTrackingConfig::default());
        let pins = BTreeSet::from(["held".to_owned()]);
        let first = tracker.update("2027-01-15", at, &[], &pins);
        assert_eq!(first.roster[0].symbol, "HELD");
        assert_eq!(first.roster[0].reason, TrackingReason::OpenPosition);

        let next = tracker.update("2027-01-16", at + Duration::days(1), &[], &pins);
        assert_eq!(next.roster.len(), 1);
        assert_eq!(next.roster[0].symbol, "HELD");
    }
}
