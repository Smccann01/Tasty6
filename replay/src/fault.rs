use crate::RawReplayRecord;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct FaultPlan {
    pub duplicate_event: Option<u64>,
    pub drop_event: Option<u64>,
    pub delay_event: Option<DelayFault>,
    pub reorder_events: Option<ReorderFault>,
    pub disconnect: Option<u64>,
    pub corrupt_segment: bool,
    pub restart_at: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DelayFault {
    pub sequence: u64,
    pub milliseconds: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReorderFault {
    pub first_sequence: u64,
    pub second_sequence: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppliedFaults {
    pub duplicate_events: u64,
    pub dropped_events: u64,
    pub delayed_events: u64,
    pub reordered_pairs: u64,
    pub disconnects: u64,
    pub restart_filtered_events: u64,
}

pub(crate) fn apply_faults(
    records: Vec<RawReplayRecord>,
    plan: &FaultPlan,
) -> Result<(Vec<RawReplayRecord>, AppliedFaults), FaultError> {
    if plan.corrupt_segment {
        return Err(FaultError::InjectedCorruption);
    }
    validate(plan)?;
    let mut applied = AppliedFaults::default();
    let mut selected = records
        .into_iter()
        .filter(|record| {
            let retained = plan
                .restart_at
                .is_none_or(|start| record.capture.transport_sequence >= start);
            if !retained {
                applied.restart_filtered_events += 1;
            }
            retained
        })
        .collect::<Vec<_>>();

    if let Some(sequence) = plan.drop_event {
        let before = selected.len();
        selected.retain(|record| record.capture.transport_sequence != sequence);
        applied.dropped_events = u64::from(selected.len() != before);
    }

    if let Some(reorder) = &plan.reorder_events {
        let first = selected
            .iter()
            .position(|record| record.capture.transport_sequence == reorder.first_sequence);
        let second = selected
            .iter()
            .position(|record| record.capture.transport_sequence == reorder.second_sequence);
        if let (Some(first), Some(second)) = (first, second) {
            selected.swap(first, second);
            applied.reordered_pairs = 1;
        }
    }

    if let Some(delay) = &plan.delay_event
        && let Some(record) = selected
            .iter_mut()
            .find(|record| record.capture.transport_sequence == delay.sequence)
    {
        record.delivery_delay_milliseconds =
            u64::try_from(delay.milliseconds).map_err(|_| FaultError::NegativeDelay)?;
        applied.delayed_events = 1;
    }

    if let Some(sequence) = plan.duplicate_event
        && let Some(index) = selected
            .iter()
            .position(|record| record.capture.transport_sequence == sequence)
    {
        let mut duplicate = selected[index].clone();
        duplicate.occurrence = duplicate.occurrence.saturating_add(1);
        selected.insert(index + 1, duplicate);
        applied.duplicate_events = 1;
    }
    Ok((selected, applied))
}

fn validate(plan: &FaultPlan) -> Result<(), FaultError> {
    if plan
        .delay_event
        .as_ref()
        .is_some_and(|fault| fault.milliseconds < 0)
    {
        return Err(FaultError::NegativeDelay);
    }
    if plan
        .reorder_events
        .as_ref()
        .is_some_and(|fault| fault.first_sequence == fault.second_sequence)
    {
        return Err(FaultError::SameReorderSequence);
    }
    let targeted = [
        plan.duplicate_event.map(|value| ("duplicate", value)),
        plan.drop_event.map(|value| ("drop", value)),
        plan.delay_event
            .as_ref()
            .map(|value| ("delay", value.sequence)),
    ]
    .into_iter()
    .flatten();
    let mut seen = BTreeMap::new();
    for (kind, sequence) in targeted {
        if let Some(previous) = seen.insert(sequence, kind) {
            return Err(FaultError::ConflictingFaults {
                sequence,
                first: previous,
                second: kind,
            });
        }
    }
    Ok(())
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum FaultError {
    #[error("injected segment corruption stopped replay before output")]
    InjectedCorruption,
    #[error("delay duration cannot be negative")]
    NegativeDelay,
    #[error("reorder sequences must be different")]
    SameReorderSequence,
    #[error("faults {first} and {second} both target transport sequence {sequence}")]
    ConflictingFaults {
        sequence: u64,
        first: &'static str,
        second: &'static str,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use tasty6_core::EventId;
    use tasty6_market::RawCapture;

    fn records() -> Vec<RawReplayRecord> {
        (1..=3)
            .map(|sequence| RawReplayRecord {
                record_id: EventId::derived(&format!("raw-{sequence}")),
                capture: RawCapture {
                    transport_sequence: sequence,
                    received_at: Utc
                        .with_ymd_and_hms(2026, 9, 15, 14, 0, u32::try_from(sequence).unwrap())
                        .unwrap(),
                    source: "test".to_owned(),
                    content_type: "application/json".to_owned(),
                    bytes: vec![u8::try_from(sequence).unwrap()],
                },
                occurrence: 0,
                delivery_delay_milliseconds: 0,
            })
            .collect()
    }

    #[test]
    fn faults_are_repeatable_and_reported() {
        let plan = FaultPlan {
            duplicate_event: Some(2),
            reorder_events: Some(ReorderFault {
                first_sequence: 1,
                second_sequence: 3,
            }),
            restart_at: Some(1),
            ..FaultPlan::default()
        };
        let first = apply_faults(records(), &plan).unwrap();
        let second = apply_faults(records(), &plan).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            first
                .0
                .iter()
                .map(|item| item.capture.transport_sequence)
                .collect::<Vec<_>>(),
            vec![3, 2, 2, 1]
        );
        assert_eq!(first.1.duplicate_events, 1);
        assert_eq!(first.1.reordered_pairs, 1);
    }

    #[test]
    fn corruption_fails_before_replay() {
        let error = apply_faults(
            records(),
            &FaultPlan {
                corrupt_segment: true,
                ..FaultPlan::default()
            },
        )
        .unwrap_err();
        assert_eq!(error, FaultError::InjectedCorruption);
    }
}
