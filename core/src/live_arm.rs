use crate::{GateDecisionId, LiveArmLeaseId, SessionId};
use chrono::{DateTime, Duration, Utc};

pub const LIVE_ARM_CONFIRMATION: &str = "Trade-";
pub const DEFAULT_LIVE_ARM_TTL_SECONDS: i64 = 120;
pub const MAX_LIVE_ARM_TTL_SECONDS: i64 = 300;

/// A short-lived, order-intent-bound authorization required before a live broker submission.
/// The typed confirmation is validated at issuance and is never retained.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LiveArmLease {
    pub lease_id: LiveArmLeaseId,
    pub session_id: SessionId,
    pub gate_decision_id: GateDecisionId,
    pub order_fingerprint: String,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    consumed_at: Option<DateTime<Utc>>,
}

/// Proof returned exactly once by a valid arm lease. Future broker adapters must require this
/// value together with an independently successful risk check and dry-run result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LiveSubmissionAuthorization {
    pub lease_id: LiveArmLeaseId,
    pub session_id: SessionId,
    pub gate_decision_id: GateDecisionId,
    pub order_fingerprint: String,
    pub consumed_at: DateTime<Utc>,
}

impl LiveArmLease {
    /// Issues an in-memory lease only for the exact, case-sensitive `Trade-` confirmation.
    ///
    /// # Errors
    ///
    /// Rejects an incorrect phrase, invalid order fingerprint, or TTL outside 1–300 seconds.
    pub fn issue(
        typed_confirmation: &str,
        session_id: SessionId,
        gate_decision_id: GateDecisionId,
        order_fingerprint: impl Into<String>,
        issued_at: DateTime<Utc>,
        ttl: Duration,
    ) -> Result<Self, LiveArmError> {
        if typed_confirmation != LIVE_ARM_CONFIRMATION {
            return Err(LiveArmError::ConfirmationMismatch);
        }
        let ttl_seconds = ttl.num_seconds();
        if !(1..=MAX_LIVE_ARM_TTL_SECONDS).contains(&ttl_seconds) {
            return Err(LiveArmError::InvalidTtl);
        }
        let order_fingerprint = order_fingerprint.into();
        if order_fingerprint.len() != 64
            || !order_fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(LiveArmError::InvalidOrderFingerprint);
        }
        Ok(Self {
            lease_id: LiveArmLeaseId::new(),
            session_id,
            gate_decision_id,
            order_fingerprint,
            issued_at,
            expires_at: issued_at + ttl,
            consumed_at: None,
        })
    }

    /// Consumes the lease before a single submission attempt.
    ///
    /// # Errors
    ///
    /// Fails closed when expired, already used, or presented for a different session, gate
    /// decision, or exact order fingerprint.
    pub fn consume(
        &mut self,
        session_id: SessionId,
        gate_decision_id: GateDecisionId,
        order_fingerprint: &str,
        now: DateTime<Utc>,
    ) -> Result<LiveSubmissionAuthorization, LiveArmError> {
        if self.consumed_at.is_some() {
            return Err(LiveArmError::AlreadyConsumed);
        }
        if now >= self.expires_at {
            self.consumed_at = Some(now);
            return Err(LiveArmError::Expired);
        }
        if session_id != self.session_id
            || gate_decision_id != self.gate_decision_id
            || order_fingerprint != self.order_fingerprint
        {
            return Err(LiveArmError::IntentMismatch);
        }
        self.consumed_at = Some(now);
        Ok(LiveSubmissionAuthorization {
            lease_id: self.lease_id,
            session_id,
            gate_decision_id,
            order_fingerprint: self.order_fingerprint.clone(),
            consumed_at: now,
        })
    }

    /// Revokes a lease on kill switch, stale data, reconciliation failure, or operator action.
    pub fn revoke(&mut self, now: DateTime<Utc>) {
        self.consumed_at.get_or_insert(now);
    }

    #[must_use]
    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        self.consumed_at.is_none() && now < self.expires_at
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum LiveArmError {
    #[error("live arm confirmation must exactly match the required phrase")]
    ConfirmationMismatch,
    #[error("live arm TTL must be between 1 and 300 seconds")]
    InvalidTtl,
    #[error("live order fingerprint must be a 32-byte hexadecimal SHA-256")]
    InvalidOrderFingerprint,
    #[error("live arm lease has expired")]
    Expired,
    #[error("live arm lease has already been consumed or revoked")]
    AlreadyConsumed,
    #[error("live arm lease does not match the exact order intent")]
    IntentMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn instant() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 9, 16, 14, 0, 0).unwrap()
    }

    fn issue(phrase: &str) -> Result<LiveArmLease, LiveArmError> {
        LiveArmLease::issue(
            phrase,
            SessionId::derived("live-session"),
            GateDecisionId::derived("gate-decision"),
            "a".repeat(64),
            instant(),
            Duration::seconds(DEFAULT_LIVE_ARM_TTL_SECONDS),
        )
    }

    #[test]
    fn confirmation_is_exact_and_case_sensitive() {
        assert!(issue(LIVE_ARM_CONFIRMATION).is_ok());
        for invalid in ["trade-", "Trade", "Trade- ", " Trade-"] {
            assert_eq!(issue(invalid), Err(LiveArmError::ConfirmationMismatch));
        }
    }

    #[test]
    fn lease_is_order_bound_short_lived_and_single_use() {
        let session_id = SessionId::derived("live-session");
        let gate_decision_id = GateDecisionId::derived("gate-decision");
        let mut lease = issue(LIVE_ARM_CONFIRMATION).unwrap();
        assert_eq!(
            lease.consume(session_id, gate_decision_id, &"b".repeat(64), instant()),
            Err(LiveArmError::IntentMismatch)
        );
        assert!(lease.is_active(instant()));
        assert!(
            lease
                .consume(session_id, gate_decision_id, &"a".repeat(64), instant())
                .is_ok()
        );
        assert_eq!(
            lease.consume(session_id, gate_decision_id, &"a".repeat(64), instant()),
            Err(LiveArmError::AlreadyConsumed)
        );
    }

    #[test]
    fn expired_lease_fails_closed_and_cannot_be_reused() {
        let mut lease = issue(LIVE_ARM_CONFIRMATION).unwrap();
        let after_expiry = instant() + Duration::seconds(DEFAULT_LIVE_ARM_TTL_SECONDS);
        assert_eq!(
            lease.consume(
                SessionId::derived("live-session"),
                GateDecisionId::derived("gate-decision"),
                &"a".repeat(64),
                after_expiry,
            ),
            Err(LiveArmError::Expired)
        );
        assert!(!lease.is_active(after_expiry));
    }

    #[test]
    fn operator_revocation_is_immediate_and_irreversible() {
        let mut lease = issue(LIVE_ARM_CONFIRMATION).unwrap();
        lease.revoke(instant());
        assert!(!lease.is_active(instant()));
        assert_eq!(
            lease.consume(
                SessionId::derived("live-session"),
                GateDecisionId::derived("gate-decision"),
                &"a".repeat(64),
                instant(),
            ),
            Err(LiveArmError::AlreadyConsumed)
        );
    }
}
