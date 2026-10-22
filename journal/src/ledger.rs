use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use tasty6_core::{
    CandidateEvidenceEvent, CandidateVolatilityEvidenceEvent, DecisionFrameDeclared, EventId,
    PredictionDispositionEvent,
};

pub struct EvidenceLedger {
    connection: Connection,
}

impl EvidenceLedger {
    /// Opens or creates a rebuildable `SQLite` evidence projection.
    ///
    /// # Errors
    ///
    /// Returns [`LedgerError`] for database open or schema initialization failures.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LedgerError> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS decision_frames (
                event_id TEXT PRIMARY KEY,
                observation_id TEXT NOT NULL UNIQUE,
                decision_frame_id TEXT NOT NULL UNIQUE,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS prediction_dispositions (
                event_id TEXT PRIMARY KEY,
                observation_id TEXT NOT NULL UNIQUE,
                payload_json TEXT NOT NULL,
                FOREIGN KEY(observation_id) REFERENCES decision_frames(observation_id)
            );
            CREATE TABLE IF NOT EXISTS candidate_events (
                event_id TEXT PRIMARY KEY,
                candidate_id TEXT NOT NULL,
                prediction_id TEXT NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS candidate_volatility_events (
                event_id TEXT PRIMARY KEY,
                candidate_id TEXT NOT NULL,
                prediction_id TEXT NOT NULL,
                surface_id TEXT NOT NULL,
                volatility_state_id TEXT NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS checkpoints (
                component TEXT PRIMARY KEY,
                segment_path TEXT NOT NULL,
                byte_offset INTEGER NOT NULL,
                event_id TEXT NOT NULL
            );
            ",
        )?;
        Ok(Self { connection })
    }

    /// Applies one immutable candidate lifecycle event idempotently.
    ///
    /// # Errors
    ///
    /// Returns [`LedgerError`] for invalid evidence, event conflicts, or database failures.
    pub fn apply_candidate_event(&self, event: &CandidateEvidenceEvent) -> Result<(), LedgerError> {
        event
            .validate()
            .map_err(LedgerError::InvalidCandidateEvidence)?;
        let payload = serde_json::to_string(event)?;
        let existing: Option<String> = self
            .connection
            .query_row(
                "SELECT payload_json FROM candidate_events WHERE event_id=?1",
                [event.event_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(existing) = existing {
            return if existing == payload {
                Ok(())
            } else {
                Err(LedgerError::EventConflict(event.event_id))
            };
        }
        self.connection.execute(
            "INSERT INTO candidate_events(event_id, candidate_id, prediction_id, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                event.event_id.to_string(),
                event.candidate_id.to_string(),
                event.prediction_id.to_string(),
                payload
            ],
        )?;
        Ok(())
    }

    /// Applies an immutable candidate-to-volatility feature join idempotently.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid evidence, conflicting IDs, serialization, or database failure.
    pub fn apply_candidate_volatility_event(
        &self,
        event: &CandidateVolatilityEvidenceEvent,
    ) -> Result<(), LedgerError> {
        event
            .validate()
            .map_err(LedgerError::InvalidCandidateVolatilityEvidence)?;
        let payload = serde_json::to_string(event)?;
        let existing: Option<String> = self
            .connection
            .query_row(
                "SELECT payload_json FROM candidate_volatility_events WHERE event_id=?1",
                [event.event_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(existing) = existing {
            return if existing == payload {
                Ok(())
            } else {
                Err(LedgerError::EventConflict(event.event_id))
            };
        }
        self.connection.execute(
            "INSERT INTO candidate_volatility_events(
                event_id,candidate_id,prediction_id,surface_id,volatility_state_id,payload_json
             ) VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                event.event_id.to_string(),
                event.candidate_id.to_string(),
                event.prediction_id.to_string(),
                event.surface_id.to_string(),
                event.volatility_state_id.to_string(),
                payload,
            ],
        )?;
        Ok(())
    }

    /// Applies an immutable decision-frame declaration idempotently.
    ///
    /// # Errors
    ///
    /// Returns [`LedgerError`] for serialization, conflicts, or database failures.
    pub fn apply_decision_frame(&self, event: &DecisionFrameDeclared) -> Result<(), LedgerError> {
        insert_immutable(
            &self.connection,
            "decision_frames",
            &event.event_id,
            &event.observation_id.to_string(),
            Some(("decision_frame_id", event.decision_frame_id.to_string())),
            &serde_json::to_string(event)?,
        )
    }

    /// Applies one terminal prediction disposition idempotently.
    ///
    /// # Errors
    ///
    /// Returns [`LedgerError`] for invalid lineage, conflicts, or database failures.
    pub fn apply_prediction_disposition(
        &self,
        event: &PredictionDispositionEvent,
    ) -> Result<(), LedgerError> {
        event.validate().map_err(LedgerError::InvalidObservation)?;
        insert_immutable(
            &self.connection,
            "prediction_dispositions",
            &event.event_id,
            &event.observation_id.to_string(),
            None,
            &serde_json::to_string(event)?,
        )
    }

    /// Stores the last durably projected journal position for a component.
    ///
    /// # Errors
    ///
    /// Returns [`LedgerError`] for invalid offsets or database failures.
    pub fn checkpoint(
        &self,
        component: &str,
        segment_path: &str,
        byte_offset: u64,
        event_id: EventId,
    ) -> Result<(), LedgerError> {
        let offset =
            i64::try_from(byte_offset).map_err(|_| LedgerError::OffsetOverflow(byte_offset))?;
        self.connection.execute(
            "INSERT INTO checkpoints(component, segment_path, byte_offset, event_id)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(component) DO UPDATE SET
                segment_path=excluded.segment_path,
                byte_offset=excluded.byte_offset,
                event_id=excluded.event_id",
            params![component, segment_path, offset, event_id.to_string()],
        )?;
        Ok(())
    }

    /// Returns a decision-frame projection by observation ID.
    ///
    /// # Errors
    ///
    /// Returns [`LedgerError`] for database or decoding failures.
    pub fn decision_frame(
        &self,
        observation_id: &str,
    ) -> Result<Option<DecisionFrameDeclared>, LedgerError> {
        let payload: Option<String> = self
            .connection
            .query_row(
                "SELECT payload_json FROM decision_frames WHERE observation_id=?1",
                [observation_id],
                |row| row.get(0),
            )
            .optional()?;
        payload
            .map(|value| serde_json::from_str(&value).map_err(LedgerError::Json))
            .transpose()
    }
}

fn insert_immutable(
    connection: &Connection,
    table: &str,
    event_id: &EventId,
    observation_id: &str,
    additional: Option<(&str, String)>,
    payload: &str,
) -> Result<(), LedgerError> {
    let existing: Option<String> = connection
        .query_row(
            &format!("SELECT payload_json FROM {table} WHERE event_id=?1"),
            [event_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(existing) = existing {
        return if existing == payload {
            Ok(())
        } else {
            Err(LedgerError::EventConflict(*event_id))
        };
    }

    let result = if let Some((column, value)) = additional {
        connection.execute(
            &format!(
                "INSERT INTO {table}(event_id, observation_id, {column}, payload_json) VALUES (?1, ?2, ?3, ?4)"
            ),
            params![event_id.to_string(), observation_id, value, payload],
        )
    } else {
        connection.execute(
            &format!(
                "INSERT INTO {table}(event_id, observation_id, payload_json) VALUES (?1, ?2, ?3)"
            ),
            params![event_id.to_string(), observation_id, payload],
        )
    };
    result.map(|_| ()).map_err(|error| {
        if error.sqlite_error_code().is_some() {
            LedgerError::ObservationConflict(observation_id.to_owned())
        } else {
            LedgerError::Sql(error)
        }
    })
}

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("event ID {0} was reused with different content")]
    EventConflict(EventId),
    #[error("observation {0} already has a conflicting immutable record")]
    ObservationConflict(String),
    #[error("checkpoint offset exceeds SQLite integer range: {0}")]
    OffsetOverflow(u64),
    #[error("invalid observation event: {0}")]
    InvalidObservation(#[source] tasty6_core::ObservationError),
    #[error("invalid candidate evidence: {0}")]
    InvalidCandidateEvidence(#[source] tasty6_core::CandidateEvidenceError),
    #[error("invalid candidate volatility evidence: {0}")]
    InvalidCandidateVolatilityEvidence(#[source] tasty6_core::CandidateVolatilityEvidenceError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use tasty6_core::{
        CandidateDisposition, CandidateId, DecisionFrameId, ObservationId, PredictionId, SessionId,
        SnapshotId, VariancePermissionId, VolSurfaceId, VolatilityStateId,
    };
    use tempfile::tempdir;

    #[test]
    fn decision_frame_round_trip_is_idempotent_and_reopenable() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("ledger.sqlite");
        let instant = Utc.with_ymd_and_hms(2026, 9, 15, 14, 0, 0).unwrap();
        let event = DecisionFrameDeclared {
            event_id: EventId::derived("frame-event"),
            observation_id: ObservationId::derived("observation"),
            decision_frame_id: DecisionFrameId::derived("frame"),
            session_id: SessionId::derived("session"),
            symbol: "SPY".to_owned(),
            horizon_seconds: 60,
            scheduled_decision_timestamp: instant,
            config_hash: "00".repeat(32),
            code_version: "test".to_owned(),
            created_at: instant,
        };
        {
            let ledger = EvidenceLedger::open(&path).unwrap();
            ledger.apply_decision_frame(&event).unwrap();
            ledger.apply_decision_frame(&event).unwrap();
        }
        let reopened = EvidenceLedger::open(&path).unwrap();
        assert_eq!(
            reopened
                .decision_frame(&event.observation_id.to_string())
                .unwrap(),
            Some(event)
        );
    }

    #[test]
    fn candidate_lifecycle_is_idempotent_but_conflicting_event_ids_fail() {
        let directory = tempdir().unwrap();
        let ledger = EvidenceLedger::open(directory.path().join("ledger.sqlite")).unwrap();
        let event = CandidateEvidenceEvent {
            event_id: EventId::derived("candidate-event"),
            candidate_id: CandidateId::derived("candidate"),
            prediction_id: PredictionId::derived("prediction"),
            snapshot_id: SnapshotId::derived("snapshot"),
            disposition: CandidateDisposition::Generated,
            reason_codes: Vec::new(),
            policy_version: "generator-v1".to_owned(),
            decided_at: Utc.with_ymd_and_hms(2026, 9, 16, 15, 0, 0).unwrap(),
        };
        ledger.apply_candidate_event(&event).unwrap();
        ledger.apply_candidate_event(&event).unwrap();
        let count: i64 = ledger
            .connection
            .query_row("SELECT COUNT(*) FROM candidate_events", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);

        let mut conflict = event.clone();
        conflict.disposition = CandidateDisposition::Filtered;
        conflict.reason_codes = vec!["POLICY_REJECTED".to_owned()];
        assert!(matches!(
            ledger.apply_candidate_event(&conflict),
            Err(LedgerError::EventConflict(_))
        ));
    }

    #[test]
    fn candidate_volatility_join_is_immutable_and_idempotent() {
        let directory = tempdir().unwrap();
        let ledger = EvidenceLedger::open(directory.path().join("ledger.sqlite")).unwrap();
        let event = CandidateVolatilityEvidenceEvent {
            event_id: EventId::derived("candidate-volatility-event"),
            candidate_id: CandidateId::derived("candidate"),
            prediction_id: PredictionId::derived("prediction"),
            source_snapshot_id: SnapshotId::derived("snapshot"),
            surface_id: VolSurfaceId::derived("surface"),
            volatility_state_id: VolatilityStateId::derived("volatility-state"),
            structure_state_id: None,
            variance_permission_id: VariancePermissionId::derived("permission"),
            data_tier: "RETAIL".to_owned(),
            authority: "SHADOW_ONLY".to_owned(),
            policy_version: "candidate-volatility-v1".to_owned(),
            attached_at: Utc.with_ymd_and_hms(2026, 9, 29, 15, 0, 0).unwrap(),
        };
        ledger.apply_candidate_volatility_event(&event).unwrap();
        ledger.apply_candidate_volatility_event(&event).unwrap();
        let count: i64 = ledger
            .connection
            .query_row(
                "SELECT COUNT(*) FROM candidate_volatility_events",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
}
