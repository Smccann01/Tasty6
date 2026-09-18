use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperatingMode {
    Replay,
    Research,
    Simulation,
    Shadow,
    LiveConfirmed,
    LiveAutomated,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Capability {
    ReadMarketData,
    ReadBrokerState,
    WriteJournal,
    RunSimulation,
    EvaluateGate,
    RequireLiveArm,
    SubmitBrokerOrder,
    AutomatedSubmission,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PermissionSet {
    pub mode: OperatingMode,
    pub capabilities: BTreeSet<Capability>,
}

impl PermissionSet {
    #[must_use]
    pub fn baseline(mode: OperatingMode) -> Self {
        use Capability::{
            AutomatedSubmission, EvaluateGate, ReadBrokerState, ReadMarketData, RequireLiveArm,
            RunSimulation, SubmitBrokerOrder, WriteJournal,
        };

        let mut capabilities = BTreeSet::from([ReadMarketData, WriteJournal]);
        match mode {
            OperatingMode::Replay | OperatingMode::Research | OperatingMode::Simulation => {
                capabilities.insert(RunSimulation);
            }
            OperatingMode::Shadow => {
                capabilities.extend([RunSimulation, EvaluateGate, ReadBrokerState]);
            }
            OperatingMode::LiveConfirmed => {
                capabilities.extend([
                    EvaluateGate,
                    ReadBrokerState,
                    RequireLiveArm,
                    SubmitBrokerOrder,
                ]);
            }
            OperatingMode::LiveAutomated => {
                capabilities.extend([
                    EvaluateGate,
                    ReadBrokerState,
                    RequireLiveArm,
                    SubmitBrokerOrder,
                    AutomatedSubmission,
                ]);
            }
        }
        Self { mode, capabilities }
    }

    /// Validates that privileged capabilities are compatible with the operating mode.
    ///
    /// # Errors
    ///
    /// Returns [`PermissionError`] when broker-write or automation privileges leak into a
    /// non-live mode or when automation lacks broker-write capability.
    pub fn validate(&self) -> Result<(), PermissionError> {
        let can_submit = self.capabilities.contains(&Capability::SubmitBrokerOrder);
        let requires_arm = self.capabilities.contains(&Capability::RequireLiveArm);
        let can_automate = self.capabilities.contains(&Capability::AutomatedSubmission);
        if can_submit
            && !matches!(
                self.mode,
                OperatingMode::LiveConfirmed | OperatingMode::LiveAutomated
            )
        {
            return Err(PermissionError::BrokerWriteOutsideLive(self.mode));
        }
        if can_automate && self.mode != OperatingMode::LiveAutomated {
            return Err(PermissionError::AutomationOutsideAutomatedMode(self.mode));
        }
        if can_automate && !can_submit {
            return Err(PermissionError::AutomationWithoutBrokerWrite);
        }
        if can_submit && !requires_arm {
            return Err(PermissionError::BrokerWriteWithoutArmGate);
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum PermissionError {
    #[error("broker-write capability is forbidden in mode {0:?}")]
    BrokerWriteOutsideLive(OperatingMode),
    #[error("automated submission is forbidden in mode {0:?}")]
    AutomationOutsideAutomatedMode(OperatingMode),
    #[error("automated submission requires broker-write capability")]
    AutomationWithoutBrokerWrite,
    #[error("broker-write capability requires the live ARM gate")]
    BrokerWriteWithoutArmGate,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_live_modes_never_receive_broker_write() {
        for mode in [
            OperatingMode::Replay,
            OperatingMode::Research,
            OperatingMode::Simulation,
            OperatingMode::Shadow,
        ] {
            let permissions = PermissionSet::baseline(mode);
            assert!(
                !permissions
                    .capabilities
                    .contains(&Capability::SubmitBrokerOrder)
            );
            assert!(permissions.validate().is_ok());
        }
    }

    #[test]
    fn injected_write_capability_is_rejected() {
        let mut permissions = PermissionSet::baseline(OperatingMode::Shadow);
        permissions
            .capabilities
            .insert(Capability::SubmitBrokerOrder);
        assert!(matches!(
            permissions.validate(),
            Err(PermissionError::BrokerWriteOutsideLive(_))
        ));
    }

    #[test]
    fn live_mode_cannot_remove_arm_gate() {
        let mut permissions = PermissionSet::baseline(OperatingMode::LiveConfirmed);
        permissions.capabilities.remove(&Capability::RequireLiveArm);
        assert_eq!(
            permissions.validate(),
            Err(PermissionError::BrokerWriteWithoutArmGate)
        );
    }
}
