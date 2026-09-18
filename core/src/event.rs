use crate::{ConfigHash, EventId, SessionId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CURRENT_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "origin_type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Origin {
    Market(MarketOrigin),
    Derived(DerivedOrigin),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MarketOrigin {
    pub source_id: String,
    pub channel_id: String,
    pub source_sequence: Option<String>,
    pub source_timestamp: DateTime<Utc>,
    pub receive_timestamp: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DerivedOrigin {
    pub producer_component: String,
    pub producer_sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub event_id: EventId,
    pub event_type: String,
    pub schema_version: u16,
    pub session_id: SessionId,
    pub causation_id: Option<EventId>,
    pub correlation_id: EventId,
    pub origin: Origin,
    pub decision_timestamp: DateTime<Utc>,
    pub config_hash: ConfigHash,
    pub code_version: String,
    pub payload: Value,
}

impl EventEnvelope {
    /// Validates version, identity metadata, and timestamp invariants.
    ///
    /// # Errors
    ///
    /// Returns [`EventValidationError`] when the envelope cannot be safely accepted.
    pub fn validate(&self) -> Result<(), EventValidationError> {
        if self.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(EventValidationError::UnknownSchemaVersion(
                self.schema_version,
            ));
        }
        if self.event_type.trim().is_empty() {
            return Err(EventValidationError::EmptyEventType);
        }
        if self.code_version.trim().is_empty() {
            return Err(EventValidationError::EmptyCodeVersion);
        }
        if self.config_hash.0.len() != 64
            || !self
                .config_hash
                .0
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(EventValidationError::InvalidConfigHash);
        }
        match &self.origin {
            Origin::Market(origin) => {
                if origin.source_id.trim().is_empty() || origin.channel_id.trim().is_empty() {
                    return Err(EventValidationError::IncompleteMarketOrigin);
                }
                if origin.receive_timestamp < origin.source_timestamp {
                    return Err(EventValidationError::ReceiveBeforeSource);
                }
            }
            Origin::Derived(origin) if origin.producer_component.trim().is_empty() => {
                return Err(EventValidationError::IncompleteDerivedOrigin);
            }
            Origin::Derived(_) => {}
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum EventValidationError {
    #[error("unknown event schema version {0}")]
    UnknownSchemaVersion(u16),
    #[error("event type cannot be empty")]
    EmptyEventType,
    #[error("code version cannot be empty")]
    EmptyCodeVersion,
    #[error("configuration hash must be a 32-byte lowercase or uppercase hexadecimal digest")]
    InvalidConfigHash,
    #[error("market origin requires source_id and channel_id")]
    IncompleteMarketOrigin,
    #[error("market receive timestamp cannot precede source timestamp")]
    ReceiveBeforeSource,
    #[error("derived origin requires producer_component")]
    IncompleteDerivedOrigin,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OperatingMode, SystemConfig, hash_config};

    fn sample() -> EventEnvelope {
        let config = SystemConfig::baseline(OperatingMode::Replay);
        let event_id = EventId::derived("sample-event");
        EventEnvelope {
            event_id,
            event_type: "TEST_EVENT".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: SessionId::derived("sample-session"),
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "core-test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: DateTime::parse_from_rfc3339("2026-09-15T14:00:00.000000000Z")
                .unwrap()
                .with_timezone(&Utc),
            config_hash: hash_config(&config).unwrap(),
            code_version: "test".to_owned(),
            payload: serde_json::json!({"ok": true}),
        }
    }

    #[test]
    fn envelope_round_trip_preserves_identity_and_payload() {
        let event = sample();
        let encoded = serde_json::to_vec(&event).unwrap();
        let decoded: EventEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, event);
        assert!(decoded.validate().is_ok());
    }

    #[test]
    fn unknown_schema_fails_loudly() {
        let mut event = sample();
        event.schema_version = 999;
        assert_eq!(
            event.validate(),
            Err(EventValidationError::UnknownSchemaVersion(999))
        );
    }
}
