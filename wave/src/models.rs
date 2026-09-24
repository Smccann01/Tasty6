use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use tasty6_core::ConfigHash;
use thiserror::Error;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SpecialistTarget {
    IgnitionUp,
    IgnitionDown,
    Continuation { horizon_seconds: u32 },
    Exhaustion { horizon_seconds: u32 },
    Reversal { horizon_seconds: u32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelExample {
    pub observed_at: DateTime<Utc>,
    pub feature_values: Vec<f64>,
    pub label: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogisticArtifact {
    pub model_id: String,
    pub target: SpecialistTarget,
    pub feature_names: Vec<String>,
    pub feature_means: Vec<f64>,
    pub feature_scales: Vec<f64>,
    pub intercept: f64,
    pub weights: Vec<f64>,
    pub trained_through: DateTime<Utc>,
    pub training_examples: u64,
    pub config_hash: ConfigHash,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogisticTrainingPolicy {
    pub iterations: u32,
    pub learning_rate: f64,
    pub l2_penalty: f64,
}

impl Default for LogisticTrainingPolicy {
    fn default() -> Self {
        Self {
            iterations: 500,
            learning_rate: 0.05,
            l2_penalty: 0.001,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecisionStump {
    pub feature_index: usize,
    pub threshold: f64,
    pub left_logit: f64,
    pub right_logit: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GbdtArtifact {
    pub model_id: String,
    pub target: SpecialistTarget,
    pub feature_names: Vec<String>,
    pub base_logit: f64,
    pub learning_rate: f64,
    pub stumps: Vec<DecisionStump>,
    pub trained_through: DateTime<Utc>,
    pub training_examples: u64,
    pub config_hash: ConfigHash,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GbdtTrainingPolicy {
    pub rounds: u32,
    pub learning_rate: f64,
    pub minimum_leaf_examples: usize,
}

impl Default for GbdtTrainingPolicy {
    fn default() -> Self {
        Self {
            rounds: 24,
            learning_rate: 0.10,
            minimum_leaf_examples: 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BinaryModelMetrics {
    pub examples: u64,
    pub positives: u64,
    pub brier_score: f64,
    pub log_loss: f64,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ModelTrainingError {
    #[error("model training configuration is invalid")]
    InvalidPolicy,
    #[error("model training examples are empty, non-finite, or dimensionally inconsistent")]
    InvalidExamples,
    #[error("training example occurs after the immutable training cutoff")]
    FutureTrainingExample,
    #[error("model feature vector dimension is inconsistent with its artifact")]
    FeatureDimensionMismatch,
    #[error("model artifact is malformed or has no inference authority")]
    InvalidArtifact,
}

/// Trains the interpretable logistic control using only examples at or before the cutoff.
///
/// # Errors
///
/// Rejects future, malformed, non-finite, single-class, or dimensionally inconsistent evidence.
#[allow(clippy::cast_precision_loss, clippy::too_many_arguments)]
pub fn train_logistic_control(
    model_id: impl Into<String>,
    target: SpecialistTarget,
    feature_names: Vec<String>,
    examples: &[ModelExample],
    trained_through: DateTime<Utc>,
    config_hash: ConfigHash,
    policy: &LogisticTrainingPolicy,
) -> Result<LogisticArtifact, ModelTrainingError> {
    let model_id = model_id.into();
    validate_examples(&feature_names, examples, trained_through)?;
    if model_id.trim().is_empty()
        || config_hash.0.trim().is_empty()
        || !valid_target(&target)
        || policy.iterations == 0
        || !policy.learning_rate.is_finite()
        || policy.learning_rate <= 0.0
        || policy.learning_rate > 1.0
        || !policy.l2_penalty.is_finite()
        || policy.l2_penalty < 0.0
        || policy.l2_penalty > 1.0
    {
        return Err(ModelTrainingError::InvalidPolicy);
    }
    let dimensions = feature_names.len();
    let (means, scales) = normalization(examples, dimensions);
    let positive_rate =
        examples.iter().filter(|row| row.label).count() as f64 / examples.len() as f64;
    let mut intercept = logit(positive_rate.clamp(1e-6, 1.0 - 1e-6));
    let mut weights = vec![0.0; dimensions];
    let count = examples.len() as f64;
    for _ in 0..policy.iterations {
        let mut intercept_gradient = 0.0;
        let mut gradients = vec![0.0; dimensions];
        for example in examples {
            let normalized = normalize(&example.feature_values, &means, &scales);
            let prediction = sigmoid(intercept + dot(&weights, &normalized));
            let error = prediction - f64::from(example.label);
            intercept_gradient += error;
            for (gradient, value) in gradients.iter_mut().zip(normalized) {
                *gradient += error * value;
            }
        }
        intercept -= policy.learning_rate * intercept_gradient / count;
        for (weight, gradient) in weights.iter_mut().zip(gradients) {
            *weight -= policy.learning_rate * (gradient / count + policy.l2_penalty * *weight);
        }
    }
    if !intercept.is_finite() || weights.iter().any(|weight| !weight.is_finite()) {
        return Err(ModelTrainingError::InvalidArtifact);
    }
    Ok(LogisticArtifact {
        model_id,
        target,
        feature_names,
        feature_means: means,
        feature_scales: scales,
        intercept,
        weights,
        trained_through,
        training_examples: u64::try_from(examples.len()).unwrap_or(u64::MAX),
        config_hash,
        authority: "RESEARCH_LOGISTIC_CONTROL_NO_PROMOTION_AUTHORITY".to_owned(),
    })
}

/// Trains a deterministic gradient-boosted decision-stump challenger.
///
/// # Errors
///
/// Rejects malformed evidence or policies that cannot support two bounded leaves.
#[allow(
    clippy::cast_precision_loss,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]
pub fn train_gbdt_challenger(
    model_id: impl Into<String>,
    target: SpecialistTarget,
    feature_names: Vec<String>,
    examples: &[ModelExample],
    trained_through: DateTime<Utc>,
    config_hash: ConfigHash,
    policy: &GbdtTrainingPolicy,
) -> Result<GbdtArtifact, ModelTrainingError> {
    let model_id = model_id.into();
    validate_examples(&feature_names, examples, trained_through)?;
    if model_id.trim().is_empty()
        || config_hash.0.trim().is_empty()
        || !valid_target(&target)
        || policy.rounds == 0
        || !policy.learning_rate.is_finite()
        || !(0.0..=1.0).contains(&policy.learning_rate)
        || policy.learning_rate == 0.0
        || policy.minimum_leaf_examples == 0
        || policy.minimum_leaf_examples.saturating_mul(2) > examples.len()
    {
        return Err(ModelTrainingError::InvalidPolicy);
    }
    let positive_rate =
        examples.iter().filter(|row| row.label).count() as f64 / examples.len() as f64;
    let base_logit = logit(positive_rate.clamp(1e-6, 1.0 - 1e-6));
    let mut logits = vec![base_logit; examples.len()];
    let mut stumps = Vec::new();
    for _ in 0..policy.rounds {
        let residuals = examples
            .iter()
            .zip(&logits)
            .map(|(example, current)| f64::from(example.label) - sigmoid(*current))
            .collect::<Vec<_>>();
        let mut best: Option<(f64, DecisionStump)> = None;
        for feature_index in 0..feature_names.len() {
            let mut values = examples
                .iter()
                .map(|example| example.feature_values[feature_index])
                .collect::<Vec<_>>();
            values.sort_by(f64::total_cmp);
            values.dedup_by(|left, right| left.total_cmp(right).is_eq());
            for pair in values.windows(2) {
                let threshold = f64::midpoint(pair[0], pair[1]);
                let mut left = Vec::new();
                let mut right = Vec::new();
                for (example, residual) in examples.iter().zip(&residuals) {
                    if example.feature_values[feature_index] <= threshold {
                        left.push(*residual);
                    } else {
                        right.push(*residual);
                    }
                }
                if left.len() < policy.minimum_leaf_examples
                    || right.len() < policy.minimum_leaf_examples
                {
                    continue;
                }
                let left_logit = average(&left);
                let right_logit = average(&right);
                let loss = left
                    .iter()
                    .map(|value| (value - left_logit).powi(2))
                    .chain(right.iter().map(|value| (value - right_logit).powi(2)))
                    .sum::<f64>();
                let stump = DecisionStump {
                    feature_index,
                    threshold,
                    left_logit,
                    right_logit,
                };
                if best.as_ref().is_none_or(|(best_loss, best_stump)| {
                    let loss_ordering = loss.total_cmp(best_loss);
                    loss_ordering.is_lt()
                        || (loss_ordering.is_eq()
                            && (feature_index < best_stump.feature_index
                                || (feature_index == best_stump.feature_index
                                    && threshold.total_cmp(&best_stump.threshold).is_lt())))
                }) {
                    best = Some((loss, stump));
                }
            }
        }
        let Some((_, stump)) = best else {
            break;
        };
        for (example, current) in examples.iter().zip(&mut logits) {
            let leaf = if example.feature_values[stump.feature_index] <= stump.threshold {
                stump.left_logit
            } else {
                stump.right_logit
            };
            *current += policy.learning_rate * leaf;
        }
        stumps.push(stump);
    }
    Ok(GbdtArtifact {
        model_id,
        target,
        feature_names,
        base_logit,
        learning_rate: policy.learning_rate,
        stumps,
        trained_through,
        training_examples: u64::try_from(examples.len()).unwrap_or(u64::MAX),
        config_hash,
        authority: "RESEARCH_GBDT_CHALLENGER_NO_PROMOTION_AUTHORITY".to_owned(),
    })
}

/// Runs logistic control inference.
///
/// # Errors
///
/// Rejects wrong-dimensional or non-finite feature vectors.
pub fn infer_logistic(
    artifact: &LogisticArtifact,
    features: &[f64],
) -> Result<f64, ModelTrainingError> {
    if artifact.model_id.trim().is_empty()
        || artifact.authority != "RESEARCH_LOGISTIC_CONTROL_NO_PROMOTION_AUTHORITY"
        || artifact.config_hash.0.trim().is_empty()
        || artifact.feature_names.is_empty()
        || artifact.feature_means.len() != artifact.feature_names.len()
        || artifact.feature_scales.len() != artifact.feature_names.len()
        || artifact.weights.len() != artifact.feature_names.len()
        || !artifact.intercept.is_finite()
        || artifact
            .feature_means
            .iter()
            .chain(&artifact.weights)
            .any(|value| !value.is_finite())
        || artifact
            .feature_scales
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        || !valid_target(&artifact.target)
    {
        return Err(ModelTrainingError::InvalidArtifact);
    }
    if features.len() != artifact.feature_names.len()
        || features.iter().any(|value| !value.is_finite())
    {
        return Err(ModelTrainingError::FeatureDimensionMismatch);
    }
    Ok(sigmoid(
        artifact.intercept
            + dot(
                &artifact.weights,
                &normalize(features, &artifact.feature_means, &artifact.feature_scales),
            ),
    ))
}

/// Runs GBDT challenger inference.
///
/// # Errors
///
/// Rejects wrong-dimensional or non-finite feature vectors.
pub fn infer_gbdt(artifact: &GbdtArtifact, features: &[f64]) -> Result<f64, ModelTrainingError> {
    if artifact.model_id.trim().is_empty()
        || artifact.authority != "RESEARCH_GBDT_CHALLENGER_NO_PROMOTION_AUTHORITY"
        || artifact.config_hash.0.trim().is_empty()
        || artifact.feature_names.is_empty()
        || !artifact.base_logit.is_finite()
        || !artifact.learning_rate.is_finite()
        || artifact.learning_rate <= 0.0
        || artifact.learning_rate > 1.0
        || !valid_target(&artifact.target)
        || artifact.stumps.iter().any(|stump| {
            stump.feature_index >= artifact.feature_names.len()
                || ![stump.threshold, stump.left_logit, stump.right_logit]
                    .into_iter()
                    .all(f64::is_finite)
        })
    {
        return Err(ModelTrainingError::InvalidArtifact);
    }
    if features.len() != artifact.feature_names.len()
        || features.iter().any(|value| !value.is_finite())
    {
        return Err(ModelTrainingError::FeatureDimensionMismatch);
    }
    let logit = artifact
        .stumps
        .iter()
        .fold(artifact.base_logit, |sum, stump| {
            let leaf = if features[stump.feature_index] <= stump.threshold {
                stump.left_logit
            } else {
                stump.right_logit
            };
            sum + artifact.learning_rate * leaf
        });
    Ok(sigmoid(logit))
}

/// Scores a fixed chronological holdout without changing either artifact.
///
/// # Errors
///
/// Rejects empty or malformed holdout evidence.
pub fn evaluate_binary_model(
    examples: &[ModelExample],
    infer: impl Fn(&[f64]) -> Result<f64, ModelTrainingError>,
) -> Result<BinaryModelMetrics, ModelTrainingError> {
    if examples.is_empty() {
        return Err(ModelTrainingError::InvalidExamples);
    }
    let mut brier = 0.0;
    let mut log_loss = 0.0;
    let mut positives = 0_u64;
    for example in examples {
        let probability = infer(&example.feature_values)?.clamp(1e-12, 1.0 - 1e-12);
        let label = f64::from(example.label);
        brier += (probability - label).powi(2);
        log_loss -= label.mul_add(probability.ln(), (1.0 - label) * (1.0 - probability).ln());
        positives += u64::from(example.label);
    }
    #[allow(clippy::cast_precision_loss)]
    let count = examples.len() as f64;
    Ok(BinaryModelMetrics {
        examples: u64::try_from(examples.len()).unwrap_or(u64::MAX),
        positives,
        brier_score: brier / count,
        log_loss: log_loss / count,
    })
}

fn validate_examples(
    feature_names: &[String],
    examples: &[ModelExample],
    trained_through: DateTime<Utc>,
) -> Result<(), ModelTrainingError> {
    if feature_names.is_empty()
        || feature_names.iter().any(|name| name.trim().is_empty())
        || feature_names.iter().collect::<BTreeSet<_>>().len() != feature_names.len()
        || examples.is_empty()
        || examples
            .iter()
            .any(|row| row.feature_values.len() != feature_names.len())
        || examples
            .iter()
            .flat_map(|row| &row.feature_values)
            .any(|value| !value.is_finite())
        || examples.iter().all(|row| row.label)
        || examples.iter().all(|row| !row.label)
    {
        return Err(ModelTrainingError::InvalidExamples);
    }
    if examples.iter().any(|row| row.observed_at > trained_through) {
        return Err(ModelTrainingError::FutureTrainingExample);
    }
    Ok(())
}

fn valid_target(target: &SpecialistTarget) -> bool {
    match target {
        SpecialistTarget::IgnitionUp | SpecialistTarget::IgnitionDown => true,
        SpecialistTarget::Continuation { horizon_seconds }
        | SpecialistTarget::Exhaustion { horizon_seconds }
        | SpecialistTarget::Reversal { horizon_seconds } => {
            crate::OPERATING_HORIZONS_SECONDS.contains(horizon_seconds)
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn normalization(examples: &[ModelExample], dimensions: usize) -> (Vec<f64>, Vec<f64>) {
    let count = examples.len() as f64;
    let means = (0..dimensions)
        .map(|index| {
            examples
                .iter()
                .map(|row| row.feature_values[index])
                .sum::<f64>()
                / count
        })
        .collect::<Vec<_>>();
    let scales = (0..dimensions)
        .map(|index| {
            (examples
                .iter()
                .map(|row| (row.feature_values[index] - means[index]).powi(2))
                .sum::<f64>()
                / count)
                .sqrt()
                .max(1e-9)
        })
        .collect::<Vec<_>>();
    (means, scales)
}

fn normalize(values: &[f64], means: &[f64], scales: &[f64]) -> Vec<f64> {
    values
        .iter()
        .zip(means)
        .zip(scales)
        .map(|((value, mean), scale)| (value - mean) / scale)
        .collect()
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

#[allow(clippy::cast_precision_loss)]
fn average(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn sigmoid(value: f64) -> f64 {
    1.0 / (1.0 + (-value.clamp(-30.0, 30.0)).exp())
}

fn logit(probability: f64) -> f64 {
    (probability / (1.0 - probability)).ln()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn examples(at: DateTime<Utc>) -> Vec<ModelExample> {
        (0_i32..40)
            .map(|index| ModelExample {
                observed_at: at + Duration::seconds(i64::from(index)),
                feature_values: vec![f64::from(index) / 40.0],
                label: index >= 20,
            })
            .collect()
    }

    #[test]
    fn logistic_control_learns_separable_wave_evidence() {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let examples = examples(at);
        let artifact = train_logistic_control(
            "continuation-logistic-v1",
            SpecialistTarget::Continuation {
                horizon_seconds: 60,
            },
            vec!["flow_persistence".to_owned()],
            &examples,
            at + Duration::seconds(40),
            ConfigHash("config".to_owned()),
            &LogisticTrainingPolicy::default(),
        )
        .unwrap();
        assert!(infer_logistic(&artifact, &[0.9]).unwrap() > 0.8);
        assert!(infer_logistic(&artifact, &[0.1]).unwrap() < 0.2);
    }

    #[test]
    fn gbdt_challenger_is_fitted_without_promotion_authority() {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let examples = examples(at);
        let artifact = train_gbdt_challenger(
            "continuation-gbdt-v1",
            SpecialistTarget::Continuation {
                horizon_seconds: 60,
            },
            vec!["flow_persistence".to_owned()],
            &examples,
            at + Duration::seconds(40),
            ConfigHash("config".to_owned()),
            &GbdtTrainingPolicy {
                minimum_leaf_examples: 4,
                ..GbdtTrainingPolicy::default()
            },
        )
        .unwrap();
        assert!(!artifact.stumps.is_empty());
        assert!(artifact.authority.contains("NO_PROMOTION_AUTHORITY"));
        assert!(infer_gbdt(&artifact, &[0.9]).unwrap() > infer_gbdt(&artifact, &[0.1]).unwrap());
    }

    #[test]
    fn future_training_rows_are_rejected() {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let result = train_logistic_control(
            "future",
            SpecialistTarget::IgnitionUp,
            vec!["action".to_owned()],
            &examples(at),
            at + Duration::seconds(10),
            ConfigHash("config".to_owned()),
            &LogisticTrainingPolicy::default(),
        );
        assert_eq!(result, Err(ModelTrainingError::FutureTrainingExample));
    }
}
