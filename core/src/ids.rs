use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

pub const DERIVED_EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x4f9e7a0a_4047_5abc_9b34_4c83a8c5d101);

macro_rules! canonical_id {
    ($name:ident) => {
        #[derive(
            Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }

            #[must_use]
            pub const fn from_uuid(value: Uuid) -> Self {
                Self(value)
            }

            #[must_use]
            pub fn derived(key: &str) -> Self {
                Self(Uuid::new_v5(&DERIVED_EVENT_NAMESPACE, key.as_bytes()))
            }

            #[must_use]
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(formatter)
            }
        }
    };
}

canonical_id!(EventId);
canonical_id!(SessionId);
canonical_id!(UnderlyingId);
canonical_id!(OptionContractId);
canonical_id!(DecisionFrameId);
canonical_id!(ObservationId);
canonical_id!(RawMarketEventId);
canonical_id!(NormalizedMarketEventId);
canonical_id!(SnapshotId);
canonical_id!(MoverObservationId);
canonical_id!(FeatureFrameId);
canonical_id!(PredictionId);
canonical_id!(ScenarioSetId);
canonical_id!(CandidateId);
canonical_id!(SpreadEvaluationId);
canonical_id!(ExecutionAttemptId);
canonical_id!(SimulationOrderId);
canonical_id!(SimulationFillId);
canonical_id!(SimulationPositionId);
canonical_id!(PredictionOutcomeId);
canonical_id!(TradeOutcomeId);
canonical_id!(ExperimentId);
canonical_id!(ValidatedSetupId);
canonical_id!(GateDecisionId);
canonical_id!(LiveArmLeaseId);
canonical_id!(LiveOrderId);
canonical_id!(LiveFillId);
canonical_id!(LivePositionId);
canonical_id!(EvidenceBundleId);
canonical_id!(IncidentId);
canonical_id!(ActionSnapshotId);
canonical_id!(WaveId);
canonical_id!(AttackCandidateId);
canonical_id!(WaveOutcomeId);
canonical_id!(TradeWaveOutcomeId);
canonical_id!(TacticalAssessmentId);
canonical_id!(MagazineGenerationId);
canonical_id!(StagedCandidateId);
canonical_id!(ArmedTicketId);
canonical_id!(HotTriggerId);
canonical_id!(FireDecisionId);
canonical_id!(VolSurfaceId);
canonical_id!(VolatilityStateId);
canonical_id!(StructureStateId);
canonical_id!(VariancePermissionId);
canonical_id!(HedgeIntentId);
canonical_id!(VolAttributionId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_ids_are_stable_and_namespaced() {
        let first = PredictionId::derived("session/frame/model-v1");
        let second = PredictionId::derived("session/frame/model-v1");
        let other = PredictionId::derived("session/frame/model-v2");
        assert_eq!(first, second);
        assert_ne!(first, other);
    }

    #[test]
    fn live_ids_are_uuid_v7() {
        assert_eq!(EventId::new().as_uuid().get_version_num(), 7);
    }
}
