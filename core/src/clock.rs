use chrono::{DateTime, Utc};
use std::sync::{Arc, RwLock};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

#[derive(Clone, Debug)]
pub struct FixedClock {
    instant: DateTime<Utc>,
}

impl FixedClock {
    #[must_use]
    pub const fn new(instant: DateTime<Utc>) -> Self {
        Self { instant }
    }
}

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.instant
    }
}

#[derive(Clone, Debug)]
pub struct ReplayClock {
    instant: Arc<RwLock<DateTime<Utc>>>,
}

impl ReplayClock {
    #[must_use]
    pub fn new(instant: DateTime<Utc>) -> Self {
        Self {
            instant: Arc::new(RwLock::new(instant)),
        }
    }

    /// Advances replay time without permitting time travel.
    ///
    /// # Errors
    ///
    /// Returns [`ClockError::MovedBackwards`] when `instant` precedes the current replay time,
    /// or [`ClockError::Poisoned`] if another thread poisoned the clock lock.
    pub fn advance_to(&self, instant: DateTime<Utc>) -> Result<(), ClockError> {
        let mut current = self.instant.write().map_err(|_| ClockError::Poisoned)?;
        if instant < *current {
            return Err(ClockError::MovedBackwards {
                current: *current,
                requested: instant,
            });
        }
        *current = instant;
        Ok(())
    }
}

impl Clock for ReplayClock {
    fn now(&self) -> DateTime<Utc> {
        *self.instant.read().expect("replay clock lock poisoned")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClockError {
    #[error("clock lock was poisoned")]
    Poisoned,
    #[error("replay clock cannot move backwards: current={current}, requested={requested}")]
    MovedBackwards {
        current: DateTime<Utc>,
        requested: DateTime<Utc>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn replay_clock_rejects_backward_time() {
        let first = Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 0).unwrap();
        let earlier = Utc.with_ymd_and_hms(2026, 9, 15, 13, 59, 59).unwrap();
        let clock = ReplayClock::new(first);
        assert!(clock.advance_to(earlier).is_err());
        assert_eq!(clock.now(), first);
    }
}
