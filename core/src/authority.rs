use serde::{Deserialize, Serialize};

/// Highest evidence stage an object has actually earned. This is deliberately monotonic:
/// displaying a contract or candidate must never imply authority from a later stage.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceAuthorityLevel {
    ReferenceOnly,
    QuoteFresh,
    GreeksFresh,
    ModelEligible,
    ScenarioEvaluated,
    Calibrated,
    Validated,
    GateEligible,
}

impl EvidenceAuthorityLevel {
    #[must_use]
    pub const fn permits_live_gate(self) -> bool {
        matches!(self, Self::Validated | Self::GateEligible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_is_ordered_and_only_validated_evidence_can_reach_the_gate() {
        assert!(EvidenceAuthorityLevel::QuoteFresh < EvidenceAuthorityLevel::ScenarioEvaluated);
        assert!(!EvidenceAuthorityLevel::Calibrated.permits_live_gate());
        assert!(EvidenceAuthorityLevel::Validated.permits_live_gate());
        assert!(EvidenceAuthorityLevel::GateEligible.permits_live_gate());
    }
}
