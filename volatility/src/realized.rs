use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExpectedRealizedVariance {
    pub annualized_variance: f64,
    pub horizon_seconds: u32,
    pub observation_count: usize,
    pub estimator_version: String,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum RealizedVarianceError {
    #[error("realized-variance inputs are invalid or insufficient")]
    InvalidInput,
}

/// Produces a causal EWMA annualized variance baseline from chronological log returns.
///
/// # Errors
///
/// Returns an error for insufficient, non-finite, or invalidly scaled observations.
#[allow(clippy::cast_precision_loss)]
pub fn ewma_expected_realized_variance(
    log_returns: &[f64],
    periods_per_year: f64,
    decay: f64,
    horizon_seconds: u32,
) -> Result<ExpectedRealizedVariance, RealizedVarianceError> {
    if log_returns.len() < 2
        || log_returns.iter().any(|value| !value.is_finite())
        || !periods_per_year.is_finite()
        || periods_per_year <= 0.0
        || !decay.is_finite()
        || !(0.0..1.0).contains(&decay)
        || horizon_seconds == 0
    {
        return Err(RealizedVarianceError::InvalidInput);
    }
    let initial_count = log_returns.len().min(20);
    let mut variance = log_returns[..initial_count]
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        / initial_count as f64;
    for value in &log_returns[initial_count..] {
        variance = decay * variance + (1.0 - decay) * value * value;
    }
    let annualized_variance = variance * periods_per_year;
    if !annualized_variance.is_finite() || annualized_variance < 0.0 {
        return Err(RealizedVarianceError::InvalidInput);
    }
    Ok(ExpectedRealizedVariance {
        annualized_variance,
        horizon_seconds,
        observation_count: log_returns.len(),
        estimator_version: format!("CAUSAL_EWMA_RV_V1_DECAY_{decay:.6}"),
    })
}

/// Standard deviation of chronological volatility observations, expressed in decimal volatility.
///
/// # Errors
///
/// Returns an error when fewer than two finite, non-negative observations are supplied.
#[allow(clippy::cast_precision_loss)]
pub fn volatility_of_volatility(volatilities: &[f64]) -> Result<f64, RealizedVarianceError> {
    if volatilities.len() < 2
        || volatilities
            .iter()
            .any(|value| !value.is_finite() || *value < 0.0)
    {
        return Err(RealizedVarianceError::InvalidInput);
    }
    let mean = volatilities.iter().sum::<f64>() / volatilities.len() as f64;
    let variance = volatilities
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / (volatilities.len() - 1) as f64;
    Ok(variance.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ewma_is_causal_and_annualized() {
        let returns = [0.001, -0.002, 0.0015, -0.0005];
        let estimate = ewma_expected_realized_variance(&returns, 98_280.0, 0.94, 300).unwrap();
        assert!(estimate.annualized_variance > 0.0);
        assert_eq!(estimate.horizon_seconds, 300);
        assert_eq!(estimate.observation_count, 4);
    }
}
