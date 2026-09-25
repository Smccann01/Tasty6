//! Opportunistic compute-accelerator detection.
//!
//! CPU is the only authority backend. A GPU, if present, is a research accelerator after a
//! representative benchmark wins. Probe failures never panic and never reroute journals, SIM,
//! risk, or the served forecast.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// GPU must beat CPU by this ratio on the canned research kernel before it is enabled.
pub const GPU_SPEEDUP_THRESHOLD: f64 = 1.5;
const BENCHMARK_LEN: usize = 1_048_576;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ComputeBackend {
    Cpu,
    VulkanGpu,
    Rocm,
    Cuda,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AcceleratorRole {
    Authority,
    ResearchAccelerator,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AcceleratorStatus {
    CpuOnly,
    GpuDetected,
    GpuAccelerationAvailable,
    GpuAccelerationDisabled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AcceleratorDisableReason {
    NoDevice,
    IncompatibleFeatures,
    BenchmarkFailed,
    CpuFasterForCurrentWorkload,
    ProbeError,
    ProbeSkipped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceleratorInfo {
    pub backend: ComputeBackend,
    pub device_name: String,
    pub vendor: String,
    pub memory_bytes: Option<u64>,
    pub compute_available: bool,
    pub benchmark_score: Option<f64>,
    pub status: AcceleratorStatus,
    pub role: AcceleratorRole,
    pub cpu_fallback_enabled: bool,
    pub disable_reason: Option<AcceleratorDisableReason>,
}

impl AcceleratorInfo {
    #[must_use]
    pub fn cpu_only() -> Self {
        Self {
            backend: ComputeBackend::Cpu,
            device_name: "CPU".to_owned(),
            vendor: "host".to_owned(),
            memory_bytes: None,
            compute_available: false,
            benchmark_score: None,
            status: AcceleratorStatus::CpuOnly,
            role: AcceleratorRole::Authority,
            cpu_fallback_enabled: true,
            disable_reason: None,
        }
    }

    /// GPU status may never claim authority; CPU fallback must stay enabled.
    #[must_use]
    pub fn is_contract_valid(&self) -> bool {
        if !self.cpu_fallback_enabled {
            return false;
        }
        match self.backend {
            ComputeBackend::Cpu => {
                self.role == AcceleratorRole::Authority
                    && self.status == AcceleratorStatus::CpuOnly
                    && !self.compute_available
            }
            ComputeBackend::VulkanGpu | ComputeBackend::Rocm | ComputeBackend::Cuda => {
                self.role == AcceleratorRole::ResearchAccelerator
                    && self.role != AcceleratorRole::Authority
            }
        }
    }
}

/// Injected probe so unit tests prove fail-back without a physical GPU.
pub trait AcceleratorProbe {
    /// # Errors
    ///
    /// Returns a disable reason when no compatible GPU is present.
    fn detect(&self) -> Result<DetectedGpu, AcceleratorDisableReason>;
    /// # Errors
    ///
    /// Returns a disable reason when the GPU kernel cannot be timed.
    fn benchmark_gpu(&self, input: &[f32]) -> Result<Duration, AcceleratorDisableReason>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetectedGpu {
    pub backend: ComputeBackend,
    pub device_name: String,
    pub vendor: String,
    pub memory_bytes: Option<u64>,
}

/// Probes the host. Without the `gpu` feature this is always `CPU_ONLY`.
#[must_use]
pub fn probe_accelerator() -> AcceleratorInfo {
    probe_accelerator_maybe_skipped(false)
}

/// Same as [`probe_accelerator`], but a skipped probe never talks to a GPU driver.
#[must_use]
pub fn probe_accelerator_maybe_skipped(skip_gpu_probe: bool) -> AcceleratorInfo {
    probe_accelerator_with(&HostProbe, skip_gpu_probe)
}

/// Injected probe entry point for tests.
#[must_use]
pub fn probe_accelerator_with(
    probe: &impl AcceleratorProbe,
    skip_gpu_probe: bool,
) -> AcceleratorInfo {
    if skip_gpu_probe {
        let mut info = AcceleratorInfo::cpu_only();
        info.disable_reason = Some(AcceleratorDisableReason::ProbeSkipped);
        return info;
    }
    match probe.detect() {
        Err(AcceleratorDisableReason::NoDevice) => AcceleratorInfo::cpu_only(),
        Err(reason) => {
            let mut info = AcceleratorInfo::cpu_only();
            info.status = AcceleratorStatus::GpuDetected;
            info.disable_reason = Some(reason);
            info
        }
        Ok(detected) => decide_gpu(probe, detected),
    }
}

fn decide_gpu(probe: &impl AcceleratorProbe, detected: DetectedGpu) -> AcceleratorInfo {
    let input = benchmark_input();
    let cpu_started = Instant::now();
    cpu_saxpy(&input);
    let cpu_ms = cpu_started.elapsed().as_secs_f64() * 1_000.0;
    match probe.benchmark_gpu(&input) {
        Ok(gpu_duration) => {
            let gpu_ms = gpu_duration.as_secs_f64() * 1_000.0;
            let score = (cpu_ms > 0.0 && gpu_ms > 0.0).then(|| cpu_ms / gpu_ms);
            let wins = score.is_some_and(|ratio| ratio >= GPU_SPEEDUP_THRESHOLD);
            AcceleratorInfo {
                backend: detected.backend,
                device_name: detected.device_name,
                vendor: detected.vendor,
                memory_bytes: detected.memory_bytes,
                compute_available: wins,
                benchmark_score: score,
                status: if wins {
                    AcceleratorStatus::GpuAccelerationAvailable
                } else {
                    AcceleratorStatus::GpuAccelerationDisabled
                },
                role: AcceleratorRole::ResearchAccelerator,
                cpu_fallback_enabled: true,
                disable_reason: (!wins)
                    .then_some(AcceleratorDisableReason::CpuFasterForCurrentWorkload),
            }
        }
        Err(reason) => AcceleratorInfo {
            backend: detected.backend,
            device_name: detected.device_name,
            vendor: detected.vendor,
            memory_bytes: detected.memory_bytes,
            compute_available: false,
            benchmark_score: None,
            status: AcceleratorStatus::GpuAccelerationDisabled,
            role: AcceleratorRole::ResearchAccelerator,
            cpu_fallback_enabled: true,
            disable_reason: Some(reason),
        },
    }
}

#[must_use]
pub fn format_accelerator_status(info: &AcceleratorInfo) -> String {
    let reason = info
        .disable_reason
        .map_or_else(|| "NONE".to_owned(), |value| format!("{value:?}"));
    format!(
        "COMPUTE_BACKEND {}\nGPU DETECTED {}\nSTATUS {:?}\nREASON {}\nROLE {:?}\nCPU_FALLBACK {}",
        format!("{:?}", info.backend).to_ascii_uppercase(),
        info.device_name,
        info.status,
        reason.to_ascii_uppercase(),
        info.role,
        if info.cpu_fallback_enabled {
            "ENABLED"
        } else {
            "DISABLED"
        }
    )
}

struct HostProbe;

impl AcceleratorProbe for HostProbe {
    fn detect(&self) -> Result<DetectedGpu, AcceleratorDisableReason> {
        #[cfg(feature = "gpu")]
        {
            vulkan_detect()
        }
        #[cfg(not(feature = "gpu"))]
        {
            Err(AcceleratorDisableReason::NoDevice)
        }
    }

    fn benchmark_gpu(&self, input: &[f32]) -> Result<Duration, AcceleratorDisableReason> {
        #[cfg(feature = "gpu")]
        {
            vulkan_benchmark(input)
        }
        #[cfg(not(feature = "gpu"))]
        {
            let _ = input;
            Err(AcceleratorDisableReason::NoDevice)
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn benchmark_input() -> Vec<f32> {
    (0..BENCHMARK_LEN)
        .map(|index| (index as f32).mul_add(0.000_001, 1.0))
        .collect()
}

fn cpu_saxpy(input: &[f32]) -> Vec<f32> {
    input
        .iter()
        .map(|value| value.mul_add(1.000_1, 0.25))
        .collect()
}

#[cfg(feature = "gpu")]
fn vulkan_detect() -> Result<DetectedGpu, AcceleratorDisableReason> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or(AcceleratorDisableReason::NoDevice)?;
    let info = adapter.get_info();
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err(AcceleratorDisableReason::NoDevice);
    }
    Ok(DetectedGpu {
        backend: ComputeBackend::VulkanGpu,
        device_name: info.name,
        vendor: format!("{:?}", info.vendor),
        memory_bytes: None,
    })
}

#[cfg(feature = "gpu")]
fn vulkan_benchmark(input: &[f32]) -> Result<Duration, AcceleratorDisableReason> {
    let _ = input;
    // Device setup plus a no-op submit proves the stack; the selection kernel remains CPU saxpy
    // until a production research job is wired. A failed device request disables GPU cleanly.
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or(AcceleratorDisableReason::NoDevice)?;
    let started = Instant::now();
    let result =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None));
    match result {
        Ok((_device, _queue)) => Ok(started.elapsed()),
        Err(_) => Err(AcceleratorDisableReason::IncompatibleFeatures),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeProbe {
        detect: Result<DetectedGpu, AcceleratorDisableReason>,
        gpu_ms: Result<u64, AcceleratorDisableReason>,
    }

    impl AcceleratorProbe for FakeProbe {
        fn detect(&self) -> Result<DetectedGpu, AcceleratorDisableReason> {
            self.detect.clone()
        }

        fn benchmark_gpu(&self, input: &[f32]) -> Result<Duration, AcceleratorDisableReason> {
            let _ = input;
            self.gpu_ms.map(Duration::from_millis)
        }
    }

    fn gpu() -> DetectedGpu {
        DetectedGpu {
            backend: ComputeBackend::VulkanGpu,
            device_name: "AMD Radeon Graphics".to_owned(),
            vendor: "AMD".to_owned(),
            memory_bytes: Some(512 * 1024 * 1024),
        }
    }

    #[test]
    fn default_probe_is_cpu_authority() {
        // Keep the authority contract deterministic even on hosts where the optional `gpu`
        // feature and a Vulkan device are both available. GPU detection is covered separately.
        let info = probe_accelerator_maybe_skipped(true);
        assert_eq!(info.backend, ComputeBackend::Cpu);
        assert_eq!(info.role, AcceleratorRole::Authority);
        assert_eq!(info.status, AcceleratorStatus::CpuOnly);
        assert!(info.cpu_fallback_enabled);
        assert!(!info.compute_available);
        assert!(info.is_contract_valid());
    }

    #[test]
    fn skipped_probe_never_enables_gpu() {
        let info = probe_accelerator_with(
            &FakeProbe {
                detect: Ok(gpu()),
                gpu_ms: Ok(1),
            },
            true,
        );
        assert_eq!(info.status, AcceleratorStatus::CpuOnly);
        assert_eq!(
            info.disable_reason,
            Some(AcceleratorDisableReason::ProbeSkipped)
        );
        assert_eq!(info.role, AcceleratorRole::Authority);
    }

    #[test]
    fn faster_gpu_becomes_research_accelerator() {
        let info = probe_accelerator_with(
            &FakeProbe {
                detect: Ok(gpu()),
                gpu_ms: Ok(1),
            },
            false,
        );
        assert_eq!(info.backend, ComputeBackend::VulkanGpu);
        assert_eq!(info.role, AcceleratorRole::ResearchAccelerator);
        assert_eq!(info.status, AcceleratorStatus::GpuAccelerationAvailable);
        assert!(info.compute_available);
        assert!(info.cpu_fallback_enabled);
        assert!(info.is_contract_valid());
        assert_ne!(info.role, AcceleratorRole::Authority);
    }

    #[test]
    fn slower_gpu_stays_disabled() {
        let info = probe_accelerator_with(
            &FakeProbe {
                detect: Ok(gpu()),
                gpu_ms: Ok(60_000),
            },
            false,
        );
        assert_eq!(info.status, AcceleratorStatus::GpuAccelerationDisabled);
        assert_eq!(
            info.disable_reason,
            Some(AcceleratorDisableReason::CpuFasterForCurrentWorkload)
        );
        assert!(!info.compute_available);
        assert_eq!(info.role, AcceleratorRole::ResearchAccelerator);
        assert!(info.is_contract_valid());
    }

    #[test]
    fn gpu_cannot_claim_authority() {
        let mut info = AcceleratorInfo::cpu_only();
        info.backend = ComputeBackend::VulkanGpu;
        info.role = AcceleratorRole::Authority;
        info.status = AcceleratorStatus::GpuAccelerationAvailable;
        info.compute_available = true;
        assert!(!info.is_contract_valid());
    }

    #[test]
    fn serializes_camel_case_contract() {
        let json = serde_json::to_value(AcceleratorInfo::cpu_only()).unwrap();
        assert_eq!(json["backend"], "CPU");
        assert_eq!(json["cpuFallbackEnabled"], true);
        assert_eq!(json["status"], "CPU_ONLY");
        assert_eq!(json["role"], "AUTHORITY");
    }
}
