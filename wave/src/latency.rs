use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FastEntryLatencyMetrics {
    pub observations: u64,
    pub ignition_to_decision_ms: Vec<u64>,
    pub decision_to_submit_ms: Vec<u64>,
    pub fills_in_first_twenty_percent: u64,
    pub false_fires: u64,
}

impl FastEntryLatencyMetrics {
    pub fn record_decision(&mut self, ignition_to_decision_ms: u64) {
        self.observations = self.observations.saturating_add(1);
        self.ignition_to_decision_ms.push(ignition_to_decision_ms);
    }

    pub fn record_submit(&mut self, decision_to_submit_ms: u64) {
        self.decision_to_submit_ms.push(decision_to_submit_ms);
    }

    #[must_use]
    pub fn median_ignition_to_decision_ms(&self) -> Option<u64> {
        median(&self.ignition_to_decision_ms)
    }

    #[must_use]
    pub fn p95_decision_to_submit_ms(&self) -> Option<u64> {
        percentile(&self.decision_to_submit_ms, 95)
    }
}

fn median(values: &[u64]) -> Option<u64> {
    percentile(values, 50)
}

fn percentile(values: &[u64], percentile: usize) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let index = ((sorted.len() - 1) * percentile).div_ceil(100);
    sorted.get(index).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_summaries_are_deterministic() {
        let mut metrics = FastEntryLatencyMetrics::default();
        for value in [5, 10, 20, 40, 80] {
            metrics.record_decision(value);
        }
        assert_eq!(metrics.median_ignition_to_decision_ms(), Some(20));
    }
}
