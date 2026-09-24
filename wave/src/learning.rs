use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tasty6_core::ConfigHash;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReturnDistribution {
    pub p10: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
    pub expected_return: f64,
    pub expected_price: f64,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct FactorResidualKey {
    pub horizon_seconds: u32,
    pub regime: Option<String>,
    pub session_phase: Option<String>,
    pub factor_state: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FactorResidualExample {
    pub observed_at: DateTime<Utc>,
    pub horizon_seconds: u32,
    pub regime: String,
    pub session_phase: String,
    pub factor_state: String,
    pub predicted_return: f64,
    pub realized_return: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResidualCell {
    pub key: FactorResidualKey,
    pub sample_size: u64,
    pub location_shift: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FactorResidualArtifact {
    pub artifact_version: String,
    pub trained_through: DateTime<Utc>,
    pub minimum_samples: u64,
    pub config_hash: ConfigHash,
    pub cells: Vec<ResidualCell>,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResidualApplication {
    pub matched_key: Option<FactorResidualKey>,
    pub sample_size: u64,
    pub location_shift: f64,
    pub corrected: ReturnDistribution,
    pub artifact_version: String,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ResidualLearningError {
    #[error("residual training set is empty")]
    EmptyTrainingSet,
    #[error("residual example or distribution contains non-finite values")]
    NonFiniteValue,
    #[error("residual learner requires positive horizons and minimum sample size")]
    InvalidConfiguration,
    #[error("residual examples later than the declared training cutoff are forbidden")]
    FutureTrainingExample,
}

/// Compiles horizon-separated factor residuals at every specified fallback level.
///
/// # Errors
///
/// Rejects future, non-finite, empty, or horizonless training data.
pub fn compile_factor_residuals(
    examples: &[FactorResidualExample],
    trained_through: DateTime<Utc>,
    minimum_samples: u64,
    config_hash: ConfigHash,
    artifact_version: impl Into<String>,
) -> Result<FactorResidualArtifact, ResidualLearningError> {
    let artifact_version = artifact_version.into();
    if examples.is_empty() {
        return Err(ResidualLearningError::EmptyTrainingSet);
    }
    if minimum_samples == 0
        || config_hash.0.trim().is_empty()
        || artifact_version.trim().is_empty()
        || examples.iter().any(|example| {
            example.horizon_seconds == 0
                || example.regime.trim().is_empty()
                || example.session_phase.trim().is_empty()
                || example.factor_state.trim().is_empty()
        })
    {
        return Err(ResidualLearningError::InvalidConfiguration);
    }
    if examples
        .iter()
        .any(|example| example.observed_at > trained_through)
    {
        return Err(ResidualLearningError::FutureTrainingExample);
    }
    if examples.iter().any(|example| {
        !example.predicted_return.is_finite() || !example.realized_return.is_finite()
    }) {
        return Err(ResidualLearningError::NonFiniteValue);
    }
    let mut groups: BTreeMap<FactorResidualKey, Vec<f64>> = BTreeMap::new();
    for example in examples {
        let residual = example.realized_return - example.predicted_return;
        for key in fallback_keys(
            example.horizon_seconds,
            &example.regime,
            &example.session_phase,
            &example.factor_state,
        ) {
            groups.entry(key).or_default().push(residual);
        }
    }
    let mut cells = groups
        .into_iter()
        .filter_map(|(key, values)| {
            let sample_size = u64::try_from(values.len()).unwrap_or(u64::MAX);
            (sample_size >= minimum_samples).then(|| ResidualCell {
                key,
                sample_size,
                location_shift: robust_location(&values),
            })
        })
        .collect::<Vec<_>>();
    cells.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(FactorResidualArtifact {
        artifact_version,
        trained_through,
        minimum_samples,
        config_hash,
        cells,
        authority: "RESEARCH_CHALLENGER_NO_OPERATING_AUTHORITY".to_owned(),
    })
}

/// Applies the most specific available horizon-matched cell and shifts the complete distribution.
///
/// # Errors
///
/// Rejects malformed distributions; an unmatched context returns the distribution unchanged.
pub fn apply_factor_residual(
    artifact: &FactorResidualArtifact,
    horizon_seconds: u32,
    regime: &str,
    session_phase: &str,
    factor_state: &str,
    distribution: &ReturnDistribution,
) -> Result<ResidualApplication, ResidualLearningError> {
    if horizon_seconds == 0
        || artifact.artifact_version.trim().is_empty()
        || artifact.config_hash.0.trim().is_empty()
        || artifact.authority != "RESEARCH_CHALLENGER_NO_OPERATING_AUTHORITY"
        || artifact.cells.iter().any(|cell| {
            cell.key.horizon_seconds == 0
                || cell.sample_size < artifact.minimum_samples
                || !cell.location_shift.is_finite()
        })
    {
        return Err(ResidualLearningError::InvalidConfiguration);
    }
    if ![
        distribution.p10,
        distribution.p25,
        distribution.p50,
        distribution.p75,
        distribution.p90,
        distribution.expected_return,
        distribution.expected_price,
    ]
    .into_iter()
    .all(f64::is_finite)
        || distribution.expected_price <= 0.0
        || !(distribution.p10 <= distribution.p25
            && distribution.p25 <= distribution.p50
            && distribution.p50 <= distribution.p75
            && distribution.p75 <= distribution.p90)
    {
        return Err(ResidualLearningError::NonFiniteValue);
    }
    let match_cell = fallback_keys(horizon_seconds, regime, session_phase, factor_state)
        .into_iter()
        .find_map(|key| {
            artifact
                .cells
                .iter()
                .find(|cell| cell.key == key)
                .map(|cell| (key, cell))
        });
    let (matched_key, sample_size, shift) = match_cell.map_or((None, 0, 0.0), |(key, cell)| {
        (Some(key), cell.sample_size, cell.location_shift)
    });
    let corrected = ReturnDistribution {
        p10: distribution.p10 + shift,
        p25: distribution.p25 + shift,
        p50: distribution.p50 + shift,
        p75: distribution.p75 + shift,
        p90: distribution.p90 + shift,
        expected_return: distribution.expected_return + shift,
        expected_price: distribution.expected_price * (1.0 + shift),
    };
    Ok(ResidualApplication {
        matched_key,
        sample_size,
        location_shift: shift,
        corrected,
        artifact_version: artifact.artifact_version.clone(),
    })
}

fn fallback_keys(
    horizon_seconds: u32,
    regime: &str,
    session_phase: &str,
    factor_state: &str,
) -> [FactorResidualKey; 4] {
    [
        FactorResidualKey {
            horizon_seconds,
            regime: Some(regime.to_owned()),
            session_phase: Some(session_phase.to_owned()),
            factor_state: Some(factor_state.to_owned()),
        },
        FactorResidualKey {
            horizon_seconds,
            regime: Some(regime.to_owned()),
            session_phase: None,
            factor_state: Some(factor_state.to_owned()),
        },
        FactorResidualKey {
            horizon_seconds,
            regime: Some(regime.to_owned()),
            session_phase: None,
            factor_state: None,
        },
        FactorResidualKey {
            horizon_seconds,
            regime: None,
            session_phase: None,
            factor_state: None,
        },
    ]
}

#[allow(clippy::cast_precision_loss)]
fn robust_location(values: &[f64]) -> f64 {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    if ordered.len().is_multiple_of(2) {
        f64::midpoint(ordered[ordered.len() / 2 - 1], ordered[ordered.len() / 2])
    } else {
        ordered[ordered.len() / 2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn example(at: DateTime<Utc>, horizon_seconds: u32, residual: f64) -> FactorResidualExample {
        FactorResidualExample {
            observed_at: at,
            horizon_seconds,
            regime: "TREND".to_owned(),
            session_phase: "OPEN".to_owned(),
            factor_state: "MARKET_UP".to_owned(),
            predicted_return: 0.01,
            realized_return: 0.01 + residual,
        }
    }

    fn distribution() -> ReturnDistribution {
        ReturnDistribution {
            p10: -0.02,
            p25: -0.01,
            p50: 0.0,
            p75: 0.01,
            p90: 0.02,
            expected_return: 0.001,
            expected_price: 100.0,
        }
    }

    #[test]
    fn horizon_is_part_of_every_residual_key() {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let artifact = compile_factor_residuals(
            &[
                example(at, 60, 0.01),
                example(at + Duration::seconds(1), 60, 0.01),
                example(at, 300, -0.02),
                example(at + Duration::seconds(1), 300, -0.02),
            ],
            at + Duration::seconds(2),
            2,
            ConfigHash("config".to_owned()),
            "residual-v1",
        )
        .unwrap();
        let short =
            apply_factor_residual(&artifact, 60, "TREND", "OPEN", "MARKET_UP", &distribution())
                .unwrap();
        let long = apply_factor_residual(
            &artifact,
            300,
            "TREND",
            "OPEN",
            "MARKET_UP",
            &distribution(),
        )
        .unwrap();
        assert!((short.location_shift - 0.01).abs() < 1e-12);
        assert!((long.location_shift - -0.02).abs() < 1e-12);
    }

    #[test]
    fn location_correction_shifts_the_complete_distribution() {
        let at = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let artifact = compile_factor_residuals(
            &[example(at, 60, 0.01)],
            at,
            1,
            ConfigHash("config".to_owned()),
            "residual-v1",
        )
        .unwrap();
        let applied =
            apply_factor_residual(&artifact, 60, "TREND", "OPEN", "MARKET_UP", &distribution())
                .unwrap();
        assert!((applied.corrected.p10 - -0.01).abs() < 1e-12);
        assert!((applied.corrected.p90 - 0.03).abs() < 1e-12);
        assert!((applied.corrected.expected_return - 0.011).abs() < 1e-12);
        assert!((applied.corrected.expected_price - 101.0).abs() < 1e-12);
    }
}
