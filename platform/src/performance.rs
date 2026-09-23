//! Bounded runtime performance telemetry for long-running session components.
//!
//! The collector retains fixed histogram buckets and counters only. It never retains one sample
//! per event, so enabling telemetry cannot recreate the market-tick memory amplification that this
//! repository deliberately removed.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

// Microsecond upper bounds. The final bucket catches every larger value.
const LATENCY_BUCKETS_US: [u64; 22] = [
    1,
    2,
    5,
    10,
    20,
    50,
    100,
    200,
    500,
    1_000,
    2_000,
    5_000,
    10_000,
    20_000,
    50_000,
    100_000,
    200_000,
    500_000,
    1_000_000,
    2_000_000,
    5_000_000,
    u64::MAX,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PerformanceMode {
    Normal,
    Degraded,
    Overload,
}

impl PerformanceMode {
    /// Derives an operational mode without weakening critical work. Consumers may reduce only
    /// coalescible intelligence work when this returns `Degraded` or `Overload`.
    #[must_use]
    pub const fn from_source_state(
        recovering: bool,
        source_age_ms: u64,
        critical_backpressure: bool,
    ) -> Self {
        if critical_backpressure || source_age_ms > 5_000 {
            Self::Overload
        } else if recovering || source_age_ms > 1_000 {
            Self::Degraded
        } else {
            Self::Normal
        }
    }
}

#[derive(Clone, Debug, Default)]
struct LatencyHistogram {
    buckets: [u64; LATENCY_BUCKETS_US.len()],
    count: u64,
    total_micros: u64,
    maximum_micros: u64,
}

impl LatencyHistogram {
    fn record(&mut self, duration: Duration) {
        let micros = u64::try_from(duration.as_micros()).unwrap_or(u64::MAX);
        let index = LATENCY_BUCKETS_US
            .iter()
            .position(|upper| micros <= *upper)
            .unwrap_or(LATENCY_BUCKETS_US.len() - 1);
        self.buckets[index] = self.buckets[index].saturating_add(1);
        self.count = self.count.saturating_add(1);
        self.total_micros = self.total_micros.saturating_add(micros);
        self.maximum_micros = self.maximum_micros.max(micros);
    }

    fn quantile(&self, numerator: u64, denominator: u64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let rank = self
            .count
            .saturating_mul(numerator)
            .div_ceil(denominator)
            .max(1);
        let mut cumulative = 0_u64;
        for (index, count) in self.buckets.iter().enumerate() {
            cumulative = cumulative.saturating_add(*count);
            if cumulative >= rank {
                return LATENCY_BUCKETS_US[index].min(self.maximum_micros);
            }
        }
        self.maximum_micros
    }

    fn report(&self) -> StagePerformance {
        StagePerformance {
            count: self.count,
            total_micros: self.total_micros,
            mean_micros: (self.count > 0).then(|| self.total_micros / self.count),
            p50_micros: self.quantile(50, 100),
            p90_micros: self.quantile(90, 100),
            p95_micros: self.quantile(95, 100),
            p99_micros: self.quantile(99, 100),
            maximum_micros: self.maximum_micros,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagePerformance {
    pub count: u64,
    pub total_micros: u64,
    pub mean_micros: Option<u64>,
    pub p50_micros: u64,
    pub p90_micros: u64,
    pub p95_micros: u64,
    pub p99_micros: u64,
    pub maximum_micros: u64,
}

#[derive(Clone, Debug, Default)]
pub struct PerformanceMonitor {
    stages: BTreeMap<String, LatencyHistogram>,
    counters: BTreeMap<String, u64>,
    gauges: BTreeMap<String, i64>,
}

impl PerformanceMonitor {
    pub fn record(&mut self, stage: impl Into<String>, duration: Duration) {
        self.stages
            .entry(stage.into())
            .or_default()
            .record(duration);
    }

    pub fn increment(&mut self, name: impl Into<String>, amount: u64) {
        let counter = self.counters.entry(name.into()).or_default();
        *counter = counter.saturating_add(amount);
    }

    pub fn gauge(&mut self, name: impl Into<String>, value: i64) {
        self.gauges.insert(name.into(), value);
    }

    /// Records accelerator probe outcome. Enabling GPU cannot grant market or broker authority.
    pub fn record_accelerator(&mut self, info: &crate::AcceleratorInfo) {
        self.increment("accelerator.enabled", u64::from(info.compute_available));
        self.gauge(
            "accelerator.backend",
            match info.backend {
                crate::ComputeBackend::Cpu => 0,
                crate::ComputeBackend::VulkanGpu => 1,
                crate::ComputeBackend::Rocm => 2,
                crate::ComputeBackend::Cuda => 3,
            },
        );
        if let Some(score) = info.benchmark_score {
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            self.gauge("accelerator.speedup_ratio_milli", (score * 1_000.0) as i64);
        }
    }

    #[must_use]
    pub fn report(
        &self,
        session_id: Option<String>,
        run_id: impl Into<String>,
        mode: PerformanceMode,
    ) -> PerformanceSessionReport {
        PerformanceSessionReport {
            schema_version: 1,
            generated_at: Utc::now(),
            session_id,
            run_id: run_id.into(),
            mode,
            stages: self
                .stages
                .iter()
                .map(|(name, histogram)| (name.clone(), histogram.report()))
                .collect(),
            counters: self.counters.clone(),
            gauges: self.gauges.clone(),
            process: process_resource_sample(),
            measurement_capabilities: BTreeMap::from([
                (
                    "latencyHistograms".to_owned(),
                    "BOUNDED_FIXED_BUCKETS".to_owned(),
                ),
                ("processRss".to_owned(), "LINUX_PROC_STATUS".to_owned()),
                (
                    "allocationCounting".to_owned(),
                    "NOT_ENABLED_AVOIDS_GLOBAL_ALLOCATOR_HOT_PATH_OVERHEAD".to_owned(),
                ),
                (
                    "queueWait".to_owned(),
                    "ZERO_FOR_SYNCHRONOUS_SESSION_ENGINE_STAGES".to_owned(),
                ),
            ]),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessResourceSample {
    pub resident_bytes: Option<u64>,
    pub peak_resident_bytes: Option<u64>,
    pub threads: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceSessionReport {
    pub schema_version: u16,
    pub generated_at: DateTime<Utc>,
    pub session_id: Option<String>,
    pub run_id: String,
    pub mode: PerformanceMode,
    pub stages: BTreeMap<String, StagePerformance>,
    pub counters: BTreeMap<String, u64>,
    pub gauges: BTreeMap<String, i64>,
    pub process: ProcessResourceSample,
    pub measurement_capabilities: BTreeMap<String, String>,
}

fn process_resource_sample() -> ProcessResourceSample {
    let status = fs::read_to_string("/proc/self/status").ok();
    let value = |key: &str| {
        status.as_deref().and_then(|contents| {
            contents.lines().find_map(|line| {
                let (name, raw) = line.split_once(':')?;
                (name == key).then(|| raw.split_whitespace().next()?.parse::<u64>().ok())?
            })
        })
    };
    ProcessResourceSample {
        resident_bytes: value("VmRSS").and_then(|kib| kib.checked_mul(1_024)),
        peak_resident_bytes: value("VmHWM").and_then(|kib| kib.checked_mul(1_024)),
        threads: value("Threads"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_is_bounded_and_reports_tail_percentiles() {
        let mut monitor = PerformanceMonitor::default();
        for micros in [1, 2, 3, 10, 100, 1_000, 10_000, 100_000, 1_000_000] {
            monitor.record("stage", Duration::from_micros(micros));
        }
        let report = monitor.report(None, "run", PerformanceMode::Normal);
        let stage = &report.stages["stage"];
        assert_eq!(stage.count, 9);
        assert!(stage.p50_micros >= 100);
        assert!(stage.p95_micros >= stage.p90_micros);
        assert_eq!(stage.maximum_micros, 1_000_000);
    }

    #[test]
    fn performance_mode_preserves_critical_overload_signal() {
        assert_eq!(
            PerformanceMode::from_source_state(false, 50, false),
            PerformanceMode::Normal
        );
        assert_eq!(
            PerformanceMode::from_source_state(true, 50, false),
            PerformanceMode::Degraded
        );
        assert_eq!(
            PerformanceMode::from_source_state(false, 6_000, false),
            PerformanceMode::Overload
        );
        assert_eq!(
            PerformanceMode::from_source_state(false, 50, true),
            PerformanceMode::Overload
        );
    }
}
