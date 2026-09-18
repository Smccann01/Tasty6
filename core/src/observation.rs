use crate::{
    DecisionFrameId, EventId, FeatureFrameId, IncidentId, MoverObservationId, ObservationId,
    PredictionDisposition, PredictionId, SessionId, SnapshotId,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DecisionFrameDeclared {
    pub event_id: EventId,
    pub observation_id: ObservationId,
    pub decision_frame_id: DecisionFrameId,
    pub session_id: SessionId,
    pub symbol: String,
    pub horizon_seconds: u32,
    pub scheduled_decision_timestamp: DateTime<Utc>,
    pub config_hash: String,
    pub code_version: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PredictionDispositionEvent {
    pub event_id: EventId,
    pub observation_id: ObservationId,
    pub disposition: PredictionDisposition,
    pub prediction_id: Option<PredictionId>,
    pub snapshot_id: Option<SnapshotId>,
    pub mover_observation_id: Option<MoverObservationId>,
    pub feature_frame_id: Option<FeatureFrameId>,
    pub incident_id: Option<IncidentId>,
    pub reason_code: Option<String>,
    pub decision_timestamp: DateTime<Utc>,
}

impl PredictionDispositionEvent {
    /// Validates disposition-specific lineage requirements.
    ///
    /// # Errors
    ///
    /// Returns [`ObservationError`] when a prediction or incident disposition is missing required
    /// lineage, or when incompatible lineage is present.
    pub fn validate(&self) -> Result<(), ObservationError> {
        match self.disposition {
            PredictionDisposition::Predicted => {
                if self.prediction_id.is_none()
                    || self.snapshot_id.is_none()
                    || self.feature_frame_id.is_none()
                {
                    return Err(ObservationError::PredictedWithoutLineage);
                }
                if self.incident_id.is_some() {
                    return Err(ObservationError::PredictedWithIncident);
                }
            }
            PredictionDisposition::Ineligible | PredictionDisposition::ExpiredBeforePrediction => {
                if self.incident_id.is_none()
                    || self.reason_code.as_deref().is_none_or(str::is_empty)
                {
                    return Err(ObservationError::IncidentDispositionWithoutReason);
                }
            }
            PredictionDisposition::Abstained => {
                if self.reason_code.as_deref().is_none_or(str::is_empty) {
                    return Err(ObservationError::AbstentionWithoutReason);
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum ObservationError {
    #[error("predicted disposition requires prediction, snapshot, and feature-frame lineage")]
    PredictedWithoutLineage,
    #[error("predicted disposition cannot carry an infrastructure incident")]
    PredictedWithIncident,
    #[error("ineligible or expired disposition requires incident_id and reason_code")]
    IncidentDispositionWithoutReason,
    #[error("abstention requires a reason_code")]
    AbstentionWithoutReason,
}
