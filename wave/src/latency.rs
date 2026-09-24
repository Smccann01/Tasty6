use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FastEntryLatencyMetrics {
    pub observations: u64,
    pub raw_crossing_to_qualified_ms: Vec<u64>,
    pub ingest_to_decision_ms: Vec<u64>,
    pub hot_evaluation_micros: Vec<u64>,
    pub decision_to_submit_ms: Vec<u64>,
    pub fills_in_first_twenty_percent: u64,
    pub false_fires: u64,
}

impl FastEntryLatencyMetrics {
    pub fn record_decision(
        &mut self,
        raw_crossing_to_qualified_ms: u64,
        ingest_to_decision_ms: u64,
        hot_evaluation_micros: u64,
    ) {
        self.observations = self.observations.saturating_add(1);
        self.raw_crossing_to_qualified_ms
            .push(raw_crossing_to_qualified_ms);
        self.ingest_to_decision_ms.push(ingest_to_decision_ms);
        self.hot_evaluation_micros.push(hot_evaluation_micros);
    }

    pub fn record_submit(&mut self, decision_to_submit_ms: u64) {
        self.decision_to_submit_ms.push(decision_to_submit_ms);
    }

    #[must_use]
    pub fn median_raw_crossing_to_qualified_ms(&self) -> Option<u64> {
        median(&self.raw_crossing_to_qualified_ms)
    }

    #[must_use]
    pub fn p95_ingest_to_decision_ms(&self) -> Option<u64> {
        percentile(&self.ingest_to_decision_ms, 95)
    }

    #[must_use]
    pub fn p99_hot_evaluation_micros(&self) -> Option<u64> {
        percentile(&self.hot_evaluation_micros, 99)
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
            metrics.record_decision(value, value / 2, value * 10);
        }
        assert_eq!(metrics.median_raw_crossing_to_qualified_ms(), Some(20));
        assert_eq!(metrics.p95_ingest_to_decision_ms(), Some(40));
        assert_eq!(metrics.p99_hot_evaluation_micros(), Some(800));
    }
}
