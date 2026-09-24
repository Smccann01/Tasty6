use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InferenceBackend {
    Cpu,
    Cuda,
    Vulkan,
    OpenvinoNpu,
    Directml,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModelManifest {
    pub model_id: String,
    pub format: String,
    pub supported_backends: Vec<InferenceBackend>,
    pub precision: String,
    pub batch_shape: Vec<usize>,
    pub fallback_backend: InferenceBackend,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackendProbe {
    pub backend: InferenceBackend,
    pub available: bool,
    pub warmed: bool,
    pub output_equivalent: bool,
    pub p50_latency_ms: f64,
    pub p95_latency_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackendSelection {
    pub model_id: String,
    pub selected: InferenceBackend,
    pub p50_latency_ms: f64,
    pub p95_latency_ms: f64,
    pub used_fallback: bool,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum InferenceSelectionError {
    #[error("model manifest is malformed")]
    InvalidManifest,
    #[error("model manifest must support CPU and use CPU as the mandatory fallback")]
    CpuFallbackMissing,
    #[error("no warmed, equivalent CPU probe is available")]
    CpuProbeMissing,
}

/// Chooses the fastest equivalent warmed backend. A valid CPU fallback is mandatory.
///
/// # Errors
///
/// Rejects manifests or probe sets that cannot guarantee CPU continuity.
pub fn select_inference_backend(
    manifest: &ModelManifest,
    probes: &[BackendProbe],
) -> Result<BackendSelection, InferenceSelectionError> {
    if manifest.model_id.trim().is_empty()
        || manifest.format.trim().is_empty()
        || manifest.precision.trim().is_empty()
        || manifest.batch_shape.is_empty()
        || manifest.batch_shape.contains(&0)
        || manifest.supported_backends.is_empty()
    {
        return Err(InferenceSelectionError::InvalidManifest);
    }
    if manifest.fallback_backend != InferenceBackend::Cpu
        || !manifest.supported_backends.contains(&InferenceBackend::Cpu)
    {
        return Err(InferenceSelectionError::CpuFallbackMissing);
    }
    let cpu = probes
        .iter()
        .find(|probe| {
            probe.backend == InferenceBackend::Cpu
                && probe.available
                && probe.warmed
                && probe.output_equivalent
                && probe.p50_latency_ms.is_finite()
                && probe.p95_latency_ms.is_finite()
                && probe.p50_latency_ms >= 0.0
                && probe.p95_latency_ms >= probe.p50_latency_ms
        })
        .ok_or(InferenceSelectionError::CpuProbeMissing)?;
    let selected = probes
        .iter()
        .filter(|probe| {
            manifest.supported_backends.contains(&probe.backend)
                && probe.available
                && probe.warmed
                && probe.output_equivalent
                && probe.p50_latency_ms.is_finite()
                && probe.p95_latency_ms.is_finite()
                && probe.p50_latency_ms >= 0.0
                && probe.p95_latency_ms >= probe.p50_latency_ms
        })
        .min_by(|left, right| {
            left.p95_latency_ms
                .total_cmp(&right.p95_latency_ms)
                .then_with(|| left.backend.cmp(&right.backend))
        })
        .unwrap_or(cpu);
    Ok(BackendSelection {
        model_id: manifest.model_id.clone(),
        selected: selected.backend,
        p50_latency_ms: selected.p50_latency_ms,
        p95_latency_ms: selected.p95_latency_ms,
        used_fallback: selected.backend == InferenceBackend::Cpu,
        reason_codes: vec![
            if selected.backend == InferenceBackend::Cpu {
                "CPU_FALLBACK_SELECTED"
            } else {
                "ACCELERATOR_EQUIVALENCE_VERIFIED"
            }
            .to_owned(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_equivalent_accelerator_cannot_displace_cpu() {
        let manifest = ModelManifest {
            model_id: "continuation-v1".to_owned(),
            format: "ONNX".to_owned(),
            supported_backends: vec![InferenceBackend::Cpu, InferenceBackend::Cuda],
            precision: "FP32".to_owned(),
            batch_shape: vec![1, 32],
            fallback_backend: InferenceBackend::Cpu,
        };
        let selection = select_inference_backend(
            &manifest,
            &[
                BackendProbe {
                    backend: InferenceBackend::Cpu,
                    available: true,
                    warmed: true,
                    output_equivalent: true,
                    p50_latency_ms: 4.0,
                    p95_latency_ms: 5.0,
                },
                BackendProbe {
                    backend: InferenceBackend::Cuda,
                    available: true,
                    warmed: true,
                    output_equivalent: false,
                    p50_latency_ms: 1.0,
                    p95_latency_ms: 2.0,
                },
            ],
        )
        .unwrap();
        assert_eq!(selection.selected, InferenceBackend::Cpu);
    }

    #[test]
    fn malformed_cpu_latency_cannot_become_a_fallback() {
        let manifest = ModelManifest {
            model_id: "continuation-v1".to_owned(),
            format: "ONNX".to_owned(),
            supported_backends: vec![InferenceBackend::Cpu],
            precision: "FP32".to_owned(),
            batch_shape: vec![1, 32],
            fallback_backend: InferenceBackend::Cpu,
        };
        assert_eq!(
            select_inference_backend(
                &manifest,
                &[BackendProbe {
                    backend: InferenceBackend::Cpu,
                    available: true,
                    warmed: true,
                    output_equivalent: true,
                    p50_latency_ms: f64::NAN,
                    p95_latency_ms: 5.0,
                }],
            ),
            Err(InferenceSelectionError::CpuProbeMissing)
        );
    }
}
