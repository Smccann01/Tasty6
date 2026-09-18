use crate::{CandidateDisposition, CandidateId, EventId, PredictionId, SnapshotId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CandidateEvidenceEvent {
    pub event_id: EventId,
    pub candidate_id: CandidateId,
    pub prediction_id: PredictionId,
    pub snapshot_id: SnapshotId,
    pub disposition: CandidateDisposition,
    pub reason_codes: Vec<String>,
    pub policy_version: String,
    pub decided_at: DateTime<Utc>,
}

impl CandidateEvidenceEvent {
    /// Validates immutable candidate lineage and explicit disposition evidence.
    ///
    /// # Errors
    ///
    /// Returns an error when policy or rejection reasons are missing.
    pub fn validate(&self) -> Result<(), CandidateEvidenceError> {
        if self.policy_version.trim().is_empty() {
            return Err(CandidateEvidenceError::MissingPolicyVersion);
        }
        if matches!(
            self.disposition,
            CandidateDisposition::Filtered | CandidateDisposition::Expired
        ) && self.reason_codes.is_empty()
        {
            return Err(CandidateEvidenceError::MissingReasonCode);
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum CandidateEvidenceError {
    #[error("candidate evidence requires a policy version")]
    MissingPolicyVersion,
    #[error("filtered or expired candidate evidence requires a reason code")]
    MissingReasonCode,
}
