use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PredictionDisposition {
    Predicted,
    Abstained,
    Ineligible,
    ExpiredBeforePrediction,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CandidateDisposition {
    Generated,
    Filtered,
    SelectedForSimulation,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CandidateGenerationResult {
    NotRun,
    NotGenerated,
    Generated,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GateDisposition {
    NotEvaluated,
    Promoted,
    Rejected,
    Abstained,
    Expired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OutcomeDisposition {
    Pending,
    Labeled,
    Invalid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExecutionVenue {
    Simulation,
    Live,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrderState {
    Created,
    Submitted,
    Acknowledged,
    PartiallyFilled,
    Filled,
    Rejected,
    CancelPending,
    Cancelled,
    Expired,
}

#[must_use]
pub const fn valid_order_transition(from: OrderState, to: OrderState) -> bool {
    use OrderState::{
        Acknowledged, CancelPending, Cancelled, Created, Expired, Filled, PartiallyFilled,
        Rejected, Submitted,
    };
    matches!(
        (from, to),
        (Created, Submitted | Rejected | Expired)
            | (
                Submitted,
                Acknowledged | PartiallyFilled | Filled | Rejected | CancelPending | Expired
            )
            | (
                Acknowledged,
                PartiallyFilled | Filled | Rejected | CancelPending | Expired
            )
            | (
                PartiallyFilled,
                PartiallyFilled | Filled | CancelPending | Cancelled | Expired
            )
            | (CancelPending, Cancelled | PartiallyFilled | Filled)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_order_states_cannot_transition() {
        for terminal in [
            OrderState::Filled,
            OrderState::Rejected,
            OrderState::Cancelled,
            OrderState::Expired,
        ] {
            for target in [
                OrderState::Created,
                OrderState::Submitted,
                OrderState::Filled,
            ] {
                assert!(!valid_order_transition(terminal, target));
            }
        }
    }

    #[test]
    fn partial_fill_can_progress_or_cancel() {
        assert!(valid_order_transition(
            OrderState::PartiallyFilled,
            OrderState::Filled
        ));
        assert!(valid_order_transition(
            OrderState::PartiallyFilled,
            OrderState::CancelPending
        ));
    }
}
