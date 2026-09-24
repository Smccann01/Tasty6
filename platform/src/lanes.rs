//! Independent bounded work lanes and explicit overload dispositions.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaneKind {
    MarketIngestion,
    JournalPersistence,
    PositionManagement,
    LiveRiskGate,
    HotTrigger,
    SnapshotGeneration,
    Prediction,
    OptionScenario,
    MagazineBuild,
    ResearchProjection,
    Ui,
}

impl LaneKind {
    #[must_use]
    pub const fn permits_obsolete_coalescing(self) -> bool {
        matches!(
            self,
            Self::Prediction
                | Self::OptionScenario
                | Self::MagazineBuild
                | Self::ResearchProjection
                | Self::Ui
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaneWork<T> {
    pub key: String,
    pub generation: u64,
    pub payload: T,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnqueueDisposition {
    Accepted,
    ReplacedObsolete,
    DroppedIncomingObsolete,
    BackpressureRequired,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LaneCounters {
    pub accepted: u64,
    pub replaced_obsolete: u64,
    pub dropped_incoming_obsolete: u64,
    pub backpressure_required: u64,
}

/// One independently bounded lane. Critical lanes never discard queued state transitions; their
/// caller receives `BackpressureRequired` and must slow or fail closed. Only research-facing lanes
/// may replace an older queued generation for the same key.
pub struct BoundedLane<T> {
    kind: LaneKind,
    capacity: usize,
    queue: VecDeque<LaneWork<T>>,
    counters: LaneCounters,
}

impl<T> BoundedLane<T> {
    /// Creates one lane with its own reservation.
    ///
    /// # Errors
    ///
    /// Returns an error when capacity is zero.
    pub fn new(kind: LaneKind, capacity: usize) -> Result<Self, LaneError> {
        if capacity == 0 {
            return Err(LaneError::ZeroCapacity);
        }
        Ok(Self {
            kind,
            capacity,
            queue: VecDeque::with_capacity(capacity),
            counters: LaneCounters::default(),
        })
    }

    pub fn enqueue(&mut self, work: LaneWork<T>) -> EnqueueDisposition {
        if self.queue.len() < self.capacity {
            self.queue.push_back(work);
            self.counters.accepted = self.counters.accepted.saturating_add(1);
            return EnqueueDisposition::Accepted;
        }
        if self.kind.permits_obsolete_coalescing()
            && let Some(index) = self.queue.iter().position(|queued| queued.key == work.key)
        {
            if self.queue[index].generation >= work.generation {
                self.counters.dropped_incoming_obsolete =
                    self.counters.dropped_incoming_obsolete.saturating_add(1);
                return EnqueueDisposition::DroppedIncomingObsolete;
            }
            self.queue[index] = work;
            self.counters.replaced_obsolete = self.counters.replaced_obsolete.saturating_add(1);
            return EnqueueDisposition::ReplacedObsolete;
        }
        self.counters.backpressure_required = self.counters.backpressure_required.saturating_add(1);
        EnqueueDisposition::BackpressureRequired
    }

    pub fn dequeue(&mut self) -> Option<LaneWork<T>> {
        self.queue.pop_front()
    }

    #[must_use]
    pub const fn kind(&self) -> LaneKind {
        self.kind
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    #[must_use]
    pub const fn counters(&self) -> LaneCounters {
        self.counters
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum LaneError {
    #[error("bounded work lane capacity must be positive")]
    ZeroCapacity,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(key: &str, generation: u64) -> LaneWork<&'static str> {
        LaneWork {
            key: key.to_owned(),
            generation,
            payload: "payload",
        }
    }

    #[test]
    fn critical_lane_never_discards_committed_work() {
        let mut lane = BoundedLane::new(LaneKind::PositionManagement, 1).unwrap();
        assert_eq!(
            lane.enqueue(work("position-1", 1)),
            EnqueueDisposition::Accepted
        );
        assert_eq!(
            lane.enqueue(work("position-1", 2)),
            EnqueueDisposition::BackpressureRequired
        );
        assert_eq!(lane.len(), 1);
        assert_eq!(lane.dequeue().unwrap().generation, 1);
    }

    #[test]
    fn prediction_lane_replaces_only_an_obsolete_generation_for_the_same_key() {
        let mut lane = BoundedLane::new(LaneKind::Prediction, 1).unwrap();
        lane.enqueue(work("SPY/5m", 2));
        assert_eq!(
            lane.enqueue(work("SPY/5m", 3)),
            EnqueueDisposition::ReplacedObsolete
        );
        assert_eq!(lane.dequeue().unwrap().generation, 3);

        lane.enqueue(work("SPY/5m", 4));
        assert_eq!(
            lane.enqueue(work("SPY/5m", 3)),
            EnqueueDisposition::DroppedIncomingObsolete
        );
        assert_eq!(lane.dequeue().unwrap().generation, 4);
    }

    #[test]
    fn independent_lanes_cannot_consume_each_others_capacity() {
        let mut market = BoundedLane::new(LaneKind::MarketIngestion, 1).unwrap();
        let mut prediction = BoundedLane::new(LaneKind::Prediction, 1).unwrap();
        market.enqueue(work("market", 1));
        prediction.enqueue(work("prediction", 1));
        assert_eq!(market.len(), 1);
        assert_eq!(prediction.len(), 1);
        assert_eq!(market.capacity(), 1);
        assert_eq!(prediction.capacity(), 1);
    }
}
